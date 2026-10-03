use axum::{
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
use tokio::sync::mpsc;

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
    session: Option<Session>,
    accepting: bool,
    burst_start: Instant,
    burst_count: u32,
    touched: Instant,
}
pub struct Hub {
    token: String,
    inner: Mutex<Inner>,
}
impl Hub {
    pub fn new(token: String) -> Arc<Self> {
        Arc::new(Self {
            token,
            inner: Mutex::new(Inner {
                session: None,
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
            connected: i.session.is_some(),
            accepting: i.session.is_some() && i.accepting,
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
                i.session.is_some() || i.touched.elapsed() < Duration::from_secs(1800)
            })
            .cloned()
    }
}
async fn create_session(State(r): State<Arc<Registry>>) -> Response {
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
        i.session.is_some() || i.touched.elapsed() < Duration::from_secs(1800)
    });
    if rooms.len() >= 100 {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "セッション数の上限に達しました。",
        );
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    rooms.insert(id.clone(), Hub::new(token.clone()));
    rate.1 += 1;
    (
        StatusCode::CREATED,
        Json(SessionInfo {
            participant_url: format!("{}/s/{id}", r.public_url),
            id,
            token,
        }),
    )
        .into_response()
}
async fn session_status(State(r): State<Arc<Registry>>, Path(id): Path<String>) -> Response {
    match r.room(&id) {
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
    match r.room(&id) {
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
        .layer(axum::middleware::map_response(|mut response: Response| async move {
            let h = response.headers_mut();
            h.insert("cache-control", "no-store".parse().unwrap());
            h.insert("x-content-type-options", "nosniff".parse().unwrap());
            h.insert("content-security-policy", "default-src 'self'; script-src 'self'; style-src 'self'; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
            response
        })).with_state(registry)
}
fn error(code: StatusCode, message: &str) -> Response {
    (code, Json(serde_json::json!({"error": message}))).into_response()
}
async fn submit(State(h): State<Arc<Hub>>, Json(mut input): Json<CommentInput>) -> Response {
    if let Err(e) = input.validate() {
        return error(StatusCode::BAD_REQUEST, e);
    }
    let mut i = h.inner.lock().unwrap();
    if !i.accepting || i.session.is_none() {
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
    match i.session.as_ref().unwrap().tx.try_send(comment) {
        Ok(()) => {
            i.burst_count += 1;
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({"id": id, "accepted": true})),
            )
                .into_response()
        }
        Err(mpsc::error::TrySendError::Full(_)) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "表示が混雑しています。少し待って再送してください。",
        ),
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "表示アプリとの接続が切れています。",
        ),
    }
}
async fn presenter(
    State(h): State<Arc<Hub>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    if !bool::from(auth.as_bytes().ct_eq(h.token.as_bytes())) {
        return error(StatusCode::UNAUTHORIZED, "認証に失敗しました。");
    }
    let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
    let id = uuid::Uuid::new_v4().to_string();
    {
        let mut i = h.inner.lock().unwrap();
        if i.session.is_some() {
            return error(StatusCode::CONFLICT, "別の表示アプリが接続しています。");
        }
        i.session = Some(Session { id: id.clone(), tx });
        i.accepting = false;
    }
    let failed_h = h.clone();
    let failed_id = id.clone();
    ws.max_message_size(4096)
        .max_frame_size(4096)
        .on_failed_upgrade(move |_| release(&failed_h, &failed_id))
        .on_upgrade(move |socket| run_session(socket, h, id, rx))
        .into_response()
}
fn release(h: &Hub, id: &str) {
    let mut i = h.inner.lock().unwrap();
    if i.session.as_ref().map(|s| s.id.as_str()) == Some(id) {
        i.session = None;
        i.accepting = false;
        i.touched = Instant::now();
    }
}
async fn run_session(mut ws: WebSocket, h: Arc<Hub>, id: String, mut rx: mpsc::Receiver<Comment>) {
    let initial = ServerEvent::Status {
        connected: true,
        accepting: false,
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
            _ = heartbeat.tick() => {
                if last_seen.elapsed() > Duration::from_secs(15) { break; }
                Message::Ping(vec![].into())
            },
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        last_seen = Instant::now();
                        if let Ok(Control::SetAccepting { accepting }) = serde_json::from_str(&text) {
                            h.inner.lock().unwrap().accepting = accepting;
                            Message::Text(serde_json::to_string(&ServerEvent::Status { connected: true, accepting }).unwrap().into())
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
        r.rooms.lock().unwrap().insert("test".into(), h);
        router(r)
            .oneshot(
                Request::post("/api/sessions/test/comments")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&input()).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }
    #[tokio::test]
    async fn stopped_and_queue_full() {
        let h = Hub::new("secret".into());
        assert_eq!(post_to(h.clone()).await, StatusCode::CONFLICT);
        let (tx, mut rx) = mpsc::channel(1);
        {
            let mut i = h.inner.lock().unwrap();
            i.session = Some(Session { id: "a".into(), tx });
            i.accepting = true;
        }
        assert_eq!(post_to(h.clone()).await, StatusCode::ACCEPTED);
        assert_eq!(post_to(h.clone()).await, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(rx.recv().await.unwrap().input.text, "こんにちは🎉");
        release(&h, "a");
        assert!(!h.status().accepting);
    }
    #[tokio::test]
    async fn burst_is_bounded() {
        let h = Hub::new("secret".into());
        let (tx, _rx) = mpsc::channel(128);
        {
            let mut i = h.inner.lock().unwrap();
            i.session = Some(Session { id: "a".into(), tx });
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
