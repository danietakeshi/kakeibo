// Garante que a pasta da interface exista para o rust-embed compilar,
// mesmo antes de rodar `npm run build` (o app então mostra um aviso).
fn main() {
    let dist = std::path::Path::new("../frontend/dist");
    if !dist.exists() {
        std::fs::create_dir_all(dist).expect("não consegui criar ../frontend/dist");
    }
    println!("cargo:rerun-if-changed=../frontend/dist");
}
