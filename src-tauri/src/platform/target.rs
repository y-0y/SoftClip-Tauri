//! Capture only on the explicit hotkey. No input hooks, retries, elevation
//! or attaching to another process's input queue.
use super::{native::OwnedHandle, sequence};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{FILETIME, HANDLE, HWND},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{
        GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    window: isize,
    focus: isize,
    pid: u32,
    thread: u32,
    created: u64,
}

pub(super) fn owner(window: HWND) -> (u32, u32) {
    let mut id = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    (id, thread)
}

fn identity(pid: u32) -> Option<u64> {
    unsafe {
        let process = OwnedHandle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        GetProcessTimes(process.0, &mut created, &mut exit, &mut kernel, &mut user).ok()?;
        let mut token = HANDLE::default();
        OpenProcessToken(process.0, TOKEN_QUERY, &mut token).ok()?;
        let token = OwnedHandle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let len = size_of::<TOKEN_ELEVATION>() as u32;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            len,
            &mut size,
        )
        .ok()?;
        (size == len && elevation.TokenIsElevated == 0)
            .then_some((created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64)
    }
}

impl Target {
    pub(super) fn hwnd(self) -> HWND {
        HWND(self.window as _)
    }

    pub(super) fn current() -> Option<Self> {
        unsafe {
            let top = GetForegroundWindow();
            if top.is_invalid() {
                return None;
            }
            let (pid, thread) = owner(top);
            if pid == 0 || pid == std::process::id() || thread == 0 {
                return None;
            }
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(thread, &mut gui).ok()?;
            let focus = gui.hwndFocus;
            if gui.hwndActive != top
                || focus.is_invalid()
                || !gui.hwndMenuOwner.is_invalid()
                || !gui.hwndMoveSize.is_invalid()
                || !gui.hwndCapture.is_invalid()
                || !IsWindowEnabled(top).as_bool()
                || !IsWindowVisible(top).as_bool()
                || IsIconic(top).as_bool()
                || !IsWindowEnabled(focus).as_bool()
                || !IsWindowVisible(focus).as_bool()
                || (focus != top && !IsChild(top, focus).as_bool())
                || owner(focus) != (pid, thread)
            {
                return None;
            }
            let created = identity(pid)?;
            (GetForegroundWindow() == top).then_some(Self {
                window: top.0 as _,
                focus: focus.0 as _,
                pid,
                thread,
                created,
            })
        }
    }

    pub(super) fn paste(self, written: u32, valid: impl Fn() -> bool) -> bool {
        let still_valid = || written != 0 && valid() && sequence() == written;
        let started = Instant::now();
        let mut requested = false;
        let mut seen = false;
        let top = self.hwnd();
        while started.elapsed() < Duration::from_millis(650) && still_valid() {
            unsafe {
                let foreground = GetForegroundWindow();
                if foreground == top {
                    seen = true;
                    if released() {
                        let keys = [
                            key(VK_CONTROL, false),
                            key(VK_V, false),
                            key(VK_V, true),
                            key(VK_CONTROL, true),
                        ];
                        if Self::current() != Some(self)
                            || !released()
                            || !still_valid()
                            || GetForegroundWindow() != top
                        {
                            return false;
                        }
                        // Windows has no atomic foreground-check-and-send. Never retry on a partial result.
                        return SendInput(&keys, size_of::<INPUT>() as i32) == keys.len() as u32;
                    }
                } else if seen {
                    return false;
                } else if !foreground.is_invalid() {
                    if owner(foreground).0 != std::process::id() {
                        return false;
                    }
                    if !requested {
                        if owner(top) != (self.pid, self.thread)
                            || identity(self.pid) != Some(self.created)
                            || !IsWindowVisible(top).as_bool()
                            || IsIconic(top).as_bool()
                            || GetForegroundWindow() != foreground
                            || !still_valid()
                            || !SetForegroundWindow(top).as_bool()
                        {
                            return false;
                        }
                        requested = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        false
    }
}

fn released() -> bool {
    [
        VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_RETURN, VK_V,
    ]
    .iter()
    .all(|key| unsafe { GetAsyncKeyState(key.0 as i32) >= 0 })
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    }
}
