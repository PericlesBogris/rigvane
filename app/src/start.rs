//! Opens the app with OpenGL, or with DirectX 12 where OpenGL does not work:
//! PCs without a graphics driver, virtual machines and some remote desktops
//! have only Windows' own OpenGL 1.1, which is too old to draw the widget.

use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
use eframe::{wgpu, NativeOptions, Renderer};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set once the app itself runs: from then on an error is not a failed start.
static STARTED: AtomicBool = AtomicBool::new(false);

/// What to draw with, in the order to try. `--directx` skips OpenGL, for a PC
/// whose OpenGL driver starts but draws wrongly.
pub fn renderers(args: &[String]) -> &'static [Renderer] {
    if args.iter().any(|a| a == "--directx") {
        &[Renderer::Wgpu]
    } else {
        &[Renderer::Glow, Renderer::Wgpu]
    }
}

/// Run with each renderer until one gets the app started. An error after that
/// is not tried again: a second app would add a second tray icon.
/// `Err` has the reason of every renderer that failed.
fn first_that_starts(renderers: &[Renderer], started: impl Fn() -> bool, mut run: impl FnMut(Renderer) -> Result<(), String>) -> Result<(), String> {
    let mut reasons = Vec::new();
    for &r in renderers {
        match run(r) {
            Ok(()) => return Ok(()),
            Err(e) => reasons.push(format!("{}: {e}", name(r))),
        }
        if started() {
            break;
        }
    }
    Err(reasons.join("\n"))
}

fn name(r: Renderer) -> &'static str {
    match r {
        Renderer::Glow => "OpenGL",
        Renderer::Wgpu => "DirectX 12",
    }
}

/// DirectX 12 with a swapchain that keeps the window see-through, on the
/// graphics chip that uses the least power.
fn directx() -> WgpuSetup {
    let mut s = WgpuSetupCreateNew::without_display_handle();
    s.instance_descriptor.backends = wgpu::Backends::DX12;
    s.instance_descriptor.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    s.power_preference = wgpu::PowerPreference::LowPower;
    s.into()
}

/// Run the app until it is closed. Says so in a message box when it cannot start.
pub fn run<A: eframe::App + 'static>(args: &[String], mut options: NativeOptions, create: impl Fn(&eframe::CreationContext<'_>) -> A) -> eframe::Result {
    options.wgpu_options.wgpu_setup = directx();
    // The release build ends at a panic, so this is the only chance to say why.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        if !STARTED.load(Ordering::Relaxed) {
            crate::platform::start_error(&info.to_string());
        }
    }));
    let mut last = Ok(());
    let result = first_that_starts(renderers(args), || STARTED.load(Ordering::Relaxed), |renderer| {
        let options = NativeOptions { renderer, ..options.clone() };
        let create = &create;
        last = eframe::run_native(
            "Rigvane",
            options,
            Box::new(move |cc| {
                if let Ok(RawWindowHandle::Win32(w)) = cc.window_handle().map(|h| h.as_raw()) {
                    crate::platform::remove_frame(w.hwnd.get());
                    match renderer {
                        Renderer::Glow => crate::platform::keep_see_through(w.hwnd.get()),
                        Renderer::Wgpu => crate::platform::clear_window_surface(w.hwnd.get()),
                    }
                }
                let app = create(cc);
                STARTED.store(true, Ordering::Relaxed);
                Ok(Box::new(app))
            }),
        );
        last.as_ref().map(|_| ()).map_err(|e| e.to_string())
    });
    if let Err(reasons) = result {
        if !STARTED.load(Ordering::Relaxed) {
            crate::platform::start_error(&reasons);
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn opengl_comes_first_unless_directx_is_asked_for() {
        assert_eq!(renderers(&args(&["Rigvane.exe"])), [Renderer::Glow, Renderer::Wgpu]);
        assert_eq!(renderers(&args(&["Rigvane.exe", "--directx"])), [Renderer::Wgpu]);
    }

    #[test]
    fn directx_runs_only_when_opengl_could_not_start() {
        let mut tried = Vec::new();
        let r = first_that_starts(&[Renderer::Glow, Renderer::Wgpu], || false, |r| {
            tried.push(r);
            if r == Renderer::Glow { Err("too old".into()) } else { Ok(()) }
        });
        assert_eq!((r, tried), (Ok(()), vec![Renderer::Glow, Renderer::Wgpu]));

        let mut tried = Vec::new();
        let r = first_that_starts(&[Renderer::Glow, Renderer::Wgpu], || false, |r| {
            tried.push(r);
            Ok(())
        });
        assert_eq!((r, tried), (Ok(()), vec![Renderer::Glow]));
    }

    #[test]
    fn an_error_after_the_start_does_not_open_a_second_app() {
        let mut tried = 0;
        let r = first_that_starts(&[Renderer::Glow, Renderer::Wgpu], || true, |_| {
            tried += 1;
            Err("driver reset".into())
        });
        assert_eq!(tried, 1);
        assert_eq!(r, Err("OpenGL: driver reset".into()));
    }

    #[test]
    fn every_reason_is_kept_when_nothing_starts() {
        let r = first_that_starts(&[Renderer::Glow, Renderer::Wgpu], || false, |r| Err(if r == Renderer::Glow { "too old" } else { "no adapter" }.into()));
        assert_eq!(r, Err("OpenGL: too old\nDirectX 12: no adapter".into()));
    }
}
