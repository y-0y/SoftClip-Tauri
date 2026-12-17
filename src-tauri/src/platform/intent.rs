//! Distinguishes explicit user copies from programmatic clipboard writes
//! (selection-assistant synthetic Ctrl+C, copy-on-select drags, voice-input
//! paste injection, and transient probe-and-restore sequences).
//!
//! Only monotonic timestamps of coarse copy-related gestures are kept in memory;
//! typed text, window titles, and pointer coordinates are never retained.
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

const COPY_WINDOW_MS: u64 = 2_000;
const CLICK_WINDOW_MS: u64 = 2_000;
const CONTEXT_MENU_WINDOW_MS: u64 = 1_500;
const MENU_MNEMONIC_WINDOW_MS: u64 = 5_000;
const ENTER_WINDOW_MS: u64 = 1_500;
const INJECTED_COPY_SUPPRESS_MS: u64 = 1_200;
const INJECTED_PASTE_PRE_MS: u64 = 50;
const MOUSEDOWN_CLICK_PRE_MS: u64 = 200;
const MOUSEDOWN_CLICK_POST_MS: u64 = 250;
pub(super) const DRAG_THRESHOLD_PX: i32 = 12;

static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Monotonic millisecond clock starting at 1 so 0 strictly means "never".
pub fn now_ms() -> u64 {
    let origin = EPOCH.get_or_init(Instant::now);
    origin.elapsed().as_millis() as u64 + 1
}

fn recent(now: u64, stamp: u64, window: u64) -> bool {
    stamp != 0 && now >= stamp && now - stamp <= window
}

/// Point-in-time view of input intent taken when `WM_CLIPBOARDUPDATE` arrives,
/// combined with post-settle signals observed before committing the record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntentSnapshot {
    pub hooks_active: bool,
    pub last_physical_copy_ms: u64,
    pub last_injected_copy_ms: u64,
    pub last_injected_paste_ms: u64,
    pub last_mouse_down_ms: u64,
    pub last_mouse_click_ms: u64,
    pub last_mouse_drag_ms: u64,
    pub last_context_menu_ms: u64,
    pub last_menu_mnemonic_ms: u64,
    pub last_enter_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostSettle {
    pub last_injected_paste_ms: u64,
    pub last_mouse_click_ms: u64,
    pub last_mouse_drag_ms: u64,
}

impl IntentSnapshot {
    pub fn has_physical_copy(&self, event_ms: u64) -> bool {
        recent(event_ms, self.last_physical_copy_ms, COPY_WINDOW_MS)
            && self.last_physical_copy_ms >= self.last_injected_copy_ms
    }

    pub fn settle_ms(&self, event_ms: u64) -> u64 {
        if self.has_physical_copy(event_ms) {
            50
        } else {
            220
        }
    }

    pub fn should_capture(
        &self,
        event_ms: u64,
        post: PostSettle,
        is_image: bool,
        elevated: bool,
    ) -> bool {
        let valid_click_ms = if self.last_mouse_click_ms >= self.last_mouse_drag_ms {
            self.last_mouse_click_ms
        } else {
            0
        };
        let mousedown_click_ms =
            if recent(event_ms, self.last_mouse_down_ms, MOUSEDOWN_CLICK_PRE_MS)
                && post.last_mouse_click_ms >= self.last_mouse_down_ms
                && post.last_mouse_click_ms >= post.last_mouse_drag_ms
                && post.last_mouse_click_ms.saturating_sub(event_ms) <= MOUSEDOWN_CLICK_POST_MS
            {
                post.last_mouse_click_ms
            } else {
                0
            };
        let last_manual_ms = self
            .last_physical_copy_ms
            .max(valid_click_ms)
            .max(mousedown_click_ms)
            .max(self.last_menu_mnemonic_ms)
            .max(self.last_context_menu_ms)
            .max(self.last_enter_ms);

        // 1. Suppress clipboard updates caused by software-injected Ctrl+C / Ctrl+Insert
        //    (and any immediate clipboard restoration that follows it).
        if self.hooks_active
            && recent(
                event_ms,
                self.last_injected_copy_ms,
                INJECTED_COPY_SUPPRESS_MS,
            )
            && last_manual_ms < self.last_injected_copy_ms
        {
            return false;
        }

        // 2. Images (screenshots, copied pictures) are allowed once injected copies are ruled out.
        if is_image {
            return true;
        }

        // 3. If low-level hooks are unavailable or UIPI prevents observing an elevated window,
        //    fail open so legitimate copies from elevated apps still work.
        if !self.hooks_active || elevated {
            return true;
        }

        // 4. Suppress voice-input / snippet-expander clipboard writes followed immediately by
        //    a software-injected Ctrl+V, unless backed by a real physical copy shortcut.
        let injected_paste = post.last_injected_paste_ms.max(self.last_injected_paste_ms);
        if injected_paste != 0
            && injected_paste >= event_ms.saturating_sub(INJECTED_PASTE_PRE_MS)
            && !self.has_physical_copy(event_ms)
        {
            return false;
        }

        // 5. Text capture requires a recent physical manual-copy gesture.
        self.has_physical_copy(event_ms)
            || recent(event_ms, self.last_menu_mnemonic_ms, COPY_WINDOW_MS)
            || recent(event_ms, valid_click_ms, CLICK_WINDOW_MS)
            || mousedown_click_ms != 0
            || recent(event_ms, self.last_context_menu_ms, CONTEXT_MENU_WINDOW_MS)
            || recent(event_ms, self.last_enter_ms, ENTER_WINDOW_MS)
    }
}

#[derive(Default)]
pub(super) struct IntentState {
    hooks_active: AtomicBool,
    tracking: AtomicBool,
    last_physical_copy_ms: AtomicU64,
    last_injected_copy_ms: AtomicU64,
    last_injected_paste_ms: AtomicU64,
    last_mouse_down_ms: AtomicU64,
    last_mouse_click_ms: AtomicU64,
    last_mouse_drag_ms: AtomicU64,
    last_context_menu_ms: AtomicU64,
    last_menu_mnemonic_ms: AtomicU64,
    last_enter_ms: AtomicU64,
}

impl IntentState {
    pub fn set_tracking(&self, active: bool) {
        self.tracking.store(active, Relaxed);
    }

    pub fn snapshot(&self) -> IntentSnapshot {
        IntentSnapshot {
            hooks_active: self.hooks_active.load(Relaxed),
            last_physical_copy_ms: self.last_physical_copy_ms.load(Relaxed),
            last_injected_copy_ms: self.last_injected_copy_ms.load(Relaxed),
            last_injected_paste_ms: self.last_injected_paste_ms.load(Relaxed),
            last_mouse_down_ms: self.last_mouse_down_ms.load(Relaxed),
            last_mouse_click_ms: self.last_mouse_click_ms.load(Relaxed),
            last_mouse_drag_ms: self.last_mouse_drag_ms.load(Relaxed),
            last_context_menu_ms: self.last_context_menu_ms.load(Relaxed),
            last_menu_mnemonic_ms: self.last_menu_mnemonic_ms.load(Relaxed),
            last_enter_ms: self.last_enter_ms.load(Relaxed),
        }
    }

    pub fn post_settle(&self) -> PostSettle {
        PostSettle {
            last_injected_paste_ms: self.last_injected_paste_ms.load(Relaxed),
            last_mouse_click_ms: self.last_mouse_click_ms.load(Relaxed),
            last_mouse_drag_ms: self.last_mouse_drag_ms.load(Relaxed),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct IntentHandle(Arc<IntentState>);

impl IntentHandle {
    pub fn set_tracking(&self, active: bool) {
        self.0.set_tracking(active);
    }

    pub fn snapshot(&self) -> IntentSnapshot {
        self.0.snapshot()
    }

    pub fn post_settle(&self) -> PostSettle {
        self.0.post_settle()
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{
        cell::RefCell,
        sync::mpsc,
        thread::{self, JoinHandle},
    };
    use windows::Win32::{
        Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    const LLMHF_INJECTED_MASK: u32 = 0x0000_0001 | 0x0000_0002;
    const MI_WP_SIGNATURE_MASK: usize = 0xFFFF_FF00;
    const MI_WP_SIGNATURE: usize = 0xFF51_5700;

    struct HookContext {
        state: Arc<IntentState>,
        phys_ctrl_l: bool,
        phys_ctrl_r: bool,
        phys_shift_l: bool,
        phys_shift_r: bool,
        phys_alt_l: bool,
        phys_alt_r: bool,
        lbtn_down: bool,
        lbtn_down_x: i32,
        lbtn_down_y: i32,
        prev_click_ms: u64,
        prev_click_x: i32,
        prev_click_y: i32,
        double_click_ms: u64,
    }

    impl HookContext {
        fn new(state: Arc<IntentState>) -> Self {
            let dbl = unsafe { GetDoubleClickTime() };
            Self {
                state,
                phys_ctrl_l: false,
                phys_ctrl_r: false,
                phys_shift_l: false,
                phys_shift_r: false,
                phys_alt_l: false,
                phys_alt_r: false,
                lbtn_down: false,
                lbtn_down_x: 0,
                lbtn_down_y: 0,
                prev_click_ms: 0,
                prev_click_x: 0,
                prev_click_y: 0,
                double_click_ms: u64::from(dbl).clamp(250, 800),
            }
        }

        fn ctrl_held(&self) -> bool {
            self.phys_ctrl_l
                || self.phys_ctrl_r
                || unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 }
        }

        fn shift_held(&self) -> bool {
            self.phys_shift_l
                || self.phys_shift_r
                || unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 }
        }

        fn alt_held(&self) -> bool {
            self.phys_alt_l || self.phys_alt_r || unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 }
        }

        fn on_key(&mut self, msg: u32, info: &KBDLLHOOKSTRUCT) {
            let injected = (info.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0)) != 0;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            let vk = VIRTUAL_KEY(info.vkCode as u16);

            // Always keep physical modifier state accurate, even while paused.
            if !injected && (down || up) {
                match vk {
                    VK_LCONTROL => self.phys_ctrl_l = down,
                    VK_RCONTROL => self.phys_ctrl_r = down,
                    VK_LSHIFT => self.phys_shift_l = down,
                    VK_RSHIFT => self.phys_shift_r = down,
                    VK_LMENU => self.phys_alt_l = down,
                    VK_RMENU => self.phys_alt_r = down,
                    _ => {}
                }
            }

            if !down || !self.state.tracking.load(Relaxed) {
                return;
            }
            let now = now_ms();
            if injected {
                if matches!(vk, VK_C | VK_X | VK_INSERT) {
                    self.state.last_injected_copy_ms.store(now, Relaxed);
                } else if vk == VK_V {
                    self.state.last_injected_paste_ms.store(now, Relaxed);
                }
                return;
            }

            let ctrl = self.ctrl_held();
            let shift = self.shift_held();
            let alt = self.alt_held();

            if ((ctrl || alt) && matches!(vk, VK_C | VK_X | VK_INSERT))
                || (shift && vk == VK_DELETE)
                || vk == VK_SNAPSHOT
            {
                self.state.last_physical_copy_ms.store(now, Relaxed);
            } else if vk == VK_APPS || (shift && vk == VK_F10) {
                self.state.last_context_menu_ms.store(now, Relaxed);
            } else if vk == VK_RETURN {
                self.state.last_enter_ms.store(now, Relaxed);
            } else if matches!(vk, VK_C | VK_X) {
                let menu_ms = self.state.last_context_menu_ms.load(Relaxed);
                if recent(now, menu_ms, MENU_MNEMONIC_WINDOW_MS) {
                    self.state.last_menu_mnemonic_ms.store(now, Relaxed);
                }
            }
        }

        fn on_mouse(&mut self, msg: u32, info: &MSLLHOOKSTRUCT) {
            if !self.state.tracking.load(Relaxed) {
                if msg == WM_LBUTTONUP {
                    self.lbtn_down = false;
                }
                return;
            }
            let touch_or_pen = (info.dwExtraInfo & MI_WP_SIGNATURE_MASK) == MI_WP_SIGNATURE;
            let software_injected = (info.flags & LLMHF_INJECTED_MASK) != 0 && !touch_or_pen;
            if software_injected {
                return;
            }
            let now = now_ms();
            match msg {
                WM_LBUTTONDOWN => {
                    self.lbtn_down = true;
                    self.lbtn_down_x = info.pt.x;
                    self.lbtn_down_y = info.pt.y;
                    self.state.last_mouse_down_ms.store(now, Relaxed);
                }
                WM_LBUTTONUP => {
                    let was_down = self.lbtn_down;
                    self.lbtn_down = false;
                    let dx = (info.pt.x - self.lbtn_down_x).abs();
                    let dy = (info.pt.y - self.lbtn_down_y).abs();
                    if was_down && dx <= DRAG_THRESHOLD_PX && dy <= DRAG_THRESHOLD_PX {
                        let same_spot = (info.pt.x - self.prev_click_x).abs() <= DRAG_THRESHOLD_PX
                            && (info.pt.y - self.prev_click_y).abs() <= DRAG_THRESHOLD_PX;
                        let is_multi_click =
                            same_spot && recent(now, self.prev_click_ms, self.double_click_ms);
                        self.prev_click_ms = now;
                        self.prev_click_x = info.pt.x;
                        self.prev_click_y = info.pt.y;
                        if is_multi_click {
                            // Double/triple-clicks select words/lines rather than clicking a Copy button.
                            self.state.last_mouse_drag_ms.store(now, Relaxed);
                        } else {
                            self.state.last_mouse_click_ms.store(now, Relaxed);
                        }
                    } else {
                        self.prev_click_ms = 0;
                        self.state.last_mouse_drag_ms.store(now, Relaxed);
                    }
                }
                WM_RBUTTONUP => {
                    self.state.last_context_menu_ms.store(now, Relaxed);
                }
                _ => {}
            }
        }
    }

    thread_local! {
        static HOOK_CTX: RefCell<Option<HookContext>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn keyboard_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l.0 != 0 {
            let info = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
            let _ = HOOK_CTX.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut()
                    && let Some(ctx) = slot.as_mut()
                {
                    ctx.on_key(w.0 as u32, info);
                }
            });
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }

    unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 && l.0 != 0 {
            let info = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
            let _ = HOOK_CTX.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut()
                    && let Some(ctx) = slot.as_mut()
                {
                    ctx.on_mouse(w.0 as u32, info);
                }
            });
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }

    pub(in crate::platform) struct IntentMonitor {
        thread_id: u32,
        join: Option<JoinHandle<()>>,
    }

    impl IntentMonitor {
        pub fn start(handle: &IntentHandle) -> Option<Self> {
            let state = Arc::clone(&handle.0);
            let (tx, rx) = mpsc::channel::<u32>();
            let join = thread::Builder::new()
                .name("softclip-intent".into())
                .spawn(move || {
                    let tid = unsafe { GetCurrentThreadId() };
                    let mut msg = MSG::default();
                    unsafe {
                        // Force message queue creation before exposing tid for WM_QUIT.
                        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
                    }
                    HOOK_CTX.with(|slot| {
                        *slot.borrow_mut() = Some(HookContext::new(Arc::clone(&state)))
                    });
                    let module = unsafe { GetModuleHandleW(None).ok().map(|h| HINSTANCE(h.0)) };
                    let kb = unsafe {
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0)
                    }
                    .ok();
                    let mouse =
                        unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) }.ok();
                    let active = kb.is_some() && mouse.is_some();
                    state.hooks_active.store(active, Relaxed);
                    let _ = tx.send(tid);
                    if active {
                        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {}
                    }
                    state.hooks_active.store(false, Relaxed);
                    if let Some(h) = kb {
                        unsafe {
                            let _ = UnhookWindowsHookEx(h);
                        }
                    }
                    if let Some(h) = mouse {
                        unsafe {
                            let _ = UnhookWindowsHookEx(h);
                        }
                    }
                    HOOK_CTX.with(|slot| slot.borrow_mut().take());
                })
                .ok()?;
            let thread_id = rx.recv().ok()?;
            Some(Self {
                thread_id,
                join: Some(join),
            })
        }
    }

    impl Drop for IntentMonitor {
        fn drop(&mut self) {
            if self.thread_id != 0 {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

#[cfg(windows)]
pub(super) use win::IntentMonitor;

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> IntentSnapshot {
        IntentSnapshot {
            hooks_active: true,
            ..Default::default()
        }
    }

    #[test]
    fn manual_ctrl_c_and_right_click_copy_are_allowed() {
        let ctrl_c = IntentSnapshot {
            last_physical_copy_ms: 1_000,
            ..active()
        };
        assert!(ctrl_c.has_physical_copy(1_020));
        assert_eq!(ctrl_c.settle_ms(1_020), 50);
        assert!(ctrl_c.should_capture(1_020, PostSettle::default(), false, false));

        // Drag to select text, then right-click -> click Copy.
        let menu_copy = IntentSnapshot {
            last_mouse_drag_ms: 1_000,
            last_context_menu_ms: 1_300,
            last_mouse_click_ms: 1_800,
            ..active()
        };
        assert!(menu_copy.should_capture(1_820, PostSettle::default(), false, false));

        // Right-click -> press C mnemonic.
        let mnemonic = IntentSnapshot {
            last_mouse_drag_ms: 1_000,
            last_context_menu_ms: 1_300,
            last_menu_mnemonic_ms: 1_700,
            ..active()
        };
        assert!(mnemonic.should_capture(1_720, PostSettle::default(), false, false));

        // Single click on an in-app Copy button.
        let button = IntentSnapshot {
            last_mouse_click_ms: 2_000,
            ..active()
        };
        assert!(button.should_capture(2_030, PostSettle::default(), false, false));

        // Mousedown-triggered Copy button whose LBUTTONUP finishes during settle window.
        let mousedown_button = IntentSnapshot {
            last_mouse_down_ms: 3_000,
            ..active()
        };
        let post = PostSettle {
            last_mouse_click_ms: 3_070,
            ..Default::default()
        };
        assert!(mousedown_button.should_capture(3_010, post, false, false));
    }

    #[test]
    fn drag_select_and_injected_selection_assistant_are_blocked() {
        // Pure drag-selection (e.g. copy-on-select or WM_COPY without Ctrl+C).
        let drag_only = IntentSnapshot {
            last_mouse_click_ms: 1_000, // earlier focus click
            last_mouse_drag_ms: 1_500,  // subsequent text drag invalidates earlier click
            ..active()
        };
        assert!(!drag_only.should_capture(1_520, PostSettle::default(), false, false));

        // Selection assistant injects synthetic Ctrl+C right after drag.
        let injected = IntentSnapshot {
            last_mouse_drag_ms: 2_000,
            last_injected_copy_ms: 2_030,
            ..active()
        };
        assert!(!injected.should_capture(2_045, PostSettle::default(), false, false));
        // Clipboard restoration 90ms later is also suppressed.
        assert!(!injected.should_capture(2_120, PostSettle::default(), false, false));

        // Selection assistant injects synthetic Ctrl+C right after a single/double click.
        let injected_after_click = IntentSnapshot {
            last_mouse_click_ms: 2_000,
            last_injected_copy_ms: 2_025,
            ..active()
        };
        assert!(!injected_after_click.should_capture(2_040, PostSettle::default(), false, false));

        // User explicitly clicks "Copy" on the assistant toolbar AFTER the probe -> allowed.
        let user_clicks_toolbar = IntentSnapshot {
            last_mouse_drag_ms: 2_000,
            last_injected_copy_ms: 2_025,
            last_mouse_click_ms: 2_600,
            ..active()
        };
        assert!(user_clicks_toolbar.should_capture(2_620, PostSettle::default(), false, false));
    }

    #[test]
    fn background_writes_and_voice_input_paste_injection_are_blocked() {
        // Silent background text write with no recent user gesture.
        let silent = active();
        assert!(!silent.should_capture(5_000, PostSettle::default(), false, false));

        // Voice input writes text to clipboard then injects Ctrl+V.
        let voice = IntentSnapshot {
            last_enter_ms: 4_800,
            ..active()
        };
        let post = PostSettle {
            last_injected_paste_ms: 5_020,
            ..Default::default()
        };
        assert!(!voice.should_capture(5_000, post, false, false));

        // Real physical Ctrl+C is still allowed even if an injected paste happens shortly after.
        let real_copy = IntentSnapshot {
            last_physical_copy_ms: 4_990,
            ..active()
        };
        assert!(real_copy.should_capture(5_000, post, false, false));
    }

    #[test]
    fn images_elevated_windows_and_inactive_hooks_still_capture() {
        // Screenshot drag produces an image -> allowed even after a drag.
        let screenshot_drag = IntentSnapshot {
            last_mouse_drag_ms: 3_000,
            ..active()
        };
        assert!(screenshot_drag.should_capture(3_050, PostSettle::default(), true, false));

        // Elevated (UIPI) window where hooks cannot see input -> allowed.
        let elevated = active();
        assert!(elevated.should_capture(5_000, PostSettle::default(), false, true));

        // Graceful fallback if hooks failed to install.
        let no_hooks = IntentSnapshot {
            hooks_active: false,
            ..Default::default()
        };
        assert!(no_hooks.should_capture(5_000, PostSettle::default(), false, false));
    }
}
