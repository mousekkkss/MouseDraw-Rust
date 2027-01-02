use egui_wgpu::{Renderer, ScreenDescriptor};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use wgpu::{
    Backends, Device, Instance, Queue, Surface, SurfaceConfiguration, TextureFormat, TextureView,
};

mod acquire;
mod startup;

pub struct Gpu {
    pub device: Device,
    pub queue: Queue,
    pub renderer: Renderer,
    pub refine:crate::ai::stage::Device,
    pub label: String,
    pub(super) startup_notice: Option<String>,
    pub lost: Arc<AtomicBool>,
    pub max_size: u32,
    pub composite: bool,
    submissions: u64,
}
impl crate::App {
    /// Compare on either side of a successful frame() call. A transient
    /// acquire timeout also returns a wake deadline but did not submit the
    /// redraw requested by Android. This is local to one attached surface.
    pub fn frame_submissions(&self) -> u64 {
        self.display.as_ref().map_or(0, |d| d.gpu.submissions)
    }
}
pub struct Display {
    pub gpu: Gpu,
    surface: Arc<Surface<'static>>,
    acquisition: acquire::Lane<Surface<'static>, Result<wgpu::SurfaceTexture, wgpu::SurfaceError>>,
    config: SurfaceConfiguration,
    extent: Extent,
    retry: AcquireRetry,
}

pub(super) enum Acquisition {
    Frame(wgpu::SurfaceTexture),
    Later(Duration),
    Pending,
}

impl Drop for Display {
    fn drop(&mut self) {
        // The shell can release its native window immediately after this
        // display is gone. Retire the reader and any texture before the
        // device or the owner's last Surface reference can be destroyed.
        self.cancel_acquire();
    }
}

// Pacing only the wake timer is insufficient. Input and completion events
// can overtake it and otherwise call the stalled graphics driver every time.
#[derive(Default)]
struct AcquireRetry {
    failures: usize,
    configured: bool,
    earliest: Option<Instant>,
}

impl AcquireRetry {
    fn remaining(&self, now: Instant) -> Option<Duration> {
        self.earliest
            .filter(|deadline| *deadline > now)
            .map(|deadline| deadline.duration_since(now))
    }

    fn failed(&mut self, error: wgpu::SurfaceError, now: Instant) -> Result<(bool, Duration), String> {
        let configure = match error {
            wgpu::SurfaceError::Timeout => false,
            wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated if !self.configured => true,
            // If reconfiguring once did not help, the existing platform
            // recovery path must recreate the actual native surface.
            other => return Err(other.to_string()),
        };
        const RETRIES_MS: [u64; 8] = [8, 16, 32, 64, 128, 250, 250, 250];
        let Some(&ms) = RETRIES_MS.get(self.failures) else {
            return Err("绘画窗口连续取帧超时".into());
        };
        self.failures += 1;
        self.configured |= configure;
        let wait = Duration::from_millis(ms);
        self.earliest = Some(now + wait);
        Ok((configure, wait))
    }
}

/// A drawable surface and its screen descriptor always have the same
/// physical pixel dimensions. Never clamp just one side of that contract.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum Extent {
    #[default]
    Dormant,
    Oversized,
    Ready([u32;2]),
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Resize {
    None,
    Configure,
    Notify,
}
impl Extent {
    fn update(&mut self,size:[u32;2],limit:u32)->Resize {
        let next=if size.contains(&0) { Self::Dormant }
            else if size[0].max(size[1])>limit {Self::Oversized}
            else {Self::Ready(size)};
        if *self==next {return Resize::None;}
        *self=next;
        match next {
            Self::Ready(_)=>Resize::Configure,
            Self::Oversized=>Resize::Notify,
            Self::Dormant=>Resize::None,
        }
    }
}

impl Gpu {
    async fn new(adapter: &wgpu::Adapter, format: TextureFormat) -> Result<Self, String> {
        let info = adapter.get_info();
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let max_size = limits.max_texture_dimension_2d;
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("MouseDraw"),
                    required_features: wgpu::Features::empty(),
                    required_limits: limits,
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        device.set_device_lost_callback(move |_, _| {
            flag.store(true, Ordering::Release);
        });
        let (renderer, composite, startup_notice) = startup::install(&device, format)?;
        if lost.load(Ordering::Acquire) {
            return Err(format!("图形设备在初始化时断开 · {}", startup_notice.unwrap_or(info.name)));
        }
        Ok(Self {
            composite,
            startup_notice,
            submissions: 0,
            refine:Default::default(),
            device,
            queue,
            renderer,
            max_size,
            lost,
            label: format!("{:?} · {}{}", info.backend, info.name,
                if composite { "" } else { " · CPU 图层合成" }),
        })
    }
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        frame: egui::FullOutput,
        view: &TextureView,
        size: [u32; 2],
    ) {
        #[cfg(feature = "open-probe")]
        let view_ready = std::time::Instant::now();
        let desc = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: frame.pixels_per_point,
        };
        for (id, delta) in &frame.textures_delta.set {
            self.renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }
        #[cfg(feature = "open-probe")]
        let textures = std::time::Instant::now();
        let jobs = ctx.tessellate(frame.shapes, frame.pixels_per_point);
        #[cfg(feature = "open-probe")]
        let tessellated = std::time::Instant::now();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        self.refine.paint(&self.device,&self.queue,&mut encoder,ctx);
        #[cfg(feature = "open-probe")]
        let refined = std::time::Instant::now();
        #[cfg(feature = "device-trial")]
        crate::paint::diagnostics::trial_frames::begin_callbacks();
        let before =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &desc);
        #[cfg(feature = "device-trial")]
        crate::paint::diagnostics::trial_frames::end_callbacks();
        #[cfg(feature = "open-probe")]
        let buffers = std::time::Instant::now();
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("desk"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.09,
                            g: 0.09,
                            b: 0.1,
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &jobs, &desc);
        }
        #[cfg(feature = "open-probe")]
        let encoded = std::time::Instant::now();
        let commands = before.into_iter().chain(std::iter::once(encoder.finish()));
        #[cfg(feature = "device-trial")]
        crate::paint::diagnostics::trial_frames::begin_submit();
        self.queue.submit(commands);
        #[cfg(feature = "device-trial")]
        crate::paint::diagnostics::trial_frames::end_submit(&self.renderer);
        #[cfg(feature = "open-probe")]
        crate::open_probe::drawing(
            [view_ready, textures, tessellated, refined, buffers, encoded, std::time::Instant::now()],
            mousedraw_composite_gpu::stats(&self.renderer),
        );
        self.submissions = self.submissions.wrapping_add(1);
        for id in frame.textures_delta.free {
            self.renderer.free_texture(&id);
        }
    }
    #[cfg(test)]
    pub async fn offscreen() -> Result<Self, String> {
        let instance = Instance::new(&wgpu::InstanceDescriptor {
            backends: Backends::VULKAN | Backends::DX12,
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .ok_or("no offscreen adapter")?;
        Self::new(&adapter, TextureFormat::Rgba8Unorm).await
    }
}

// Building the native brush and layer pipelines is synchronous during
// attach. Prefer the Vulkan path before compiling those shaders with the
// Windows DX12 backend. Retain a per-process override for driver issues.
fn surface_backends(windows: bool, dx12_first: bool) -> [Backends; 3] {
    if !windows {
        [Backends::VULKAN, Backends::GL, Backends::empty()]
    } else if dx12_first {
        [Backends::DX12, Backends::VULKAN, Backends::GL]
    } else {
        [Backends::VULKAN, Backends::DX12, Backends::GL]
    }
}

fn deferred_acquire(android: bool, backend: Backends) -> bool {
    android && backend == Backends::VULKAN
}

impl Display {
    /// Safety: the host must keep both handles alive through detach, on their owner thread.
    pub unsafe fn attach(
        display: RawDisplayHandle,
        window: RawWindowHandle,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let mut errors = Vec::new();
        let mut startup_failures = Vec::new();
        let dx12_first = cfg!(windows) && std::env::var("MOUSEDRAW_WINDOWS_GPU")
            .is_ok_and(|name| name.eq_ignore_ascii_case("dx12"));
        let options = surface_backends(cfg!(windows), dx12_first);
        for backends in options {
            if backends.is_empty() {
                continue;
            }
            let instance = Instance::new(&wgpu::InstanceDescriptor {
                backends,
                ..Default::default()
            });
            let target = wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: display,
                raw_window_handle: window,
            };
            // SAFETY: the shell serializes resize, attach and detach with
            // rendering. Any outstanding Vulkan acquire is joined before
            // reconfiguration and before the host can release its window.
            let surface = match unsafe { instance.create_surface_unsafe(target) } {
                Ok(s) => s,
                Err(e) => {
                    errors.push(e.to_string());
                    continue;
                }
            };
            let Some(adapter) =
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                }))
            else {
                errors.push(format!("{backends:?} unavailable"));
                continue;
            };
            let Some(mut config) =
                surface.get_default_config(&adapter, width.max(1), height.max(1))
            else {
                continue;
            };
            let caps = surface.get_capabilities(&adapter);
            if let Some(format) = caps
                .formats
                .iter()
                .copied()
                .find(|f| matches!(f, TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm))
            {
                config.format = format;
            }
            config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else {
                wgpu::PresentMode::Fifo
            };
            config.desired_maximum_frame_latency = 1;
            match pollster::block_on(Gpu::new(&adapter, config.format)) {
                Ok(mut gpu) => {
                    if !startup_failures.is_empty() {
                        let reason = startup_failures.join(" / ");
                        let current = gpu.startup_notice.take().map_or(String::new(), |s| format!(" · {s}"));
                        gpu.startup_notice = Some(format!("已改用 {backends:?}{current} · {reason}"));
                    }
                    // restore_viewport() configures the first valid extent.
                    // An oversized maximized window can be resized without
                    // destroying the device or entering a device-loss loop.
                    return Ok(Self {
                        gpu,
                        surface: Arc::new(surface),
                        acquisition: acquire::Lane::new(
                            deferred_acquire(cfg!(target_os = "android"), backends),
                            Surface::get_current_texture,
                        ),
                        config,
                        extent:Extent::Dormant,
                        retry: AcquireRetry::default(),
                    });
                }
                Err(e) => {
                    let reason = format!("{backends:?} · {e}");
                    startup_failures.push(reason.clone());
                    errors.push(reason);
                }
            }
        }
        Err(format!("无法创建原生绘画表面 · {}", errors.join(" / ")))
    }
    pub fn resize(&mut self,width:u32,height:u32)->Option<u32>{
        let previous = self.extent;
        let change = self.extent.update([width,height],self.gpu.max_size);
        if previous != self.extent {
            // Includes a transition to a zero-sized or oversized window.
            self.cancel_acquire();
        }
        match change {
            Resize::None=>return None,
            Resize::Notify=>return Some(self.gpu.max_size),
            Resize::Configure=>{}
        }
        self.retry = AcquireRetry::default();
        if !self.gpu.lost.load(Ordering::Acquire) {
            self.config.width=width;
            self.config.height=height;
            self.surface.configure(&self.gpu.device,&self.config);
        }
        None
    }
    pub fn ready(&self,size:[u32;2])->bool {
        self.extent==Extent::Ready(size)
    }
    pub fn oversized(&self)->bool {
        self.extent==Extent::Oversized
    }
    pub(super) fn acquire(&mut self) -> Result<Acquisition, String> {
        self.acquire_async(None, false)
    }
    #[cfg(feature = "device-trial")]
    pub(super) fn completed_read(&mut self) -> Option<[Instant; 2]> {
        self.acquisition.completed.take()
    }

    pub(super) fn acquire_ready(&self) -> bool {
        self.acquisition.ready()
    }
    pub(super) fn cancel_acquire(&mut self) {
        self.acquisition.cancel();
    }
    pub(super) fn acquire_async(
        &mut self,
        wake: Option<Arc<dyn Fn() + Send + Sync + 'static>>,
        allow: bool,
    ) -> Result<Acquisition, String> {
        if self.gpu.lost.load(Ordering::Acquire) {
            self.cancel_acquire();
            return Err("device lost".into());
        }
        if let Some(delay) = self.retry.remaining(Instant::now()) {
            return Ok(Acquisition::Later(delay));
        }
        let result = self.acquisition.acquire(&self.surface, wake, allow)?;
        let std::task::Poll::Ready(result) = result else {
            return Ok(Acquisition::Pending);
        };
        if self.gpu.lost.load(Ordering::Acquire) {
            drop(result);
            self.cancel_acquire();
            return Err("device lost".into());
        }
        match result {
            Ok(frame) => {
                self.retry = AcquireRetry::default();
                Ok(Acquisition::Frame(frame))
            }
            Err(error) => {
                let (configure, delay) = self.retry.failed(error, Instant::now())?;
                if configure {
                    self.cancel_acquire();
                    self.surface.configure(&self.gpu.device, &self.config);
                }
                Ok(Acquisition::Later(delay))
            }
        }
    }
}

#[cfg(test)]
mod extent_tests {
    use super::{AcquireRetry, Duration, Extent, Instant, Resize};
    use wgpu::SurfaceError::{Lost, OutOfMemory, Outdated, Timeout};

    #[test]
    fn windows_prefers_vulkan_and_retains_explicit_dx12_and_gl_fallbacks() {
        use super::{Backends as B, surface_backends};
        assert_eq!(surface_backends(true, false), [B::VULKAN, B::DX12, B::GL]);
        assert_eq!(surface_backends(true, true), [B::DX12, B::VULKAN, B::GL]);
        assert_eq!(surface_backends(false, true), [B::VULKAN, B::GL, B::empty()]);
    }

    #[test]
    fn only_android_vulkan_can_defer_a_surface_read() {
        use super::{Backends as B, deferred_acquire};
        assert!(deferred_acquire(true, B::VULKAN));
        assert!(!deferred_acquire(false, B::VULKAN));
        assert!(!deferred_acquire(false, B::DX12));
        assert!(!deferred_acquire(true, B::GL));
        assert!(!deferred_acquire(true, B::VULKAN | B::GL));
    }

    #[test]
    fn a_permanently_stalled_surface_reaches_native_recovery_despite_frequent_input() {
        let mut retry = AcquireRetry::default();
        let mut now = Instant::now();
        for ms in [8, 16, 32, 64, 128, 250, 250, 250] {
            let duration = Duration::from_millis(ms);
            assert_eq!(retry.failed(Timeout, now), Ok((false, duration)));
            for offset in 0..ms {
                let elapsed = Duration::from_millis(offset);
                assert_eq!(retry.remaining(now + elapsed), Some(duration - elapsed));
            }
            now += duration;
            assert!(retry.remaining(now).is_none());
        }
        assert!(retry.failed(Timeout, now).is_err());
    }

    #[test]
    fn only_one_reconfiguration_per_failure_sequence() {
        let mut retry = AcquireRetry::default();
        let now = Instant::now();
        assert!(retry.failed(Outdated, now).unwrap().0);
        assert!(!retry.failed(Timeout, now + Duration::from_secs(1)).unwrap().0);
        assert!(retry.failed(Lost, now + Duration::from_secs(2)).is_err());
        assert!(AcquireRetry::default().failed(Lost, now).unwrap().0);
        assert!(AcquireRetry::default().failed(OutOfMemory, now).is_err());
    }

    #[test]
    fn never_publish_a_clipped_target_or_repeat_a_failed_size() {
        let mut state=Extent::default();
        assert_eq!(state.update([1600,900],4096),Resize::Configure);
        assert_eq!(state.update([1600,900],4096),Resize::None);
        assert_eq!(state.update([6000,1200],4096),Resize::Notify);
        for larger in [[6000,1200],[8400,1200],[1800,20000],[u32::MAX,u32::MAX]] {
            assert_eq!(state.update(larger,4096),Resize::None);
            assert_eq!(state,Extent::Oversized);
        }
        assert_eq!(state.update([1600,900],4096),Resize::Configure);
        assert_eq!(state,Extent::Ready([1600,900]));
    }

    #[test]
    fn a_minimized_or_large_initial_window_resumes_on_the_next_valid_geometry() {
        let mut state=Extent::default();
        assert_eq!(state.update([8200,1080],8192),Resize::Notify);
        assert_eq!(state.update([8192,1080],8192),Resize::Configure);
        assert_eq!(state.update([0,1080],8192),Resize::None);
        assert_eq!(state,Extent::Dormant);
        assert_eq!(state.update([8192,1080],8192),Resize::Configure);
        assert_eq!(state.update([8192,1080],4096),Resize::Notify);
        assert_eq!(state.update([8192,1080],16384),Resize::Configure);
    }
}
