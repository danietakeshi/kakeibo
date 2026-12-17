//! Interface web embutida no executável.
//!
//! O conteúdo de `frontend/dist` é copiado para dentro do binário na
//! compilação (rust-embed), então o `kakeibo.exe` funciona sozinho.
//! Em desenvolvimento, `KAKEIBO_STATIC` aponta para uma pasta no disco.

use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../frontend/dist"]
struct Assets;

const MISSING: &str = "<!doctype html><meta charset=utf-8><title>Kakeibo</title>\
<body style=\"font-family:system-ui;max-width:640px;margin:60px auto\">\
<h1>Kakeibo</h1><p>O servidor está rodando, mas a interface não foi compilada junto.</p>\
<p>Rode <code>npm install &amp;&amp; npm run build</code> em <code>frontend/</code> e depois \
<code>cargo build --release</code> de novo. A API continua disponível em <code>/api</code>.</p></body>";

pub fn has_embedded_ui() -> bool {
    Assets::get("index.html").is_some()
}

fn serve(path: &str, bytes: std::borrow::Cow<'static, [u8]>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    // Arquivos com hash no nome (assets/) podem ficar em cache para sempre.
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(bytes.into_owned()))
        .unwrap()
}

/// Serve um arquivo embutido; rotas desconhecidas caem no index.html (SPA).
pub async fn embedded(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "não encontrado").into_response();
    }
    if let Some(f) = Assets::get(path).filter(|_| !path.is_empty()) {
        return serve(path, f.data);
    }
    match Assets::get("index.html") {
        Some(f) => serve("index.html", f.data),
        None => Html(MISSING).into_response(),
    }
}
