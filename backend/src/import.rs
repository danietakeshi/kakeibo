//! Importação de extratos OFX para o banco, com detecção de duplicatas.

use crate::installments;
use crate::ofx::{self, OfxStatement, StatementKind};
use crate::rules;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Debug, Serialize)]
pub struct ImportSummary {
    pub import_id: i64,
    pub statements: Vec<StatementSummary>,
    pub inserted: usize,
    pub skipped_duplicates: usize,
    /// Transações novas classificadas automaticamente por regra.
    pub auto_classified: usize,
}

#[derive(Debug, Serialize)]
pub struct StatementSummary {
    pub account_id: i64,
    pub account_name: String,
    pub account_created: bool,
    pub start: Option<String>,
    pub end: Option<String>,
    pub ledger_balance_cents: Option<i64>,
    pub inserted: usize,
    pub skipped_duplicates: usize,
    pub installments_linked: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Ofx(#[from] ofx::OfxError),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

/// Nome do banco pelo código COMPE.
pub fn institution_name(bank_code: Option<&str>, org: Option<&str>) -> Option<String> {
    let code = bank_code.map(|c| c.trim_start_matches('0'));
    let known = match code {
        Some("341") => Some("Itaú"),
        Some("237") => Some("Bradesco"),
        Some("208") => Some("BTG Pactual"),
        Some("1") => Some("Banco do Brasil"),
        Some("104") => Some("Caixa"),
        Some("33") => Some("Santander"),
        Some("260") => Some("Nubank"),
        Some("77") => Some("Inter"),
        _ => None,
    };
    known.map(str::to_string).or_else(|| org.map(str::to_string))
}

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase()
}

/// Chave de deduplicação: hash dos campos estáveis da transação mais um
/// contador de ocorrência, para que duas compras idênticas no mesmo dia
/// não sejam confundidas, enquanto reimportar o mesmo extrato (ou um
/// período sobreposto) não duplique nada.
fn dedup_base(t: &ofx::OfxTransaction) -> String {
    let mut h = Sha256::new();
    h.update(t.fitid.as_deref().unwrap_or("").trim().as_bytes());
    h.update(b"|");
    h.update(t.posted.to_string().as_bytes());
    h.update(b"|");
    h.update(t.amount_cents.to_string().as_bytes());
    h.update(b"|");
    h.update(normalize(&t.description()).as_bytes());
    h.update(b"|");
    h.update(normalize(t.memo.as_deref().unwrap_or("")).as_bytes());
    hex::encode(h.finalize())
}

fn find_or_create_account(conn: &Connection, st: &OfxStatement) -> rusqlite::Result<(i64, String, bool)> {
    let kind = match st.kind {
        StatementKind::CreditCard => "credit_card",
        StatementKind::Bank => match st.account.account_type.as_deref() {
            Some("SAVINGS") => "savings",
            _ => "checking",
        },
    };
    let bank_code = st.account.bank_id.clone().unwrap_or_default();
    let number = st.account.account_id.trim().to_string();
    if let Some((id, name)) = conn
        .query_row(
            "SELECT id, name FROM accounts WHERE bank_code = ?1 AND account_number = ?2 AND kind = ?3",
            params![bank_code, number, kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
    {
        return Ok((id, name, false));
    }
    let institution = institution_name(st.account.bank_id.as_deref(), st.org.as_deref());
    let suffix: String = number
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let label = match kind {
        "credit_card" => "Cartão",
        "savings" => "Poupança",
        _ => "Conta",
    };
    let name = format!("{} {} {}", institution.as_deref().unwrap_or("Banco"), label, suffix);
    conn.execute(
        "INSERT INTO accounts (name, institution, bank_code, branch, account_number, kind) VALUES (?1,?2,?3,?4,?5,?6)",
        params![name, institution, bank_code, st.account.branch_id, number, kind],
    )?;
    Ok((conn.last_insert_rowid(), name, true))
}

fn link_installment(
    conn: &Connection,
    account_id: i64,
    is_card: bool,
    t: &ofx::OfxTransaction,
) -> rusqlite::Result<Option<(i64, u32)>> {
    let Some(d) = installments::detect(&t.description(), is_card) else {
        return Ok(None);
    };
    let amount = t.amount_cents.abs();
    let start = installments::start_month(t.posted, d.number);
    // Aceita o mês inicial com 1 mês de tolerância: a data de lançamento
    // pode ser a da compra ou a do fechamento da fatura.
    let candidates = [
        Some(start.clone()),
        installments::month_of(&start, 0),
        installments::month_of(&start, 2),
    ];
    for m in candidates.iter().flatten() {
        if let Some(id) = conn
            .query_row(
                "SELECT id FROM installment_plans WHERE account_id=?1 AND description=?2 AND total_installments=?3
                 AND installment_amount_cents=?4 AND start_month=?5",
                params![account_id, d.base_description, d.total, amount, m],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(Some((id, d.number)));
        }
    }
    let kind = if is_card {
        "card_purchase"
    } else {
        let up = d.base_description.as_str();
        if up.contains("FINANC") {
            "financing"
        } else if up.contains("EMPREST") || up.contains("CREDITO PESSOAL") || up.contains("CDC") {
            "loan"
        } else {
            "other"
        }
    };
    conn.execute(
        "INSERT INTO installment_plans (account_id, description, kind, total_installments, installment_amount_cents, start_month, auto_detected)
         VALUES (?1,?2,?3,?4,?5,?6,1)",
        params![account_id, d.base_description, kind, d.total, amount, start],
    )?;
    Ok(Some((conn.last_insert_rowid(), d.number)))
}

/// Importa um arquivo OFX inteiro numa única transação do banco.
pub fn import_ofx(conn: &mut Connection, filename: Option<&str>, bytes: &[u8]) -> Result<ImportSummary, ImportError> {
    let statements = ofx::parse(bytes)?;
    let file_hash = hex::encode(Sha256::digest(bytes));
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO imports (source, filename, file_sha256, inserted, skipped) VALUES ('ofx', ?1, ?2, 0, 0)",
        params![filename, file_hash],
    )?;
    let import_id = tx.last_insert_rowid();
    let mut summaries = Vec::new();
    for st in &statements {
        let (account_id, account_name, created) = find_or_create_account(&tx, st)?;
        let is_card = st.kind == StatementKind::CreditCard;
        let mut seen: HashMap<String, u32> = HashMap::new();
        let (mut inserted, mut skipped, mut linked) = (0, 0, 0);
        for t in &st.transactions {
            let base = dedup_base(t);
            let occ = seen.entry(base.clone()).or_insert(0);
            let key = format!("{base}:{occ}");
            *occ += 1;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM transactions WHERE account_id=?1 AND dedup_key=?2)",
                params![account_id, key],
                |r| r.get(0),
            )?;
            if exists {
                skipped += 1;
                continue;
            }
            let inst = link_installment(&tx, account_id, is_card, t)?;
            if inst.is_some() {
                linked += 1;
            }
            tx.execute(
                "INSERT INTO transactions (account_id, posted_at, amount_cents, description, memo, trn_type, fitid,
                    dedup_key, import_id, installment_plan_id, installment_number)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    account_id,
                    t.posted.to_string(),
                    t.amount_cents,
                    t.description(),
                    t.memo,
                    t.trn_type,
                    t.fitid,
                    key,
                    import_id,
                    inst.map(|i| i.0),
                    inst.map(|i| i.1),
                ],
            )?;
            inserted += 1;
        }
        summaries.push(StatementSummary {
            account_id,
            account_name,
            account_created: created,
            start: st.start.map(|d| d.to_string()),
            end: st.end.map(|d| d.to_string()),
            ledger_balance_cents: st.ledger_balance_cents,
            inserted,
            skipped_duplicates: skipped,
            installments_linked: linked,
        });
    }
    let inserted: usize = summaries.iter().map(|s| s.inserted).sum();
    let skipped: usize = summaries.iter().map(|s| s.skipped_duplicates).sum();
    tx.execute(
        "UPDATE imports SET inserted=?1, skipped=?2 WHERE id=?3",
        params![inserted as i64, skipped as i64, import_id],
    )?;
    let auto = rules::apply(&tx, rules::Scope::Import(import_id))?;
    tx.commit()?;
    Ok(ImportSummary {
        import_id,
        statements: summaries,
        inserted,
        skipped_duplicates: skipped,
        auto_classified: auto.classified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn card_ofx(extra: &str) -> String {
        format!(
            "OFXHEADER:100\nDATA:OFXSGML\n\n<OFX><SIGNONMSGSRSV1><SONRS><FI><ORG>BTG</FI></SONRS></SIGNONMSGSRSV1>\
<CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>BRL<CCACCTFROM><ACCTID>4111XXXX9999</CCACCTFROM><BANKTRANLIST>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261110<TRNAMT>-199.90<MEMO>MAGAZINE LOJA 03/10</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261111<TRNAMT>-12.00<MEMO>PADARIA</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261111<TRNAMT>-12.00<MEMO>PADARIA</STMTTRN>\
{extra}</BANKTRANLIST></CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>"
        )
    }

    #[test]
    fn reimport_does_not_duplicate_and_keeps_identical_purchases() {
        let mut conn = db::open_in_memory().unwrap();
        let s1 = import_ofx(&mut conn, Some("nov.ofx"), card_ofx("").as_bytes()).unwrap();
        assert_eq!(s1.inserted, 3, "as duas padarias idênticas são mantidas");
        assert!(s1.statements[0].account_created);
        assert_eq!(s1.statements[0].installments_linked, 1);

        let next = "<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261210<TRNAMT>-199.90<MEMO>MAGAZINE LOJA 04/10</STMTTRN>";
        let s2 = import_ofx(&mut conn, Some("dez.ofx"), card_ofx(next).as_bytes()).unwrap();
        assert_eq!(s2.inserted, 1);
        assert_eq!(s2.skipped_duplicates, 3);
        assert!(!s2.statements[0].account_created);

        let plans: i64 = conn
            .query_row("SELECT COUNT(*) FROM installment_plans", [], |r| r.get(0))
            .unwrap();
        assert_eq!(plans, 1, "parcelas 03/10 e 04/10 caem no mesmo plano");
        let (start, kind): (String, String) = conn
            .query_row("SELECT start_month, kind FROM installment_plans", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(start, "2026-09");
        assert_eq!(kind, "card_purchase");
    }

    #[test]
    fn names_known_banks() {
        assert_eq!(institution_name(Some("0341"), None).unwrap(), "Itaú");
        assert_eq!(institution_name(Some("999"), Some("XPTO")).unwrap(), "XPTO");
    }
}
