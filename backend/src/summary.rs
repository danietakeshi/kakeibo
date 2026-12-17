//! Resumos para o painel: receitas, despesas, por categoria e centro de custo.
//!
//! Estornos no cartão abatem a despesa em vez de contar como receita.
//! Transações com categoria do tipo `transfer` (pagamento de fatura,
//! transferência entre contas, aplicação/resgate) ficam fora de receitas e
//! despesas, para não contar o mesmo gasto duas vezes.

use rusqlite::{Connection, params};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Slice {
    pub id: Option<i64>,
    pub name: String,
    pub total_cents: i64,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct MonthSummary {
    pub from: String,
    pub to: String,
    pub income_cents: i64,
    pub expense_cents: i64,
    pub balance_cents: i64,
    pub transfer_cents: i64,
    pub unclassified_count: i64,
    pub unclassified_cents: i64,
    /// Despesas por categoria principal (subcategorias somadas na mãe).
    pub expenses_by_category: Vec<Slice>,
    /// Despesas por subcategoria (ou categoria, quando não houver sub).
    pub expenses_by_subcategory: Vec<Slice>,
    pub expenses_by_cost_center: Vec<Slice>,
    pub income_by_category: Vec<Slice>,
}

const BASE: &str = "FROM transactions t
    JOIN accounts a ON a.id = t.account_id
    LEFT JOIN categories c ON c.id = t.category_id
    LEFT JOIN categories pc ON pc.id = c.parent_id
    WHERE t.posted_at BETWEEN ?1 AND ?2";
const NOT_TRANSFER: &str = "COALESCE(c.kind, '') <> 'transfer'";
/// Despesa: saídas, e no cartão também os créditos (estornos abatem a despesa).
const IS_EXPENSE: &str = "(t.amount_cents < 0 OR a.kind = 'credit_card')";
const IS_INCOME: &str = "(t.amount_cents > 0 AND a.kind <> 'credit_card')";

fn slices(conn: &Connection, sql: &str, from: &str, to: &str) -> rusqlite::Result<Vec<Slice>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![from, to], |r| {
        Ok(Slice {
            id: r.get(0)?,
            name: r
                .get::<_, Option<String>>(1)?
                .unwrap_or_else(|| "Sem classificação".into()),
            total_cents: r.get(2)?,
            count: r.get(3)?,
        })
    })?;
    rows.collect()
}

pub fn period(conn: &Connection, from: &str, to: &str) -> rusqlite::Result<MonthSummary> {
    let (income, expense, transfer): (i64, i64, i64) = conn.query_row(
        &format!(
            "SELECT
                COALESCE(SUM(CASE WHEN {NOT_TRANSFER} AND {IS_INCOME} THEN t.amount_cents END), 0),
                COALESCE(SUM(CASE WHEN {NOT_TRANSFER} AND {IS_EXPENSE} THEN -t.amount_cents END), 0),
                COALESCE(SUM(CASE WHEN c.kind = 'transfer' THEN ABS(t.amount_cents) END), 0)
             {BASE}"
        ),
        params![from, to],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (uc, uv): (i64, i64) = conn.query_row(
        &format!("SELECT COUNT(*), COALESCE(SUM(ABS(t.amount_cents)),0) {BASE} AND t.category_id IS NULL"),
        params![from, to],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let by_cat = slices(
        conn,
        &format!(
            "SELECT COALESCE(pc.id, c.id), COALESCE(pc.name, c.name), SUM(-t.amount_cents), COUNT(*)
             {BASE} AND {IS_EXPENSE} AND {NOT_TRANSFER}
             GROUP BY 1 ORDER BY 3 DESC"
        ),
        from,
        to,
    )?;
    let by_sub = slices(
        conn,
        &format!(
            "SELECT c.id, CASE WHEN pc.name IS NULL THEN c.name ELSE pc.name || ' › ' || c.name END,
                    SUM(-t.amount_cents), COUNT(*)
             {BASE} AND {IS_EXPENSE} AND {NOT_TRANSFER}
             GROUP BY 1 ORDER BY 3 DESC"
        ),
        from,
        to,
    )?;
    let by_cc = slices(
        conn,
        &format!(
            "SELECT cc.id, cc.name, SUM(-t.amount_cents), COUNT(*)
             FROM transactions t
             JOIN accounts a ON a.id = t.account_id
             LEFT JOIN categories c ON c.id = t.category_id
             LEFT JOIN cost_centers cc ON cc.id = t.cost_center_id
             WHERE t.posted_at BETWEEN ?1 AND ?2 AND {IS_EXPENSE} AND {NOT_TRANSFER}
             GROUP BY 1 ORDER BY 3 DESC"
        ),
        from,
        to,
    )?;
    let inc = slices(
        conn,
        &format!(
            "SELECT COALESCE(pc.id, c.id), COALESCE(pc.name, c.name), SUM(t.amount_cents), COUNT(*)
             {BASE} AND {IS_INCOME} AND {NOT_TRANSFER}
             GROUP BY 1 ORDER BY 3 DESC"
        ),
        from,
        to,
    )?;
    Ok(MonthSummary {
        from: from.into(),
        to: to.into(),
        income_cents: income,
        expense_cents: expense,
        balance_cents: income - expense,
        transfer_cents: transfer,
        unclassified_count: uc,
        unclassified_cents: uv,
        expenses_by_category: by_cat,
        expenses_by_subcategory: by_sub,
        expenses_by_cost_center: by_cc,
        income_by_category: inc,
    })
}

#[derive(Debug, Serialize)]
pub struct MonthPoint {
    pub month: String,
    pub income_cents: i64,
    pub expense_cents: i64,
}

/// Série mensal de receitas e despesas (meses sem movimento aparecem zerados).
pub fn months(conn: &Connection, last_month: &str, count: u32) -> rusqlite::Result<Vec<MonthPoint>> {
    let mut out = Vec::new();
    for i in (0..count).rev() {
        let Some(m) = shift_month(last_month, -(i as i32)) else {
            continue;
        };
        let (from, to) = (format!("{m}-01"), format!("{m}-31"));
        let (inc, exp): (i64, i64) = conn.query_row(
            &format!(
                "SELECT
                    COALESCE(SUM(CASE WHEN {NOT_TRANSFER} AND {IS_INCOME} THEN t.amount_cents END), 0),
                    COALESCE(SUM(CASE WHEN {NOT_TRANSFER} AND {IS_EXPENSE} THEN -t.amount_cents END), 0)
                 {BASE}"
            ),
            params![from, to],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        out.push(MonthPoint {
            month: m,
            income_cents: inc,
            expense_cents: exp,
        });
    }
    Ok(out)
}

/// "2026-03" + (-4) = "2025-11"
pub fn shift_month(month: &str, delta: i32) -> Option<String> {
    let (y, m) = month.split_once('-')?;
    let total = y.parse::<i32>().ok()? * 12 + m.parse::<i32>().ok()? - 1 + delta;
    Some(format!("{:04}-{:02}", total.div_euclid(12), total.rem_euclid(12) + 1))
}

#[cfg(test)]
mod tests {
    #[test]
    fn shift() {
        assert_eq!(super::shift_month("2026-03", -4).unwrap(), "2025-11");
        assert_eq!(super::shift_month("2026-12", 1).unwrap(), "2027-01");
    }
}
