//! The HTTP and WebSocket server: the tablet's page on `/` (built into the binary), the frames on `/ws`.

use std::future::IntoFuture;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use tokio::sync::{oneshot, watch};

use crate::{Log, Shared, local_ipv4s};

const PAGE: &str = include_str!("../client/index.html");
const SCRIPT: &str = include_str!("../client/app.js");
const MANIFEST: &str = include_str!("../client/manifest.json");
const ICON_256: &[u8] = include_bytes!("../client/icon-256.png");
const ICON_512: &[u8] = include_bytes!("../client/icon-512.png");
/// A silent 3-second 64×36 video the page loops to keep the tablet's screen on (Wake Lock needs https).
const NO_SLEEP: &[u8] = include_bytes!("../client/nosleep.webm");

#[derive(Clone)]
pub(crate) struct State {
    pub shared: Arc<Shared>,
    /// The newest JPEG (none yet before the first).
    pub frames: Arc<watch::Sender<Option<Bytes>>>,
    /// The hello every client gets first.
    pub hello: String,
}

/// Serves on `0.0.0.0:port` till `stopped`. A failure is logged, and the thread ends.
pub(crate) fn run(port: u16, state: State, stopped: oneshot::Receiver<()>, log: &Log) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            log(&format!("Remote Screen: couldn't start: {e}"));
            return;
        }
    };
    runtime.block_on(async {
        let listener = match tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(listener) => listener,
            Err(e) => {
                log(&format!("Remote Screen: couldn't listen on port {port} (taken by another program?): {e}"));
                return;
            }
        };
        let addresses = local_ipv4s();
        match addresses.split_first() {
            Some((first, [])) => log(&format!("Remote Screen: http://{first}:{port}")),
            Some((first, others)) => {
                let others: Vec<String> = others.iter().map(|ip| format!("http://{ip}:{port}")).collect();
                log(&format!("Remote Screen: http://{first}:{port} (other adapters: {})", others.join(", ")));
            }
            None => log(&format!("Remote Screen: http://<this PC's IPv4>:{port} (no network address found)")),
        }
        let app = Router::new()
            .route("/", get(page))
            .route("/app.js", get(|| file("text/javascript; charset=utf-8", SCRIPT.as_bytes())))
            .route("/manifest.json", get(|| file("application/manifest+json", MANIFEST.as_bytes())))
            .route("/icon-256.png", get(|| file("image/png", ICON_256)))
            .route("/icon-512.png", get(|| file("image/png", ICON_512)))
            .route("/nosleep.webm", get(|| file("video/webm", NO_SLEEP)))
            .route("/ws", get(socket))
            .with_state(state);
        tokio::select! {
            served = axum::serve(listener, app).into_future() => {
                if let Err(e) = served {
                    log(&format!("Remote Screen: the server stopped: {e}"));
                }
            }
            _ = stopped => {}
        }
    });
    // Dropping the runtime closes every connection and the listener.
    drop(runtime);
    log("Remote Screen: stopped");
}

/// The page; `no-cache`: a tablet checks for a newer WestPlay's page each time instead of keeping an old one.
async fn page() -> Response {
    ([(header::CACHE_CONTROL, "no-cache")], Html(PAGE)).into_response()
}

/// One of the page's files, built into the binary.
async fn file(content_type: &'static str, body: &'static [u8]) -> Response {
    ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}

async fn socket(upgrade: WebSocketUpgrade, axum::extract::State(state): axum::extract::State<State>) -> Response {
    upgrade.on_upgrade(move |socket| client(socket, state))
}

/// Counts a client while it's connected; the first frame it waits for goes out though the screen hasn't changed.
struct Connected(Arc<Shared>);

impl Connected {
    fn new(shared: Arc<Shared>) -> Self {
        shared.clients.fetch_add(1, Ordering::Relaxed);
        shared.refresh.store(true, Ordering::Relaxed);
        Self(shared)
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One client: the hello, the newest frame there is, then each newest frame as it's done with the one before.
async fn client(mut socket: WebSocket, state: State) {
    let _connected = Connected::new(state.shared.clone());
    if socket.send(Message::Text(state.hello.clone().into())).await.is_err() {
        return;
    }
    let mut frames = state.frames.subscribe();
    // The newest frame there is, at once (the screen may not change for a while).
    frames.mark_changed();
    loop {
        tokio::select! {
            changed = frames.changed() => {
                if changed.is_err() {
                    break;
                }
                // Only the newest: any that came while the one before was going out are skipped.
                let frame = frames.borrow_and_update().clone();
                if let Some(jpeg) = frame
                    && socket.send(Message::Binary(jpeg)).await.is_err()
                {
                    break;
                }
            }
            message = socket.recv() => match message {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                // Nothing from the client is used yet (touches: a later stage).
                Some(Ok(_)) => {}
            },
        }
    }
}

#[cfg(test)]
pub(crate) fn subscribe_for_tests(server: &crate::Server) -> watch::Receiver<Option<Bytes>> {
    server.frames.subscribe()
}
