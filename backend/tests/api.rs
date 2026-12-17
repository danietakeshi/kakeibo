use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const OFX: &str = "OFXHEADER:100\nDATA:OFXSGML\nCHARSET:1252\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>BRL\
<BANKACCTFROM><BANKID>237<BRANCHID>0001<ACCTID>12345-6<ACCTTYPE>CHECKING</BANKACCTFROM><BANKTRANLIST>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261205<TRNAMT>-850.00<FITID>A1<MEMO>EMPRESTIMO PARCELA 07/24</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261206<TRNAMT>-32.50<FITID>A2<MEMO>PAG BOLETO 15/12</STMTTRN>\
</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";

async fn call(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn json_req(method: &str, uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn upload(content: &str) -> Request<Body> {
    let b = "XBOUNDARYX";
    let body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"bradesco.ofx\"\r\nContent-Type: application/x-ofx\r\n\r\n{content}\r\n--{b}--\r\n"
    );
    Request::builder()
        .method("POST")
        .uri("/api/imports/ofx")
        .header("content-type", format!("multipart/form-data; boundary={b}"))
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn import_classify_and_installments_flow() {
    let app = kakeibo::app(kakeibo::db::open_in_memory().unwrap(), None);

    let (s, v) = call(&app, upload(OFX)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v[0]["inserted"], 2);
    assert_eq!(v[0]["statements"][0]["account_name"], "Bradesco Conta 45-6");

    let (_, v) = call(&app, upload(OFX)).await;
    assert_eq!(v[0]["inserted"], 0);
    assert_eq!(v[0]["skipped_duplicates"], 2);

    let (s, cat) = call(&app, json_req("POST", "/api/categories", json!({"name": "Cartões"}))).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = call(&app, json_req("POST", "/api/categories", json!({"name": "cartões"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, cc) = call(&app, json_req("POST", "/api/cost-centers", json!({"name": "Pessoal"}))).await;

    let (_, page) = call(
        &app,
        Request::get("/api/transactions?uncategorized=true")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(page["total"], 2);
    let loan = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["installment_number"] == 7)
        .unwrap()
        .clone();
    assert_eq!(loan["installment_total"], 24);

    let uri = format!("/api/transactions/{}", loan["id"]);
    let (s, _) = call(
        &app,
        json_req(
            "PATCH",
            &uri,
            json!({"category_id": cat["id"], "cost_center_id": cc["id"]}),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (_, page) = call(
        &app,
        Request::get("/api/transactions?uncategorized=true")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(page["total"], 1);

    let (_, plans) = call(&app, Request::get("/api/installments").body(Body::empty()).unwrap()).await;
    let p = &plans[0];
    assert_eq!(p["kind"], "loan");
    assert_eq!(p["start_month"], "2026-06");
    assert_eq!(p["end_month"], "2028-05");
    assert_eq!(p["remaining_installments"], 17);
    assert_eq!(p["remaining_amount_cents"], 17 * 85000);

    // limpar a categoria com null
    let (s, _) = call(&app, json_req("PATCH", &uri, json!({"category_id": null}))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, page) = call(
        &app,
        Request::get("/api/transactions?uncategorized=true")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(page["total"], 2);
}

#[tokio::test]
async fn rejects_invalid_ofx() {
    let app = kakeibo::app(kakeibo::db::open_in_memory().unwrap(), None);
    let (s, v) = call(&app, upload("isto não é ofx")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(v["error"].as_str().unwrap().contains("OFX"));
}

async fn get(app: &axum::Router, uri: &str) -> Value {
    call(app, Request::get(uri).body(Body::empty()).unwrap()).await.1
}

fn category_id(cats: &Value, name: &str) -> i64 {
    cats.as_array().unwrap().iter().find(|c| c["name"] == name).unwrap()["id"]
        .as_i64()
        .unwrap()
}

const ITAU: &str = "OFXHEADER:100\nDATA:OFXSGML\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>BRL\
<BANKACCTFROM><BANKID>0341<BRANCHID>1<ACCTID>99887<ACCTTYPE>CHECKING</BANKACCTFROM><BANKTRANLIST>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261201<TRNAMT>-45.90<FITID>1<MEMO>IFOOD *RESTAURANTE</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261202<TRNAMT>-60.00<FITID>2<MEMO>IFOOD *MERCADO</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261203<TRNAMT>-23.10<FITID>3<MEMO>UBER *TRIP</STMTTRN>\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261205<TRNAMT>9000.00<FITID>4<MEMO>SALARIO EMPRESA X</STMTTRN>\
</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";

#[tokio::test]
async fn rules_classify_without_overwriting_manual() {
    let app = kakeibo::app(kakeibo::db::open_in_memory().unwrap(), None);
    let cats = get(&app, "/api/categories").await;
    let delivery = category_id(&cats, "Restaurantes e delivery");
    let transporte = category_id(&cats, "Apps e táxi");
    let salario = category_id(&cats, "Salário");
    let (_, pessoal) = call(&app, json_req("POST", "/api/cost-centers", json!({"name": "Pessoal"}))).await;
    let pessoal = pessoal["id"].as_i64().unwrap();

    // Regra criada antes do import: aplicada no import.
    let (s, v) = call(
        &app,
        json_req(
            "POST",
            "/api/rules",
            json!({"pattern": "ifood", "category_id": delivery}),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (_, v) = call(&app, upload(ITAU)).await;
    assert_eq!(v[0]["auto_classified"], 2);

    // Classificação manual da corrida de Uber em outra categoria.
    let page = get(&app, "/api/transactions?q=UBER").await;
    let uber = page["items"][0]["id"].as_i64().unwrap();
    let (s, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/transactions/{uber}"),
            json!({"category_id": salario}),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    // Preview: a regra de Uber pega 1, e ela é manual.
    let (_, pv) = call(
        &app,
        json_req(
            "POST",
            "/api/rules/preview",
            json!({"match_type": "regex", "pattern": "^UBER", "category_id": transporte}),
        ),
    )
    .await;
    assert_eq!(pv["matched"], 1);
    assert_eq!(pv["manual_kept"], 1);

    // Criar a regra não sobrescreve o manual.
    call(
        &app,
        json_req(
            "POST",
            "/api/rules",
            json!({"match_type": "regex", "pattern": "^UBER", "category_id": transporte}),
        ),
    )
    .await;
    let page = get(&app, "/api/transactions?q=UBER").await;
    assert_eq!(page["items"][0]["category_id"], salario);
    assert_eq!(page["items"][0]["classified_by"], "manual");

    // Regra só de centro de custo (débitos) complementa as de categoria.
    let (_, r) = call(&app, json_req("POST", "/api/rules", json!({"pattern": "*", "match_type": "regex", "direction": "debit", "cost_center_id": pessoal, "priority": 500}))).await;
    assert_eq!(r["error"].as_str().map(|e| e.contains("regular")), Some(true), "{r}");
    let (_, r) = call(&app, json_req("POST", "/api/rules", json!({"pattern": ".", "match_type": "regex", "direction": "debit", "cost_center_id": pessoal, "priority": 500}))).await;
    let cc_rule = r["id"].as_i64().unwrap();
    let page = get(&app, "/api/transactions?q=IFOOD").await;
    for t in page["items"].as_array().unwrap() {
        assert_eq!(t["category_id"], delivery);
        assert_eq!(t["cost_center_id"], pessoal);
        assert_eq!(t["classified_by"], "rule");
    }
    // Salário (crédito) continua sem classificação.
    assert_eq!(get(&app, "/api/transactions?classified_by=none").await["total"], 1);

    // Editar a regra do iFood para "MERCADO" reclassifica as automáticas.
    let rules = get(&app, "/api/rules").await;
    let ifood = rules
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["pattern"] == "ifood")
        .unwrap();
    assert_eq!(ifood["applied_count"], 2);
    let id = ifood["id"].as_i64().unwrap();
    let (s, _) = call(
        &app,
        json_req(
            "PATCH",
            &format!("/api/rules/{id}"),
            json!({"pattern": "ifood *restaurante", "category_id": delivery}),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let page = get(&app, "/api/transactions?q=MERCADO").await;
    assert_eq!(page["items"][0]["category_id"], Value::Null);
    assert_eq!(page["items"][0]["cost_center_id"], pessoal);

    // Apagar a regra de centro de custo limpa o que só ela classificava.
    call(
        &app,
        Request::delete(format!("/api/rules/{cc_rule}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let page = get(&app, "/api/transactions?q=MERCADO").await;
    assert_eq!(page["items"][0]["classified_by"], Value::Null);

    // Lote manual.
    let none = get(&app, "/api/transactions?classified_by=none").await;
    let ids: Vec<i64> = none["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    let (s, v) = call(
        &app,
        json_req(
            "POST",
            "/api/transactions/bulk",
            json!({"ids": ids, "cost_center_id": pessoal}),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["updated"], 2);
    assert_eq!(get(&app, "/api/transactions?classified_by=manual").await["total"], 3);
}

#[tokio::test]
async fn summary_excludes_card_payments_and_nets_refunds() {
    let app = kakeibo::app(kakeibo::db::open_in_memory().unwrap(), None);
    let checking = "OFXHEADER:100\nDATA:OFXSGML\n\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>BRL\
<BANKACCTFROM><BANKID>0341<BRANCHID>1<ACCTID>1<ACCTTYPE>CHECKING</BANKACCTFROM><BANKTRANLIST>\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261205<TRNAMT>10000.00<FITID>1<MEMO>SALARIO</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261210<TRNAMT>-900.00<FITID>2<MEMO>PAG FATURA ITAU CARTAO</STMTTRN>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261211<TRNAMT>-100.00<FITID>3<MEMO>PADARIA</STMTTRN>\
</BANKTRANLIST></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";
    let card = "OFXHEADER:100\nDATA:OFXSGML\n\n<OFX><CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>BRL\
<CCACCTFROM><ACCTID>4111</CCACCTFROM><BANKTRANLIST>\
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261202<TRNAMT>-500.00<FITID>a<MEMO>LOJA</STMTTRN>\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261203<TRNAMT>50.00<FITID>b<MEMO>ESTORNO LOJA</STMTTRN>\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261210<TRNAMT>900.00<FITID>c<MEMO>PAGAMENTO RECEBIDO</STMTTRN>\
</BANKTRANLIST></CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>";
    let (_, v) = call(&app, upload(checking)).await;
    assert_eq!(v[0]["auto_classified"], 1, "PAG FATURA cai na regra padrão");
    let (_, v) = call(&app, upload(card)).await;
    assert_eq!(v[0]["auto_classified"], 1, "PAGAMENTO RECEBIDO no cartão");

    let s = get(&app, "/api/summary?month=2026-12").await;
    assert_eq!(s["income_cents"], 1_000_000);
    assert_eq!(s["expense_cents"], 55_000, "padaria 100 + loja 500 - estorno 50");
    assert_eq!(s["transfer_cents"], 180_000);
    assert_eq!(s["balance_cents"], 945_000);

    let m = get(&app, "/api/summary/months?until=2026-12&count=2").await;
    assert_eq!(m[0]["month"], "2026-11");
    assert_eq!(m[1]["expense_cents"], 55_000);
}
