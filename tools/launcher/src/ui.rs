//! Native splash, so even PCs without WebView2 can see a clear error and next step.
use crate::{
    bundle::{self, Issue, Stage},
    system,
};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Globalization::GetUserDefaultUILanguage,
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
            Gdi::*,
            GdiPlus as gp,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForSystem,
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB,
            },
            WindowsAndMessaging::*,
        },
    },
};
mod paint;
const WIDTH: i32 = 432;
const HEIGHT: i32 = 314;
const TIMER: usize = 1;
const CLASS: *const u16 = w!("zhiyin.Direct.Splash.1");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Run(Stage),
    Failed(Issue),
    Finished,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Close,
    Download,
    Retry,
}
#[derive(Clone, Copy)]
struct View {
    phase: Phase,
    focus: Option<Button>,
    hover: Option<Button>,
    pressed: Option<Button>,
    zh: bool,
    started: Instant,
    animated: bool,
}
static VIEW: OnceLock<Mutex<View>> = OnceLock::new();
static CANCEL: AtomicBool = AtomicBool::new(false);
fn state() -> std::sync::MutexGuard<'static, View> {
    VIEW.get()
        .unwrap()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
impl View {
    fn has_download(self) -> bool {
        matches!(
            self.phase,
            Phase::Failed(Issue::MissingWeb | Issue::MissingVc | Issue::Damaged)
        )
    }
    fn hit(self, x: i32, y: i32) -> Option<Button> {
        if (386..426).contains(&x) && (4..44).contains(&y) {
            return Some(Button::Close);
        }
        if matches!(self.phase, Phase::Failed(_)) && (242..288).contains(&y) {
            if self.has_download() {
                if (32..194).contains(&x) {
                    return Some(Button::Retry);
                }
                if (206..400).contains(&x) {
                    return Some(Button::Download);
                }
            } else if (81..351).contains(&x) {
                return Some(Button::Retry);
            }
        }
        None
    }
    fn cycle(&mut self) {
        self.focus = Some(match self.focus {
            Some(Button::Retry) if self.has_download() => Button::Download,
            Some(Button::Close) | None if matches!(self.phase, Phase::Failed(_)) => Button::Retry,
            _ => Button::Close,
        });
    }
}

fn start() {
    CANCEL.store(false, Ordering::Release);
    {
        let mut v = state();
        v.phase = Phase::Run(Stage::Checking);
        v.pressed = None;
        v.focus = None;
        v.started = Instant::now();
    }
    let worker = thread::Builder::new()
        .name("zhiyin-prepare".into())
        .spawn(|| {
            let progress = |s| {
                if CANCEL.load(Ordering::Acquire) {
                    return Err(Issue::Canceled);
                }
                state().phase = Phase::Run(s);
                Ok(())
            };
            let result = std::panic::catch_unwind(|| {
                system::prerequisites()?;
                let ready = bundle::prepare(progress)?;
                system::launch(&ready.app, progress)
            })
            .unwrap_or(Err(Issue::Cache));
            state().phase = match result {
                Ok(()) | Err(Issue::Canceled) => Phase::Finished,
                Err(e) => Phase::Failed(e),
            };
        });
    if let Err(e) = worker {
        state().phase = Phase::Failed(e.into())
    }
}

unsafe fn close(hwnd: HWND) {
    let phase = state().phase;
    if matches!(phase, Phase::Run(_)) {
        CANCEL.store(true, Ordering::Release);
    } else {
        DestroyWindow(hwnd);
    }
}
unsafe fn act(hwnd: HWND, button: Button) {
    let v = *state();
    match (button, v.phase) {
        (Button::Close, _) => close(hwnd),
        (Button::Retry, Phase::Failed(_)) => {
            if SetTimer(hwnd, TIMER, 24, None) != 0 {
                start();
            }
        }
        (Button::Download, Phase::Failed(issue)) if !system::download(hwnd, issue) => {
            MessageBoxW(
                hwnd,
                if v.zh {
                    w!("无法打开浏览器。请在知音官网的“常见问题”中查看下载链接。")
                } else {
                    w!("Could not open your browser. See the download links in the FAQ on the zhiyin website.")
                },
                w!("zhiyin"),
                MB_ICONERROR,
            );
        }
        _ => (),
    }
}
unsafe fn logical(hwnd: HWND, l: LPARAM) -> (i32, i32) {
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r);
    (
        (l as i16 as i32) * WIDTH / r.right.max(1),
        ((l >> 16) as i16 as i32) * HEIGHT / r.bottom.max(1),
    )
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => close(hwnd),
        WM_DESTROY => {
            KillTimer(hwnd, TIMER);
            PostQuitMessage(0);
        }
        WM_ERASEBKGND => return 1,
        WM_TIMER => {
            let v = *state();
            if v.phase == Phase::Finished
                || CANCEL.load(Ordering::Acquire) && matches!(v.phase, Phase::Failed(_))
            {
                DestroyWindow(hwnd);
                return 0;
            }
            let error = matches!(v.phase, Phase::Failed(_));
            if (error || v.started.elapsed() >= Duration::from_millis(180))
                && IsWindowVisible(hwnd) == 0
            {
                ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            if IsWindowVisible(hwnd) != 0 {
                if error {
                    // The first ShowWindow may honor a caller's initial hidden state.
                    // Stop repainting only after the error is actually visible.
                    KillTimer(hwnd, TIMER);
                }
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            if r.right > 0 && r.bottom > 0 && !dc.is_null() {
                let v = *state();
                paint::frame(dc, r.right, r.bottom, v);
            }
            EndPaint(hwnd, &ps);
        }
        WM_DPICHANGED => {
            if l != 0 {
                let r = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let (x, y) = logical(hwnd, l);
            let hit = state().hit(x, y);
            state().hover = hit;
            if hit.is_some() {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            }
            if msg == WM_LBUTTONDOWN {
                if hit.is_none() {
                    ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                } else {
                    SetCapture(hwnd);
                    let mut v = state();
                    v.pressed = hit;
                    v.focus = None;
                }
            } else if msg == WM_LBUTTONUP {
                let pressed = state().pressed.take();
                ReleaseCapture();
                if let Some(btn) = hit.filter(|b| Some(*b) == pressed) {
                    act(hwnd, btn)
                }
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_KEYDOWN => {
            let key = w as u16;
            if key == VK_ESCAPE {
                close(hwnd)
            } else if key == VK_TAB {
                state().cycle();
            } else if key == VK_RETURN || key == VK_SPACE {
                let v = *state();
                if let Some(button) = v.focus {
                    act(hwnd, button)
                } else if matches!(v.phase, Phase::Failed(_)) {
                    act(hwnd, Button::Retry)
                }
            }
            InvalidateRect(hwnd, null(), 0);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn run_native(zh: bool) -> bool {
    let instance = GetModuleHandleW(null());
    let class = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        // MAKEINTRESOURCEW(1) refers to the numeric icon ID in launcher.rc.
        hIcon: LoadIconW(instance, std::ptr::without_provenance(1)),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: CLASS,
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return false;
    }
    let mut work = RECT::default();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0);
    let scale = GetDpiForSystem().max(96) as f32 / 96.;
    let width = (WIDTH as f32 * scale).round() as i32;
    let height = (HEIGHT as f32 * scale).round() as i32;
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        CLASS,
        if zh {
            w!("知音 · 启动")
        } else {
            w!("zhiyin · Starting")
        },
        WS_POPUP | WS_SYSMENU,
        (work.right + work.left - width) / 2,
        (work.bottom + work.top - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return false;
    }
    let corner = DWMWCP_ROUND;
    if DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        (&corner as *const i32).cast(),
        4,
    ) < 0
    {
        let radius = (32. * scale) as i32;
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius);
        if SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
    }
    if SetTimer(hwnd, TIMER, 24, None) == 0 {
        DestroyWindow(hwnd);
        return false;
    }
    start();
    let mut msg = MSG::default();
    loop {
        let r = GetMessageW(&mut msg, null_mut(), 0, 0);
        if r <= 0 {
            return r == 0;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

pub fn run() -> i32 {
    unsafe {
        let zh = GetUserDefaultUILanguage() & 0x3ff == 4;
        let mut animated = 1i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut animated as *mut i32).cast(),
            0,
        );
        let _ = VIEW.set(Mutex::new(View {
            phase: Phase::Run(Stage::Checking),
            focus: None,
            hover: None,
            pressed: None,
            zh,
            started: Instant::now(),
            animated: animated != 0,
        }));
        let mut token = 0usize;
        let input = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..Default::default()
        };
        let started = gp::GdiplusStartup(&mut token, &input, null_mut()) == 0;
        let ok = started && run_native(zh);
        if started {
            gp::GdiplusShutdown(token);
        }
        if !ok {
            MessageBoxW(
                null_mut(),
                if zh {
                    w!("启动窗口未能打开。请确认系统为 Windows 10 或 11 x64，并重新打开知音。")
                } else {
                    w!("Could not display the launcher. Please check that your PC runs Windows 10 or 11 x64 and retry.")
                },
                w!("zhiyin"),
                MB_ICONERROR,
            );
            return 2;
        }
        if matches!(state().phase, Phase::Failed(_)) {
            return 2;
        }
        0
    }
}
