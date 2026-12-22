#![cfg_attr(not(test), windows_subsystem = "windows")]
#[cfg(feature = "universal")]
mod adaptive;
mod audio;
#[cfg(feature = "universal")]
mod callout_text;
#[cfg(feature = "universal")]
mod delivery;
#[cfg(feature = "universal")]
mod languages;
#[cfg(feature = "universal")]
mod pack_fetch;
#[cfg(feature = "universal")]
mod packs;
#[cfg(feature = "universal")]
mod personal;
#[cfg(feature = "universal")]
use personal::language_voice;
// The pilot consumes the same events, without linking the virtual cable backend.
#[cfg_attr(feature = "star-pilot", path = "bridge_events.rs")]
mod bridge;
#[cfg(not(feature = "star-pilot"))]
mod defaults;
#[cfg(feature = "star-pilot")]
mod endpoint;
#[cfg(test)]
mod endpoint_lab;
#[cfg(feature = "star-pilot")]
mod endpoint_raw;
#[cfg(test)]
mod endpoint_test;
#[cfg(not(feature = "star-pilot"))]
mod health;
#[cfg(feature = "preview")]
mod preview;
mod routing;
mod session;
#[cfg(not(feature = "star-pilot"))]
mod setup;
mod speech;
mod tray;
mod voice;

use session::Command;
use tao::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::windows::{WindowBuilderExtWindows, WindowExtWindows},
    window::{Icon, WindowBuilder},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND},
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{
            FindWindowW, MessageBoxW, SetForegroundWindow, ShowWindow, MB_ICONERROR, SW_RESTORE,
        },
    },
};
use wry::{WebContext, WebViewBuilder, WebViewBuilderExtWindows};
#[derive(Debug, Clone)]
enum UiEvent {
    Action(String),
    State(String),
}

fn main() {
    #[cfg(feature = "universal")]
    if std::env::args().nth(1).as_deref() == Some("--spanish-voice-worker") {
        std::process::exit(if language_voice::worker().is_ok() {
            0
        } else {
            2
        });
    }
    #[cfg(feature = "universal")]
    if std::env::args().nth(1).as_deref() == Some("--check-languages") {
        match languages::check() {
            Ok(report) => println!("{report}"),
            Err(reason) => {
                println!(
                    "{}",
                    serde_json::json!({"error":reason, "captureStarted":false})
                );
                std::process::exit(2);
            }
        }
        return;
    }
    #[cfg(feature = "universal")]
    if std::env::args()
        .nth(1)
        .is_some_and(|cmd| personal::cli(&cmd))
    {
        return;
    }
    #[cfg(feature = "universal")]
    if let Some((report, ok)) =
        endpoint_raw::audit::cli(&std::env::args().skip(1).collect::<Vec<_>>())
    {
        println!("{report}");
        if !ok {
            std::process::exit(2);
        }
        return;
    }
    #[cfg(feature = "universal")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-inputs")) {
        endpoint::devices::report();
        return;
    }
    #[cfg(feature = "star-pilot")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-star-y360")) {
        endpoint::check_installation();
        return;
    }
    // A mistyped diagnostics command must never fall through to automatic capture.
    #[cfg(feature = "universal")]
    if std::env::args_os().nth(1).is_some() {
        println!(
            "{}",
            serde_json::json!({"error":"未知检查选项","captureStarted":false})
        );
        std::process::exit(2);
    }
    #[cfg(not(feature = "star-pilot"))]
    if defaults::watchdog_entry() {
        return;
    }
    if let Err(e) = app() {
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(format!("无法打开 zhiyin。\n{e}")),
                w!("zhiyin"),
                MB_ICONERROR,
            );
        }
    }
}
fn app() -> Result<(), Box<dyn std::error::Error>> {
    let mutex = if cfg!(feature = "preview") {
        w!("Local\\Lilt.preview.v1.3e6e1b")
    } else {
        w!("Local\\Lilt.app.v1.3e6e1b")
    };
    let _singleton = unsafe { CreateMutexW(None, false, mutex)? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if cfg!(feature = "preview") {
            return Ok(());
        }
        unsafe {
            if let Ok(win) = FindWindowW(w!("Lilt.Window.3e6e1b"), None) {
                let _ = ShowWindow(win, SW_RESTORE);
                let _ = SetForegroundWindow(win);
            }
        }
        return Ok(());
    }
    // Keep taskbar grouping independent of the IDE or launcher.
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(w!(
            "zhiyin.Voice.Desktop"
        ));
    }
    let events = EventLoopBuilder::<UiEvent>::with_user_event().build();
    let proxy = events.create_proxy();
    let normal = LogicalSize::new(428., 640.);
    #[cfg(feature = "star-pilot")]
    let title = if cfg!(feature = "distribution") {
        "zhiyin · 语音翻译预览版"
    } else if cfg!(feature = "universal") {
        "zhiyin · 实体麦克风测试版"
    } else {
        "zhiyin · Star Y360 测试版"
    };
    #[cfg(not(feature = "star-pilot"))]
    let title = "zhiyin · 全局语音翻译";
    let mut builder = WindowBuilder::new()
        .with_title(title)
        .with_window_classname(if cfg!(feature = "preview") {
            "Lilt.Preview.3e6e1b"
        } else {
            "Lilt.Window.3e6e1b"
        })
        .with_inner_size(normal)
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_resizable(false)
        .with_visible(false)
        .with_window_icon(Some(Icon::from_rgba(
            include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")).to_vec(),
            64,
            64,
        )?));
    let mut scale = 1.0;
    if let Some(m) = events.primary_monitor() {
        let dpi = m.scale_factor();
        let sz = m.size();
        let org = m.position();
        scale = ((sz.height as f64 / dpi - 60.) / normal.height).clamp(0.65, 1.);
        builder = builder
            .with_inner_size(LogicalSize::new(
                normal.width * scale,
                normal.height * scale,
            ))
            .with_position(PhysicalPosition::new(
                org.x + (sz.width as i32 - (normal.width * scale * dpi) as i32) / 2,
                org.y + (sz.height as i32 - (normal.height * scale * dpi) as i32) / 2 - 12,
            ));
    }
    let window = builder.build(&events)?;
    let hwnd = window.hwnd();
    unsafe {
        let p = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as _),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &p as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&p) as _,
        );
    }
    let dir =
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("无法找到本地应用目录")?)
            .join("Lilt")
            .join(if cfg!(feature = "preview") {
                "PreviewWebView"
            } else {
                "WebView"
            });
    std::fs::create_dir_all(&dir)?;
    let mut context = WebContext::new(Some(dir));
    let html = include_str!("../ui/index.html")
        .replace("/*STYLE*/", include_str!("../ui/app.css"))
        .replace("/*SCRIPT*/", include_str!("../ui/app.js"));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(html)
        .with_devtools(false)
        .with_browser_accelerator_keys(false)
        .with_default_context_menus(false)
        .with_hotkeys_zoom(false)
        .with_background_color((246, 248, 254, 255))
        .with_navigation_handler(|url| {
            url == "about:blank" || url == "about:srcdoc" || url.starts_with("data:text/html")
        })
        .with_on_page_load_handler({
            let p = events.create_proxy();
            move |stage, _| {
                if matches!(stage, wry::PageLoadEvent::Finished) {
                    let _ = p.send_event(UiEvent::Action("sync".into()));
                }
            }
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |r| {
            let _ = proxy.send_event(UiEvent::Action(r.body().clone()));
        })
        .build(&window)?;
    let mut tray = tray::Tray::attach(HWND(hwnd as _));
    let (tx, worker) = session::start(hwnd, events.create_proxy());
    let mut worker = Some(worker);
    #[cfg(feature = "preview")]
    preview::run(events.create_proxy());
    let mut compact = false;
    let mut shown = false;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let mut quit = false;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => quit = true,
            Event::UserEvent(UiEvent::Action(cmd)) => match cmd.as_str() {
                #[cfg(feature = "preview")]
                key if key.starts_with("qa-") => preview::action(&view, key),
                "close" => quit = true,
                "minimize" => {
                    if !tray.as_ref().is_some_and(tray::Tray::hide) {
                        window.set_minimized(true);
                    }
                }
                "compact" => {
                    compact = !compact;
                    let s = if compact {
                        LogicalSize::new(346. * scale, 100. * scale)
                    } else {
                        LogicalSize::new(normal.width * scale, normal.height * scale)
                    };
                    window.set_inner_size(s);
                    window.set_always_on_top(compact);
                    let _ = view.evaluate_script(&format!("window.mini({compact})"));
                }
                "drag" => {
                    let _ = window.drag_window();
                }
                _ => {
                    if cmd == "sync" && !shown && !cfg!(feature = "preview") {
                        window.set_visible(true);
                        window.set_focus();
                        shown = true;
                    }
                    let _ = tx.send(Command::Ui(cmd));
                }
            },
            Event::UserEvent(UiEvent::State(data)) => {
                let _ = view.evaluate_script(&format!("window.receive({data})"));
            }
            Event::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            } if shown => {
                let _ = tx.send(Command::Ui("sync".into()));
            }
            _ => {}
        }
        if quit {
            drop(tray.take());
            let _ = tx.send(Command::Exit);
            if let Some(w) = worker.take() {
                let _ = w.join();
            }
            *flow = ControlFlow::Exit;
        }
    })
}
