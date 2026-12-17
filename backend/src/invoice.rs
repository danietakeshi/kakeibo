//! Importação da fatura do cartão de crédito em PDF.
//!
//! O texto do PDF é extraído e cada linha no formato
//! `DD/MM DESCRIÇÃO [nn/mm] VALOR` vira um lançamento. Funciona com o
//! layout comum das faturas brasileiras (inclusive duas colunas na mesma
//! linha). Itens que já vieram pelo OFX do cartão são reconhecidos e não
//! duplicados, e o pagamento da fatura na conta corrente é conciliado.

use crate::import::institution_name;
use crate::installments;
use crate::ofx::parse_amount_cents;
use crate::rules;
use chrono::{Datelike, Months, NaiveDate};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

#[derive(Debug, thiserror::Error)]
pub enum InvoiceError {
    #[error("não foi possível ler o PDF: {0}")]
    Pdf(String),
    #[error("nenhum lançamento encontrado no PDF (o layout pode não ser suportado ainda)")]
    NoItems,
    #[error("não encontrei a data de vencimento no PDF; informe-a no campo due_date (AAAA-MM-DD)")]
    NoDueDate,
    #[error("{0}")]
    Invalid(String),
    #[error("PDF protegido: {0}")]
    Password(String),
    #[error(
        "este PDF não tem texto, só desenho (acontece com o Imprimir como PDF e com faturas escaneadas). \
         Use o PDF original baixado do app ou do site do banco; se ele tiver senha, informe a senha"
    )]
    NoText,
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InvoiceItem {
    pub date: NaiveDate,
    pub description: String,
    /// Negativo = compra; positivo = crédito/estorno/pagamento.
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParsedInvoice {
    /// Qual leitor reconheceu o arquivo ("bradesco" ou "generico").
    pub layout: &'static str,
    /// Vencimento; numa fatura em aberto sem vencimento, a data de emissão.
    pub due_date: Option<NaiveDate>,
    pub total_cents: Option<i64>,
    pub items: Vec<InvoiceItem>,
}

const AMOUNT: &str = r"\d{1,3}(?:\.\d{3})*,\d{2}";

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:^|\s)(\d{{2}})/(\d{{2}})(?:/\d{{2,4}})?\s+(.+?)\s+(-\s?)?(?:R\$\s?)?(-\s?)?({AMOUNT})(\s?-)?(?:\s|$)"
    ))
    .unwrap()
});
/// Bradesco (app Bradesco Cartões): "DD/MM HISTÓRICO BRL <orig> <US$> R$ <cotação> <R$>".
static BRADESCO_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(\d{{2}})/(\d{{2}})\s+(.+?)\s+([A-Z]{{3}})\s+-?{AMOUNT}\s+-?{AMOUNT}\s+R\$\s+-?{AMOUNT}\s+(-?)({AMOUNT})$"
    ))
    .unwrap()
});
static DUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)venc\w*\W{0,20}?(?:em\W*)?(\d{2})/(\d{2})/(\d{2,4})").unwrap());
/// Data de emissão/consulta, usada quando não há vencimento (fatura em aberto).
static ISSUED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:data|emiss[aã]o)\W{0,5}(\d{2})/(\d{2})/(\d{4})").unwrap());
static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:total\s+(?:desta|da)\s+fatura|valor\s+total(?:\s+da\s+fatura)?|total\s+a\s+pagar)[^\d\n]{{0,40}}?({AMOUNT})"
    ))
    .unwrap()
});
/// Linhas de resumo que parecem lançamento mas não são.
static SKIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(total|subtotal|saldo|limite|pagamento\s+m[ií]nimo|vencimento|fechamento|encargos\s+m[aá]x)")
        .unwrap()
});
/// Pagamento da fatura anterior (fica fora da soma desta fatura).
static PAYMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bPAG(AMENTO|TO)\b").unwrap());
static CREDIT_WORDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(PAGAMENTO|PAGTO|ESTORNO|CR[EÉ]DITO|DEVOLU|REEMBOLSO|CASHBACK)").unwrap());

fn date_from(c: &regex::Captures, d: usize, m: usize, y: usize) -> Option<NaiveDate> {
    let year: i32 = c[y].parse().ok()?;
    let year = if year < 100 { 2000 + year } else { year };
    NaiveDate::from_ymd_opt(year, c[m].parse().ok()?, c[d].parse().ok()?)
}

/// Data de lançamento de um item da fatura.
///
/// A fatura mostra só dia/mês. O ano é escolhido para que a data fique
/// antes da data de referência (vencimento). Parcelas vêm com a data da
/// compra original ("20/03 LOJA 9/10" numa fatura de dezembro): a parcela
/// é lançada no mês em que caiu (compra + n−1 meses), para o gasto
/// aparecer no mês certo do painel.
fn item_date(day: u32, month: u32, reference: NaiveDate, installment: Option<u32>) -> Option<NaiveDate> {
    let limit = reference + chrono::Days::new(10);
    let recent = reference - chrono::Days::new(75);
    let years = [
        reference.year(),
        reference.year() - 1,
        reference.year() - 2,
        reference.year() - 3,
    ];
    let shift = installment.unwrap_or(1).saturating_sub(1);
    if shift > 0 {
        // Data da compra original: a parcela tem de cair perto desta fatura.
        for year in years {
            let Some(purchase) = NaiveDate::from_ymd_opt(year, month, day) else {
                continue;
            };
            let posted = purchase.checked_add_months(Months::new(shift))?;
            if posted <= limit && posted >= recent {
                return Some(posted);
            }
        }
    }
    // Data já é a do lançamento: o ano mais recente que não passa da referência.
    years
        .into_iter()
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
        .find(|d| *d <= limit)
}

fn clean(desc: &str) -> String {
    desc.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn push_item(
    items: &mut Vec<InvoiceItem>,
    day: u32,
    month: u32,
    desc: &str,
    value: i64,
    credit: bool,
    reference: NaiveDate,
) {
    let desc = clean(desc);
    if SKIP.is_match(&desc) || desc.len() < 2 {
        return;
    }
    let installment = installments::detect(&desc, true).map(|d| d.number);
    let Some(date) = item_date(day, month, reference, installment) else {
        return;
    };
    let credit = credit || CREDIT_WORDS.is_match(&desc);
    items.push(InvoiceItem {
        date,
        description: desc,
        amount_cents: if credit { value } else { -value },
    });
}

/// Layout genérico: "DD/MM DESCRIÇÃO [nn/mm] VALOR", inclusive duas colunas.
fn parse_generic(text: &str, reference: NaiveDate) -> Vec<InvoiceItem> {
    let mut items = Vec::new();
    for line in text.lines() {
        for c in ITEM.captures_iter(line.trim()) {
            let (Ok(day), Ok(month)) = (c[1].parse::<u32>(), c[2].parse::<u32>()) else {
                continue;
            };
            let Ok(value) = parse_amount_cents(&c[6]) else { continue };
            let negative = c.get(4).is_some() || c.get(5).is_some() || c.get(7).is_some();
            push_item(&mut items, day, month, &c[3], value, negative, reference);
        }
    }
    items
}

fn is_bradesco(text: &str) -> bool {
    text.contains("Bradesco") && text.contains("BRL")
}

/// Bradesco: cada lançamento é um bloco separado por linha em branco, e a
/// descrição longa quebra em duas linhas ("SAMSUNG PARQUE DOM\nPED 9/10 BRL…").
fn parse_bradesco(text: &str, reference: NaiveDate) -> Vec<InvoiceItem> {
    let mut items = Vec::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            continue;
        }
        // "PLUGCITARIOS S 7" + "/10" -> "S 7/10"
        if !cur.is_empty() && !line.starts_with('/') && !cur.ends_with('/') {
            cur.push(' ');
        }
        cur.push_str(line);
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    for b in blocks {
        let b = clean(&b);
        let Some(c) = BRADESCO_ITEM.captures(&b) else { continue };
        let (Ok(day), Ok(month)) = (c[1].parse::<u32>(), c[2].parse::<u32>()) else {
            continue;
        };
        let Ok(value) = parse_amount_cents(&c[6]) else { continue };
        push_item(&mut items, day, month, &c[3], value, !c[5].is_empty(), reference);
    }
    items
}

/// Lê o texto já extraído do PDF.
pub fn parse_text(text: &str, due_override: Option<NaiveDate>) -> Result<ParsedInvoice, InvoiceError> {
    let reference = due_override
        .or_else(|| DUE.captures(text).and_then(|c| date_from(&c, 1, 2, 3)))
        .or_else(|| ISSUED.captures(text).and_then(|c| date_from(&c, 1, 2, 3)))
        .ok_or(InvoiceError::NoDueDate)?;
    let total = TOTAL.captures(text).and_then(|c| parse_amount_cents(&c[1]).ok());
    let (layout, items) = if is_bradesco(text) {
        ("bradesco", parse_bradesco(text, reference))
    } else {
        ("generico", parse_generic(text, reference))
    };
    if items.is_empty() {
        return Err(InvoiceError::NoItems);
    }
    Ok(ParsedInvoice {
        layout,
        due_date: Some(reference),
        total_cents: total,
        items,
    })
}

/// Extrai o texto do PDF, com senha se o banco protegeu o arquivo.
/// Bibliotecas de PDF podem entrar em pânico com arquivos fora do padrão;
/// isso vira um erro comum.
pub fn extract_text(bytes: &[u8], password: Option<&str>) -> Result<String, InvoiceError> {
    let owned = bytes.to_vec();
    let password = password.map(str::to_string).filter(|p| !p.is_empty());
    let has_password = password.is_some();
    let result = std::panic::catch_unwind(move || match &password {
        Some(p) => pdf_extract::extract_text_from_mem_encrypted(&owned, p),
        None => pdf_extract::extract_text_from_mem(&owned),
    })
    .map_err(|_| InvoiceError::Pdf("formato de PDF não suportado".into()))?;
    let text = result.map_err(|e| {
        let msg = e.to_string().to_lowercase();
        if msg.contains("encrypt") || msg.contains("password") || msg.contains("decrypt") {
            if has_password {
                InvoiceError::Password("senha incorreta".into())
            } else {
                InvoiceError::Password("este PDF tem senha; informe a senha no campo Senha do PDF".into())
            }
        } else {
            InvoiceError::Pdf(e.to_string())
        }
    })?;
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 30 {
        return Err(InvoiceError::NoText);
    }
    Ok(text)
}

#[derive(Debug, Serialize)]
pub struct InvoiceSummary {
    pub import_id: i64,
    pub account_id: i64,
    pub account_name: String,
    pub due_date: String,
    pub total_cents: i64,
    pub items_total_cents: i64,
    /// Diferença entre o total impresso e a soma lida (0 = bateu).
    pub difference_cents: i64,
    pub items_found: usize,
    pub inserted: usize,
    pub already_present: usize,
    pub auto_classified: usize,
    /// Pagamento encontrado na conta corrente e marcado como "Pagamento de fatura".
    pub payment_transaction_id: Option<i64>,
}

pub struct CardTarget<'a> {
    pub account_id: Option<i64>,
    /// Nome para criar um cartão novo quando `account_id` não é informado.
    pub card_name: Option<&'a str>,
}

fn normalize(s: &str) -> String {
    rules::fold(s)
}

fn resolve_account(conn: &Connection, target: &CardTarget) -> Result<(i64, String), InvoiceError> {
    if let Some(id) = target.account_id {
        let row: Option<(String, String)> = conn
            .query_row("SELECT name, kind FROM accounts WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        return match row {
            Some((name, kind)) if kind == "credit_card" => Ok((id, name)),
            Some(_) => Err(InvoiceError::Invalid(
                "a conta escolhida não é um cartão de crédito".into(),
            )),
            None => Err(InvoiceError::Invalid("conta não existe".into())),
        };
    }
    let name = target
        .card_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or_else(|| InvoiceError::Invalid("escolha o cartão ou informe um nome para criar um novo".into()))?;
    let number = format!("pdf:{}", normalize(name));
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM accounts WHERE account_number = ?1 AND kind = 'credit_card'",
            [&number],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok((id, name.to_string()));
    }
    let up = normalize(name);
    let code = if up.contains("ITAU") {
        Some("341")
    } else if up.contains("BRADESCO") {
        Some("237")
    } else if up.contains("BTG") {
        Some("208")
    } else {
        None
    };
    conn.execute(
        "INSERT INTO accounts (name, institution, bank_code, account_number, kind) VALUES (?1,?2,?3,?4,'credit_card')",
        params![name, institution_name(code, None), code.unwrap_or(""), number],
    )?;
    Ok((conn.last_insert_rowid(), name.to_string()))
}

/// Grava os itens da fatura no cartão e concilia o pagamento.
pub fn import_parsed(
    conn: &mut Connection,
    target: &CardTarget,
    filename: Option<&str>,
    file_bytes: &[u8],
    inv: &ParsedInvoice,
) -> Result<InvoiceSummary, InvoiceError> {
    let due = inv.due_date.ok_or(InvoiceError::NoDueDate)?;
    let tx = conn.transaction()?;
    let (account_id, account_name) = resolve_account(&tx, target)?;
    tx.execute(
        "INSERT INTO imports (source, filename, file_sha256, inserted, skipped) VALUES ('card_pdf', ?1, ?2, 0, 0)",
        params![filename, hex::encode(Sha256::digest(file_bytes))],
    )?;
    let import_id = tx.last_insert_rowid();

    let (mut inserted, mut present) = (0usize, 0usize);
    let mut seen = std::collections::HashMap::<String, u32>::new();
    // Transações do OFX já "casadas" com um item do PDF nesta importação.
    let mut claimed = std::collections::HashSet::<i64>::new();
    for it in &inv.items {
        // Já existe (veio pelo OFX do cartão ou por outra importação)?
        // Compara data (±3 dias, pois OFX e PDF às vezes divergem) e valor.
        let base = format!("pdf|{}|{}|{}", it.date, it.amount_cents, normalize(&it.description));
        let occ = seen.entry(base.clone()).or_insert(0);
        let key = format!("{}:{}", hex::encode(Sha256::digest(base.as_bytes())), occ);
        *occ += 1;
        let same_key: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE account_id=?1 AND dedup_key=?2)",
            params![account_id, key],
            |r| r.get(0),
        )?;
        let candidates: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT t.id FROM transactions t LEFT JOIN imports i ON i.id = t.import_id
                 WHERE t.account_id = ?1 AND t.amount_cents = ?2 AND COALESCE(i.source, '') <> 'card_pdf'
                   AND ABS(julianday(t.posted_at) - julianday(?3)) <= 3
                 ORDER BY ABS(julianday(t.posted_at) - julianday(?3)), t.id",
            )?;
            stmt.query_map(params![account_id, it.amount_cents, it.date.to_string()], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let from_ofx = candidates.into_iter().find(|id| !claimed.contains(id));
        if same_key {
            present += 1;
            continue;
        }
        if let Some(id) = from_ofx {
            claimed.insert(id);
            present += 1;
            continue;
        }
        let inst = installments::detect(&it.description, true);
        let plan = match &inst {
            Some(d) => Some(link_plan(&tx, account_id, it, d)?),
            None => None,
        };
        tx.execute(
            "INSERT INTO transactions (account_id, posted_at, amount_cents, description, dedup_key, import_id,
                installment_plan_id, installment_number, trn_type)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                account_id,
                it.date.to_string(),
                it.amount_cents,
                it.description,
                key,
                import_id,
                plan,
                inst.as_ref().map(|d| d.number),
                if it.amount_cents < 0 { "DEBIT" } else { "CREDIT" },
            ],
        )?;
        inserted += 1;
    }

    // Soma da fatura: compras menos estornos, sem o pagamento da fatura anterior.
    let items_total: i64 = inv
        .items
        .iter()
        .filter(|i| !PAYMENT.is_match(&normalize(&i.description)))
        .map(|i| -i.amount_cents)
        .sum();
    let total = inv.total_cents.unwrap_or(items_total);

    // Pagamento na conta corrente: saída com o valor da fatura até 10 dias
    // antes ou 5 depois do vencimento, em conta que não é cartão.
    let payment: Option<i64> = tx
        .query_row(
            "SELECT t.id FROM transactions t JOIN accounts a ON a.id = t.account_id
             WHERE a.kind <> 'credit_card' AND t.amount_cents = ?1
               AND julianday(t.posted_at) BETWEEN julianday(?2) - 10 AND julianday(?2) + 5
               AND t.id NOT IN (SELECT payment_transaction_id FROM card_statements WHERE payment_transaction_id IS NOT NULL)
             ORDER BY ABS(julianday(t.posted_at) - julianday(?2)) LIMIT 1",
            params![-total, due.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(pid) = payment {
        let cat: Option<i64> = tx
            .query_row(
                "SELECT id FROM categories WHERE kind = 'transfer' AND name = 'Pagamento de fatura'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(cat) = cat {
            tx.execute(
                "UPDATE transactions SET category_id = ?1, classified_by = 'manual', rule_id = NULL
                 WHERE id = ?2 AND (classified_by IS NULL OR classified_by = 'rule')",
                params![cat, pid],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO card_statements (account_id, import_id, due_date, total_cents, items_total_cents, payment_transaction_id)
         VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT (account_id, due_date) DO UPDATE SET import_id = excluded.import_id,
             total_cents = excluded.total_cents, items_total_cents = excluded.items_total_cents,
             payment_transaction_id = COALESCE(excluded.payment_transaction_id, payment_transaction_id)",
        params![account_id, import_id, due.to_string(), total, items_total, payment],
    )?;
    tx.execute(
        "UPDATE imports SET inserted = ?1, skipped = ?2 WHERE id = ?3",
        params![inserted as i64, present as i64, import_id],
    )?;
    let auto = rules::apply(&tx, rules::Scope::Import(import_id))?;
    tx.commit()?;
    Ok(InvoiceSummary {
        import_id,
        account_id,
        account_name,
        due_date: due.to_string(),
        total_cents: total,
        items_total_cents: items_total,
        difference_cents: total - items_total,
        items_found: inv.items.len(),
        inserted,
        already_present: present,
        auto_classified: auto.classified,
        payment_transaction_id: payment,
    })
}

fn link_plan(
    conn: &Connection,
    account_id: i64,
    it: &InvoiceItem,
    d: &installments::Detected,
) -> rusqlite::Result<i64> {
    let amount = it.amount_cents.abs();
    let start = installments::start_month(it.date, d.number);
    for m in [
        Some(start.clone()),
        installments::month_of(&start, 0),
        installments::month_of(&start, 2),
    ]
    .iter()
    .flatten()
    {
        if let Some(id) = conn
            .query_row(
                "SELECT id FROM installment_plans WHERE account_id=?1 AND description=?2 AND total_installments=?3
                 AND installment_amount_cents=?4 AND start_month=?5",
                params![account_id, d.base_description, d.total, amount, m],
                |r| r.get(0),
            )
            .optional()?
        {
            return Ok(id);
        }
    }
    conn.execute(
        "INSERT INTO installment_plans (account_id, description, kind, total_installments, installment_amount_cents, start_month, auto_detected)
         VALUES (?1,?2,'card_purchase',?3,?4,?5,1)",
        params![account_id, d.base_description, d.total, amount, start],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Atalho: PDF → texto → itens → banco.
pub fn import_pdf(
    conn: &mut Connection,
    target: &CardTarget,
    filename: Option<&str>,
    bytes: &[u8],
    due_override: Option<NaiveDate>,
    password: Option<&str>,
) -> Result<InvoiceSummary, InvoiceError> {
    let text = extract_text(bytes, password)?;
    let parsed = parse_text(&text, due_override)?;
    import_parsed(conn, target, filename, bytes, &parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const TEXT: &str = "Resumo da fatura\n\
        Vencimento 10/01/2027   Total desta fatura R$ 1.512,40\n\
        Pagamento mínimo 151,24\n\
        Lançamentos: compras e saques\n\
        28/11 MAGAZINE LOJA 03/10 199,90      02/12 IFOOD *RESTAURANTE 45,90\n\
        15/12 POSTO SHELL 250,00\n\
        16/12 AMAZON MARKETPLACE 1.120,50\n\
        20/12 ESTORNO AMAZON - 103,90\n\
        18/12 PAGAMENTO EFETUADO -1.000,00\n\
        Total dos lançamentos atuais 1.512,40\n";

    fn due() -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 1, 10).unwrap()
    }

    #[test]
    fn parses_items_two_columns_and_credits() {
        let p = parse_text(TEXT, None).unwrap();
        assert_eq!(p.due_date, Some(due()));
        assert_eq!(p.total_cents, Some(151240));
        let descs: Vec<_> = p.items.iter().map(|i| i.description.as_str()).collect();
        assert_eq!(
            descs,
            [
                "MAGAZINE LOJA 03/10",
                "IFOOD *RESTAURANTE",
                "POSTO SHELL",
                "AMAZON MARKETPLACE",
                "ESTORNO AMAZON",
                "PAGAMENTO EFETUADO"
            ]
        );
        assert_eq!(p.items[0].date, NaiveDate::from_ymd_opt(2026, 11, 28).unwrap());
        assert_eq!(p.items[0].amount_cents, -19990);
        assert_eq!(p.items[3].amount_cents, -112050);
        assert_eq!(p.items[4].amount_cents, 10390);
        assert_eq!(p.items[5].amount_cents, 100000);
    }

    /// Estrutura do texto do app Bradesco Cartões (dados fictícios).
    const BRADESCO: &str = "Aplicativo Bradesco Cartões\n\nData: 17/12/2026 - 17:42\n\n\
        Situação do Extrato: EM ABERTO\n\nFULANO - VISA SIGNATURE\n\n\
        Data Histórico Moeda de \norigem US$ Cotação \nUS$ R$\n\n\
        01/12 SALDO ANTERIOR BRL 0,00 0,00 R$ 0,00 1.000,00\n\n\
        01/12 PAGTO. POR DEB EM C/C BRL \n-1.000,00 0,00 R$ 0,00 -1.000,00\n\n\
        . Total para FULANO \nDE TAL . . . R$ 0,00\n\n\
        27/10 SEGURO AUTO 2/10 BRL 90,00 0,00 R$ 0,00 90,00\n\n\
        30/05 LOJA ONLINE S 7\n/10 BRL 150,00 0,00 R$ 0,00 150,00\n\n\
        20/03 LOJA DE ELETRONICOS \nPED 9/10 BRL 800,00 0,00 R$ 0,00 800,00\n\n\
        05/12 NETFLIX.COM USD 9,99 9,99 R$ 5,50 54,95\n\n\
        . Total da Fatura em Real . . . R$ 1.094,95\n";

    #[test]
    fn parses_bradesco_app_statement() {
        let p = parse_text(BRADESCO, None).unwrap();
        assert_eq!(p.layout, "bradesco");
        assert_eq!(p.due_date, NaiveDate::from_ymd_opt(2026, 12, 17));
        assert_eq!(p.total_cents, Some(109495));
        let got: Vec<_> = p
            .items
            .iter()
            .map(|i| (i.date.to_string(), i.amount_cents, i.description.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("2026-12-01".into(), 100000, "PAGTO. POR DEB EM C/C"),
                ("2026-11-27".into(), -9000, "SEGURO AUTO 2/10"),
                ("2026-11-30".into(), -15000, "LOJA ONLINE S 7/10"),
                ("2026-11-20".into(), -80000, "LOJA DE ELETRONICOS PED 9/10"),
                ("2026-12-05".into(), -5495, "NETFLIX.COM"),
            ]
        );
        let purchases: i64 = p
            .items
            .iter()
            .filter(|i| i.amount_cents < 0)
            .map(|i| -i.amount_cents)
            .sum();
        assert_eq!(Some(purchases), p.total_cents);
    }

    #[test]
    fn bradesco_import_total_matches() {
        let mut conn = db::open_in_memory().unwrap();
        let parsed = parse_text(BRADESCO, None).unwrap();
        let target = CardTarget {
            account_id: None,
            card_name: Some("Bradesco Visa"),
        };
        let s = import_parsed(&mut conn, &target, None, b"x", &parsed).unwrap();
        assert_eq!(s.difference_cents, 0, "pagamento da fatura anterior fica fora da soma");
        assert_eq!(s.auto_classified, 1, "PAGTO. POR DEB EM C/C cai na regra padrão");
    }

    #[test]
    fn installment_dates_land_in_billing_month() {
        let r = NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
        // compra em 20/03/2026, parcela 9/10 -> 20/11/2026
        assert_eq!(item_date(20, 3, r, Some(9)), NaiveDate::from_ymd_opt(2026, 11, 20));
        // compra à vista em 15/12 numa fatura de janeiro -> ano anterior
        assert_eq!(item_date(15, 12, r, None), NaiveDate::from_ymd_opt(2026, 12, 15));
        // parcela 15/18 de compra feita há mais de um ano
        assert_eq!(item_date(10, 11, r, Some(15)), NaiveDate::from_ymd_opt(2027, 1, 10));
    }

    #[test]
    fn requires_due_date() {
        assert!(matches!(
            parse_text("01/12 LOJA 10,00", None),
            Err(InvoiceError::NoDueDate)
        ));
        let p = parse_text("01/12 LOJA 10,00", Some(due())).unwrap();
        assert_eq!(p.items[0].date.year(), 2026);
    }

    #[test]
    fn import_reconciles_ofx_items_and_payment() {
        let mut conn = db::open_in_memory().unwrap();
        // Conta corrente com o pagamento da fatura, e cartão com 1 item já vindo do OFX.
        conn.execute_batch(
            "INSERT INTO accounts (id, name, bank_code, account_number, kind) VALUES
                (1, 'Itaú Conta', '0341', '123', 'checking'),
                (2, 'Itaú Cartão', '', '5555', 'credit_card');
             INSERT INTO transactions (account_id, posted_at, amount_cents, description, dedup_key) VALUES
                (1, '2027-01-09', -151240, 'ITAU BLACK 3102-1234', 'k1'),
                (2, '2026-12-15', -25000, 'POSTO SHELL', 'k2');",
        )
        .unwrap();
        let parsed = parse_text(TEXT, None).unwrap();
        let target = CardTarget {
            account_id: Some(2),
            card_name: None,
        };
        let s = import_parsed(&mut conn, &target, Some("fatura.pdf"), b"pdf", &parsed).unwrap();
        assert_eq!(s.items_found, 6);
        assert_eq!(s.already_present, 1, "POSTO SHELL veio pelo OFX");
        assert_eq!(s.inserted, 5);
        assert_eq!(s.total_cents, 151240);
        assert!(s.payment_transaction_id.is_some());
        let (cat, by): (String, String) = conn
            .query_row(
                "SELECT c.name, t.classified_by FROM transactions t JOIN categories c ON c.id = t.category_id
                 WHERE t.id = ?1",
                [s.payment_transaction_id.unwrap()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(cat, "Pagamento de fatura");
        assert_eq!(by, "manual");

        // "PAGAMENTO EFETUADO" no cartão cai na regra padrão de pagamento de fatura.
        let paid_cat: Option<String> = conn
            .query_row(
                "SELECT c.name FROM transactions t LEFT JOIN categories c ON c.id = t.category_id
                 WHERE t.description = 'PAGAMENTO EFETUADO'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(paid_cat.as_deref(), Some("Pagamento de fatura"));

        // Reimportar o mesmo PDF não duplica.
        let s2 = import_parsed(&mut conn, &target, Some("fatura.pdf"), b"pdf", &parsed).unwrap();
        assert_eq!(s2.inserted, 0);
        assert_eq!(s2.already_present, 6);
    }
}
