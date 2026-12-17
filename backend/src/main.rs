use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tracing_subscriber::EnvFilter;

/// Onde fica o banco: `KAKEIBO_DB` ou a pasta de dados do usuário
/// (Windows: %APPDATA%\Kakeibo\kakeibo.db).
fn default_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("KAKEIBO_DB") {
        return PathBuf::from(p);
    }
    dirs::data_dir()
        .map(|d| d.join("Kakeibo"))
        .unwrap_or_else(|| PathBuf::from("data"))
        .join("kakeibo.db")
}

/// Versões até a 0.1.2 guardavam o banco em `data/kakeibo.db` na pasta de
/// onde o programa era aberto. Se ele existir e o novo ainda não, copia
/// (o arquivo antigo fica intacto, como backup).
fn migrate_legacy_db(target: &Path) -> anyhow::Result<()> {
    let legacy = PathBuf::from("data").join("kakeibo.db");
    if target.exists() || !legacy.exists() || std::env::var("KAKEIBO_DB").is_ok() {
        return Ok(());
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let conn = rusqlite::Connection::open(&legacy)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    conn.execute("VACUUM INTO ?1", [target.to_string_lossy()])?;
    tracing::info!("banco copiado de {} para {}", legacy.display(), target.display());
    Ok(())
}

fn open_browser(url: &str) {
    let disabled = std::env::var("KAKEIBO_NO_BROWSER").is_ok() || std::env::args().any(|a| a == "--no-browser");
    if !disabled && webbrowser::open(url).is_err() {
        tracing::warn!("não consegui abrir o navegador; acesse {url}");
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "kakeibo=info".into()))
        .init();

    // Padrão: só esta máquina. Para acessar de outro aparelho da rede,
    // use KAKEIBO_BIND=0.0.0.0:7878.
    let bind: SocketAddr = std::env::var("KAKEIBO_BIND")
        .unwrap_or_else(|_| "127.0.0.1:7878".into())
        .parse()?;
    let url = format!(
        "http://{}:{}",
        if bind.ip().is_unspecified() {
            "127.0.0.1".to_string()
        } else {
            bind.ip().to_string()
        },
        bind.port()
    );

    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // Provavelmente o Kakeibo já está aberto: só mostra a janela.
            println!("O Kakeibo já está rodando em {url}. Abrindo o navegador…");
            open_browser(&url);
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };

    let db_path = default_db_path();
    if let Err(e) = migrate_legacy_db(&db_path) {
        tracing::warn!("não consegui copiar o banco antigo: {e}");
    }
    let conn = kakeibo::db::open(&db_path)?;
    let static_dir = std::env::var("KAKEIBO_STATIC").ok().map(PathBuf::from);
    if static_dir.is_none() && !kakeibo::web::has_embedded_ui() {
        tracing::warn!("este executável foi compilado sem a interface (rode npm run build antes do cargo build)");
    }
    let app = kakeibo::app(conn, static_dir);

    println!();
    println!("  Kakeibo {} rodando em {url}", env!("CARGO_PKG_VERSION"));
    println!("  Banco de dados: {}", db_path.display());
    println!("  Feche esta janela (ou Ctrl+C) para encerrar.");
    println!();
    open_browser(&url);
    axum::serve(listener, app).await?;
    Ok(())
}
