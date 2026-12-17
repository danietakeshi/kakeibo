# Changelog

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
