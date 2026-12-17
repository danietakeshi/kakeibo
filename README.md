# Kakeibo

App local de finanças pessoais. O nome vem do *kakeibo* (家計簿), o caderno japonês de controle de gastos da casa.

Backend em Rust (Axum + SQLite) que roda na sua máquina; frontend em TypeScript (em breve). Seus dados ficam num único arquivo SQLite local.

## Roadmap

1. **Base do backend e importação de OFX** ✅: contas, transações, categorias, centros de custo e parcelamentos; import de OFX com detecção de duplicatas.
2. **Classificação** ✅: regras automáticas por descrição e classificação manual em lote.
3. **Frontend**: lista de transações, fila de não classificados e painel mensal por categoria e centro de custo.
4. **Fatura do cartão em PDF**: detalhamento e conciliação com o pagamento do OFX (Itaú, depois BTG e Bradesco).
5. **Investimentos** (fase 2).

## Como rodar

Requer [Rust](https://rustup.rs) instalado.

```sh
cd backend
cargo run --release
```

O servidor sobe em `http://127.0.0.1:7878`. Variáveis de ambiente:

| Variável         | Padrão              | Uso                                                        |
|------------------|---------------------|------------------------------------------------------------|
| `KAKEIBO_BIND`   | `127.0.0.1:7878`    | Use `0.0.0.0:7878` para acessar de outros aparelhos da rede |
| `KAKEIBO_DB`     | `data/kakeibo.db`   | Caminho do banco SQLite (faça backup deste arquivo)        |
| `KAKEIBO_STATIC` | `../frontend/dist`  | Pasta do frontend compilado                                |

No Windows (PowerShell): `$env:KAKEIBO_BIND="0.0.0.0:7878"; cargo run --release`.

> Atenção: ainda não há login. Só exponha na rede de casa, nunca na internet.

## Importar um extrato OFX

```sh
curl -F file=@extrato-itau.ofx http://127.0.0.1:7878/api/imports/ofx
```

- A conta é criada automaticamente a partir do banco/agência/conta do arquivo (Itaú 341, Bradesco 237, BTG 208…).
- Reimportar o mesmo arquivo, ou um período sobreposto, não duplica lançamentos. Duas compras idênticas no mesmo dia continuam sendo duas.
- Arquivos em Windows-1252 (padrão dos bancos) e UTF-8 são aceitos; OFX 1.x (SGML) e 2.x (XML).
- Parcelas são detectadas na descrição (`PARC 03/10`, `PARCELA 12 DE 48` e, em cartão, `LOJA 03/10` no fim) e agrupadas num plano de parcelamento.

## Classificação

Cada transação pode ter uma **categoria** (o quê: Alimentação, Moradia…) e um **centro de custo** (para quem/para quê: Pessoal, Casa, Empresa…). O banco já vem com categorias padrão, inclusive as de tipo `transfer` (pagamento de fatura, transferência entre contas, aplicação/resgate), que não devem contar como despesa.

**Regras automáticas** classificam pela descrição:

```sh
curl -X POST -H 'content-type: application/json' \
  -d '{"pattern": "ifood", "category_id": 18}' http://127.0.0.1:7878/api/rules
```

- `match_type`: `contains` (padrão), `starts_with`, `equals` ou `regex`. A comparação ignora maiúsculas e acentos.
- Filtros opcionais: `account_id`, `direction` (`debit`/`credit`), `min_amount_cents`, `max_amount_cents`.
- Uma regra define categoria, centro de custo ou os dois. Regras rodam por `priority` (menor primeiro): a primeira que casar vence, e as seguintes só preenchem o campo que ficou vazio. Ex.: "IFOOD → Restaurantes" + "todo débito do cartão BTG → Pessoal".
- `POST /api/rules/preview` mostra quantas transações a regra pegaria antes de salvar.
- Criar, editar ou apagar uma regra reaplica as regras automaticamente.
- **O que você classifica à mão nunca é sobrescrito por regra.** Limpar categoria e centro de custo de uma transação devolve ela para as regras.

## API

| Método | Rota                       | Descrição |
|--------|----------------------------|-----------|
| GET    | `/api/accounts`            | Contas com saldo e nº de transações |
| POST   | `/api/accounts`            | Cria conta (`kind`: checking, savings, credit_card, investment, loan) |
| PATCH  | `/api/accounts/{id}`       | Renomeia conta |
| GET/POST | `/api/categories`        | Categorias (`parent_id` para subcategoria; `kind`: expense, income, transfer) |
| PATCH/DELETE | `/api/categories/{id}` | Renomeia / remove categoria |
| GET/POST | `/api/cost-centers`      | Centros de custo |
| PATCH/DELETE | `/api/cost-centers/{id}` | Renomeia / remove centro de custo |
| GET    | `/api/transactions`        | Filtros: `account_id`, `from`, `to`, `category_id`, `cost_center_id`, `uncategorized=true`, `classified_by` (`none`/`rule`/`manual`), `q`, `limit`, `offset` |
| PATCH  | `/api/transactions/{id}`   | Define `category_id`, `cost_center_id`, `notes` (`null` limpa) — classificação manual |
| POST   | `/api/transactions/bulk`   | Classificação manual em lote: `{"ids": [...], "category_id": 1, "cost_center_id": 2}` |
| GET/POST | `/api/rules`             | Lista (com nº de transações classificadas) / cria regra |
| PATCH/DELETE | `/api/rules/{id}`    | Edita / remove regra |
| POST   | `/api/rules/preview`       | Testa uma regra sem salvar |
| POST   | `/api/rules/apply`         | Reaplica: `{"scope": "unclassified"}` ou `"all_automatic"` |
| GET    | `/api/installments`        | Parcelamentos com parcelas pagas, restantes e saldo devedor |
| POST   | `/api/installments`        | Cadastra financiamento/empréstimo manualmente |
| GET    | `/api/imports`             | Histórico de importações |
| POST   | `/api/imports/ofx`         | Upload multipart de um ou mais OFX (campo `file`) |

Valores são sempre em centavos (inteiros); negativo = saída.

## Testes

```sh
cd backend && cargo test
```
