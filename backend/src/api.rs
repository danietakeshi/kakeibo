//! Rotas HTTP do Kakeibo (JSON em /api).

use crate::import;
use crate::installments;
use crate::invoice;
use crate::rules::{self, Compiled, Rule, RuleError};
use crate::summary;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub type Db = Arc<Mutex<Connection>>;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("não encontrado")]
    NotFound,
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Import(#[from] import::ImportError),
    #[error(transparent)]
    Rule(#[from] RuleError),
    #[error(transparent)]
    Invoice(#[from] invoice::InvoiceError),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) | ApiError::Rule(_) => StatusCode::BAD_REQUEST,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::Import(import::ImportError::Ofx(_)) => StatusCode::UNPROCESSABLE_ENTITY,
            ApiError::Invoice(invoice::InvoiceError::Db(_)) => StatusCode::INTERNAL_SERVER_ERROR,
            ApiError::Invoice(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApiError::Db(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                StatusCode::CONFLICT
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!("{self:?}");
        }
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn router(db: Db) -> Router {
    Router::new()
        .route("/api/health", get(|| async { Json(json!({ "status": "ok" })) }))
        .route("/api/accounts", get(list_accounts).post(create_account))
        .route("/api/accounts/{id}", patch(update_account))
        .route("/api/categories", get(list_categories).post(create_category))
        .route("/api/cost-centers", get(list_cost_centers).post(create_cost_center))
        .route("/api/categories/{id}", patch(update_category).delete(delete_category))
        .route(
            "/api/cost-centers/{id}",
            patch(update_cost_center).delete(delete_cost_center),
        )
        .route("/api/transactions", get(list_transactions))
        .route("/api/transactions/bulk", post(bulk_classify))
        .route("/api/transactions/{id}", patch(update_transaction))
        .route("/api/rules", get(list_rules).post(create_rule))
        .route("/api/rules/preview", post(preview_rule))
        .route("/api/rules/apply", post(apply_rules))
        .route("/api/rules/{id}", patch(update_rule).delete(delete_rule))
        .route("/api/installments", get(list_installments).post(create_installment))
        .route("/api/imports", get(list_imports))
        .route("/api/imports/ofx", post(import_ofx))
        .route("/api/imports/card-pdf", post(import_card_pdf))
        .route("/api/card-statements", get(list_card_statements))
        .route("/api/summary", get(get_summary))
        .route("/api/summary/months", get(get_months))
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
        .with_state(db)
}

// ---------- Contas ----------

#[derive(Serialize)]
struct Account {
    id: i64,
    name: String,
    institution: Option<String>,
    bank_code: Option<String>,
    branch: Option<String>,
    account_number: String,
    kind: String,
    balance_cents: i64,
    transaction_count: i64,
}

const ACCOUNT_KINDS: &[&str] = &["checking", "savings", "credit_card", "investment", "loan"];

async fn list_accounts(State(db): State<Db>) -> ApiResult<Vec<Account>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT a.id, a.name, a.institution, a.bank_code, a.branch, a.account_number, a.kind,
                COALESCE(SUM(t.amount_cents),0), COUNT(t.id)
         FROM accounts a LEFT JOIN transactions t ON t.account_id = a.id
         GROUP BY a.id ORDER BY a.name",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Account {
                id: r.get(0)?,
                name: r.get(1)?,
                institution: r.get(2)?,
                bank_code: r.get(3)?,
                branch: r.get(4)?,
                account_number: r.get(5)?,
                kind: r.get(6)?,
                balance_cents: r.get(7)?,
                transaction_count: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct NewAccount {
    name: String,
    institution: Option<String>,
    bank_code: Option<String>,
    branch: Option<String>,
    account_number: String,
    kind: String,
}

async fn create_account(State(db): State<Db>, Json(a): Json<NewAccount>) -> Result<impl IntoResponse, ApiError> {
    if !ACCOUNT_KINDS.contains(&a.kind.as_str()) {
        return Err(ApiError::BadRequest(format!("tipo de conta inválido: {}", a.kind)));
    }
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO accounts (name, institution, bank_code, branch, account_number, kind) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            a.name,
            a.institution,
            a.bank_code.unwrap_or_default(),
            a.branch,
            a.account_number,
            a.kind
        ],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "id": conn.last_insert_rowid() }))))
}

#[derive(Deserialize)]
struct AccountPatch {
    name: Option<String>,
    institution: Option<String>,
}

async fn update_account(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(p): Json<AccountPatch>,
) -> ApiResult<serde_json::Value> {
    let conn = db.lock().unwrap();
    let n = conn.execute(
        "UPDATE accounts SET name = COALESCE(?1, name), institution = COALESCE(?2, institution) WHERE id = ?3",
        params![p.name, p.institution, id],
    )?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "id": id })))
}

// ---------- Categorias e centros de custo ----------

#[derive(Serialize)]
struct Category {
    id: i64,
    name: String,
    parent_id: Option<i64>,
    kind: String,
}

async fn list_categories(State(db): State<Db>) -> ApiResult<Vec<Category>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare("SELECT id, name, parent_id, kind FROM categories ORDER BY COALESCE(parent_id, id), parent_id IS NOT NULL, name")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Category {
                id: r.get(0)?,
                name: r.get(1)?,
                parent_id: r.get(2)?,
                kind: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct NewCategory {
    name: String,
    parent_id: Option<i64>,
    kind: Option<String>,
}

async fn create_category(State(db): State<Db>, Json(c): Json<NewCategory>) -> Result<impl IntoResponse, ApiError> {
    let name = c.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("nome obrigatório".into()));
    }
    let kind = c.kind.unwrap_or_else(|| "expense".into());
    if !["expense", "income", "transfer"].contains(&kind.as_str()) {
        return Err(ApiError::BadRequest(format!("tipo de categoria inválido: {kind}")));
    }
    let conn = db.lock().unwrap();
    // UNIQUE não cobre parent_id NULL no SQLite; checa categorias raiz aqui.
    let dup: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM categories WHERE parent_id IS ?1 AND lower(name) = lower(?2))",
        params![c.parent_id, name],
        |r| r.get(0),
    )?;
    if dup {
        return Err(ApiError::BadRequest(format!("categoria '{name}' já existe")));
    }
    conn.execute(
        "INSERT INTO categories (name, parent_id, kind) VALUES (?1,?2,?3)",
        params![name, c.parent_id, kind],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "id": conn.last_insert_rowid() }))))
}

#[derive(Serialize)]
struct CostCenter {
    id: i64,
    name: String,
    description: Option<String>,
}

async fn list_cost_centers(State(db): State<Db>) -> ApiResult<Vec<CostCenter>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare("SELECT id, name, description FROM cost_centers ORDER BY name")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(CostCenter {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct NewCostCenter {
    name: String,
    description: Option<String>,
}

async fn create_cost_center(State(db): State<Db>, Json(c): Json<NewCostCenter>) -> Result<impl IntoResponse, ApiError> {
    let name = c.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("nome obrigatório".into()));
    }
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO cost_centers (name, description) VALUES (?1,?2)",
        params![name, c.description],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "id": conn.last_insert_rowid() }))))
}

// ---------- Transações ----------

#[derive(Serialize)]
struct Transaction {
    id: i64,
    account_id: i64,
    account_name: String,
    posted_at: String,
    amount_cents: i64,
    description: String,
    memo: Option<String>,
    category_id: Option<i64>,
    category_name: Option<String>,
    cost_center_id: Option<i64>,
    cost_center_name: Option<String>,
    notes: Option<String>,
    installment_plan_id: Option<i64>,
    installment_number: Option<i64>,
    installment_total: Option<i64>,
    classified_by: Option<String>,
    rule_id: Option<i64>,
}

fn row_to_tx(r: &Row) -> rusqlite::Result<Transaction> {
    Ok(Transaction {
        id: r.get(0)?,
        account_id: r.get(1)?,
        account_name: r.get(2)?,
        posted_at: r.get(3)?,
        amount_cents: r.get(4)?,
        description: r.get(5)?,
        memo: r.get(6)?,
        category_id: r.get(7)?,
        category_name: r.get(8)?,
        cost_center_id: r.get(9)?,
        cost_center_name: r.get(10)?,
        notes: r.get(11)?,
        installment_plan_id: r.get(12)?,
        installment_number: r.get(13)?,
        installment_total: r.get(14)?,
        classified_by: r.get(15)?,
        rule_id: r.get(16)?,
    })
}

#[derive(Deserialize, Default)]
struct TxFilter {
    account_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
    category_id: Option<i64>,
    cost_center_id: Option<i64>,
    /// true = só transações sem categoria
    uncategorized: Option<bool>,
    /// "rule", "manual" ou "none"
    classified_by: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Serialize)]
struct TxPage {
    total: i64,
    items: Vec<Transaction>,
}

async fn list_transactions(State(db): State<Db>, Query(f): Query<TxFilter>) -> ApiResult<TxPage> {
    let mut wheres: Vec<&str> = vec!["1=1"];
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    macro_rules! filt {
        ($cond:expr, $val:expr) => {{
            wheres.push($cond);
            args.push(Box::new($val));
        }};
    }
    if let Some(v) = f.account_id {
        filt!("t.account_id = ?", v)
    }
    if let Some(v) = f.from {
        filt!("t.posted_at >= ?", v)
    }
    if let Some(v) = f.to {
        filt!("t.posted_at <= ?", v)
    }
    if let Some(v) = f.category_id {
        filt!("t.category_id = ?", v)
    }
    if let Some(v) = f.cost_center_id {
        filt!("t.cost_center_id = ?", v)
    }
    if f.uncategorized == Some(true) {
        wheres.push("t.category_id IS NULL");
    }
    match f.classified_by.as_deref() {
        Some("none") => wheres.push("t.classified_by IS NULL"),
        Some("rule") => wheres.push("t.classified_by = 'rule'"),
        Some("manual") => wheres.push("t.classified_by = 'manual'"),
        Some(other) => return Err(ApiError::BadRequest(format!("classified_by inválido: {other}"))),
        None => {}
    }
    if let Some(q) = f.q.filter(|q| !q.trim().is_empty()) {
        filt!("(t.description LIKE ? OR t.memo LIKE ?)", format!("%{}%", q.trim()));
        args.push(Box::new(format!("%{}%", q.trim())));
    }
    let where_sql = wheres.join(" AND ");
    let limit = f.limit.unwrap_or(100).clamp(1, 1000);
    let offset = f.offset.unwrap_or(0).max(0);

    let conn = db.lock().unwrap();
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM transactions t WHERE {where_sql}"),
        rusqlite::params_from_iter(args.iter().map(|b| b.as_ref())),
        |r| r.get(0),
    )?;
    let sql = format!(
        "SELECT t.id, t.account_id, a.name, t.posted_at, t.amount_cents, t.description, t.memo,
                t.category_id, c.name, t.cost_center_id, cc.name, t.notes,
                t.installment_plan_id, t.installment_number, p.total_installments,
                t.classified_by, t.rule_id
         FROM transactions t
         JOIN accounts a ON a.id = t.account_id
         LEFT JOIN categories c ON c.id = t.category_id
         LEFT JOIN cost_centers cc ON cc.id = t.cost_center_id
         LEFT JOIN installment_plans p ON p.id = t.installment_plan_id
         WHERE {where_sql}
         ORDER BY t.posted_at DESC, t.id DESC LIMIT {limit} OFFSET {offset}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let items = stmt
        .query_map(rusqlite::params_from_iter(args.iter().map(|b| b.as_ref())), row_to_tx)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(TxPage { total, items }))
}

/// Campo opcional que distingue "ausente" de "null" (para limpar o valor).
#[derive(Default)]
enum Patch<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

fn deserialize_patch<'de, D, T>(d: D) -> Result<Patch<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(match Option::<T>::deserialize(d)? {
        Some(v) => Patch::Value(v),
        None => Patch::Null,
    })
}

#[derive(Deserialize)]
struct TxPatch {
    #[serde(default, deserialize_with = "deserialize_patch")]
    category_id: Patch<i64>,
    #[serde(default, deserialize_with = "deserialize_patch")]
    cost_center_id: Patch<i64>,
    #[serde(default, deserialize_with = "deserialize_patch")]
    notes: Patch<String>,
}

async fn update_transaction(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(p): Json<TxPatch>,
) -> ApiResult<serde_json::Value> {
    let conn = db.lock().unwrap();
    let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM transactions WHERE id=?1)", [id], |r| {
        r.get(0)
    })?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    fn apply<T: rusqlite::ToSql>(conn: &Connection, col: &str, id: i64, p: &Patch<T>) -> rusqlite::Result<()> {
        let sql = format!("UPDATE transactions SET {col} = ?1 WHERE id = ?2");
        match p {
            Patch::Missing => Ok(()),
            Patch::Null => conn.execute(&sql, params![rusqlite::types::Null, id]).map(|_| ()),
            Patch::Value(v) => conn.execute(&sql, params![v, id]).map(|_| ()),
        }
    }
    apply(&conn, "category_id", id, &p.category_id)?;
    apply(&conn, "cost_center_id", id, &p.cost_center_id)?;
    apply(&conn, "notes", id, &p.notes)?;
    if !matches!(p.category_id, Patch::Missing) || !matches!(p.cost_center_id, Patch::Missing) {
        mark_manual(&conn, &[id])?;
    }
    Ok(Json(json!({ "id": id })))
}

/// Depois de uma edição manual: com categoria ou centro de custo vira
/// 'manual' (regras não mexem mais); sem nenhum dos dois volta a ficar
/// livre para as regras.
fn mark_manual(conn: &Connection, ids: &[i64]) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "UPDATE transactions SET rule_id = NULL,
            classified_by = CASE WHEN category_id IS NULL AND cost_center_id IS NULL THEN NULL ELSE 'manual' END
         WHERE id = ?1",
    )?;
    for id in ids {
        stmt.execute([id])?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct BulkClassify {
    ids: Vec<i64>,
    #[serde(default, deserialize_with = "deserialize_patch")]
    category_id: Patch<i64>,
    #[serde(default, deserialize_with = "deserialize_patch")]
    cost_center_id: Patch<i64>,
}

fn set_patch(conn: &Connection, col: &str, id: i64, p: &Patch<i64>) -> rusqlite::Result<usize> {
    let sql = format!("UPDATE transactions SET {col} = ?1 WHERE id = ?2");
    match p {
        Patch::Missing => Ok(0),
        Patch::Null => conn.execute(&sql, params![rusqlite::types::Null, id]),
        Patch::Value(v) => conn.execute(&sql, params![v, id]),
    }
}

/// Classificação manual em lote.
async fn bulk_classify(State(db): State<Db>, Json(b): Json<BulkClassify>) -> ApiResult<serde_json::Value> {
    if b.ids.is_empty() {
        return Err(ApiError::BadRequest("informe ao menos um id".into()));
    }
    if matches!(b.category_id, Patch::Missing) && matches!(b.cost_center_id, Patch::Missing) {
        return Err(ApiError::BadRequest("informe category_id e/ou cost_center_id".into()));
    }
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction()?;
    let mut updated = 0;
    for &id in &b.ids {
        let a = set_patch(&tx, "category_id", id, &b.category_id)?;
        let c = set_patch(&tx, "cost_center_id", id, &b.cost_center_id)?;
        updated += a.max(c);
    }
    mark_manual(&tx, &b.ids)?;
    tx.commit()?;
    Ok(Json(json!({ "updated": updated })))
}

// ---------- Parcelamentos ----------

#[derive(Serialize)]
struct InstallmentPlan {
    id: i64,
    account_id: i64,
    account_name: String,
    description: String,
    kind: String,
    total_installments: i64,
    installment_amount_cents: i64,
    start_month: String,
    end_month: Option<String>,
    paid_installments: i64,
    remaining_installments: i64,
    remaining_amount_cents: i64,
    auto_detected: bool,
}

async fn list_installments(State(db): State<Db>) -> ApiResult<Vec<InstallmentPlan>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT p.id, p.account_id, a.name, p.description, p.kind, p.total_installments,
                p.installment_amount_cents, p.start_month, p.auto_detected,
                COALESCE(MAX(t.installment_number), 0)
         FROM installment_plans p
         JOIN accounts a ON a.id = p.account_id
         LEFT JOIN transactions t ON t.installment_plan_id = p.id
         GROUP BY p.id ORDER BY p.start_month DESC, p.description",
    )?;
    let rows = stmt
        .query_map([], |r| {
            let total: i64 = r.get(5)?;
            let amount: i64 = r.get(6)?;
            let start: String = r.get(7)?;
            let paid: i64 = r.get(9)?;
            let remaining = (total - paid).max(0);
            Ok(InstallmentPlan {
                id: r.get(0)?,
                account_id: r.get(1)?,
                account_name: r.get(2)?,
                description: r.get(3)?,
                kind: r.get(4)?,
                total_installments: total,
                installment_amount_cents: amount,
                end_month: installments::month_of(&start, total as u32),
                start_month: start,
                paid_installments: paid,
                remaining_installments: remaining,
                remaining_amount_cents: remaining * amount,
                auto_detected: r.get::<_, i64>(8)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct NewInstallment {
    account_id: i64,
    description: String,
    kind: String,
    total_installments: i64,
    installment_amount_cents: i64,
    start_month: String,
}

async fn create_installment(
    State(db): State<Db>,
    Json(n): Json<NewInstallment>,
) -> Result<impl IntoResponse, ApiError> {
    if !["card_purchase", "loan", "financing", "other"].contains(&n.kind.as_str()) {
        return Err(ApiError::BadRequest(format!("tipo inválido: {}", n.kind)));
    }
    if n.total_installments < 1 || n.installment_amount_cents <= 0 {
        return Err(ApiError::BadRequest("parcelas e valor devem ser positivos".into()));
    }
    if installments::month_of(&n.start_month, 1).is_none() {
        return Err(ApiError::BadRequest("start_month deve ser AAAA-MM".into()));
    }
    let conn = db.lock().unwrap();
    let account: Option<i64> = conn
        .query_row("SELECT id FROM accounts WHERE id=?1", [n.account_id], |r| r.get(0))
        .optional()?;
    if account.is_none() {
        return Err(ApiError::BadRequest("conta não existe".into()));
    }
    conn.execute(
        "INSERT INTO installment_plans (account_id, description, kind, total_installments, installment_amount_cents, start_month)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![n.account_id, n.description.trim().to_uppercase(), n.kind, n.total_installments, n.installment_amount_cents, n.start_month],
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "id": conn.last_insert_rowid() }))))
}

// ---------- Importações ----------

async fn list_imports(State(db): State<Db>) -> ApiResult<Vec<serde_json::Value>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, source, filename, imported_at, inserted, skipped FROM imports ORDER BY id DESC LIMIT 100",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "source": r.get::<_, String>(1)?,
                "filename": r.get::<_, Option<String>>(2)?,
                "imported_at": r.get::<_, String>(3)?,
                "inserted": r.get::<_, i64>(4)?,
                "skipped": r.get::<_, i64>(5)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

/// Recebe um ou mais arquivos OFX via multipart (campo "file").
async fn import_ofx(State(db): State<Db>, mut mp: Multipart) -> ApiResult<Vec<import::ImportSummary>> {
    let mut files = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::BadRequest(e.to_string()))? {
        let name = field.file_name().map(str::to_string);
        let bytes = field.bytes().await.map_err(|e| ApiError::BadRequest(e.to_string()))?;
        files.push((name, bytes));
    }
    if files.is_empty() {
        return Err(ApiError::BadRequest(
            "envie ao menos um arquivo OFX no campo 'file'".into(),
        ));
    }
    let mut conn = db.lock().unwrap();
    let mut out = Vec::new();
    for (name, bytes) in files {
        out.push(import::import_ofx(&mut conn, name.as_deref(), &bytes)?);
    }
    Ok(Json(out))
}

// ---------- Edição de categorias e centros de custo ----------

#[derive(Deserialize)]
struct NamePatch {
    name: Option<String>,
    description: Option<String>,
}

async fn update_category(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(p): Json<NamePatch>,
) -> ApiResult<serde_json::Value> {
    let conn = db.lock().unwrap();
    let name = p.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let n = conn.execute(
        "UPDATE categories SET name = COALESCE(?1, name) WHERE id = ?2",
        params![name, id],
    )?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "id": id })))
}

async fn delete_category(State(db): State<Db>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let conn = db.lock().unwrap();
    let children: i64 = conn.query_row("SELECT COUNT(*) FROM categories WHERE parent_id = ?1", [id], |r| {
        r.get(0)
    })?;
    if children > 0 {
        return Err(ApiError::BadRequest("remova ou mova as subcategorias antes".into()));
    }
    // Transações ficam sem categoria; regras que só definiam essa categoria são removidas.
    let n = conn.execute("DELETE FROM categories WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    reset_orphans(&conn)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn update_cost_center(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(p): Json<NamePatch>,
) -> ApiResult<serde_json::Value> {
    let conn = db.lock().unwrap();
    let name = p.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let n = conn.execute(
        "UPDATE cost_centers SET name = COALESCE(?1, name), description = COALESCE(?2, description) WHERE id = ?3",
        params![name, p.description, id],
    )?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "id": id })))
}

async fn delete_cost_center(State(db): State<Db>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let conn = db.lock().unwrap();
    let n = conn.execute("DELETE FROM cost_centers WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    reset_orphans(&conn)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Transações que perderam categoria e centro de custo voltam a "não classificada".
fn reset_orphans(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE transactions SET classified_by = NULL, rule_id = NULL
         WHERE category_id IS NULL AND cost_center_id IS NULL AND classified_by IS NOT NULL",
        [],
    )?;
    Ok(())
}

// ---------- Regras ----------

#[derive(Deserialize)]
struct RuleInput {
    name: Option<String>,
    priority: Option<i64>,
    match_type: Option<String>,
    pattern: String,
    account_id: Option<i64>,
    direction: Option<String>,
    min_amount_cents: Option<i64>,
    max_amount_cents: Option<i64>,
    category_id: Option<i64>,
    cost_center_id: Option<i64>,
    enabled: Option<bool>,
}

impl RuleInput {
    fn into_rule(self, id: i64) -> Rule {
        Rule {
            id,
            name: self.name.filter(|n| !n.trim().is_empty()),
            priority: self.priority.unwrap_or(100),
            match_type: self.match_type.unwrap_or_else(|| "contains".into()),
            pattern: self.pattern.trim().to_string(),
            account_id: self.account_id,
            direction: self.direction.unwrap_or_else(|| "any".into()),
            min_amount_cents: self.min_amount_cents,
            max_amount_cents: self.max_amount_cents,
            category_id: self.category_id,
            cost_center_id: self.cost_center_id,
            enabled: self.enabled.unwrap_or(true),
        }
    }
}

#[derive(Serialize)]
struct RuleView {
    #[serde(flatten)]
    rule: Rule,
    category_name: Option<String>,
    cost_center_name: Option<String>,
    /// Quantas transações esta regra classificou (como regra principal).
    applied_count: i64,
}

async fn list_rules(State(db): State<Db>) -> ApiResult<Vec<RuleView>> {
    let conn = db.lock().unwrap();
    let cols = rules::RULE_COLUMNS
        .split(',')
        .map(|c| format!("r.{}", c.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    let mut stmt = conn.prepare(&format!(
        "SELECT {cols}, c.name, cc.name,
                (SELECT COUNT(*) FROM transactions t WHERE t.rule_id = r.id)
         FROM classification_rules r
         LEFT JOIN categories c ON c.id = r.category_id
         LEFT JOIN cost_centers cc ON cc.id = r.cost_center_id
         ORDER BY r.priority, r.id"
    ))?;
    let mut rows = stmt
        .query_map([], |r| {
            Ok(RuleView {
                rule: rules::row_to_rule(r)?,
                category_name: r.get(12)?,
                cost_center_name: r.get(13)?,
                applied_count: 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // Conta as transações automáticas em que a regra contribuiu com algum
    // campo (não só como regra principal), para regras que "completam".
    let mut tstmt = conn.prepare(
        "SELECT account_id, amount_cents, description, category_id, cost_center_id
         FROM transactions WHERE classified_by = 'rule'",
    )?;
    let txs = tstmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let enabled = rules::load_enabled(&conn)?;
    for view in rows.iter_mut() {
        let c = &view.rule;
        if !c.enabled {
            continue;
        }
        view.applied_count = txs
            .iter()
            .filter(|(acc, amt, desc, cat, cc)| {
                let id = Some(c.id);
                (c.category_id.is_some() && *cat == c.category_id && first_with(&enabled, *acc, *amt, desc, true) == id)
                    || (c.cost_center_id.is_some()
                        && *cc == c.cost_center_id
                        && first_with(&enabled, *acc, *amt, desc, false) == id)
            })
            .count() as i64;
    }
    Ok(Json(rows))
}

/// Primeira regra que casa e define categoria (`category = true`) ou centro de custo.
fn first_with(rules: &[Compiled], acc: i64, amt: i64, desc: &str, category: bool) -> Option<i64> {
    rules
        .iter()
        .find(|c| {
            (if category {
                c.rule.category_id.is_some()
            } else {
                c.rule.cost_center_id.is_some()
            }) && c.matches(acc, amt, desc)
        })
        .map(|c| c.rule.id)
}

fn check_targets(conn: &Connection, r: &Rule) -> Result<(), ApiError> {
    let exists = |table: &str, id: Option<i64>| -> rusqlite::Result<bool> {
        match id {
            None => Ok(true),
            Some(id) => conn.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"),
                [id],
                |r| r.get(0),
            ),
        }
    };
    if !exists("categories", r.category_id)? {
        return Err(ApiError::BadRequest("categoria não existe".into()));
    }
    if !exists("cost_centers", r.cost_center_id)? {
        return Err(ApiError::BadRequest("centro de custo não existe".into()));
    }
    if !exists("accounts", r.account_id)? {
        return Err(ApiError::BadRequest("conta não existe".into()));
    }
    Ok(())
}

fn save_rule(conn: &Connection, r: &Rule, id: Option<i64>) -> rusqlite::Result<i64> {
    let p = params![
        r.name,
        r.priority,
        r.match_type,
        r.pattern,
        r.account_id,
        r.direction,
        r.min_amount_cents,
        r.max_amount_cents,
        r.category_id,
        r.cost_center_id,
        r.enabled as i64,
        id
    ];
    match id {
        None => {
            conn.execute(
                "INSERT INTO classification_rules (name, priority, match_type, pattern, account_id, direction,
                    min_amount_cents, max_amount_cents, category_id, cost_center_id, enabled)
                 SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11 WHERE ?12 IS NULL",
                p,
            )?;
            Ok(conn.last_insert_rowid())
        }
        Some(id) => {
            conn.execute(
                "UPDATE classification_rules SET name=?1, priority=?2, match_type=?3, pattern=?4, account_id=?5,
                    direction=?6, min_amount_cents=?7, max_amount_cents=?8, category_id=?9, cost_center_id=?10,
                    enabled=?11 WHERE id = ?12",
                p,
            )?;
            Ok(id)
        }
    }
}

/// Cria a regra e reaplica as regras em tudo que não foi classificado à mão.
async fn create_rule(State(db): State<Db>, Json(input): Json<RuleInput>) -> Result<impl IntoResponse, ApiError> {
    let rule = input.into_rule(0);
    Compiled::new(rule.clone())?;
    let mut conn = db.lock().unwrap();
    check_targets(&conn, &rule)?;
    let tx = conn.transaction()?;
    let id = save_rule(&tx, &rule, None)?;
    let applied = rules::apply(&tx, rules::Scope::AllAutomatic)?;
    tx.commit()?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id, "applied": applied }))))
}

/// Edita a regra e reaplica todas as regras nas transações automáticas
/// (as classificadas à mão continuam intactas).
async fn update_rule(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(input): Json<RuleInput>,
) -> ApiResult<serde_json::Value> {
    let rule = input.into_rule(id);
    Compiled::new(rule.clone())?;
    let mut conn = db.lock().unwrap();
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM classification_rules WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    check_targets(&conn, &rule)?;
    let tx = conn.transaction()?;
    save_rule(&tx, &rule, Some(id))?;
    let applied = rules::apply(&tx, rules::Scope::AllAutomatic)?;
    tx.commit()?;
    Ok(Json(json!({ "id": id, "applied": applied })))
}

async fn delete_rule(State(db): State<Db>, Path(id): Path<i64>) -> ApiResult<serde_json::Value> {
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction()?;
    let n = tx.execute("DELETE FROM classification_rules WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    let applied = rules::apply(&tx, rules::Scope::AllAutomatic)?;
    tx.commit()?;
    Ok(Json(json!({ "deleted": id, "applied": applied })))
}

/// Testa uma regra sem salvar: quantas transações ela pegaria.
async fn preview_rule(State(db): State<Db>, Json(input): Json<RuleInput>) -> ApiResult<serde_json::Value> {
    let compiled = Compiled::new(input.into_rule(0))?;
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, account_id, posted_at, amount_cents, description, classified_by
         FROM transactions ORDER BY posted_at DESC, id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let (mut matched, mut manual, mut sample) = (0, 0, Vec::new());
    for row in rows {
        let (id, account_id, posted_at, amount, desc, by) = row?;
        if !compiled.matches(account_id, amount, &desc) {
            continue;
        }
        matched += 1;
        if by.as_deref() == Some("manual") {
            manual += 1;
        }
        if sample.len() < 20 {
            sample.push(json!({
                "id": id, "posted_at": posted_at, "amount_cents": amount,
                "description": desc, "classified_by": by
            }));
        }
    }
    Ok(Json(
        json!({ "matched": matched, "manual_kept": manual, "sample": sample }),
    ))
}

#[derive(Deserialize)]
struct ApplyInput {
    /// "unclassified" (padrão) ou "all_automatic"
    scope: Option<String>,
}

async fn apply_rules(State(db): State<Db>, Json(input): Json<ApplyInput>) -> ApiResult<rules::ApplySummary> {
    let scope = match input.scope.as_deref().unwrap_or("unclassified") {
        "unclassified" => rules::Scope::Unclassified,
        "all_automatic" => rules::Scope::AllAutomatic,
        other => return Err(ApiError::BadRequest(format!("scope inválido: {other}"))),
    };
    let mut conn = db.lock().unwrap();
    let tx = conn.transaction()?;
    let summary = rules::apply(&tx, scope)?;
    tx.commit()?;
    Ok(Json(summary))
}

// ---------- Fatura em PDF ----------

/// Multipart: `file` (PDF), `account_id` (cartão existente) ou `card_name`
/// (cria um cartão novo) e, opcionalmente, `due_date` (AAAA-MM-DD) e
/// `password` (senha do PDF, quando o banco protege o arquivo).
async fn import_card_pdf(State(db): State<Db>, mut mp: Multipart) -> ApiResult<invoice::InvoiceSummary> {
    let (mut file, mut filename, mut account_id, mut card_name, mut due, mut password) =
        (None, None, None, None, None, None);
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::BadRequest(e.to_string()))? {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            filename = field.file_name().map(str::to_string);
            file = Some(field.bytes().await.map_err(|e| ApiError::BadRequest(e.to_string()))?);
            continue;
        }
        let text = field.text().await.map_err(|e| ApiError::BadRequest(e.to_string()))?;
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        match name.as_str() {
            "account_id" => {
                account_id = Some(
                    text.parse::<i64>()
                        .map_err(|_| ApiError::BadRequest("account_id inválido".into()))?,
                )
            }
            "card_name" => card_name = Some(text),
            "password" => password = Some(text),
            "due_date" => {
                due = Some(
                    chrono::NaiveDate::parse_from_str(&text, "%Y-%m-%d")
                        .map_err(|_| ApiError::BadRequest("due_date deve ser AAAA-MM-DD".into()))?,
                )
            }
            _ => {}
        }
    }
    let file = file.ok_or_else(|| ApiError::BadRequest("envie o PDF no campo 'file'".into()))?;
    let target = invoice::CardTarget {
        account_id,
        card_name: card_name.as_deref(),
    };
    // Extrair texto do PDF pode demorar; fora do lock.
    let text = tokio::task::spawn_blocking({
        let bytes = file.clone();
        move || invoice::extract_text(&bytes, password.as_deref())
    })
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))??;
    let parsed = invoice::parse_text(&text, due)?;
    let mut conn = db.lock().unwrap();
    Ok(Json(invoice::import_parsed(
        &mut conn,
        &target,
        filename.as_deref(),
        &file,
        &parsed,
    )?))
}

async fn list_card_statements(State(db): State<Db>) -> ApiResult<Vec<serde_json::Value>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT s.id, s.account_id, a.name, s.due_date, s.total_cents, s.items_total_cents, s.payment_transaction_id
         FROM card_statements s JOIN accounts a ON a.id = s.account_id ORDER BY s.due_date DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "account_id": r.get::<_, i64>(1)?,
                "account_name": r.get::<_, String>(2)?,
                "due_date": r.get::<_, String>(3)?,
                "total_cents": r.get::<_, i64>(4)?,
                "items_total_cents": r.get::<_, i64>(5)?,
                "payment_transaction_id": r.get::<_, Option<i64>>(6)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(rows))
}

// ---------- Resumos ----------

#[derive(Deserialize)]
struct SummaryQuery {
    /// AAAA-MM; alternativa a from/to
    month: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

fn valid_month(m: &str) -> bool {
    summary::shift_month(m, 0).as_deref() == Some(m)
}

async fn get_summary(State(db): State<Db>, Query(q): Query<SummaryQuery>) -> ApiResult<summary::MonthSummary> {
    let (from, to) = match (q.month, q.from, q.to) {
        (Some(m), _, _) if valid_month(&m) => (format!("{m}-01"), format!("{m}-31")),
        (Some(_), _, _) => return Err(ApiError::BadRequest("month deve ser AAAA-MM".into())),
        (None, Some(f), Some(t)) => (f, t),
        _ => return Err(ApiError::BadRequest("informe month ou from e to".into())),
    };
    let conn = db.lock().unwrap();
    Ok(Json(summary::period(&conn, &from, &to)?))
}

#[derive(Deserialize)]
struct MonthsQuery {
    until: Option<String>,
    count: Option<u32>,
}

async fn get_months(State(db): State<Db>, Query(q): Query<MonthsQuery>) -> ApiResult<Vec<summary::MonthPoint>> {
    let until = q
        .until
        .unwrap_or_else(|| chrono::Local::now().format("%Y-%m").to_string());
    if !valid_month(&until) {
        return Err(ApiError::BadRequest("until deve ser AAAA-MM".into()));
    }
    let conn = db.lock().unwrap();
    Ok(Json(summary::months(
        &conn,
        &until,
        q.count.unwrap_or(12).clamp(1, 60),
    )?))
}
