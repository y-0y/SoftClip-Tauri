//! A hidden top-level tool window on the Tauri UI thread receives Win32
//! broadcasts, including Explorer restarts. It never runs a second message loop.
use super::{
    Clipboard, Target,
    intent::{self, IntentHandle, IntentMonitor, IntentSnapshot},
    sequence, shell,
};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, OnceCell, RefCell},
    fs::{File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        },
        System::{
            DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::*,
            Threading::*,
        },
        UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
            },
            Shell::NIN_SELECT,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PWSTR, w},
};

pub enum Event {
    Open,
    Hotkey(Option<Target>),
    Toggle,
    Settings,
    Storage,
    Exit,
    Locked(bool),
    Changed {
        seq: u32,
        at: u64,
        snapshot: IntentSnapshot,
    },
}

pub(super) struct OwnedHandle(pub HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wake_event(root: &Path) -> io::Result<OwnedHandle> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let token = OwnedHandle(token);
        // Aligned TOKEN_USER followed by the variable-sized user SID.
        let mut buffer = [0usize; 128];
        let mut len = 0;
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut len,
        )?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.0.cast())));
        let hash = format!("{:X}", Sha256::digest(sid.as_bytes()));
        // Match the 0.2 wake name only if explicitly running against its root.
        let prefix = if root
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("SoftClip"))
        {
            "SoftClip"
        } else if cfg!(feature = "trial") {
            "SoftClip.Trial"
        } else {
            "SoftClip.Rust"
        };
        let name = format!("Local\\{prefix}.Wake.{}", &hash[..24]);
        Ok(OwnedHandle(CreateEventW(
            None,
            false,
            false,
            &HSTRING::from(name),
        )?))
    }
}

fn session_locked() -> bool {
    unsafe {
        let mut buf = PWSTR::null();
        let mut len = 0;
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut len,
        )
        .is_err()
            || buf.is_null()
        {
            return true;
        }
        let mut locked = true;
        if len as usize >= size_of::<WTSINFOEXW>() {
            let info = &*buf.0.cast::<WTSINFOEXW>();
            if info.Level == 1 {
                let level = info.Data.WTSInfoExLevel1;
                locked = level.SessionState != WTSActive
                    || level.SessionFlags as u32 != WTS_SESSIONSTATE_UNLOCK;
            }
        }
        WTSFreeMemory(buf.0.cast());
        locked
    }
}

// The callback may pump messages (e.g. TrackPopupMenu). Never leave a RefCell
// borrowed across a Win32 call or retain a pointer from an untrusted message.
thread_local! { static ACTIVE:RefCell<Weak<Bridge>> = const { RefCell::new(Weak::new()) }; }

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Bridge {
    window: Window,
    wake: OwnedHandle,
    _lock: File,
    clipboard: Clipboard,
    intent: IntentHandle,
    monitor: RefCell<Option<IntentMonitor>>,
    previous: Cell<u32>,
    hotkey: Cell<i32>,
    menu: RefCell<shell::Menu>,
    callback: OnceCell<Box<dyn Fn(Event)>>,
    taskbar_created: u32,
    tray_active: Cell<bool>,
}

pub struct Platform(Rc<Bridge>);

impl Platform {
    pub fn acquire(root: &Path) -> io::Result<Option<Self>> {
        std::fs::create_dir_all(root)?;
        let wake = wake_event(root)?;
        let lock = match OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .share_mode(0)
            .open(root.join("run.lock"))
        {
            Ok(file) => file,
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => {
                unsafe {
                    SetEvent(wake.0)?;
                }
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let window = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: w!("SoftClip.Rust.Bridge"),
                lpfnWndProc: Some(window_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            Window(CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("SoftClip"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )?)
        };
        let intent = IntentHandle::default();
        let clipboard = Clipboard::new(window.0, intent.clone())?;
        let bridge = Rc::new(Bridge {
            window,
            wake,
            _lock: lock,
            clipboard,
            intent,
            monitor: RefCell::new(None),
            previous: Cell::new(sequence()),
            hotkey: Cell::new(0),
            menu: Default::default(),
            callback: OnceCell::new(),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            tray_active: Cell::new(false),
        });
        ACTIVE.with(|slot| slot.replace(Rc::downgrade(&bridge)));
        Ok(Some(Self(bridge)))
    }

    /// Enqueue work in the controller; the callback runs inside a native window procedure.
    pub fn start(&self, callback: impl Fn(Event) + 'static) -> io::Result<()> {
        let b = &self.0;
        let hwnd = b.window.0;
        b.callback
            .set(Box::new(callback))
            .map_err(|_| io::Error::other("重复启动"))?;
        unsafe {
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)?;
            AddClipboardFormatListener(hwnd)?;
            if SetTimer(Some(hwnd), 1, 500, None) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        b.lock(session_locked());
        *b.monitor.borrow_mut() = IntentMonitor::start(&b.intent);
        b.refresh_tray(true);
        if !b.tray_active.get() {
            return Err(io::Error::other("无法创建托盘图标"));
        }
        Ok(())
    }

    pub fn clipboard(&self) -> Clipboard {
        self.0.clipboard.clone()
    }

    pub fn notice(&self, msg: &str) {
        shell::notice(self.0.window.0, msg)
    }

    pub fn update(&self, ever: bool, recording: bool, status: &str) {
        let b = &self.0;
        let recording = ever && recording;
        let mut menu = b.menu.borrow_mut();
        if menu.recording != recording {
            b.clipboard.set_recording(recording);
            b.previous.set(sequence());
        }
        b.intent.set_tracking(recording && !b.clipboard.locked());
        menu.ever = ever;
        menu.recording = recording;
        if menu.status != status {
            menu.status = status.to_owned();
            drop(menu);
            if b.tray_active.get() {
                b.refresh_tray(false)
            }
        }
    }

    pub fn change_key(&self, key: &str, save: impl FnOnce() -> bool) -> Result<(), &'static str> {
        let (label, mods, vk) =
            crate::prefs::shortcut(key).map_err(|_| "请使用两个或三个修饰键加字母")?;
        let b = &self.0;
        let hwnd = b.window.0;
        let old = b.hotkey.get();
        let changing = old == 0 || b.menu.borrow().shortcut != label;
        let new = if old == 1 { 2 } else { 1 };
        if changing
            && unsafe {
                RegisterHotKey(Some(hwnd), new, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk)
            }
            .is_err()
        {
            return Err("快捷键不可用或已被占用，可从托盘打开");
        }
        if !save() {
            if changing {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), new);
                }
            }
            return Err("无法保存设置，快捷键未改变");
        }
        if changing {
            b.hotkey.set(new);
            b.menu.borrow_mut().shortcut = label;
            if old != 0 {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), old);
                }
            }
        }
        Ok(())
    }
}

impl Bridge {
    fn emit(&self, event: Event) {
        if let Some(callback) = self.callback.get() {
            callback(event)
        }
    }

    fn lock(&self, locked: bool) {
        self.clipboard.set_locked(locked);
        self.intent
            .set_tracking(!locked && self.menu.borrow().recording);
        self.previous.set(sequence());
        self.emit(Event::Locked(locked));
    }

    fn refresh_tray(&self, add: bool) {
        let status = self.menu.borrow().status.clone();
        self.tray_active
            .set(shell::tray(self.window.0, &status, add))
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let hwnd = self.window.0;
        match msg {
            WM_CLIPBOARDUPDATE => {
                let seq = sequence();
                if self.previous.replace(seq) != seq && self.clipboard.observe(seq) {
                    let at = intent::now_ms();
                    let snapshot = self.intent.snapshot();
                    self.emit(Event::Changed { seq, at, snapshot })
                }
            }
            WM_HOTKEY
                if w.0 != 0 && w.0 == self.hotkey.get() as usize && !self.clipboard.locked() =>
            {
                self.emit(Event::Hotkey(Target::current()))
            }
            WM_WTSSESSION_CHANGE => match w.0 as u32 {
                WTS_SESSION_LOCK
                | WTS_SESSION_LOGOFF
                | WTS_REMOTE_DISCONNECT
                | WTS_CONSOLE_DISCONNECT => self.lock(true),
                WTS_SESSION_UNLOCK | WTS_REMOTE_CONNECT | WTS_CONSOLE_CONNECT => {
                    self.lock(session_locked())
                }
                _ => {}
            },
            WM_ENDSESSION if w.0 != 0 => {
                self.lock(true);
                self.emit(Event::Exit)
            }
            WM_CLOSE => self.emit(Event::Exit),
            WM_TIMER if w.0 == 1 => {
                if !self.tray_active.get() {
                    self.refresh_tray(true)
                }
                if unsafe { WaitForSingleObject(self.wake.0, 0) } == WAIT_OBJECT_0
                    && !self.clipboard.locked()
                {
                    self.emit(Event::Open)
                }
            }
            shell::TRAY if !self.clipboard.locked() && (l.0 >> 16) == 1 => {
                let action = (l.0 & 0xffff) as u32;
                // Version 4 sends NIN_SELECT or NIN_KEYSELECT (NIN_SELECT | NINF_KEY).
                if action == NIN_SELECT || action == NIN_SELECT | 1 {
                    self.emit(Event::Open)
                } else if action == WM_CONTEXTMENU {
                    let point = POINT {
                        x: w.0 as i16 as i32,
                        y: (w.0 >> 16) as i16 as i32,
                    };
                    let menu = self.menu.borrow().clone();
                    match shell::popup(hwnd, point, &menu) {
                        Ok(Some(event)) if !self.clipboard.locked() => self.emit(event),
                        Err(_) => shell::notice(hwnd, "无法打开托盘菜单"),
                        _ => {}
                    }
                }
            }
            _ if msg != 0 && msg == self.taskbar_created => self.refresh_tray(true),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.clipboard.set_locked(true);
        self.intent.set_tracking(false);
        self.monitor.borrow_mut().take();
        let hwnd = self.window.0;
        unsafe {
            let _ = KillTimer(Some(hwnd), 1);
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = WTSUnRegisterSessionNotification(hwnd);
            if self.hotkey.get() != 0 {
                let _ = UnregisterHotKey(Some(hwnd), self.hotkey.get());
            }
            shell::remove(hwnd);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let bridge = ACTIVE
        .try_with(|slot| slot.borrow().upgrade())
        .ok()
        .flatten();
    if let Some(bridge) = bridge
        && bridge.window.0 == hwnd
        && let Some(result) = bridge.message(msg, w, l)
    {
        return result;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
