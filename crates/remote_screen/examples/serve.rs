//! Remote Screen without WestPlay or the game: serves moving test frames (1280×720) on the default port, to check
//! the page, the network and the frame rate. `cargo run -p westplay-remote-screen --example serve [port]`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use remote_screen::{Frame, Server, Settings};

fn main() {
    let port = std::env::args().nth(1).and_then(|port| port.parse().ok()).unwrap_or(remote_screen::DEFAULT_PORT);
    let settings = Settings { enabled: true, port, ..Settings::default() };
    let (width, height) = (1280u32, 720u32);
    let server = Server::start(settings, (width, height), Arc::new(|line| println!("{line}")));
    let start = Instant::now();
    loop {
        let now = Instant::now();
        if server.frame_due(true, now) {
            // A bar sweeping across a gradient.
            let bar = ((now - start).as_millis() / 4 % u128::from(width)) as u32;
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            for (i, pixel) in bgra.chunks_mut(4).enumerate() {
                let (x, y) = (i as u32 % width, i as u32 / width);
                let on_bar = x.abs_diff(bar) < 20;
                pixel.copy_from_slice(&[
                    (y * 255 / height) as u8,
                    if on_bar { 255 } else { 40 },
                    (x * 255 / width) as u8,
                    255,
                ]);
            }
            server.submit(Frame { width, height, stride: width as usize * 4, bgra });
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
