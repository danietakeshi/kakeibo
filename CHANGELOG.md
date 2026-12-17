# Changelog

## 0.1.4 — 2026-12-17

- Painel e Transações abrem no mês do lançamento mais recente, e não no mês atual. Extratos de meses anteriores não ficam mais "escondidos" depois da importação.
- Botão "Todos os meses" em Transações e links para ver tudo logo após importar.

## 0.1.3 — 2026-12-17

- **Um executável só:** a interface vai embutida no `kakeibo.exe`; dá para copiar o arquivo para qualquer pasta.
- Banco de dados em local fixo: `%APPDATA%\Kakeibo\kakeibo.db` no Windows. Quem usava `data\kakeibo.db` tem o banco copiado automaticamente na primeira execução (o arquivo antigo fica como backup).
- Abre o navegador sozinho ao iniciar; se o Kakeibo já estiver aberto, só abre o navegador de novo.
- Build automático no GitHub Actions: testes e `kakeibo.exe` a cada push, e release com o executável a cada tag `v*`.

## 0.1.2 — 2026-12-17

- Leitor da fatura BTG Pactual (valor antes da descrição, data "21 Out", compras em dólar convertidas, parcelas "(5/10)").
- Itaú: lê o "Total desta fatura" (e não o da fatura anterior) e ignora a seção "Compras parceladas - próximas faturas".
- "Mensalidade cartão de crédito" passa a contar como despesa, não como crédito.
- Validado com faturas reais de Itaú, BTG e Bradesco: a soma dos lançamentos bate com o total de cada fatura.

## 0.1.1 — 2026-12-17

Ajustes com faturas reais.

- Leitor dedicado para o extrato do app Bradesco Cartões (descrições quebradas em duas linhas, colunas de moeda e cotação, extrato em aberto sem vencimento).
- Parcelas lançadas no mês em que caem (a fatura mostra a data da compra original).
- Campo de senha para PDFs protegidos pelo banco.
- Mensagem clara para PDFs sem texto (gerados por "Imprimir como PDF" ou escaneados).
- Pagamento da fatura anterior fica fora da soma da fatura; regra padrão reconhece "PAGTO. POR DEB EM C/C" e "PAGAMENTO DEB AUTOMATIC".
- Ferramenta de diagnóstico: `cargo run --example pdftext -- fatura.pdf [senha]`.

## 0.1.0 — 2026-12-17

Primeira versão.

### Backend (Rust + SQLite)
- Importação de extratos OFX 1.x (SGML) e 2.x (XML), em Windows-1252 ou UTF-8, de conta corrente e cartão.
- Contas criadas automaticamente a partir do OFX (Itaú, Bradesco, BTG e outros bancos pelo código).
- Deduplicação: reimportar o mesmo período não duplica lançamentos.
- Parcelamentos detectados pela descrição e cadastro manual de empréstimos e financiamentos, com saldo devedor.
- Categorias (com subcategorias e tipos despesa, receita e transferência) e centros de custo.
- Regras automáticas de classificação com prioridade, filtros e teste antes de salvar. Classificação manual nunca é sobrescrita.
- Importação da fatura do cartão em PDF, sem duplicar o que veio pelo OFX, e conciliação do pagamento na conta corrente.
- Resumos mensais que ignoram transferências e pagamentos de fatura e abatem estornos do cartão.

### Interface (React + TypeScript)
- Painel, Transações, Regras, Parcelamentos, Importar e Cadastros.
- Modo claro e escuro conforme o sistema.
