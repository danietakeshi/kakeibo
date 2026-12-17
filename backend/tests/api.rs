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

    let (s, cat) = call(
        &app,
        json_req("POST", "/api/categories", json!({"name": "Dívidas"})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = call(
        &app,
        json_req("POST", "/api/categories", json!({"name": "dívidas"})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, cc) = call(
        &app,
        json_req("POST", "/api/cost-centers", json!({"name": "Pessoal"})),
    )
    .await;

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

    let (_, plans) = call(
        &app,
        Request::get("/api/installments")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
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
