use futures_util::{SinkExt, StreamExt};
use nico_server::{router, Registry, SessionInfo};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

async fn fixture() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(Registry::new(url.clone()));
    let job = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, job)
}
async fn session(client: &reqwest::Client, url: &str) -> SessionInfo {
    let response = client
        .post(format!("{url}/api/sessions"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}
fn ws_request(
    base: &str,
    s: &SessionInfo,
    token: &str,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut r = format!(
        "{}/api/sessions/{}/presenter",
        base.replace("http:", "ws:"),
        s.id
    )
    .into_client_request()
    .unwrap();
    r.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    r
}
fn comment() -> serde_json::Value {
    serde_json::json!({"text":"日本語と🎉 <script>alert(1)</script>","color":"white","size":"medium","position":"flow"})
}

#[tokio::test]
async fn sessions_are_isolated_and_control_requires_owner_token() {
    let (base, job) = fixture().await;
    let http = reqwest::Client::new();
    let a = session(&http, &base).await;
    let b = session(&http, &base).await;
    assert_ne!(a.token, b.token);
    assert!(!a.participant_url.contains(&a.token));
    assert_eq!(
        http.get(&a.participant_url).send().await.unwrap().status(),
        200
    );
    let wrong = tokio_tungstenite::connect_async(ws_request(&base, &a, &b.token)).await;
    assert!(
        matches!(wrong, Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 401)
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_request(&base, &a, &a.token))
        .await
        .unwrap();
    let initial = ws.next().await.unwrap().unwrap();
    assert!(initial.to_text().unwrap().contains("\"accepting\":false"));
    let duplicate = tokio_tungstenite::connect_async(ws_request(&base, &a, &a.token)).await;
    assert!(
        matches!(duplicate, Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 409)
    );
    ws.send(Message::Text(
        r#"{"type":"set_accepting","accepting":true}"#.into(),
    ))
    .await
    .unwrap();
    loop {
        if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
            if t.contains("\"accepting\":true") {
                break;
            }
        }
    }
    let now = Instant::now();
    let response = http
        .post(format!("{base}/api/sessions/{}/comments", a.id))
        .json(&comment())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
    let accepted: serde_json::Value = response.json().await.unwrap();
    loop {
        if let Message::Text(t) = tokio::time::timeout(Duration::from_secs(1), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
        {
            let event: serde_json::Value = serde_json::from_str(&t).unwrap();
            if event["type"] == "comment" {
                assert_eq!(event["comment"]["id"], accepted["id"]);
                assert_eq!(event["comment"]["text"], comment()["text"]);
                break;
            }
        }
    }
    assert!(now.elapsed() < Duration::from_secs(1));
    assert_eq!(
        http.post(format!("{base}/api/sessions/{}/comments", b.id))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    ws.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        http.post(format!("{base}/api/sessions/{}/comments", a.id))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let (mut reconnect, _) = tokio_tungstenite::connect_async(ws_request(&base, &a, &a.token))
        .await
        .unwrap();
    assert!(reconnect
        .next()
        .await
        .unwrap()
        .unwrap()
        .to_text()
        .unwrap()
        .contains("\"accepting\":false"));
    job.abort();
}

#[tokio::test]
async fn hundred_simultaneous_posts_remain_bounded() {
    let (base, job) = fixture().await;
    let http = reqwest::Client::new();
    let s = session(&http, &base).await;
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_request(&base, &s, &s.token))
        .await
        .unwrap();
    ws.next().await.unwrap().unwrap();
    ws.send(Message::Text(
        r#"{"type":"set_accepting","accepting":true}"#.into(),
    ))
    .await
    .unwrap();
    loop {
        if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
            if t.contains("\"accepting\":true") {
                break;
            }
        }
    }
    let mut posts = tokio::task::JoinSet::new();
    for _ in 0..100 {
        let client = http.clone();
        let url = format!("{base}/api/sessions/{}/comments", s.id);
        posts.spawn(async move {
            client
                .post(url)
                .json(&comment())
                .send()
                .await
                .unwrap()
                .status()
        });
    }
    let mut accepted = 0;
    let mut limited = 0;
    while let Some(r) = posts.join_next().await {
        match r.unwrap().as_u16() {
            202 => accepted += 1,
            429 => limited += 1,
            v => panic!("unexpected {v}"),
        }
    }
    assert!(accepted > 0);
    assert!(limited > 0);
    assert_eq!(accepted + limited, 100);
    job.abort();
}

#[tokio::test]
async fn malformed_input_is_client_error_and_tokens_are_not_public() {
    let (base, job) = fixture().await;
    let client = reqwest::Client::new();
    let s = session(&client, &base).await;
    let url = format!("{base}/api/sessions/{}/comments", s.id);
    assert_eq!(
        client
            .post(&url)
            .json(&serde_json::json!({"text":42}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        client
            .post(&url)
            .header("Content-Type", "application/json")
            .body("x".repeat(5000))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    let status = client
        .get(format!("{base}/api/sessions/{}/status", s.id))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!status.contains(&s.token));
    assert_eq!(
        client
            .get(format!("{base}/api/sessions/missing/status"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    job.abort();
}
