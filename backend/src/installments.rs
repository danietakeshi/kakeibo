//! Detecção de parcelamentos a partir da descrição do lançamento
//! (ex.: "MAGAZINE LOJA PARC 03/10", "LOJA X 03/10", "EMPRESTIMO PARCELA 12/48").

use chrono::{Months, NaiveDate};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// Descrição sem o trecho "nn/mm", usada para agrupar as parcelas.
    pub base_description: String,
    pub number: u32,
    pub total: u32,
}

static WITH_KEYWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:PARC(?:ELA)?|PRESTACAO|PREST)\.?\s*(\d{1,3})\s*(?:/|DE)\s*(\d{1,3})\b").unwrap()
});
/// "LOJA 03/10" ou "LOJA (5/10)" no fim da descrição.
static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s\(?(\d{1,2})/(\d{1,2})\)?\s*$").unwrap());

/// Procura um padrão de parcela. O padrão "nn/mm" sem palavra-chave só é
/// aceito no fim da descrição e em cartão de crédito, para não confundir
/// com datas ("PAG BOLETO 15/12") em extratos de conta corrente.
pub fn detect(description: &str, is_credit_card: bool) -> Option<Detected> {
    let (m, number, total) = if let Some(c) = WITH_KEYWORD.captures(description) {
        (c.get(0).unwrap(), c[1].parse().ok()?, c[2].parse().ok()?)
    } else if is_credit_card {
        let c = TRAILING.captures(description)?;
        (c.get(0).unwrap(), c[1].parse().ok()?, c[2].parse().ok()?)
    } else {
        return None;
    };
    if number == 0 || total < 2 || number > total {
        return None;
    }
    let mut base = String::new();
    base.push_str(&description[..m.start()]);
    base.push(' ');
    base.push_str(&description[m.end()..]);
    let base_description = base.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase();
    if base_description.is_empty() {
        return None;
    }
    Some(Detected {
        base_description,
        number,
        total,
    })
}

/// Mês (AAAA-MM) da 1ª parcela, dado o mês da parcela `number`.
pub fn start_month(posted: NaiveDate, number: u32) -> String {
    let first = posted
        .checked_sub_months(Months::new(number.saturating_sub(1)))
        .unwrap_or(posted);
    first.format("%Y-%m").to_string()
}

/// Mês (AAAA-MM) da parcela `number` (1-based) a partir do mês inicial.
pub fn month_of(start_month: &str, number: u32) -> Option<String> {
    let d = NaiveDate::parse_from_str(&format!("{start_month}-01"), "%Y-%m-%d").ok()?;
    let m = d.checked_add_months(Months::new(number.saturating_sub(1)))?;
    Some(m.format("%Y-%m").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_keyword_patterns() {
        let d = detect("MAGAZINE LOJA PARC 03/10", false).unwrap();
        assert_eq!((d.number, d.total), (3, 10));
        assert_eq!(d.base_description, "MAGAZINE LOJA");
        let d = detect("Emprestimo Parcela 12 DE 48 contrato 99", false).unwrap();
        assert_eq!((d.number, d.total), (12, 48));
        assert_eq!(d.base_description, "EMPRESTIMO CONTRATO 99");
    }

    #[test]
    fn trailing_only_on_credit_card() {
        assert_eq!(detect("NETSHOES 02/06", true).unwrap().total, 6);
        let d = detect("Jim Plugcitarios (5/10)", true).unwrap();
        assert_eq!(
            (d.number, d.total, d.base_description.as_str()),
            (5, 10, "JIM PLUGCITARIOS")
        );
        assert!(detect("PAG BOLETO 15/12", false).is_none());
        // "15/12" não é parcela válida (15 > 12)
        assert!(detect("PAG BOLETO 15/12", true).is_none());
    }

    #[test]
    fn months() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        assert_eq!(start_month(d, 3), "2026-01");
        assert_eq!(start_month(d, 4), "2025-12");
        assert_eq!(month_of("2025-12", 4).unwrap(), "2026-03");
    }
}
