use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch};

const QUEUE_CAPACITY: usize = 128;
pub const COLORS: [&str; 8] = [
    "white", "red", "pink", "orange", "yellow", "green", "cyan", "purple",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CommentInput {
    pub text: String,
    pub color: String,
    pub size: String,
    pub position: String,
}
impl CommentInput {
    pub fn validate(&mut self) -> Result<(), &'static str> {
        self.text = self.text.trim().to_string();
        if self.text.is_empty()
            || self.text.chars().count() > 100
            || self.text.chars().any(char::is_control)
        {
            return Err("本文は改行なしの1〜100文字で入力してください。");
        }
        if !COLORS.contains(&self.color.as_str())
            || !["small", "medium", "big"].contains(&self.size.as_str())
            || !["flow", "top", "bottom"].contains(&self.position.as_str())
        {
            return Err("コメントの装飾が正しくありません。");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    #[serde(flatten)]
    pub input: CommentInput,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub connected: bool,
    pub accepting: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    Status { connected: bool, accepting: bool },
    Comment { comment: Comment },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Control {
    SetAccepting { accepting: bool },
}

struct Session {
    id: String,
    tx: mpsc::Sender<Comment>,
}
struct Inner {
    sessions: HashMap<String, Session>,
    tokens: HashMap<String, Instant>,
    accepting: bool,
    burst_start: Instant,
    burst_count: u32,
    touched: Instant,
}
pub struct Hub {
    participant_id: String,
    accepting_tx: watch::Sender<bool>,
    inner: Mutex<Inner>,
}
impl Hub {
    pub fn new(token: String) -> Arc<Self> {
        Arc::new(Self {
            participant_id: uuid::Uuid::new_v4().simple().to_string(),
            accepting_tx: watch::channel(false).0,
            inner: Mutex::new(Inner {
                sessions: HashMap::new(),
                tokens: HashMap::from([(token, Instant::now())]),
                accepting: false,
                burst_start: Instant::now(),
                burst_count: 0,
                touched: Instant::now(),
            }),
        })
    }
    fn status(&self) -> Status {
        let i = self.inner.lock().unwrap();
        Status {
            connected: !i.sessions.is_empty(),
            accepting: !i.sessions.is_empty() && i.accepting,
        }
    }
}

pub struct Registry {
    public_url: String,
    rooms: Mutex<HashMap<String, Arc<Hub>>>,
    creation: Mutex<(Instant, u32)>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub token: String,
    pub participant_url: String,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRequest {
    pub id: Option<String>,
}
pub fn validate_session_id(id: &str) -> Result<(), &'static str> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err(
            "セッションIDは半角英数字・ハイフン・アンダースコアの1〜64文字で指定してください。",
        );
    }
    Ok(())
}
impl Registry {
    pub fn new(public_url: String) -> Arc<Self> {
        Arc::new(Self {
            public_url: public_url.trim_end_matches('/').into(),
            rooms: Mutex::new(HashMap::new()),
            creation: Mutex::new((Instant::now(), 0)),
        })
    }
    fn room(&self, id: &str) -> Option<Arc<Hub>> {
        self.rooms
            .lock()
            .unwrap()
            .get(id)
            .filter(|h| {
                let i = h.inner.lock().unwrap();
                !i.sessions.is_empty() || i.touched.elapsed() < Duration::from_secs(1800)
            })
            .cloned()
    }
    fn participant_room(&self, id: &str) -> Option<Arc<Hub>> {
        self.rooms
            .lock()
            .unwrap()
            .values()
            .find(|h| {
                if h.participant_id != id {
                    return false;
                }
                let i = h.inner.lock().unwrap();
                !i.sessions.is_empty() || i.touched.elapsed() < Duration::from_secs(1800)
            })
            .cloned()
    }
}
async fn create_session(
    State(r): State<Arc<Registry>>,
    headers: HeaderMap,
    body: Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let body = match body {
        Ok(body) => body,
        Err(_) => return error(StatusCode::PAYLOAD_TOO_LARGE, "リクエストが大きすぎます。"),
    };
    let request: SessionRequest = if body.is_empty() {
        SessionRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(_) => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "セッション作成データが正しくありません。",
                )
            }
        }
    };
    let requested_id = request.id.filter(|id| !id.is_empty());
    if let Some(id) = &requested_id {
        if let Err(message) = validate_session_id(id) {
            return error(StatusCode::BAD_REQUEST, message);
        }
    }
    let mut rate = r.creation.lock().unwrap();
    if rate.0.elapsed() >= Duration::from_secs(60) {
        *rate = (Instant::now(), 0);
    }
    if rate.1 >= 20 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "セッション作成が集中しています。1分待って再接続してください。",
        );
    }
    let mut rooms = r.rooms.lock().unwrap();
    rooms.retain(|_, h| {
        let i = h.inner.lock().unwrap();
        !i.sessions.is_empty() || i.touched.elapsed() < Duration::from_secs(1800)
    });
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    if let Some((id, hub)) = requested_id
        .as_ref()
        .and_then(|id| rooms.get(id).map(|h| (id, h)))
    {
        let mut inner = hub.inner.lock().unwrap();
        if !authorized(&inner, bearer(&headers)) {
            return error(
                StatusCode::UNAUTHORIZED,
                "既存セッションへの参加には管理キーが必要です。",
            );
        }
        let active: Vec<_> = inner.sessions.keys().cloned().collect();
        inner.tokens.retain(|token, issued| {
            active.contains(token) || issued.elapsed() < Duration::from_secs(1800)
        });
        if inner.tokens.len() >= 100 {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                "このセッションへの参加数が上限に達しました。",
            );
        }
        inner.tokens.insert(token.clone(), Instant::now());
        inner.touched = Instant::now();
        rate.1 += 1;
        return (
            StatusCode::CREATED,
            Json(SessionInfo {
                id: id.clone(),
                token,
                participant_url: format!("{}/s/{}", r.public_url, hub.participant_id),
            }),
        )
            .into_response();
    }
    // A stale or mistyped invitation must never create a new session.
    if headers.contains_key("authorization") {
        return error(StatusCode::NOT_FOUND, "参加先のセッションが存在しません。");
    }
    if rooms.len() >= 100 {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "セッション数の上限に達しました。",
        );
    }
    let id = requested_id.unwrap_or_else(|| loop {
        let id = uuid::Uuid::new_v4().simple().to_string();
        if !rooms.contains_key(&id) {
            break id;
        }
    });
    let hub = Hub::new(token.clone());
    let participant_url = format!("{}/s/{}", r.public_url, hub.participant_id);
    rooms.insert(id.clone(), hub);
    rate.1 += 1;
    (
        StatusCode::CREATED,
        Json(SessionInfo {
            participant_url,
            id,
            token,
        }),
    )
        .into_response()
}
async fn session_status(State(r): State<Arc<Registry>>, Path(id): Path<String>) -> Response {
    match r.participant_room(&id) {
        Some(h) => Json(h.status()).into_response(),
        None => error(
            StatusCode::NOT_FOUND,
            "このセッションは終了しています。新しいQRコードを読み取ってください。",
        ),
    }
}
async fn session_submit(
    State(r): State<Arc<Registry>>,
    Path(id): Path<String>,
    input: Result<Json<CommentInput>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let input = match input {
        Ok(v) => v,
        Err(e) => {
            return error(
                if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                },
                "投稿データが正しくありません。",
            )
        }
    };
    match r.participant_room(&id) {
        Some(h) => submit(State(h), input).await,
        None => error(StatusCode::NOT_FOUND, "このセッションは終了しています。"),
    }
}
async fn session_presenter(
    State(r): State<Arc<Registry>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    match r.room(&id) {
        Some(h) => presenter(State(h), headers, ws).await,
        None => error(
            StatusCode::NOT_FOUND,
            "セッションの有効期限が切れています。再接続してください。",
        ),
    }
}
pub fn router(registry: Arc<Registry>) -> Router {
    Router::new().route("/", get(|| async { Html("<!doctype html><html lang=ja><meta charset=utf-8><title>コメントを送る</title><p>投影画面のQRコードから参加してください。</p></html>") }))
        .route("/s/{id}", get(|| async { Html(include_str!("../../participant/index.html")) }))
        .route("/app.js", get(|| async { ([("content-type", "text/javascript; charset=utf-8")], include_str!("../../participant/app.js")) }))
        .route("/style.css", get(|| async { ([("content-type", "text/css; charset=utf-8")], include_str!("../../participant/style.css")) }))
        .route("/health", get(|| async { "ok" }))
        .route("/api/sessions", post(create_session))
        .route("/api/sessions/{id}/status", get(session_status))
        .route("/api/sessions/{id}/comments", post(session_submit))
        .route("/api/sessions/{id}/presenter", get(session_presenter))
        .layer(DefaultBodyLimit::max(4096))
        .layer(axum::middleware::from_fn(log_http_errors))
        .layer(axum::middleware::map_response(|mut response: Response| async move {
            let h = response.headers_mut();
            h.insert("cache-control", "no-store".parse().unwrap());
            h.insert("x-content-type-options", "nosniff".parse().unwrap());
            h.insert("content-security-policy", "default-src 'self'; script-src 'self'; style-src 'self'; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
            response
        })).with_state(registry)
}
async fn log_http_errors(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|path| path.as_str().to_string())
        .unwrap_or_else(|| "unmatched".into());
    let response = next.run(request).await;
    if response.status().is_client_error() || response.status().is_server_error() {
        // Log only the route template: never tokens, request bodies or session IDs.
        eprintln!(
            "HTTP error method={method} route={route} status={}",
            response.status().as_u16()
        );
    }
    response
}
fn error(code: StatusCode, message: &str) -> Response {
    (code, Json(serde_json::json!({"error": message}))).into_response()
}
async fn submit(State(h): State<Arc<Hub>>, Json(mut input): Json<CommentInput>) -> Response {
    if let Err(e) = input.validate() {
        return error(StatusCode::BAD_REQUEST, e);
    }
    let mut i = h.inner.lock().unwrap();
    if !i.accepting || i.sessions.is_empty() {
        return error(
            StatusCode::CONFLICT,
            "現在、コメントの受付を停止しています。",
        );
    }
    if i.burst_start.elapsed() >= Duration::from_secs(1) {
        i.burst_start = Instant::now();
        i.burst_count = 0;
    }
    if i.burst_count >= 20 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "投稿が集中しています。少し待って再送してください。",
        );
    }
    let comment = Comment {
        id: uuid::Uuid::new_v4().to_string(),
        input,
    };
    let id = comment.id.clone();
    let mut delivered = false;
    let mut full = false;
    for session in i.sessions.values() {
        match session.tx.try_send(comment.clone()) {
            Ok(()) => delivered = true,
            Err(mpsc::error::TrySendError::Full(_)) => full = true,
            Err(_) => {}
        }
    }
    if delivered {
        i.burst_count += 1;
        (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({"id": id, "accepted": true})),
        )
            .into_response()
    } else if full {
        error(
            StatusCode::TOO_MANY_REQUESTS,
            "表示が混雑しています。少し待って再送してください。",
        )
    } else {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "表示アプリとの接続が切れています。",
        )
    }
}
async fn presenter(
    State(h): State<Arc<Hub>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let auth = bearer(&headers);
    let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
    let id = uuid::Uuid::new_v4().to_string();
    {
        let mut i = h.inner.lock().unwrap();
        if !authorized(&i, auth) {
            return error(StatusCode::UNAUTHORIZED, "認証に失敗しました。");
        }
        if i.sessions.contains_key(auth) {
            return error(
                StatusCode::CONFLICT,
                "この管理トークンの表示アプリは既に接続しています。",
            );
        }
        i.sessions
            .insert(auth.to_string(), Session { id: id.clone(), tx });
    }
    let failed_h = h.clone();
    let failed_id = id.clone();
    ws.max_message_size(4096)
        .max_frame_size(4096)
        .on_failed_upgrade(move |_| release(&failed_h, &failed_id))
        .on_upgrade(move |socket| run_session(socket, h, id, rx))
        .into_response()
}
fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("")
}
fn authorized(inner: &Inner, auth: &str) -> bool {
    inner.tokens.iter().any(|(token, issued)| {
        (inner.sessions.contains_key(token) || issued.elapsed() < Duration::from_secs(1800))
            && bool::from(auth.as_bytes().ct_eq(token.as_bytes()))
    })
}
fn release(h: &Hub, id: &str) {
    let mut i = h.inner.lock().unwrap();
    let token = i
        .sessions
        .iter()
        .find(|(_, s)| s.id == id)
        .map(|(token, _)| token.clone());
    if let Some(token) = token {
        i.sessions.remove(&token);
        i.tokens.insert(token, Instant::now());
        if i.sessions.is_empty() {
            i.accepting = false;
            h.accepting_tx.send_replace(false);
            i.touched = Instant::now();
        }
    }
}
async fn run_session(mut ws: WebSocket, h: Arc<Hub>, id: String, mut rx: mpsc::Receiver<Comment>) {
    let mut accepting = h.accepting_tx.subscribe();
    let initial = ServerEvent::Status {
        connected: true,
        accepting: *accepting.borrow_and_update(),
    };
    if ws
        .send(Message::Text(
            serde_json::to_string(&initial).unwrap().into(),
        ))
        .await
        .is_err()
    {
        release(&h, &id);
        return;
    }
    let mut heartbeat = tokio::time::interval(Duration::from_secs(5));
    let mut last_seen = Instant::now();
    loop {
        let outbound = tokio::select! {
            changed = accepting.changed() => {
                if changed.is_err() { break; }
                Message::Text(serde_json::to_string(&ServerEvent::Status { connected: true, accepting: *accepting.borrow_and_update() }).unwrap().into())
            },
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > Duration::from_secs(15) { break; }
                Message::Ping(vec![].into())
            },
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        last_seen = Instant::now();
                        if let Ok(Control::SetAccepting { accepting }) = serde_json::from_str(&text) {
                            let mut inner = h.inner.lock().unwrap();
                            inner.accepting = accepting;
                            h.accepting_tx.send_replace(accepting);
                            continue;
                        } else { continue; }
                    },
                    Some(Ok(Message::Ping(v))) => { last_seen = Instant::now(); Message::Pong(v) },
                    Some(Ok(Message::Pong(_))) => { last_seen = Instant::now(); continue; },
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => continue,
                }
            },
            comment = rx.recv() => {
                let Some(comment) = comment else { break; };
                Message::Text(serde_json::to_string(&ServerEvent::Comment { comment }).unwrap().into())
            }
        };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(3), ws.send(outbound)).await,
            Ok(Ok(()))
        ) {
            break;
        }
    }
    release(&h, &id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    #[test]
    fn expired_management_keys_cannot_authorize_joining() {
        let h = Hub::new("expired".into());
        let mut inner = h.inner.lock().unwrap();
        inner
            .tokens
            .insert("expired".into(), Instant::now() - Duration::from_secs(1801));
        assert!(!authorized(&inner, "expired"));
        let (tx, _rx) = mpsc::channel(1);
        inner.sessions.insert(
            "expired".into(),
            Session {
                id: "active".into(),
                tx,
            },
        );
        assert!(authorized(&inner, "expired"));
    }
    fn input() -> CommentInput {
        CommentInput {
            text: "こんにちは🎉".into(),
            color: "white".into(),
            size: "medium".into(),
            position: "flow".into(),
        }
    }
    #[test]
    fn unicode_and_validation() {
        let mut v = input();
        assert!(v.validate().is_ok());
        v.text = "🎉".repeat(100);
        assert!(v.validate().is_ok());
        v.text.push('あ');
        assert!(v.validate().is_err());
        v.text = "\n ".into();
        assert!(v.validate().is_err());
        v.text = "hello".into();
        v.color = "white ue".into();
        assert!(v.validate().is_err());
    }
    async fn post_to(h: Arc<Hub>) -> StatusCode {
        let r = Registry::new("http://localhost:3000".into());
        let path = format!("/api/sessions/{}/comments", h.participant_id);
        r.rooms.lock().unwrap().insert("test".into(), h);
        router(r)
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&input()).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }
    #[tokio::test]
    async fn old_participant_links_never_reach_recreated_sessions() {
        use http_body_util::BodyExt;
        async fn create(r: Arc<Registry>, id: &str) -> SessionInfo {
            let response = router(r)
                .oneshot(
                    Request::post("/api/sessions")
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::json!({"id": id}).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap()
        }
        for restart in [false, true] {
            for use_public_id in [false, true] {
                let mut r = Registry::new("http://localhost:3000".into());
                let old = create(r.clone(), "conference").await;
                let old_public = old.participant_url.rsplit('/').next().unwrap();
                if restart {
                    r = Registry::new("http://localhost:3000".into());
                } else {
                    r.rooms
                        .lock()
                        .unwrap()
                        .get(&old.id)
                        .unwrap()
                        .inner
                        .lock()
                        .unwrap()
                        .touched = Instant::now() - Duration::from_secs(1801);
                }
                // Try both alias reuse and claiming the participant ID as an alias.
                let new = create(r.clone(), if use_public_id { old_public } else { &old.id }).await;
                assert_ne!(old.participant_url, new.participant_url);
                let hub = r.room(&new.id).unwrap();
                let (tx, mut rx) = mpsc::channel(1);
                {
                    let mut inner = hub.inner.lock().unwrap();
                    inner.sessions.insert(
                        new.token.clone(),
                        Session {
                            id: "new-presenter".into(),
                            tx,
                        },
                    );
                    inner.accepting = true;
                }
                for endpoint in ["status", "comments"] {
                    let path = format!("/api/sessions/{old_public}/{endpoint}");
                    let request = if endpoint == "status" {
                        Request::get(path).body(Body::empty()).unwrap()
                    } else {
                        Request::post(path)
                            .header("content-type", "application/json")
                            .body(Body::from(serde_json::to_vec(&input()).unwrap()))
                            .unwrap()
                    };
                    assert_eq!(
                        router(r.clone()).oneshot(request).await.unwrap().status(),
                        StatusCode::NOT_FOUND
                    );
                }
                assert!(rx.try_recv().is_err());
                let response = router(r.clone())
                    .oneshot(
                        Request::post(format!("/api/sessions/{}/comments", hub.participant_id))
                            .header("content-type", "application/json")
                            .body(Body::from(serde_json::to_vec(&input()).unwrap()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::ACCEPTED);
                assert_eq!(rx.try_recv().unwrap().input.text, input().text);
            }
        }
    }
    #[tokio::test]
    async fn stopped_and_queue_full() {
        let h = Hub::new("secret".into());
        assert_eq!(post_to(h.clone()).await, StatusCode::CONFLICT);
        let (tx, mut rx) = mpsc::channel(1);
        {
            let mut i = h.inner.lock().unwrap();
            i.sessions
                .insert("secret".into(), Session { id: "a".into(), tx });
            i.accepting = true;
        }
        assert_eq!(post_to(h.clone()).await, StatusCode::ACCEPTED);
        assert_eq!(post_to(h.clone()).await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(rx.recv().await.unwrap().input.text, "こんにちは🎉");
        release(&h, "a");
        assert!(!h.status().accepting);
    }
    #[tokio::test]
    async fn full_presenter_queue_does_not_block_other_presenters() {
        let h = Hub::new("secret".into());
        let (slow_tx, _slow_rx) = mpsc::channel(1);
        slow_tx
            .try_send(Comment {
                id: "old".into(),
                input: input(),
            })
            .unwrap();
        let (fast_tx, mut fast_rx) = mpsc::channel(1);
        {
            let mut i = h.inner.lock().unwrap();
            i.sessions.insert(
                "slow".into(),
                Session {
                    id: "slow".into(),
                    tx: slow_tx,
                },
            );
            i.sessions.insert(
                "fast".into(),
                Session {
                    id: "fast".into(),
                    tx: fast_tx,
                },
            );
            i.accepting = true;
        }
        assert_eq!(post_to(h.clone()).await, StatusCode::ACCEPTED);
        assert_eq!(fast_rx.recv().await.unwrap().input.text, input().text);
        release(&h, "fast");
        assert!(h.status().accepting);
        assert_eq!(post_to(h).await, StatusCode::TOO_MANY_REQUESTS);
    }
    #[tokio::test]
    async fn burst_is_bounded() {
        let h = Hub::new("secret".into());
        let (tx, _rx) = mpsc::channel(128);
        {
            let mut i = h.inner.lock().unwrap();
            i.sessions
                .insert("secret".into(), Session { id: "a".into(), tx });
            i.accepting = true;
        }
        let mut accepted = 0;
        for _ in 0..100 {
            if post_to(h.clone()).await == StatusCode::ACCEPTED {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 20);
    }
}
