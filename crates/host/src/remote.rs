//! Remote Screen's tie to the host (`docs/REMOTE_PLAN.md`): starts and stops `remote_screen`'s server as the settings
//! say, and hands it the page's frames as captured (`Capture::clean_frame`: no cursor, full light).
//!
//! Only while a client is connected and a frame is due: the frame is copied on the GPU into a readable texture, and
//! read a turn or more later without waiting for the GPU (`D3D11_MAP_FLAG_DO_NOT_WAIT`), so the frames going to the
//! game never wait on it. Scaling and encoding happen on `remote_screen`'s own thread.

use std::sync::Arc;
use std::time::Instant;

use remote_screen::{Frame, Server, Settings};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::Interface;

use crate::capture::Capture;
use crate::gpu::Gpu;

pub struct Remote {
    server: Option<Server>,
    /// The frames' size (the stage's).
    source: (u32, u32),
    readback: Option<Readback>,
    /// The page's frame last taken (`Capture::clean_frame`'s count).
    taken: Option<u64>,
}

/// A readable copy of the page's frame, for the texture it was made for.
struct Readback {
    staging: ID3D11Texture2D,
    of: ID3D11Texture2D,
    width: u32,
    height: u32,
    /// A copy handed to the GPU, not yet read.
    waiting: bool,
}

impl Remote {
    pub fn new(width: u32, height: u32) -> Self {
        Self { server: None, source: (width, height), readback: None, taken: None }
    }

    /// Starts, restarts or stops the server as `settings` say (nothing if they're as it runs).
    pub fn apply(&mut self, settings: Settings) {
        let settings = settings.sanitized();
        if !settings.enabled {
            // Dropped: stopped, the port let go.
            self.server = None;
            self.readback = None;
            return;
        }
        if self.server.as_ref().is_some_and(|server| server.settings() == settings) {
            return;
        }
        // The one before stopped first, its port free.
        self.server = None;
        self.server = Some(Server::start(settings, self.source, Arc::new(|line| crate::log!("{line}"))));
    }

    /// Each turn of the host's loop: reads back the frame copied before, if the GPU is done with it, and hands it to
    /// the server; then, if one is due, copies the newest.
    pub fn turn(&mut self, gpu: &Gpu, capture: &Capture) {
        let Some(server) = &self.server else { return };
        let Some((clean, count)) = capture.clean_frame() else { return };
        // A pipeline built anew (another GPU): a readable texture for its frames.
        if self.readback.as_ref().is_none_or(|readback| readback.of.as_raw() != clean.as_raw()) {
            self.readback = Readback::new(gpu, clean);
        }
        let Some(readback) = &mut self.readback else { return };
        if readback.waiting {
            match readback.read(gpu) {
                Ok(Some(frame)) => server.submit(frame),
                // The GPU not done yet: next turn.
                Ok(None) => return,
                Err(e) => {
                    crate::log!("Remote Screen: a frame couldn't be read: {e}");
                    self.readback = None;
                    return;
                }
            }
        }
        if !server.frame_due(self.taken != Some(count), Instant::now()) {
            return;
        }
        // SAFETY: both textures are alive, on this device, the same size and format; the readable one isn't mapped.
        unsafe {
            gpu.context.CopyResource(&readback.staging, clean);
            gpu.context.Flush();
        }
        readback.waiting = true;
        self.taken = Some(count);
    }
}

impl Readback {
    fn new(gpu: &Gpu, of: &ID3D11Texture2D) -> Option<Self> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the texture is alive; the description is a local.
        unsafe { of.GetDesc(&mut desc) };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut staging = None;
        // SAFETY: the host's live device; the description is a local.
        if let Err(e) = unsafe { gpu.device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) } {
            crate::log!("Remote Screen: no texture to read frames from: {e}");
            return None;
        }
        Some(Self { staging: staging?, of: of.clone(), width: desc.Width, height: desc.Height, waiting: false })
    }

    /// The frame copied before, if the GPU is done with it (`None`: not yet).
    fn read(&mut self, gpu: &Gpu) -> windows::core::Result<Option<Frame>> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the readable texture is ours, mapped for reading and unmapped below.
        let map = unsafe {
            gpu.context.Map(&self.staging, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut mapped))
        };
        match map {
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        let stride = mapped.RowPitch as usize;
        let length = stride * (self.height as usize - 1) + self.width as usize * 4;
        // SAFETY: mapped for reading, `height` rows `RowPitch` apart, each at least `width` pixels.
        let bgra = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, length) }.to_vec();
        // SAFETY: mapped above.
        unsafe { gpu.context.Unmap(&self.staging, 0) };
        self.waiting = false;
        Ok(Some(Frame { width: self.width, height: self.height, stride, bgra }))
    }
}
