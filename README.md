# Kakeibo

App local de finanças pessoais. O nome vem do *kakeibo* (家計簿), o caderno japonês de controle de gastos da casa.

Backend em Rust (Axum + SQLite) que roda na sua máquina; frontend em TypeScript (em breve). Seus dados ficam num único arquivo SQLite local.

## O que tem na versão 0.1.0

- **Painel** do mês: receitas, despesas, saldo, o que falta classificar, despesas por categoria, subcategoria ou centro de custo, e os últimos 12 meses.
- **Transações** com filtros, classificação por categoria e centro de custo direto na tabela e em lote.
- **Regras** automáticas de classificação, com teste antes de salvar.
- **Parcelamentos**: compras parceladas, empréstimos e financiamentos com saldo devedor e mês final.
- **Importação** de extratos OFX (Itaú, Bradesco, BTG…) e da **fatura do cartão em PDF**.

Próximos passos: investimentos (fase 2), login para acesso pela rede, layouts específicos de fatura conforme os PDFs reais.

## Instalar e usar (Windows)

1. Baixe o `kakeibo.exe` da [última release](https://github.com/danietakeshi/kakeibo/releases/latest) ou, a cada push, em **Actions → build → Artifacts → kakeibo-windows**.
2. Coloque o arquivo onde quiser (ex.: `C:\Programas\Kakeibo\`) e dê dois cliques. O navegador abre em `http://127.0.0.1:7878`.
3. Para encerrar, feche a janela preta do Kakeibo.

Seus dados ficam em `%APPDATA%\Kakeibo\kakeibo.db`. **Faça backup desse arquivo.** Na primeira vez o Windows pode mostrar o aviso do SmartScreen ("Executar assim mesmo"), porque o executável não é assinado.

Configurações opcionais (variáveis de ambiente):

| Variável             | Padrão                          | Uso |
|----------------------|---------------------------------|-----|
| `KAKEIBO_BIND`       | `127.0.0.1:7878`                | `0.0.0.0:7878` para acessar de outros aparelhos da rede |
| `KAKEIBO_DB`         | `%APPDATA%\Kakeibo\kakeibo.db`  | Outro caminho para o banco |
| `KAKEIBO_NO_BROWSER` | —                               | Qualquer valor: não abre o navegador ao iniciar (ou use `--no-browser`) |
| `KAKEIBO_STATIC`     | —                               | Servir a interface de uma pasta (desenvolvimento) |

Exemplo para liberar na rede de casa (PowerShell): `$env:KAKEIBO_BIND="0.0.0.0:7878"; .\kakeibo.exe`. O Windows vai pedir para liberar a porta no firewall.

> Atenção: ainda não há login. Só exponha na rede de casa, nunca na internet.

## Compilar a partir do código

Requer [Rust](https://rustup.rs) e [Node.js](https://nodejs.org) 20+.

```sh
cd frontend
npm install
npm run build          # a interface precisa ser compilada antes do backend

cd ../backend
cargo build --release  # gera target/release/kakeibo(.exe) com a interface embutida
```

Para desenvolver a interface com recarga automática: rode o backend (`cargo run`) e, em `frontend/`, `npm run dev` (abre em `http://localhost:5173`).

Para gerar uma release com o executável: crie a tag `vX.Y.Z` no GitHub (Releases → Draft a new release). O workflow `build` compila e anexa o `kakeibo.exe`.

## Importar um extrato OFX

```sh
curl -F file=@extrato-itau.ofx http://127.0.0.1:7878/api/imports/ofx
```

- A conta é criada automaticamente a partir do banco/agência/conta do arquivo (Itaú 341, Bradesco 237, BTG 208…).
- Reimportar o mesmo arquivo, ou um período sobreposto, não duplica lançamentos. Duas compras idênticas no mesmo dia continuam sendo duas.
- Arquivos em Windows-1252 (padrão dos bancos) e UTF-8 são aceitos; OFX 1.x (SGML) e 2.x (XML).
- Parcelas são detectadas na descrição (`PARC 03/10`, `PARCELA 12 DE 48` e, em cartão, `LOJA 03/10` no fim) e agrupadas num plano de parcelamento.

## Fatura do cartão em PDF

Em **Importar**, escolha o PDF da fatura e o cartão (ou crie um novo).

- O leitor reconhece linhas no formato `DD/MM DESCRIÇÃO VALOR`, inclusive faturas com duas colunas, e lê o vencimento e o total.
- Itens que já vieram pelo OFX do cartão (mesmo valor, data até 3 dias de diferença) não são duplicados.
- O pagamento da fatura na conta corrente (mesmo valor, perto do vencimento) é marcado como **Pagamento de fatura**, para não contar a despesa duas vezes.
- Se a soma lida não bater com o total impresso, a tela avisa a diferença.

Situação por banco:

| Banco | Situação |
|-------|----------|
| Itaú (PDF original, com senha) | Testado com fatura real; ignora as parcelas de faturas futuras |
| BTG Pactual (PDF original, com senha) | Leitor dedicado, testado com fatura real, inclui compras em dólar |
| Bradesco (PDF do app Bradesco Cartões) | Leitor dedicado, testado com fatura real |

- Use o **PDF original** baixado do app ou do site do banco. PDFs gerados por "Imprimir como PDF" ou escaneados não têm texto e não podem ser lidos.
- Se o banco protege o PDF com senha, informe a senha no campo **Senha do PDF**. Ela é usada só para abrir o arquivo e não é guardada.
- Para ver o que o leitor entende de um PDF: `cd backend && cargo run --example pdftext -- fatura.pdf [senha]`.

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
| POST   | `/api/imports/card-pdf`    | Fatura em PDF: `file` + `account_id` ou `card_name`, `due_date` opcional |
| GET    | `/api/card-statements`     | Faturas importadas e pagamento conciliado |
| GET    | `/api/summary?month=AAAA-MM` | Receitas, despesas e quebras por categoria/centro de custo |
| GET    | `/api/summary/months?until=AAAA-MM&count=12` | Série mensal de receitas e despesas |

Valores são sempre em centavos (inteiros); negativo = saída.

## Testes

```sh
cd backend && cargo test
cd frontend && npm run typecheck
```
