//! Parser de arquivos OFX (versões 1.x SGML e 2.x XML).
//!
//! Bancos brasileiros costumam gerar OFX 1.02 em SGML, com tags sem
//! fechamento e codificação Windows-1252. O parser monta uma árvore
//! tolerante a tags não fechadas e extrai apenas o que o Kakeibo usa.

use chrono::NaiveDate;
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum OfxError {
    #[error("arquivo não parece ser um OFX válido (tag <OFX> não encontrada)")]
    NotOfx,
    #[error("nenhum extrato encontrado no arquivo")]
    NoStatements,
    #[error("data inválida: {0}")]
    InvalidDate(String),
    #[error("valor inválido: {0}")]
    InvalidAmount(String),
    #[error("transação sem campo obrigatório {0}")]
    MissingField(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatementKind {
    Bank,
    CreditCard,
}

#[derive(Debug, Clone)]
pub struct OfxAccount {
    pub bank_id: Option<String>,
    pub branch_id: Option<String>,
    pub account_id: String,
    /// CHECKING, SAVINGS, CREDITLINE... (vazio em cartão de crédito)
    pub account_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OfxTransaction {
    pub trn_type: Option<String>,
    pub posted: NaiveDate,
    pub amount_cents: i64,
    pub fitid: Option<String>,
    pub name: Option<String>,
    pub memo: Option<String>,
    pub check_num: Option<String>,
}

impl OfxTransaction {
    /// Descrição principal: NAME quando existir, senão MEMO.
    pub fn description(&self) -> String {
        self.name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| self.memo.clone())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct OfxStatement {
    pub kind: StatementKind,
    pub org: Option<String>,
    pub currency: Option<String>,
    pub account: OfxAccount,
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    pub ledger_balance_cents: Option<i64>,
    pub transactions: Vec<OfxTransaction>,
}

#[derive(Debug, Default)]
struct Node {
    name: String,
    value: Option<String>,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn value_of(&self, name: &str) -> Option<String> {
        self.child(name)
            .and_then(|c| c.value.clone())
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    /// Busca em profundidade todos os nós com o nome dado.
    fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            } else {
                c.find_all(name, out);
            }
        }
    }

    fn find_first(&self, name: &str) -> Option<&Node> {
        let mut v = Vec::new();
        self.find_all(name, &mut v);
        v.into_iter().next()
    }
}

#[derive(Debug)]
enum Token {
    Open(String),
    Close(String),
    Text(String),
}

/// Converte os bytes do arquivo em texto. Tenta UTF-8 primeiro; se falhar,
/// usa Windows-1252 (padrão dos bancos brasileiros em OFX 1.x).
pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
            cow.into_owned()
        }
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let before = &rest[..start];
        if !before.trim().is_empty() {
            tokens.push(Token::Text(unescape(before.trim())));
        }
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else { break };
        let tag = after[..end].trim();
        rest = &after[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') || tag.is_empty() {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            tokens.push(Token::Close(name.trim().to_ascii_uppercase()));
        } else {
            let name = tag.split_whitespace().next().unwrap_or(tag);
            let self_closing = tag.ends_with('/');
            let name = name.trim_end_matches('/').to_ascii_uppercase();
            tokens.push(Token::Open(name.clone()));
            if self_closing {
                tokens.push(Token::Close(name));
            }
        }
    }
    if !rest.trim().is_empty() {
        tokens.push(Token::Text(unescape(rest.trim())));
    }
    tokens
}

fn build_tree(tokens: Vec<Token>) -> Node {
    let mut stack: Vec<Node> = vec![Node {
        name: "#ROOT".into(),
        ..Default::default()
    }];
    let mut iter = tokens.into_iter().peekable();
    while let Some(tok) = iter.next() {
        match tok {
            Token::Open(name) => {
                if let Some(Token::Text(_)) = iter.peek() {
                    let Some(Token::Text(value)) = iter.next() else {
                        unreachable!()
                    };
                    if matches!(iter.peek(), Some(Token::Close(n)) if *n == name) {
                        iter.next();
                    }
                    stack.last_mut().unwrap().children.push(Node {
                        name,
                        value: Some(value),
                        children: vec![],
                    });
                } else if matches!(iter.peek(), Some(Token::Close(n)) if *n == name) {
                    iter.next();
                    stack.last_mut().unwrap().children.push(Node {
                        name,
                        ..Default::default()
                    });
                } else {
                    stack.push(Node {
                        name,
                        ..Default::default()
                    });
                }
            }
            Token::Close(name) => {
                if stack.iter().skip(1).any(|n| n.name == name) {
                    loop {
                        let node = stack.pop().unwrap();
                        let done = node.name == name;
                        stack.last_mut().unwrap().children.push(node);
                        if done {
                            break;
                        }
                    }
                }
            }
            Token::Text(_) => {}
        }
    }
    while stack.len() > 1 {
        let node = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(node);
    }
    stack.pop().unwrap()
}

/// Lê a data no formato OFX: AAAAMMDD[HHMMSS[.XXX]][[-3:BRT]].
pub fn parse_date(s: &str) -> Result<NaiveDate, OfxError> {
    let digits: String = s.trim().chars().take(8).collect();
    if digits.len() != 8 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(OfxError::InvalidDate(s.to_string()));
    }
    NaiveDate::parse_from_str(&digits, "%Y%m%d").map_err(|_| OfxError::InvalidDate(s.to_string()))
}

/// Converte um valor como "-1234.56", "1234,5" ou "1.234,56" em centavos.
pub fn parse_amount_cents(s: &str) -> Result<i64, OfxError> {
    let err = || OfxError::InvalidAmount(s.to_string());
    let mut t: String = s.trim().chars().filter(|c| !c.is_whitespace()).collect();
    if t.contains(',') {
        // Vírgula como separador decimal; pontos são milhares.
        t = t.replace('.', "").replace(',', ".");
    }
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r.to_string()),
        None => (false, t.trim_start_matches('+').to_string()),
    };
    let (int_part, frac_part) = match t.split_once('.') {
        Some((i, f)) => (i, f),
        None => (t.as_str(), ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return Err(err());
    }
    if !int_part.chars().all(|c| c.is_ascii_digit())
        || !frac_part.chars().all(|c| c.is_ascii_digit())
    {
        return Err(err());
    }
    let int: i64 = if int_part.is_empty() {
        0
    } else {
        int_part.parse().map_err(|_| err())?
    };
    let mut frac_digits: Vec<u32> = frac_part.chars().map(|c| c.to_digit(10).unwrap()).collect();
    frac_digits.resize(3, 0);
    let mut cents = int * 100 + (frac_digits[0] * 10 + frac_digits[1]) as i64;
    if frac_digits[2] >= 5 {
        cents += 1;
    }
    Ok(if neg { -cents } else { cents })
}

fn parse_transaction(node: &Node) -> Result<OfxTransaction, OfxError> {
    let posted = node
        .value_of("DTPOSTED")
        .or_else(|| node.value_of("DTUSER"))
        .ok_or(OfxError::MissingField("DTPOSTED"))?;
    let amount = node
        .value_of("TRNAMT")
        .ok_or(OfxError::MissingField("TRNAMT"))?;
    Ok(OfxTransaction {
        trn_type: node.value_of("TRNTYPE"),
        posted: parse_date(&posted)?,
        amount_cents: parse_amount_cents(&amount)?,
        fitid: node.value_of("FITID"),
        name: node.value_of("NAME").or_else(|| node.value_of("PAYEE")),
        memo: node.value_of("MEMO"),
        check_num: node.value_of("CHECKNUM"),
    })
}

fn parse_statement(
    root: &Node,
    stmt: &Node,
    kind: StatementKind,
) -> Result<OfxStatement, OfxError> {
    let account = match kind {
        StatementKind::Bank => {
            let a = stmt
                .find_first("BANKACCTFROM")
                .ok_or(OfxError::MissingField("BANKACCTFROM"))?;
            OfxAccount {
                bank_id: a.value_of("BANKID"),
                branch_id: a.value_of("BRANCHID"),
                account_id: a
                    .value_of("ACCTID")
                    .ok_or(OfxError::MissingField("ACCTID"))?,
                account_type: a.value_of("ACCTTYPE"),
            }
        }
        StatementKind::CreditCard => {
            let a = stmt
                .find_first("CCACCTFROM")
                .ok_or(OfxError::MissingField("CCACCTFROM"))?;
            OfxAccount {
                bank_id: None,
                branch_id: None,
                account_id: a
                    .value_of("ACCTID")
                    .ok_or(OfxError::MissingField("ACCTID"))?,
                account_type: None,
            }
        }
    };
    let tranlist = stmt.find_first("BANKTRANLIST");
    let mut trn_nodes = Vec::new();
    if let Some(list) = tranlist {
        list.find_all("STMTTRN", &mut trn_nodes);
    }
    let transactions = trn_nodes
        .into_iter()
        .map(parse_transaction)
        .collect::<Result<Vec<_>, _>>()?;
    let org = root.find_first("FI").and_then(|fi| fi.value_of("ORG"));
    Ok(OfxStatement {
        kind,
        org,
        currency: stmt.value_of("CURDEF"),
        account,
        start: tranlist
            .and_then(|l| l.value_of("DTSTART"))
            .and_then(|d| parse_date(&d).ok()),
        end: tranlist
            .and_then(|l| l.value_of("DTEND"))
            .and_then(|d| parse_date(&d).ok()),
        ledger_balance_cents: stmt
            .find_first("LEDGERBAL")
            .and_then(|b| b.value_of("BALAMT"))
            .and_then(|v| parse_amount_cents(&v).ok()),
        transactions,
    })
}

/// Lê um arquivo OFX completo e devolve todos os extratos que ele contém.
pub fn parse(bytes: &[u8]) -> Result<Vec<OfxStatement>, OfxError> {
    let text = decode(bytes);
    let tree = build_tree(tokenize(&text));
    let ofx = tree.find_first("OFX").ok_or(OfxError::NotOfx)?;
    let mut statements = Vec::new();
    let mut bank = Vec::new();
    ofx.find_all("STMTRS", &mut bank);
    for s in bank {
        statements.push(parse_statement(ofx, s, StatementKind::Bank)?);
    }
    let mut cc = Vec::new();
    ofx.find_all("CCSTMTRS", &mut cc);
    for s in cc {
        statements.push(parse_statement(ofx, s, StatementKind::CreditCard)?);
    }
    if statements.is_empty() {
        return Err(OfxError::NoStatements);
    }
    Ok(statements)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SGML: &str = "OFXHEADER:100\r\nDATA:OFXSGML\r\nVERSION:102\r\nENCODING:USASCII\r\nCHARSET:1252\r\n\r\n\
<OFX>\r\n<SIGNONMSGSRSV1><SONRS><STATUS><CODE>0<SEVERITY>INFO</STATUS><DTSERVER>20261215<LANGUAGE>POR\
<FI><ORG>Banco Itau<FID>341</FI></SONRS></SIGNONMSGSRSV1>\
<BANKMSGSRSV1><STMTTRNRS><TRNUID>1<STATUS><CODE>0<SEVERITY>INFO</STATUS>\
<STMTRS><CURDEF>BRL<BANKACCTFROM><BANKID>0341<BRANCHID>1234<ACCTID>567890<ACCTTYPE>CHECKING</BANKACCTFROM>\
<BANKTRANLIST><DTSTART>20261201<DTEND>20261215\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261202120000[-3:BRT]<TRNAMT>-45.90<FITID>20261202001<MEMO>IFOOD *RESTAURANTE</STMTTRN>\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261205<TRNAMT>5000,00<FITID>20261205001<NAME>SALARIO &amp; BONUS</STMTTRN>\
</BANKTRANLIST><LEDGERBAL><BALAMT>4954.10<DTASOF>20261215</LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";

    #[test]
    fn parses_sgml_bank_statement() {
        let st = parse(SGML.as_bytes()).unwrap();
        assert_eq!(st.len(), 1);
        let s = &st[0];
        assert_eq!(s.kind, StatementKind::Bank);
        assert_eq!(s.org.as_deref(), Some("Banco Itau"));
        assert_eq!(s.account.bank_id.as_deref(), Some("0341"));
        assert_eq!(s.account.account_id, "567890");
        assert_eq!(s.transactions.len(), 2);
        assert_eq!(s.transactions[0].amount_cents, -4590);
        assert_eq!(s.transactions[0].description(), "IFOOD *RESTAURANTE");
        assert_eq!(s.transactions[1].amount_cents, 500000);
        assert_eq!(s.transactions[1].description(), "SALARIO & BONUS");
        assert_eq!(s.ledger_balance_cents, Some(495410));
        assert_eq!(s.end, NaiveDate::from_ymd_opt(2026, 12, 15));
    }

    #[test]
    fn parses_xml_credit_card_statement() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?><?OFX OFXHEADER="200" VERSION="211"?>
<OFX><CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>BRL</CURDEF>
<CCACCTFROM><ACCTID>5555XXXXXXXX1234</ACCTID></CCACCTFROM>
<BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT</TRNTYPE><DTPOSTED>20261110</DTPOSTED><TRNAMT>-199.90</TRNAMT>
<FITID>abc</FITID><MEMO>MAGAZINE LOJA PARC 03/10</MEMO></STMTTRN></BANKTRANLIST></CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>"#;
        let st = parse(xml.as_bytes()).unwrap();
        assert_eq!(st[0].kind, StatementKind::CreditCard);
        assert_eq!(st[0].account.account_id, "5555XXXXXXXX1234");
        assert_eq!(st[0].transactions[0].amount_cents, -19990);
    }

    #[test]
    fn decodes_windows_1252() {
        let bytes = b"<OFX><MEMO>PAGAMENTO CART\xC3O</MEMO></OFX>";
        assert_eq!(decode(bytes), "<OFX><MEMO>PAGAMENTO CARTÃO</MEMO></OFX>");
    }

    #[test]
    fn amounts() {
        assert_eq!(parse_amount_cents("-1234.56").unwrap(), -123456);
        assert_eq!(parse_amount_cents("1.234,56").unwrap(), 123456);
        assert_eq!(parse_amount_cents("10").unwrap(), 1000);
        assert_eq!(parse_amount_cents("0.5").unwrap(), 50);
        assert_eq!(parse_amount_cents("+3.005").unwrap(), 301);
        assert!(parse_amount_cents("abc").is_err());
    }

    #[test]
    fn rejects_non_ofx() {
        assert_eq!(parse(b"hello").unwrap_err(), OfxError::NotOfx);
    }
}
