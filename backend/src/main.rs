use std::net::SocketAddr;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "kakeibo=info".into()),
        )
        .init();

    // Padrão: só esta máquina. Para acessar de outro aparelho da rede,
    // use KAKEIBO_BIND=0.0.0.0:7878.
    let bind: SocketAddr = std::env::var("KAKEIBO_BIND")
        .unwrap_or_else(|_| "127.0.0.1:7878".into())
        .parse()?;
    let db_path =
        PathBuf::from(std::env::var("KAKEIBO_DB").unwrap_or_else(|_| "data/kakeibo.db".into()));
    let static_dir = std::env::var("KAKEIBO_STATIC")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../frontend/dist"));

    let conn = kakeibo::db::open(&db_path)?;
    let app = kakeibo::app(conn, Some(static_dir));
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(
        "Kakeibo ouvindo em http://{bind} (banco: {})",
        db_path.display()
    );
    axum::serve(listener, app).await?;
    Ok(())
}
