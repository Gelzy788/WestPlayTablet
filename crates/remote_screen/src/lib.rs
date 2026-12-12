//! Remote Screen: the cab's screen, as the game shows it, on a web page for a tablet on the local network
//! (`docs/REMOTE_PLAN.md`).
//!
//! [`Server::start`] serves the page on `/` and the frames on `/ws` (WebSocket) at `0.0.0.0:port`, on a thread of its
//! own with its own small tokio runtime. A client gets `{"type":"hello","width","height","version"}` first, then each
//! frame as a binary message, a JPEG.
//!
//! Threads, so nothing holds up the frames going to the game:
//! - the host's thread asks [`Server::frame_due`] (cheap: atomics) and, only then, reads a frame back and hands it
//!   over with [`Server::submit`], which only swaps it into a one-frame slot;
//! - the encoder's thread takes the newest frame from that slot, scales and encodes it, and leaves the JPEG in a
//!   `watch` channel: only the newest is kept;
//! - each client sends the newest JPEG when it's done with the one before: a slow client skips frames, nothing
//!   queues up.
//!
//! Nothing is read back or encoded while no client is connected. A failure (the port taken) is logged, never
//! raised: WestPlay carries on without Remote Screen.

mod encode;
mod server;
mod settings;

use std::cell::Cell;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::sync::{oneshot, watch};

pub use encode::{Frame, encode, scaled_size};
pub use settings::{DEFAULT_MAX_FPS, DEFAULT_MAX_SIDE, DEFAULT_PORT, DEFAULT_QUALITY, Settings};

/// Where Remote Screen's lines go (the host's log).
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// What the threads share.
struct Shared {
    /// Clients connected now.
    clients: AtomicUsize,
    /// A client came and waits for a frame: the next goes out though the screen hasn't changed.
    refresh: AtomicBool,
    /// The newest frame waiting for the encoder, and its wake-up.
    slot: Mutex<Option<Frame>>,
    wake: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Frame>> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Remote Screen running: its server and encoder, stopped when dropped.
pub struct Server {
    settings: Settings,
    shared: Arc<Shared>,
    /// When the last frame was taken for the clients (on the host's thread alone).
    last_frame: Cell<Option<Instant>>,
    interval: Duration,
    /// The newest JPEG, as the clients get it.
    #[cfg_attr(not(test), allow(dead_code))]
    frames: Arc<watch::Sender<Option<Bytes>>>,
    shutdown: Option<oneshot::Sender<()>>,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    /// Starts serving with `settings` (corrected into their limits) frames of `source` (width, height) size. Never
    /// fails: what goes wrong (the port taken) is said in `log`, and the server then just has no clients.
    pub fn start(settings: Settings, source: (u32, u32), log: Log) -> Self {
        let settings = settings.sanitized();
        let shared = Arc::new(Shared {
            clients: AtomicUsize::new(0),
            refresh: AtomicBool::new(false),
            slot: Mutex::new(None),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let (frames, _) = watch::channel::<Option<Bytes>>(None);
        let frames = Arc::new(frames);
        let (shutdown, stopped) = oneshot::channel();
        let (width, height) = scaled_size(source.0, source.1, settings.max_side);
        let hello = serde_json::json!({
            "type": "hello",
            "width": width,
            "height": height,
            "version": env!("CARGO_PKG_VERSION"),
        })
        .to_string();
        let mut threads = Vec::new();
        let spawned = std::thread::Builder::new().name("remote-screen-encoder".into()).spawn({
            let (shared, frames, log) = (shared.clone(), frames.clone(), log.clone());
            move || encoder(&shared, &frames, settings, &log)
        });
        match spawned {
            Ok(thread) => threads.push(thread),
            Err(e) => log(&format!("Remote Screen: the encoder couldn't start: {e}")),
        }
        let state = server::State { shared: shared.clone(), frames: frames.clone(), hello };
        let spawned = std::thread::Builder::new().name("remote-screen-server".into()).spawn({
            let log = log.clone();
            move || server::run(settings.port, state, stopped, &log)
        });
        match spawned {
            Ok(thread) => threads.push(thread),
            Err(e) => log(&format!("Remote Screen: the server couldn't start: {e}")),
        }
        Self {
            settings,
            shared,
            last_frame: Cell::new(None),
            interval: Duration::from_micros(1_000_000 / u64::from(settings.max_fps)),
            frames,
            shutdown: Some(shutdown),
            threads,
        }
    }

    /// The settings it runs with (corrected).
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Clients connected now.
    pub fn clients(&self) -> usize {
        self.shared.clients.load(Ordering::Relaxed)
    }

    /// Whether to take a frame for the clients now: someone is watching, the last was taken long enough ago (at most
    /// `max_fps`), and the screen `changed` since or a new client waits for its first. If so, it's counted as taken.
    pub fn frame_due(&self, changed: bool, now: Instant) -> bool {
        if self.clients() == 0 || !(changed || self.shared.refresh.load(Ordering::Relaxed)) {
            return false;
        }
        if self.last_frame.get().is_some_and(|at| now.saturating_duration_since(at) < self.interval) {
            return false;
        }
        self.last_frame.set(Some(now));
        self.shared.refresh.store(false, Ordering::Relaxed);
        true
    }

    /// Hands a frame to the encoder, replacing one it hasn't taken yet (never waits on it).
    pub fn submit(&self, frame: Frame) {
        if self.clients() == 0 {
            return;
        }
        *self.shared.slot() = Some(frame);
        self.shared.wake.notify_one();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.wake.notify_all();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        // Both end at once (the server's runtime drops its connections): the port is free for a new server.
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The encoder's thread: the newest frame handed over, scaled and encoded, left for the clients.
fn encoder(shared: &Shared, frames: &watch::Sender<Option<Bytes>>, settings: Settings, log: &Log) {
    let mut rgb = Vec::new();
    let mut failed = false;
    loop {
        let frame = {
            let mut slot = shared.slot();
            loop {
                if shared.stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(frame) = slot.take() {
                    break frame;
                }
                slot = shared.wake.wait(slot).unwrap_or_else(|e| e.into_inner());
            }
        };
        match encode(&frame, settings.max_side, settings.quality, &mut rgb) {
            Ok(jpeg) => {
                frames.send_replace(Some(Bytes::from(jpeg)));
            }
            // Said once, not for every frame.
            Err(e) if !failed => {
                failed = true;
                log(&format!("Remote Screen: a frame couldn't be encoded: {e}"));
            }
            Err(_) => {}
        }
    }
}

/// This PC's IPv4 addresses a tablet on the local network could reach, the likeliest first: a home network's
/// (192.168.x.x, then 172.16–31.x.x, then 10.x.x.x), then any other; never loopback or link-local (169.254.x.x).
/// A VPN's adapter (often 10.x.x.x or its own public-looking range) thus comes after the home network's.
pub fn local_ipv4s() -> Vec<Ipv4Addr> {
    let mut found: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|interface| match interface.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() => Some(ip),
            _ => None,
        })
        .collect();
    found.sort_by_key(|&ip| rank(ip));
    found.dedup();
    found
}

/// How likely `ip` is the home network's (lower: likelier).
fn rank(ip: Ipv4Addr) -> u8 {
    match ip.octets() {
        [192, 168, ..] => 0,
        [172, 16..=31, ..] => 1,
        [10, ..] => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Log {
        Arc::new(|_| {})
    }

    #[test]
    fn a_home_networks_address_comes_before_a_vpns() {
        let mut ips: Vec<Ipv4Addr> =
            ["26.212.182.89", "10.8.1.7", "192.168.1.6", "172.20.0.2"].map(|ip| ip.parse().unwrap()).into();
        ips.sort_by_key(|&ip| rank(ip));
        assert_eq!(
            ips.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["192.168.1.6", "172.20.0.2", "10.8.1.7", "26.212.182.89"]
        );
    }

    #[test]
    fn no_frames_are_due_without_clients_and_at_most_max_fps_with() {
        // A port of its own, so tests running together don't meet.
        let settings = Settings { enabled: true, port: 28765, ..Settings::default() };
        let server = Server::start(settings, (1280, 720), quiet());
        let now = Instant::now();
        assert!(!server.frame_due(true, now));
        server.shared.clients.store(1, Ordering::Relaxed);
        assert!(server.frame_due(true, now));
        // Too soon for 30 a second; unchanged, never; changed after the interval, again.
        assert!(!server.frame_due(true, now + Duration::from_millis(10)));
        assert!(!server.frame_due(false, now + Duration::from_millis(100)));
        assert!(server.frame_due(true, now + Duration::from_millis(34)));
        // A new client waiting: due though unchanged.
        server.shared.refresh.store(true, Ordering::Relaxed);
        assert!(server.frame_due(false, now + Duration::from_millis(100)));
        server.shared.clients.store(0, Ordering::Relaxed);
    }

    #[test]
    fn a_frame_handed_over_comes_out_a_jpeg() {
        let settings = Settings { enabled: true, port: 28766, ..Settings::default() };
        let server = Server::start(settings, (64, 32), quiet());
        server.shared.clients.store(1, Ordering::Relaxed);
        let frames = server::subscribe_for_tests(&server);
        server.submit(Frame { width: 64, height: 32, stride: 256, bgra: vec![128; 64 * 32 * 4] });
        let deadline = Instant::now() + Duration::from_secs(10);
        while frames.borrow().is_none() {
            assert!(Instant::now() < deadline, "no frame encoded");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(&frames.borrow().as_ref().unwrap()[..2], [0xff, 0xd8]);
        server.shared.clients.store(0, Ordering::Relaxed);
    }
}
