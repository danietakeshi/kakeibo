//! Banco de dados SQLite local e migrações.

use rusqlite::Connection;
use std::path::Path;

/// Cada item é uma migração; a posição + 1 vira o `user_version` do SQLite.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE accounts (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    institution     TEXT,
    bank_code       TEXT,
    branch          TEXT,
    account_number  TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('checking','savings','credit_card','investment','loan')),
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (bank_code, account_number, kind)
);

CREATE TABLE categories (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    parent_id   INTEGER REFERENCES categories(id) ON DELETE RESTRICT,
    kind        TEXT NOT NULL DEFAULT 'expense' CHECK (kind IN ('expense','income','transfer')),
    UNIQUE (parent_id, name)
);

CREATE TABLE cost_centers (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT
);

CREATE TABLE imports (
    id              INTEGER PRIMARY KEY,
    source          TEXT NOT NULL,
    filename        TEXT,
    file_sha256     TEXT NOT NULL,
    imported_at     TEXT NOT NULL DEFAULT (datetime('now')),
    inserted        INTEGER NOT NULL,
    skipped         INTEGER NOT NULL
);

CREATE TABLE installment_plans (
    id                          INTEGER PRIMARY KEY,
    account_id                  INTEGER NOT NULL REFERENCES accounts(id),
    description                 TEXT NOT NULL,
    kind                        TEXT NOT NULL CHECK (kind IN ('card_purchase','loan','financing','other')),
    total_installments          INTEGER NOT NULL CHECK (total_installments > 0),
    installment_amount_cents    INTEGER NOT NULL,
    start_month                 TEXT NOT NULL, -- AAAA-MM da 1ª parcela
    auto_detected               INTEGER NOT NULL DEFAULT 0,
    created_at                  TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (account_id, description, total_installments, installment_amount_cents, start_month)
);

CREATE TABLE transactions (
    id                  INTEGER PRIMARY KEY,
    account_id          INTEGER NOT NULL REFERENCES accounts(id),
    posted_at           TEXT NOT NULL,      -- AAAA-MM-DD
    amount_cents        INTEGER NOT NULL,   -- negativo = saída
    description         TEXT NOT NULL,
    memo                TEXT,
    trn_type            TEXT,
    fitid               TEXT,
    dedup_key           TEXT NOT NULL,
    category_id         INTEGER REFERENCES categories(id) ON DELETE SET NULL,
    cost_center_id      INTEGER REFERENCES cost_centers(id) ON DELETE SET NULL,
    notes               TEXT,
    import_id           INTEGER REFERENCES imports(id),
    installment_plan_id INTEGER REFERENCES installment_plans(id) ON DELETE SET NULL,
    installment_number  INTEGER,
    created_at          TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (account_id, dedup_key)
);

CREATE INDEX idx_transactions_posted ON transactions(posted_at);
CREATE INDEX idx_transactions_category ON transactions(category_id);
CREATE INDEX idx_transactions_cost_center ON transactions(cost_center_id);
"#];

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    let conn = Connection::open(path)?;
    init(conn)
}

pub fn open_in_memory() -> rusqlite::Result<Connection> {
    init(Connection::open_in_memory()?)
}

fn init(mut conn: Connection) -> rusqlite::Result<Connection> {
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let current: usize =
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
        tracing::info!("migração {} aplicada", i + 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn migrations_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.db");
        drop(super::open(&path).unwrap());
        let conn = super::open(&path).unwrap();
        let v: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, super::MIGRATIONS.len());
    }
}
