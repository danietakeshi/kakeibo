//! Ferramenta de diagnóstico: mostra o texto que o Kakeibo extrai de um PDF
//! e os lançamentos que o leitor de faturas reconhece.
//!
//! cargo run --example pdftext -- fatura.pdf [senha]

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("uso: pdftext <arquivo.pdf> [senha]");
    let password = args.next();
    let bytes = std::fs::read(&path).expect("não consegui ler o arquivo");
    let text = match kakeibo::invoice::extract_text(&bytes, password.as_deref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("erro: {e}");
            std::process::exit(1);
        }
    };
    println!("===== TEXTO =====\n{text}");
    println!("===== LEITURA =====");
    match kakeibo::invoice::parse_text(&text, None) {
        Ok(p) => {
            println!("layout: {:?}", p.layout);
            println!("vencimento: {:?}  total: {:?}", p.due_date, p.total_cents);
            for i in &p.items {
                println!("{}  {:>12}  {}", i.date, i.amount_cents, i.description);
            }
            let soma: i64 = p.items.iter().map(|i| -i.amount_cents).sum();
            println!("itens: {}  soma: {}", p.items.len(), soma);
        }
        Err(e) => println!("erro: {e}"),
    }
}
