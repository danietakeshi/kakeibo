//! Regras automáticas de classificação.
//!
//! Cada regra casa a descrição da transação (e opcionalmente conta,
//! sentido e faixa de valor) e define categoria e/ou centro de custo.
//! As regras são avaliadas por prioridade (menor primeiro); a primeira que
//! casar define os campos que ela tem, e regras seguintes só preenchem os
//! campos que ainda estiverem vazios. Classificação manual nunca é
//! sobrescrita por regra.

use regex::{Regex, RegexBuilder};
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub id: i64,
    pub name: Option<String>,
    pub priority: i64,
    pub match_type: String,
    pub pattern: String,
    pub account_id: Option<i64>,
    pub direction: String,
    pub min_amount_cents: Option<i64>,
    pub max_amount_cents: Option<i64>,
    pub category_id: Option<i64>,
    pub cost_center_id: Option<i64>,
    pub enabled: bool,
}

pub const RULE_COLUMNS: &str = "id, name, priority, match_type, pattern, account_id, direction, \
     min_amount_cents, max_amount_cents, category_id, cost_center_id, enabled";

pub fn row_to_rule(r: &Row) -> rusqlite::Result<Rule> {
    Ok(Rule {
        id: r.get(0)?,
        name: r.get(1)?,
        priority: r.get(2)?,
        match_type: r.get(3)?,
        pattern: r.get(4)?,
        account_id: r.get(5)?,
        direction: r.get(6)?,
        min_amount_cents: r.get(7)?,
        max_amount_cents: r.get(8)?,
        category_id: r.get(9)?,
        cost_center_id: r.get(10)?,
        enabled: r.get::<_, i64>(11)? != 0,
    })
}

/// Maiúsculas, sem acentos e com espaços normalizados, para comparar
/// "Padaria São João" com "PADARIA SAO JOAO".
pub fn fold(s: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'O',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ç' | 'Ç' => 'C',
            'ñ' | 'Ñ' => 'N',
            c => c.to_ascii_uppercase(),
        })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Regra pronta para avaliar (padrão normalizado / regex compilada).
pub struct Compiled {
    pub rule: Rule,
    needle: String,
    regex: Option<Regex>,
}

#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("tipo de comparação inválido: {0} (use contains, starts_with, equals ou regex)")]
    MatchType(String),
    #[error("sentido inválido: {0} (use any, debit ou credit)")]
    Direction(String),
    #[error("expressão regular inválida: {0}")]
    Regex(String),
    #[error("o padrão não pode ser vazio")]
    EmptyPattern,
    #[error("a regra precisa definir categoria e/ou centro de custo")]
    NoTarget,
    #[error("valor mínimo maior que o máximo")]
    AmountRange,
}

impl Compiled {
    pub fn new(rule: Rule) -> Result<Self, RuleError> {
        if rule.pattern.trim().is_empty() {
            return Err(RuleError::EmptyPattern);
        }
        if rule.category_id.is_none() && rule.cost_center_id.is_none() {
            return Err(RuleError::NoTarget);
        }
        if !["any", "debit", "credit"].contains(&rule.direction.as_str()) {
            return Err(RuleError::Direction(rule.direction.clone()));
        }
        if let (Some(a), Some(b)) = (rule.min_amount_cents, rule.max_amount_cents)
            && a > b
        {
            return Err(RuleError::AmountRange);
        }
        let regex = match rule.match_type.as_str() {
            "regex" => Some(
                RegexBuilder::new(&rule.pattern)
                    .case_insensitive(true)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|e| RuleError::Regex(e.to_string()))?,
            ),
            "contains" | "starts_with" | "equals" => None,
            other => return Err(RuleError::MatchType(other.to_string())),
        };
        Ok(Compiled {
            needle: fold(&rule.pattern),
            regex,
            rule,
        })
    }

    pub fn matches(&self, account_id: i64, amount_cents: i64, description: &str) -> bool {
        let r = &self.rule;
        if r.account_id.is_some_and(|a| a != account_id) {
            return false;
        }
        match r.direction.as_str() {
            "debit" if amount_cents >= 0 => return false,
            "credit" if amount_cents <= 0 => return false,
            _ => {}
        }
        let abs = amount_cents.abs();
        if r.min_amount_cents.is_some_and(|m| abs < m) || r.max_amount_cents.is_some_and(|m| abs > m) {
            return false;
        }
        if let Some(re) = &self.regex {
            return re.is_match(description);
        }
        let d = fold(description);
        match r.match_type.as_str() {
            "contains" => d.contains(&self.needle),
            "starts_with" => d.starts_with(&self.needle),
            "equals" => d == self.needle,
            _ => false,
        }
    }
}

/// Carrega as regras ativas, já ordenadas por prioridade.
pub fn load_enabled(conn: &Connection) -> rusqlite::Result<Vec<Compiled>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {RULE_COLUMNS} FROM classification_rules WHERE enabled = 1 ORDER BY priority, id"
    ))?;
    let rules = stmt.query_map([], row_to_rule)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rules
        .into_iter()
        .filter_map(|r| match Compiled::new(r) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!("regra ignorada: {e}");
                None
            }
        })
        .collect())
}

/// Resultado da avaliação para uma transação.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub category_id: Option<i64>,
    pub cost_center_id: Option<i64>,
    /// Primeira regra que casou (a "principal").
    pub rule_id: Option<i64>,
}

pub fn evaluate(rules: &[Compiled], account_id: i64, amount_cents: i64, description: &str) -> Outcome {
    let mut out = Outcome::default();
    for c in rules {
        if out.category_id.is_some() && out.cost_center_id.is_some() {
            break;
        }
        if !c.matches(account_id, amount_cents, description) {
            continue;
        }
        let mut used = false;
        if out.category_id.is_none() && c.rule.category_id.is_some() {
            out.category_id = c.rule.category_id;
            used = true;
        }
        if out.cost_center_id.is_none() && c.rule.cost_center_id.is_some() {
            out.cost_center_id = c.rule.cost_center_id;
            used = true;
        }
        if used && out.rule_id.is_none() {
            out.rule_id = Some(c.rule.id);
        }
    }
    out
}

/// Quais transações reclassificar.
pub enum Scope {
    /// Transações de uma importação (sem classificação).
    Import(i64),
    /// Todas sem classificação.
    Unclassified,
    /// Sem classificação + as que já foram classificadas por regra
    /// (útil depois de editar regras). Manuais ficam intactas.
    AllAutomatic,
}

#[derive(Debug, Default, Serialize)]
pub struct ApplySummary {
    pub examined: usize,
    pub classified: usize,
    pub cleared: usize,
}

/// Aplica as regras ativas e grava o resultado. Nunca toca em
/// transações com `classified_by = 'manual'`.
pub fn apply(conn: &Connection, scope: Scope) -> rusqlite::Result<ApplySummary> {
    let rules = load_enabled(conn)?;
    let (where_sql, arg): (&str, Option<i64>) = match scope {
        Scope::Import(id) => ("import_id = ?1 AND classified_by IS NULL", Some(id)),
        Scope::Unclassified => ("classified_by IS NULL", None),
        Scope::AllAutomatic => ("(classified_by IS NULL OR classified_by = 'rule')", None),
    };
    let sql =
        format!("SELECT id, account_id, amount_cents, description, classified_by FROM transactions WHERE {where_sql}");
    let mut stmt = conn.prepare(&sql)?;
    let map = |r: &Row| -> rusqlite::Result<(i64, i64, i64, String, Option<String>)> {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    };
    let rows = match arg {
        Some(a) => stmt.query_map([a], map)?.collect::<Result<Vec<_>, _>>()?,
        None => stmt.query_map([], map)?.collect::<Result<Vec<_>, _>>()?,
    };
    let mut summary = ApplySummary {
        examined: rows.len(),
        ..Default::default()
    };
    let mut update = conn.prepare(
        "UPDATE transactions SET category_id = ?1, cost_center_id = ?2, rule_id = ?3, classified_by = ?4 WHERE id = ?5",
    )?;
    for (id, account_id, amount, desc, by) in rows {
        let o = evaluate(&rules, account_id, amount, &desc);
        if o.rule_id.is_some() {
            update.execute(params![o.category_id, o.cost_center_id, o.rule_id, "rule", id])?;
            summary.classified += 1;
        } else if by.as_deref() == Some("rule") {
            // Regra que classificava esta transação foi removida/alterada.
            update.execute(params![
                rusqlite::types::Null,
                rusqlite::types::Null,
                rusqlite::types::Null,
                rusqlite::types::Null,
                id
            ])?;
            summary.cleared += 1;
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, mt: &str, p: &str, cat: Option<i64>, cc: Option<i64>) -> Compiled {
        Compiled::new(Rule {
            id,
            name: None,
            priority: 100,
            match_type: mt.into(),
            pattern: p.into(),
            account_id: None,
            direction: "any".into(),
            min_amount_cents: None,
            max_amount_cents: None,
            category_id: cat,
            cost_center_id: cc,
            enabled: true,
        })
        .unwrap()
    }

    #[test]
    fn fold_removes_accents() {
        assert_eq!(fold("  Padaria  São João "), "PADARIA SAO JOAO");
    }

    #[test]
    fn match_types() {
        assert!(rule(1, "contains", "ifood", Some(1), None).matches(1, -100, "IFOOD *RESTAURANTE"));
        assert!(rule(1, "starts_with", "pix enviado", Some(1), None).matches(1, -100, "PIX ENVIADO FULANO"));
        assert!(!rule(1, "equals", "uber", Some(1), None).matches(1, -100, "UBER TRIP"));
        assert!(rule(1, "regex", r"^UBER\s*(\*|TRIP)", Some(1), None).matches(1, -100, "uber* trip"));
        assert!(rule(1, "contains", "são joão", Some(1), None).matches(1, -100, "PADARIA SAO JOAO"));
    }

    #[test]
    fn filters_direction_amount_account() {
        let mut r = rule(1, "contains", "PIX", Some(1), None).rule;
        r.direction = "credit".into();
        r.min_amount_cents = Some(1000);
        r.account_id = Some(7);
        let c = Compiled::new(r).unwrap();
        assert!(c.matches(7, 5000, "PIX RECEBIDO"));
        assert!(!c.matches(7, -5000, "PIX ENVIADO"));
        assert!(!c.matches(7, 500, "PIX RECEBIDO"));
        assert!(!c.matches(8, 5000, "PIX RECEBIDO"));
    }

    #[test]
    fn first_rule_wins_later_rules_fill_gaps() {
        let rules = vec![
            rule(1, "contains", "IFOOD", Some(10), None),
            rule(2, "contains", "IFOOD", Some(99), Some(20)),
            rule(3, "contains", "IFOOD", None, Some(30)),
        ];
        let o = evaluate(&rules, 1, -100, "IFOOD");
        assert_eq!(
            o,
            Outcome {
                category_id: Some(10),
                cost_center_id: Some(20),
                rule_id: Some(1)
            }
        );
    }

    #[test]
    fn invalid_rules_are_rejected() {
        let mut r = rule(1, "contains", "x", Some(1), None).rule;
        r.category_id = None;
        assert!(matches!(Compiled::new(r.clone()), Err(RuleError::NoTarget)));
        r.category_id = Some(1);
        r.match_type = "regex".into();
        r.pattern = "(".into();
        assert!(matches!(Compiled::new(r), Err(RuleError::Regex(_))));
    }
}
