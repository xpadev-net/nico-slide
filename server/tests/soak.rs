//! Opt-in wall-clock test. NICO_SOAK_SECONDS defaults to a full hour.
use futures_util::{SinkExt, StreamExt};
use nico_server::{router, Registry, SessionInfo};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

#[tokio::test]
#[ignore = "wall-clock soak; run explicitly with --ignored --nocapture"]
async fn sustained_delivery() {
    let seconds = std::env::var("NICO_SOAK_SECONDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(3600);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = router(Registry::new(base.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let session: SessionInfo = http
        .post(format!("{base}/api/sessions"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut req = format!(
        "{}/api/sessions/{}/presenter",
        base.replace("http:", "ws:"),
        session.id
    )
    .into_client_request()
    .unwrap();
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", session.token).parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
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
    let received = Arc::new(AtomicU64::new(0));
    let count = received.clone();
    let reader = tokio::spawn(async move {
        while let Some(Ok(message)) = ws.next().await {
            match message {
                Message::Ping(v) => ws.send(Message::Pong(v)).await.unwrap(),
                Message::Text(t) => {
                    if t.contains("\"type\":\"comment\"") {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                _ => {}
            }
        }
    });
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let total = seconds * 10;
    for n in 0..total {
        tick.tick().await;
        let response=http.post(format!("{base}/api/sessions/{}/comments",session.participant_url.rsplit('/').next().unwrap())).json(&serde_json::json!({"text":format!("{n} テスト🎉"),"color":"white","size":"medium","position":"flow"})).send().await.unwrap();
        assert_eq!(response.status(), 202);
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while received.load(Ordering::Relaxed) < total {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    println!(
        "{seconds}s, sent {total}, received {}",
        received.load(Ordering::Relaxed)
    );
    reader.abort();
    server.abort();
}
