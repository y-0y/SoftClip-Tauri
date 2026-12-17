//! Clipboard access runs on the worker, never inside WM_CLIPBOARDUPDATE.
use super::{
    codec,
    formats::{DIB, DIB_V5, Formats, TEXT},
    gate::Gate,
    intent::{IntentHandle, IntentSnapshot},
    native::OwnedHandle,
    target::{Target, owner},
};
use crate::store::Payload;
use std::{sync::Arc, time::Duration};
use windows::{
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            DataExchange::*,
            Memory::*,
            Threading::{
                OpenProcess, OpenProcessToken, PROCESS_NAME_FORMAT,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::GetForegroundWindow,
    },
    core::{HSTRING, PWSTR},
};

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

struct Shared {
    hwnd: isize,
    gate: Gate,
    formats: Formats,
    intent: IntentHandle,
}

#[derive(Clone)]
pub struct Clipboard(Arc<Shared>);

impl Clipboard {
    pub(super) fn new(hwnd: HWND, intent: IntentHandle) -> std::io::Result<Self> {
        let format = |name: &str| {
            let code = unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) };
            if code == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(code)
            }
        };
        Ok(Self(Arc::new(Shared {
            hwnd: hwnd.0 as isize,
            gate: Gate::default(),
            formats: Formats {
                own: format("SoftClip.Internal.v1")?,
                exclude: format("ExcludeClipboardContentFromMonitorProcessing")?,
                ignore: format("Clipboard Viewer Ignore")?,
                history: format("CanIncludeInClipboardHistory")?,
                cloud: format("CanUploadToCloudClipboard")?,
                file: [
                    format("FileGroupDescriptor")?,
                    format("FileGroupDescriptorW")?,
                    format("FileContents")?,
                ],
                png: [format("PNG")?, format("image/png")?],
            },
            intent,
        })))
    }

    pub fn locked(&self) -> bool {
        self.0.gate.locked()
    }
    pub(super) fn set_locked(&self, locked: bool) {
        self.0.gate.set_locked(locked)
    }
    pub(super) fn set_recording(&self, on: bool) {
        self.0.gate.set_recording(on)
    }
    pub(super) fn observe(&self, seq: u32) -> bool {
        self.0.gate.observe(seq)
    }

    fn open(&self, valid: impl Fn() -> bool) -> Option<Open> {
        for delay in [0, 20, 60] {
            std::thread::sleep(Duration::from_millis(delay));
            if self.locked() || !valid() {
                return None;
            }
            if unsafe { OpenClipboard(Some(HWND(self.0.hwnd as _))) }.is_ok() {
                return Some(Open);
            }
        }
        None
    }

    pub fn capture(
        &self,
        seq: u32,
        event_ms: u64,
        snapshot: IntentSnapshot,
        exclusions: &[String],
    ) -> Option<Payload> {
        let fmt = &self.0.formats;
        let valid = || self.0.gate.accepts(seq) && sequence() == seq;
        // Wait briefly so transient save->copy->restore probes are superseded before reading.
        let mut remaining = snapshot.settle_ms(event_ms);
        while remaining > 0 {
            if !valid() {
                return None;
            }
            let step = remaining.min(55);
            std::thread::sleep(Duration::from_millis(step));
            remaining -= step;
        }
        let opened = self.open(valid)?;
        if !valid() || !allowed_owner(exclusions) {
            return None;
        }
        let format = fmt.select(has, || opened.read(fmt.history, 64))?;
        let is_image = format != TEXT;
        let elevated = !is_image && is_elevated_context();
        if !snapshot.should_capture(event_ms, self.0.intent.post_settle(), is_image, elevated) {
            return None;
        }
        let cap = match format {
            TEXT => codec::MAX_TEXT_BUFFER,
            DIB | DIB_V5 => codec::MAX_DIB,
            _ => codec::MAX_PNG,
        };
        if !valid() {
            return None;
        }
        let bytes = opened.read(format, cap)?;
        drop(opened);
        if !valid() {
            return None;
        }
        let payload = if format == TEXT {
            codec::read_text(&bytes)
        } else {
            codec::read_image(&bytes, fmt.png.contains(&format))
        }?;
        valid().then_some(payload)
    }

    pub fn write(&self, payload: &Payload, valid: impl Fn() -> bool) -> Option<u32> {
        if !valid() || self.locked() {
            return None;
        }
        let fmt = &self.0.formats;
        // Allocate and validate *all* representations before touching the clipboard.
        let mut blocks = vec![
            Block::new(fmt.own, &1u32.to_le_bytes())?,
            Block::new(fmt.exclude, &1u32.to_le_bytes())?,
            Block::new(fmt.history, &[0; 4])?,
            Block::new(fmt.cloud, &[0; 4])?,
        ];
        if payload.width == 0 {
            blocks.push(Block::new(TEXT, &codec::write_text(&payload.data)?)?);
        } else {
            let dib = codec::prepare_dib(payload)?;
            blocks.push(Block::new(fmt.png[0], &payload.data)?);
            blocks.push(Block::new(DIB_V5, &dib)?);
        }
        let opened = self.open(&valid)?;
        if self.locked() || !valid() {
            return None;
        }
        unsafe { EmptyClipboard().ok()? };
        // Once started, publish only once and synchronously, markers first.
        for block in blocks {
            block.publish()?;
        }
        let seq = sequence();
        self.0.gate.wrote(seq);
        opened.close()?;

        (seq != 0).then_some(seq)
    }

    pub fn paste(&self, target: Target, written: u32, valid: impl Fn() -> bool) -> bool {
        // Consume paste eligibility even on failure. The same clipboard write
        // must never cause a second keyboard attempt after fallback.
        self.0.gate.take_paste(written)
            && target.paste(written, || self.0.gate.owns(written) && valid())
    }
}

fn has(format: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(format).is_ok() }
}

fn allowed_owner(exclusions: &[String]) -> bool {
    let Ok(hwnd) = (unsafe { GetClipboardOwner() }) else {
        return exclusions.is_empty();
    };
    let (pid, thread) = owner(hwnd);
    if pid == 0 || thread == 0 {
        return exclusions.is_empty();
    }
    if pid == std::process::id() {
        return false;
    }
    if exclusions.is_empty() {
        return true;
    }
    let Some(name) = process_name(pid) else {
        return false;
    };
    !exclusions.iter().any(|item| item.to_lowercase() == name) && owner(hwnd) == (pid, thread)
}

fn is_elevated_context() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if !fg.is_invalid() && is_process_elevated(owner(fg).0) {
        return true;
    }
    if let Ok(clip_owner) = unsafe { GetClipboardOwner() }
        && !clip_owner.is_invalid()
        && is_process_elevated(owner(clip_owner).0)
    {
        return true;
    }
    false
}

fn is_process_elevated(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    unsafe {
        let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(_) => return GetLastError() == ERROR_ACCESS_DENIED,
        };
        let process = OwnedHandle(handle);
        let mut token = HANDLE::default();
        if OpenProcessToken(process.0, TOKEN_QUERY, &mut token).is_err() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let token = OwnedHandle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let len = size_of::<TOKEN_ELEVATION>() as u32;
        if GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            len,
            &mut size,
        )
        .is_err()
        {
            return false;
        }
        size == len && elevation.TokenIsElevated != 0
    }
}

fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let process = OwnedHandle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut path = vec![0u16; 32768];
        let mut size = path.len() as u32;
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )
        .ok()?;
        let path = String::from_utf16(&path[..size as usize]).ok()?;
        Some(
            std::path::Path::new(&path)
                .file_name()?
                .to_str()?
                .to_lowercase(),
        )
    }
}

struct Open;

impl Open {
    fn read(&self, format: u32, cap: usize) -> Option<Vec<u8>> {
        unsafe {
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(h);
            if size == 0 || size > cap {
                return None;
            }
            let ptr = GlobalLock(h);
            if ptr.is_null() {
                return None;
            }
            // The producer owns this allocation. Copy only while the clipboard
            // is open and the HGLOBAL is locked, never free it.
            let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(h);
            Some(bytes)
        }
    }
    fn close(self) -> Option<()> {
        std::mem::forget(self);
        unsafe { CloseClipboard().ok() }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct Block(u32, HGLOBAL);
impl Block {
    fn new(format: u32, bytes: &[u8]) -> Option<Self> {
        unsafe {
            let block = Self(
                format,
                GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).ok()?,
            );
            let ptr = GlobalLock(block.1);
            if ptr.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
            let _ = GlobalUnlock(block.1);
            Some(block)
        }
    }

    fn publish(self) -> Option<()> {
        unsafe {
            SetClipboardData(self.0, Some(HANDLE(self.1.0))).ok()?;
        }
        // Win32 takes ownership on success only.
        std::mem::forget(self);
        Some(())
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.1));
        }
    }
}
