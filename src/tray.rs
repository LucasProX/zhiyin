//! Windows notification-area icon owned by Lilt's existing UI thread.
//! The subclass stores only a registered message number, never a Rust pointer.
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
            },
            WindowsAndMessaging::*,
        },
    },
};

const ICON_ID: u32 = 1;
const CALLBACK: u32 = WM_APP + 0x312;
const HIDE_IF_MINIMIZED: u32 = CALLBACK + 1;
const SUBCLASS: usize = 0x4c69_6c74;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn publish(hwnd: HWND) -> bool {
    let mut data = identity(hwnd);
    let mut tip = [0u16; 128];
    for (dst, ch) in tip
        .iter_mut()
        .zip("zhiyin · 点击打开，右键显示菜单".encode_utf16())
    {
        *dst = ch;
    }
    data.szTip = tip;
    data.uFlags = NIF_TIP | NIF_SHOWTIP;
    unsafe {
        // Also verify that a hidden window will be reachable before hiding it.
        if Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
            return true;
        }
        // build.rs emits a single 64 px icon after the 6+16 byte ICO header.
        let ico = include_bytes!(concat!(env!("OUT_DIR"), "/lilt.ico"));
        let Ok(icon) = CreateIconFromResourceEx(
            &ico[22..],
            true,
            0x0003_0000,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        ) else {
            return false;
        };
        data.hIcon = icon;
        data.uFlags |= NIF_ICON | NIF_MESSAGE;
        data.uCallbackMessage = CALLBACK;
        let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        let _ = DestroyIcon(icon);
        if added {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
        added
    }
}

pub(crate) struct Tray(HWND);

impl Tray {
    pub(crate) fn attach(hwnd: HWND) -> Option<Self> {
        if cfg!(feature = "preview") {
            return None;
        }
        unsafe {
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if created == 0
                || !SetWindowSubclass(hwnd, Some(callback), SUBCLASS, created as usize).as_bool()
            {
                return None;
            }
        }
        // If Explorer isn't ready, try again when its taskbar is created.
        publish(hwnd);
        Some(Self(hwnd))
    }

    pub(crate) fn hide(&self) -> bool {
        hide(self.0)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.0, Some(callback), SUBCLASS);
            let _ = Shell_NotifyIconW(NIM_DELETE, &identity(self.0));
        }
    }
}

fn hide(hwnd: HWND) -> bool {
    if !publish(hwnd) {
        return false;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    true
}

fn restore(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn popup(hwnd: HWND, anchor: Option<POINT>) {
    unsafe {
        let mut point = anchor.unwrap_or(POINT { x: -1, y: -1 });
        if point.x == -1 && point.y == -1 && GetCursorPos(&mut point).is_err() {
            return;
        }
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("打开 zhiyin"));
        let _ = SetMenuDefaultItem(menu, 1, 0);
        if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("收进托盘"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("退出 zhiyin"));
        let _ = SetForegroundWindow(hwnd);
        let action = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_WORKAREA,
            point.x,
            point.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        // Required by TrackPopupMenu for a notification-area menu to dismiss.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        match action {
            1 => restore(hwnd),
            2 => {
                hide(hwnd);
            }
            3 => {
                // Route through Tao's regular CloseRequested / session cleanup.
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    created: usize,
) -> LRESULT {
    match msg {
        CALLBACK => {
            // Version 4 encodes the action and icon ID in the two words of
            // lParam. Older shells send the ID in wParam and use mouse events.
            let action = lp.0 as u16 as u32;
            let icon = (lp.0 as u32) >> 16;
            if icon == ICON_ID {
                match action {
                    NIN_SELECT | NIN_KEYSELECT => restore(hwnd),
                    WM_CONTEXTMENU => popup(
                        hwnd,
                        Some(POINT {
                            x: wp.0 as i16 as i32,
                            y: (wp.0 >> 16) as i16 as i32,
                        }),
                    ),
                    _ => {}
                }
            } else if icon == 0 && wp.0 == ICON_ID as usize {
                match action {
                    WM_LBUTTONUP => restore(hwnd),
                    WM_RBUTTONUP => popup(hwnd, None),
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_SIZE if wp.0 == SIZE_MINIMIZED as usize => {
            // Let the native minimize complete before suppressing its taskbar entry.
            let _ = PostMessageW(Some(hwnd), HIDE_IF_MINIMIZED, WPARAM(0), LPARAM(0));
        }
        HIDE_IF_MINIMIZED => {
            if IsIconic(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() {
                hide(hwnd);
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(callback), SUBCLASS);
            let _ = Shell_NotifyIconW(NIM_DELETE, &identity(hwnd));
        }
        _ if msg == created as u32 => {
            if !publish(hwnd) && !IsWindowVisible(hwnd).as_bool() {
                // Don't strand a hidden app if Explorer cannot restore the icon.
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

#[cfg(all(test, not(feature = "preview")))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows shell and briefly adds a tray icon"]
    fn register_restore_remove_without_audio() -> windows::core::Result<()> {
        unsafe {
            // A hidden native window only. Never start Lilt, audio or WebView2.
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Lilt tray smoke test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            let tray = Tray::attach(hwnd).expect("install notification callback");
            let data = identity(hwnd);
            assert!(Shell_NotifyIconW(NIM_MODIFY, &data).as_bool());
            assert!(tray.hide() && !IsWindowVisible(hwnd).as_bool());
            assert!(Shell_NotifyIconW(NIM_DELETE, &data).as_bool());
            let created = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = SendMessageW(hwnd, created, None, None);
            assert!(Shell_NotifyIconW(NIM_MODIFY, &data).as_bool());
            assert!(!IsWindowVisible(hwnd).as_bool());
            drop(tray);
            assert!(!Shell_NotifyIconW(NIM_MODIFY, &data).as_bool());
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }
}
