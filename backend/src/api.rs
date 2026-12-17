//! Rotas HTTP do Kakeibo (JSON em /api).

use crate::import;
use crate::installments;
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
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::Import(import::ImportError::Ofx(_)) => StatusCode::UNPROCESSABLE_ENTITY,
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
        .route(
            "/api/health",
            get(|| async { Json(json!({ "status": "ok" })) }),
        )
        .route("/api/accounts", get(list_accounts).post(create_account))
        .route("/api/accounts/{id}", patch(update_account))
        .route(
            "/api/categories",
            get(list_categories).post(create_category),
        )
        .route(
            "/api/cost-centers",
            get(list_cost_centers).post(create_cost_center),
        )
        .route("/api/transactions", get(list_transactions))
        .route("/api/transactions/{id}", patch(update_transaction))
        .route(
            "/api/installments",
            get(list_installments).post(create_installment),
        )
        .route("/api/imports", get(list_imports))
        .route("/api/imports/ofx", post(import_ofx))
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

async fn create_account(
    State(db): State<Db>,
    Json(a): Json<NewAccount>,
) -> Result<impl IntoResponse, ApiError> {
    if !ACCOUNT_KINDS.contains(&a.kind.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "tipo de conta inválido: {}",
            a.kind
        )));
    }
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO accounts (name, institution, bank_code, branch, account_number, kind) VALUES (?1,?2,?3,?4,?5,?6)",
        params![a.name, a.institution, a.bank_code.unwrap_or_default(), a.branch, a.account_number, a.kind],
    )?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": conn.last_insert_rowid() })),
    ))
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

async fn create_category(
    State(db): State<Db>,
    Json(c): Json<NewCategory>,
) -> Result<impl IntoResponse, ApiError> {
    let name = c.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("nome obrigatório".into()));
    }
    let kind = c.kind.unwrap_or_else(|| "expense".into());
    if !["expense", "income", "transfer"].contains(&kind.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "tipo de categoria inválido: {kind}"
        )));
    }
    let conn = db.lock().unwrap();
    // UNIQUE não cobre parent_id NULL no SQLite; checa categorias raiz aqui.
    let dup: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM categories WHERE parent_id IS ?1 AND lower(name) = lower(?2))",
        params![c.parent_id, name],
        |r| r.get(0),
    )?;
    if dup {
        return Err(ApiError::BadRequest(format!(
            "categoria '{name}' já existe"
        )));
    }
    conn.execute(
        "INSERT INTO categories (name, parent_id, kind) VALUES (?1,?2,?3)",
        params![name, c.parent_id, kind],
    )?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": conn.last_insert_rowid() })),
    ))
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

async fn create_cost_center(
    State(db): State<Db>,
    Json(c): Json<NewCostCenter>,
) -> Result<impl IntoResponse, ApiError> {
    let name = c.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest("nome obrigatório".into()));
    }
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO cost_centers (name, description) VALUES (?1,?2)",
        params![name, c.description],
    )?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": conn.last_insert_rowid() })),
    ))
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
    if let Some(q) = f.q.filter(|q| !q.trim().is_empty()) {
        filt!(
            "(t.description LIKE ? OR t.memo LIKE ?)",
            format!("%{}%", q.trim())
        );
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
                t.installment_plan_id, t.installment_number, p.total_installments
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
        .query_map(
            rusqlite::params_from_iter(args.iter().map(|b| b.as_ref())),
            row_to_tx,
        )?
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
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM transactions WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(ApiError::NotFound);
    }
    fn apply<T: rusqlite::ToSql>(
        conn: &Connection,
        col: &str,
        id: i64,
        p: &Patch<T>,
    ) -> rusqlite::Result<()> {
        let sql = format!("UPDATE transactions SET {col} = ?1 WHERE id = ?2");
        match p {
            Patch::Missing => Ok(()),
            Patch::Null => conn
                .execute(&sql, params![rusqlite::types::Null, id])
                .map(|_| ()),
            Patch::Value(v) => conn.execute(&sql, params![v, id]).map(|_| ()),
        }
    }
    apply(&conn, "category_id", id, &p.category_id)?;
    apply(&conn, "cost_center_id", id, &p.cost_center_id)?;
    apply(&conn, "notes", id, &p.notes)?;
    Ok(Json(json!({ "id": id })))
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
        return Err(ApiError::BadRequest(
            "parcelas e valor devem ser positivos".into(),
        ));
    }
    if installments::month_of(&n.start_month, 1).is_none() {
        return Err(ApiError::BadRequest("start_month deve ser AAAA-MM".into()));
    }
    let conn = db.lock().unwrap();
    let account: Option<i64> = conn
        .query_row("SELECT id FROM accounts WHERE id=?1", [n.account_id], |r| {
            r.get(0)
        })
        .optional()?;
    if account.is_none() {
        return Err(ApiError::BadRequest("conta não existe".into()));
    }
    conn.execute(
        "INSERT INTO installment_plans (account_id, description, kind, total_installments, installment_amount_cents, start_month)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![n.account_id, n.description.trim().to_uppercase(), n.kind, n.total_installments, n.installment_amount_cents, n.start_month],
    )?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": conn.last_insert_rowid() })),
    ))
}

// ---------- Importações ----------

async fn list_imports(State(db): State<Db>) -> ApiResult<Vec<serde_json::Value>> {
    let conn = db.lock().unwrap();
    let mut stmt = conn.prepare("SELECT id, source, filename, imported_at, inserted, skipped FROM imports ORDER BY id DESC LIMIT 100")?;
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
async fn import_ofx(
    State(db): State<Db>,
    mut mp: Multipart,
) -> ApiResult<Vec<import::ImportSummary>> {
    let mut files = Vec::new();
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?
    {
        let name = field.file_name().map(str::to_string);
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::BadRequest(e.to_string()))?;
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
