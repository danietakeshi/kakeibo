//! Banco de dados SQLite local e migrações.

use rusqlite::Connection;
use std::path::Path;

/// Cada item é uma migração; a posição + 1 vira o `user_version` do SQLite.
const MIGRATIONS: &[&str] = &[
    r#"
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
"#,
    // 2: regras de classificação, origem da classificação e categorias padrão
    r#"
ALTER TABLE transactions ADD COLUMN classified_by TEXT CHECK (classified_by IN ('rule','manual'));
ALTER TABLE transactions ADD COLUMN rule_id INTEGER REFERENCES classification_rules(id) ON DELETE SET NULL;

CREATE TABLE classification_rules (
    id              INTEGER PRIMARY KEY,
    name            TEXT,
    priority        INTEGER NOT NULL DEFAULT 100,   -- menor = avaliada antes
    match_type      TEXT NOT NULL CHECK (match_type IN ('contains','starts_with','equals','regex')),
    pattern         TEXT NOT NULL,
    account_id      INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
    direction       TEXT NOT NULL DEFAULT 'any' CHECK (direction IN ('any','debit','credit')),
    min_amount_cents INTEGER,                        -- valor absoluto
    max_amount_cents INTEGER,
    category_id     INTEGER REFERENCES categories(id) ON DELETE CASCADE,
    cost_center_id  INTEGER REFERENCES cost_centers(id) ON DELETE CASCADE,
    enabled         INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    CHECK (category_id IS NOT NULL OR cost_center_id IS NOT NULL)
);

UPDATE transactions SET classified_by = 'manual'
 WHERE category_id IS NOT NULL OR cost_center_id IS NOT NULL;

INSERT INTO categories (name, kind) SELECT v.name, v.kind FROM (
    SELECT 'Moradia' AS name, 'expense' AS kind UNION ALL
    SELECT 'Alimentação', 'expense' UNION ALL
    SELECT 'Transporte', 'expense' UNION ALL
    SELECT 'Saúde', 'expense' UNION ALL
    SELECT 'Educação', 'expense' UNION ALL
    SELECT 'Lazer', 'expense' UNION ALL
    SELECT 'Compras', 'expense' UNION ALL
    SELECT 'Assinaturas', 'expense' UNION ALL
    SELECT 'Contas e serviços', 'expense' UNION ALL
    SELECT 'Impostos e taxas', 'expense' UNION ALL
    SELECT 'Dívidas', 'expense' UNION ALL
    SELECT 'Salário', 'income' UNION ALL
    SELECT 'Outras receitas', 'income' UNION ALL
    SELECT 'Transferência entre contas', 'transfer' UNION ALL
    SELECT 'Pagamento de fatura', 'transfer' UNION ALL
    SELECT 'Aplicação / resgate', 'transfer'
) v WHERE NOT EXISTS (SELECT 1 FROM categories);

INSERT INTO categories (name, parent_id, kind)
SELECT v.name, p.id, 'expense' FROM (
    SELECT 'Alimentação' AS parent, 'Supermercado' AS name UNION ALL
    SELECT 'Alimentação', 'Restaurantes e delivery' UNION ALL
    SELECT 'Transporte', 'Combustível' UNION ALL
    SELECT 'Transporte', 'Apps e táxi' UNION ALL
    SELECT 'Moradia', 'Aluguel / condomínio' UNION ALL
    SELECT 'Moradia', 'Energia, água e gás' UNION ALL
    SELECT 'Dívidas', 'Empréstimos' UNION ALL
    SELECT 'Dívidas', 'Financiamentos' UNION ALL
    SELECT 'Dívidas', 'Juros e encargos'
) v JOIN categories p ON p.name = v.parent AND p.parent_id IS NULL
WHERE (SELECT COUNT(*) FROM categories WHERE parent_id IS NOT NULL) = 0
  AND (SELECT COUNT(*) FROM categories) = 16;
"#,
    // 3: faturas de cartão em PDF e regra padrão de pagamento de fatura
    r#"
CREATE TABLE card_statements (
    id                      INTEGER PRIMARY KEY,
    account_id              INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    import_id               INTEGER REFERENCES imports(id),
    due_date                TEXT NOT NULL,      -- AAAA-MM-DD
    total_cents             INTEGER NOT NULL,   -- valor a pagar (positivo)
    items_total_cents       INTEGER NOT NULL,   -- soma dos lançamentos lidos
    payment_transaction_id  INTEGER REFERENCES transactions(id) ON DELETE SET NULL,
    created_at              TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (account_id, due_date)
);

INSERT INTO classification_rules (name, priority, match_type, pattern, direction, category_id)
SELECT 'Pagamento de fatura (padrão)', 10, 'regex',
       '(PAG(AMEN)?(TO)?|PGTO)\W*(DE\W*)?(FATURA|CART(AO|ÃO))|FATURA\W*PAGA', 'any', id
FROM categories WHERE name = 'Pagamento de fatura' AND parent_id IS NULL;

-- No cartão, o pagamento aparece como crédito ("PAGAMENTO EFETUADO/RECEBIDO").
INSERT INTO classification_rules (name, priority, match_type, pattern, direction, category_id)
SELECT 'Pagamento recebido no cartão (padrão)', 11, 'regex',
       '^PAGAMENTO\W*(RECEBIDO|EFETUADO)|^PAGTO\W*(RECEBIDO|EFETUADO)', 'credit', id
FROM categories WHERE name = 'Pagamento de fatura' AND parent_id IS NULL;
"#,
    // 4: regra padrão de pagamento no cartão também pega o débito em conta
    //    ("PAGTO. POR DEB EM C/C" no Bradesco, "PAGAMENTO DEB AUTOMATIC" no Itaú).
    //    Só altera a regra se ela ainda estiver como veio de fábrica.
    r#"
UPDATE classification_rules
   SET pattern = '^(PAGAMENTO|PAGTO)\.?\W*(RECEBIDO|EFETUADO|POR\W*DEB|DEB\W*AUTOM)'
 WHERE name = 'Pagamento recebido no cartão (padrão)'
   AND pattern = '^PAGAMENTO\W*(RECEBIDO|EFETUADO)|^PAGTO\W*(RECEBIDO|EFETUADO)';
"#,
];

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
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
    let current: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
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
        let v: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v as usize, super::MIGRATIONS.len());
    }
}
