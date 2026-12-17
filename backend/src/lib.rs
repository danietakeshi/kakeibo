//! Kakeibo: backend local de finanças pessoais.

pub mod api;
pub mod db;
pub mod import;
pub mod installments;
pub mod invoice;
pub mod ofx;
pub mod rules;
pub mod summary;

use axum::Router;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tower_http::services::{ServeDir, ServeFile};

/// Monta o app: API em /api e, se existir, o frontend compilado em `static_dir`.
pub fn app(conn: rusqlite::Connection, static_dir: Option<PathBuf>) -> Router {
    let router = api::router(Arc::new(Mutex::new(conn)));
    match static_dir {
        Some(dir) if dir.join("index.html").exists() => {
            let index = dir.join("index.html");
            router.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
        }
        _ => router,
    }
}
