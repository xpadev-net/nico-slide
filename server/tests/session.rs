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
fn participant_id(session: &SessionInfo) -> &str {
    session.participant_url.rsplit('/').next().unwrap()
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
        .post(format!(
            "{base}/api/sessions/{}/comments",
            participant_id(&a)
        ))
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
        http.post(format!(
            "{base}/api/sessions/{}/comments",
            participant_id(&b)
        ))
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
        http.post(format!(
            "{base}/api/sessions/{}/comments",
            participant_id(&a)
        ))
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
        let url = format!("{base}/api/sessions/{}/comments", participant_id(&s));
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
    let url = format!("{base}/api/sessions/{}/comments", participant_id(&s));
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
        .get(format!("{base}/api/sessions/{}/status", participant_id(&s)))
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

#[tokio::test]
async fn custom_id_is_separate_from_participant_urls_and_keeps_token_authentication() {
    let (base, job) = fixture().await;
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{base}/api/sessions"))
        .json(&serde_json::json!({"id":"Conference-2026_01"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let session: SessionInfo = response.json().await.unwrap();
    assert_eq!(session.id, "Conference-2026_01");
    assert_ne!(participant_id(&session), session.id);
    assert_eq!(participant_id(&session).len(), 32);
    assert!(!session.participant_url.contains(&session.token));
    let wrong = tokio_tungstenite::connect_async(ws_request(&base, &session, "wrong")).await;
    assert!(
        matches!(wrong, Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 401)
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_request(&base, &session, &session.token))
        .await
        .unwrap();
    ws.next().await.unwrap().unwrap();
    assert_eq!(
        client
            .post(format!(
                "{base}/api/sessions/{}/comments",
                participant_id(&session)
            ))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        409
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
    assert_eq!(
        client
            .post(format!(
                "{base}/api/sessions/{}/comments",
                participant_id(&session)
            ))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        202
    );
    loop {
        if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
            if t.contains("\"type\":\"comment\"") {
                break;
            }
        }
    }
    job.abort();
}

async fn next_event(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> serde_json::Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

#[tokio::test]
async fn shared_ids_broadcast_comments_and_controls_and_survive_one_disconnect() {
    let (base, job) = fixture().await;
    let client = reqwest::Client::new();
    let request = |token: Option<&str>| {
        let request = client
            .post(format!("{base}/api/sessions"))
            .json(&serde_json::json!({"id":"same-id"}));
        if let Some(token) = token {
            request.bearer_auth(token)
        } else {
            request
        }
        .send()
    };
    let a = request(None).await.unwrap();
    assert_eq!(a.status(), 201);
    let a: SessionInfo = a.json().await.unwrap();
    assert_eq!(request(None).await.unwrap().status(), 401);
    let b = request(Some(&a.token)).await.unwrap();
    assert_eq!(b.status(), 201);
    let b: SessionInfo = b.json().await.unwrap();
    assert_eq!(a.id, b.id);
    assert_ne!(a.token, b.token);
    assert_eq!(a.participant_url, b.participant_url);
    let (mut wa, _) = tokio_tungstenite::connect_async(ws_request(&base, &a, &a.token))
        .await
        .unwrap();
    let (mut wb, _) = tokio_tungstenite::connect_async(ws_request(&base, &b, &b.token))
        .await
        .unwrap();
    assert_eq!(next_event(&mut wa).await["accepting"], false);
    assert_eq!(next_event(&mut wb).await["accepting"], false);
    wa.send(Message::Text(
        r#"{"type":"set_accepting","accepting":true}"#.into(),
    ))
    .await
    .unwrap();
    assert_eq!(next_event(&mut wa).await["accepting"], true);
    assert_eq!(next_event(&mut wb).await["accepting"], true);
    let response = client
        .post(format!(
            "{base}/api/sessions/{}/comments",
            participant_id(&a)
        ))
        .json(&comment())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
    let ea = next_event(&mut wa).await;
    let eb = next_event(&mut wb).await;
    assert_eq!(ea["type"], "comment");
    assert_eq!(ea, eb);
    // A new presenter joins the current accepting state without stopping the others.
    let c: SessionInfo = request(Some(&b.token)).await.unwrap().json().await.unwrap();
    let (mut wc, _) = tokio_tungstenite::connect_async(ws_request(&base, &c, &c.token))
        .await
        .unwrap();
    assert_eq!(next_event(&mut wc).await["accepting"], true);
    wa.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let status: serde_json::Value = client
        .get(format!("{base}/api/sessions/{}/status", participant_id(&a)))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["accepting"], true);
    assert_eq!(
        client
            .post(format!(
                "{base}/api/sessions/{}/comments",
                participant_id(&a)
            ))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        202
    );
    assert_eq!(next_event(&mut wb).await, next_event(&mut wc).await);
    wb.send(Message::Text(
        r#"{"type":"set_accepting","accepting":false}"#.into(),
    ))
    .await
    .unwrap();
    assert_eq!(next_event(&mut wb).await["accepting"], false);
    assert_eq!(next_event(&mut wc).await["accepting"], false);
    assert_eq!(
        client
            .post(format!(
                "{base}/api/sessions/{}/comments",
                participant_id(&a)
            ))
            .json(&comment())
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    // The first presenter's private token remains usable for reconnection.
    let (mut wa, _) = tokio_tungstenite::connect_async(ws_request(&base, &a, &a.token))
        .await
        .unwrap();
    assert_eq!(next_event(&mut wa).await["accepting"], false);
    job.abort();
}

#[tokio::test]
async fn public_ids_cannot_grant_management_access() {
    let (base, job) = fixture().await;
    let client = reqwest::Client::new();
    let automatic = session(&client, &base).await;
    let other = session(&client, &base).await;
    let custom: SessionInfo = client
        .post(format!("{base}/api/sessions"))
        .json(&serde_json::json!({"id":"public-event"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for target in [&automatic, &custom] {
        for token in [None, Some("wrong"), Some(other.token.as_str())] {
            let request = client
                .post(format!("{base}/api/sessions"))
                .json(&serde_json::json!({"id":target.id}));
            let response = if let Some(token) = token {
                request.bearer_auth(token)
            } else {
                request
            }
            .send()
            .await
            .unwrap();
            assert_eq!(response.status(), 401);
            let body = response.text().await.unwrap();
            assert!(!body.contains(&target.token));
        }
        let joined: SessionInfo = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&target.token)
            .json(&serde_json::json!({"id":target.id}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_ne!(joined.token, target.token);
        assert_eq!(joined.id, target.id);
        let public = client
            .get(format!(
                "{base}/api/sessions/{}/status",
                participant_id(&target)
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(!public.contains(&target.token));
        assert!(!public.contains(&joined.token));
        assert!(!joined.participant_url.contains(&joined.token));
    }
    let response = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&automatic.token)
        .json(&serde_json::json!({"id":"missing"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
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

#[tokio::test]
async fn session_creation_validates_ids_and_preserves_automatic_creation() {
    let (base, job) = fixture().await;
    let client = reqwest::Client::new();
    let endpoint = format!("{base}/api/sessions");
    for id in [
        "日本語".to_string(),
        "../other".into(),
        "has space".into(),
        "a?b".into(),
        "a#b".into(),
        "a".repeat(65),
    ] {
        assert_eq!(
            client
                .post(&endpoint)
                .json(&serde_json::json!({"id":id}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    for body in [r#"{"id":1}"#, r#"{"unknown":"x"}"#, "not json"] {
        assert_eq!(
            client
                .post(&endpoint)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert_eq!(
        client
            .post(&endpoint)
            .body("x".repeat(5000))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    for body in [
        serde_json::json!({}),
        serde_json::json!({"id":""}),
        serde_json::json!({"id":null}),
    ] {
        let response = client.post(&endpoint).json(&body).send().await.unwrap();
        assert_eq!(response.status(), 201);
        let s: SessionInfo = response.json().await.unwrap();
        assert_eq!(s.id.len(), 32);
    }
    let response = client
        .post(&endpoint)
        .json(&serde_json::json!({"id":"a".repeat(64)}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    job.abort();
}
