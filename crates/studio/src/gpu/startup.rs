//! Restrict error scopes to pipeline construction on a fresh device.
//! Ordinary frames keep wgpu's usual error reporting and do not poll here.
use egui_wgpu::Renderer;
use std::future::Future;
use std::task::{Context, Poll, Waker};
use wgpu::{Device, ErrorFilter, TextureFormat};

pub(super) fn install(
    device: &Device,
    format: TextureFormat,
) -> Result<(Renderer, bool, Option<String>), String> {
    initialize(
        || {
            let mut renderer = checked(device, "界面管线", || {
                Renderer::new(device, format, None, 1, false)
            })?;
            checked(device, "笔迹预览管线", || {
                mousedraw_preview::install(&mut renderer, device, format);
            })?;
            Ok(renderer)
        },
        |renderer| {
            checked(device, "图层合成管线", || {
                mousedraw_composite_gpu::install(renderer, device, format)
            })
        },
    )
}

fn initialize<T>(
    mut required: impl FnMut() -> Result<T, String>,
    composite: impl FnOnce(&mut T) -> Result<bool, String>,
) -> Result<(T, bool, Option<String>), String> {
    let mut renderer = required()?;
    match composite(&mut renderer) {
        Ok(enabled) => Ok((renderer, enabled, None)),
        Err(problem) => {
            // A failed optional installation can leave invalid callback
            // resources in the renderer. Do not reuse any of its handles.
            drop(renderer);
            let clean = required().map_err(|e| format!("{problem} / {e}"))?;
            Ok((clean, false, Some(format!("已切换为 CPU 图层合成 · {problem}"))))
        }
    }
}

// The native wgpu-core backend in wgpu 24 pops synchronously and returns
// a ready future. A future backend must not park the Android render thread
// or the Win32 event loop if this assumption changes.
fn once<T>(future: impl Future<Output = T>) -> Poll<T> {
    std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop()))
}

fn checked<T>(device: &Device, stage: &str, build: impl FnOnce() -> T) -> Result<T, String> {
    const FILTERS: [ErrorFilter; 3] = [
        ErrorFilter::Internal,
        ErrorFilter::OutOfMemory,
        ErrorFilter::Validation,
    ];
    for filter in FILTERS {
        device.push_error_scope(filter);
    }
    let value = build();
    // Always unwind all scopes. Returning on the first error would leave
    // an outer filter active and could hide a later frame's real failure.
    let mut errors = Vec::new();
    for filter in FILTERS.into_iter().rev() {
        match once(device.pop_error_scope()) {
            Poll::Ready(None) => {}
            Poll::Ready(Some(e)) => errors.push(format!("{filter:?} · {e}")),
            Poll::Pending => errors.push(format!("{filter:?} · 设备未立即返回验证结果")),
        }
    }
    if errors.is_empty() {
        Ok(value)
    } else {
        Err(format!("{stage}初始化失败 · {}", errors.join(" / ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_failure_is_forwarded_to_adapter_selection() {
        let result = initialize(
            || Err::<(), _>("preview failed".into()),
            |_| panic!("a rejected renderer must not run optional setup"),
        );
        assert_eq!(result.unwrap_err(), "preview failed");
    }

    #[test]
    fn optional_failure_replaces_partial_resources_and_retains_the_error() {
        let mut count = 0;
        let (fresh, enabled, notice) = initialize(
            || {
                count += 1;
                Ok(vec![count])
            },
            |renderer| {
                renderer.push(99);
                Err("composite failed".into())
            },
        ).unwrap();
        assert_eq!(fresh, [2]);
        assert!(!enabled);
        assert!(notice.unwrap().contains("composite failed"));
        let result = initialize(
            || if count == 2 {count += 1; Ok(())} else {Err("preview failed".into())},
            |_| Err("composite failed".into()),
        );
        assert_eq!(result.unwrap_err(), "composite failed / preview failed");
    }

    #[test]
    fn normal_installation_runs_once_and_a_delayed_check_never_blocks() {
        let mut count = 0;
        let result = initialize(
            || { count += 1; Ok(()) },
            |_| Ok(true),
        );
        assert_eq!(result, Ok(((), true, None)));
        assert_eq!(count, 1);
        assert!(once(std::future::pending::<()>()).is_pending());
    }

    #[test]
    #[ignore = "requires Vulkan software adapter in CI"]
    fn offscreen_pipeline_validation_failure_leaves_no_active_error_scope() {
        let gpu = pollster::block_on(super::super::Gpu::offscreen()).unwrap();
        let device = &gpu.device;
        let rejected = || {
            let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("synthetic invalid entry point"),
                source: wgpu::ShaderSource::Wgsl(
                    "@compute @workgroup_size(1) fn main() { let x = missing_value; }".into(),
                ),
            });
        };
        device.push_error_scope(ErrorFilter::Validation);
        let primary = initialize(
            || checked(device, "preview", rejected),
            |_| panic!("optional pipeline was unexpectedly created"),
        );
        assert!(primary.unwrap_err().contains("preview"));
        let (_, enabled, issue) = initialize(
            || Ok(()),
            |_| checked(device, "layers", rejected).map(|()| true),
        ).unwrap();
        assert!(!enabled);
        assert!(issue.unwrap().contains("layers"));
        // This later validation error must reach the caller's outer scope.
        rejected();
        assert!(matches!(once(device.pop_error_scope()), Poll::Ready(Some(_))));
    }
}
