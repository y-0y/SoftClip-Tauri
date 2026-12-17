use super::{Event, Target};
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::Com::*,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            HiDpi::*,
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Result, w},
};

pub(super) const TRAY: u32 = WM_APP + 11;
const TRAY_NAME: &str = if cfg!(feature = "trial") {
    "SoftClip 体验版"
} else {
    "SoftClip"
};

#[derive(Default, Clone)]
pub(super) struct Menu {
    pub ever: bool,
    pub recording: bool,
    pub shortcut: String,
    pub status: String,
}

fn label<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0; N];
    for (dst, word) in out[..N - 1].iter_mut().zip(s.encode_utf16()) {
        *dst = word
    }
    out
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

pub(super) fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
    }
}

pub(super) fn notice(hwnd: HWND, msg: &str) {
    let data = NOTIFYICONDATAW {
        uFlags: NIF_INFO,
        szInfoTitle: label(TRAY_NAME),
        szInfo: label(msg),
        dwInfoFlags: NIIF_INFO,
        ..tray_data(hwnd)
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

// Only the bundled, immutable multi-size icon is parsed here.
fn icon(size: i32) -> Option<HICON> {
    let ico = include_bytes!("../../assets/softclip.ico");
    let count = u16::from_le_bytes(ico[4..6].try_into().ok()?) as usize;
    let entry = ico[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .min_by_key(|e| {
            let width = if e[0] == 0 { 256 } else { e[0] as i32 };
            ((width - size).abs(), width < size)
        })?;
    let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    let off = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    unsafe {
        CreateIconFromResourceEx(
            ico.get(off..off + len)?,
            true,
            0x30000,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
        .ok()
    }
}

pub(super) fn tray(hwnd: HWND, status: &str, add: bool) -> bool {
    unsafe {
        let custom = icon(GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()));
        let mut data = NOTIFYICONDATAW {
            uFlags: NIF_TIP | NIF_MESSAGE | NIF_ICON | NIF_SHOWTIP,
            uCallbackMessage: TRAY,
            hIcon: custom.unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default()),
            szTip: label(&format!("{TRAY_NAME} · {status}")),
            ..tray_data(hwnd)
        };
        let ok = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &data).as_bool();
        if let Some(handle) = custom {
            let _ = DestroyIcon(handle);
        }
        if ok && add {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
                remove(hwnd);
                return false;
            }
        }
        ok
    }
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

pub(super) fn popup(hwnd: HWND, mut pt: POINT, menu: &Menu) -> Result<Option<Event>> {
    unsafe {
        let history = if menu.shortcut.is_empty() {
            "打开历史".to_owned()
        } else {
            format!("打开历史\t{}", menu.shortcut)
        };
        let pause = if !menu.ever {
            "启用记录…"
        } else if menu.recording {
            "暂停记录"
        } else {
            "恢复记录"
        };
        let m = Popup(CreatePopupMenu()?);
        for (id, text) in [
            (1, history.as_str()),
            (2, pause),
            (0, ""),
            (3, "设置"),
            (4, "存储位置"),
            (0, ""),
            (5, "退出 SoftClip"),
        ] {
            AppendMenuW(
                m.0,
                if id == 0 { MF_SEPARATOR } else { MF_STRING },
                id,
                &HSTRING::from(text),
            )?;
        }
        if pt.x == -1 && pt.y == -1 {
            GetCursorPos(&mut pt)?;
        }
        // Windows owns menu placement, keyboard, Esc, outside-click and contrast.
        // The owner must be foreground and receive a queued benign message after dismissal.
        if !SetForegroundWindow(hwnd).as_bool() {
            return Ok(None);
        }
        let command = TrackPopupMenu(
            m.0,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        Ok(match command {
            1 => Some(Event::Open),
            2 => Some(Event::Toggle),
            3 => Some(Event::Settings),
            4 => Some(Event::Storage),
            5 => Some(Event::Exit),
            _ => None,
        })
    }
}

pub fn place(target: Option<Target>, size: (i32, i32)) -> Option<(i32, i32, u32, u32)> {
    unsafe {
        let monitor = if let Some(target) = target {
            MonitorFromWindow(target.hwnd(), MONITOR_DEFAULTTONEAREST)
        } else {
            let mut point = POINT::default();
            GetCursorPos(&mut point).ok()?;
            MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut dpi, mut y) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).is_err() || dpi == 0 {
            dpi = GetDpiForSystem()
        }
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(
            &mut frame,
            WS_OVERLAPPEDWINDOW,
            false,
            WS_EX_WINDOWEDGE,
            dpi,
        )
        .ok()?;
        let work = info.rcWork;
        Some(super::placement::fit(
            (work.left, work.top, work.right, work.bottom),
            (frame.right - frame.left, frame.bottom - frame.top),
            dpi,
            size,
        ))
    }
}

pub struct Colors {
    pub background: u32,
    pub text: u32,
    pub selected: u32,
    pub selected_text: u32,
}

pub fn colors() -> Option<Colors> {
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            Default::default(),
        )
        .ok()?;
        if !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
            return None;
        }
        let argb = |index| {
            let [r, g, b, _] = GetSysColor(index).to_le_bytes();
            u32::from_be_bytes([255, r, g, b])
        };
        Some(Colors {
            background: argb(COLOR_WINDOW),
            text: argb(COLOR_WINDOWTEXT),
            selected: argb(COLOR_HIGHLIGHT),
            selected_text: argb(COLOR_HIGHLIGHTTEXT),
        })
    }
}

pub fn choose_folder() -> Option<PathBuf> {
    pick(false)
}
pub fn choose_png() -> Option<PathBuf> {
    pick(true).filter(|p| {
        p.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    })
}
fn pick(save: bool) -> Option<PathBuf> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        // Release COM objects before balancing the successful CoInitializeEx.
        let path = (|| {
            let picker: IFileDialog = if save {
                let dialog: IFileSaveDialog =
                    CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                dialog
                    .SetFileTypes(&[Common::COMDLG_FILTERSPEC {
                        pszName: w!("PNG 图片"),
                        pszSpec: w!("*.png"),
                    }])
                    .ok()?;
                dialog.SetDefaultExtension(w!("png")).ok()?;
                dialog.SetFileName(w!("SoftClip.png")).ok()?;
                dialog
                    .SetOptions(
                        dialog.GetOptions().ok()?
                            | FOS_OVERWRITEPROMPT
                            | FOS_FORCEFILESYSTEM
                            | FOS_DONTADDTORECENT,
                    )
                    .ok()?;
                dialog.into()
            } else {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                dialog
                    .SetOptions(
                        dialog.GetOptions().ok()?
                            | FOS_PICKFOLDERS
                            | FOS_FORCEFILESYSTEM
                            | FOS_PATHMUSTEXIST
                            | FOS_DONTADDTORECENT,
                    )
                    .ok()?;
                dialog
                    .SetTitle(w!("选择存放 SoftClip History 的上级目录"))
                    .ok()?;
                dialog.into()
            };
            picker.Show(Some(GetActiveWindow())).ok()?;
            let path = picker
                .GetResult()
                .ok()?
                .GetDisplayName(SIGDN_FILESYSPATH)
                .ok()?;
            let result = OsString::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            Some(PathBuf::from(result))
        })();
        CoUninitialize();
        path
    }
}

/// A transient null foreground (e.g. during Alt+Tab) is not this process.
pub fn is_foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow().0 as isize == hwnd }
}

pub fn foreground_ours() -> bool {
    let window = unsafe { GetForegroundWindow() };
    !window.is_invalid() && super::target::owner(window).0 == std::process::id()
}

/// Follow the per-user *application* preference, not the taskbar tint.
/// A missing or unexpected value falls back to light. System contrast colors
/// take precedence over this convention.
pub fn prefers_dark() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    result.is_ok() && size == size_of::<u32>() as u32 && light == 0
}

use webview2_com::{CapturePreviewCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::core::Interface;

pub fn configure_webview(view: tauri::webview::PlatformWebview) -> Result<()> {
    unsafe {
        let settings = view.controller().CoreWebView2()?.Settings()?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        let forms = settings.cast::<ICoreWebView2Settings4>()?;
        forms.SetIsGeneralAutofillEnabled(false)?;
        forms.SetIsPasswordAutosaveEnabled(false)
    }
}

pub fn snapshot(
    view: tauri::webview::PlatformWebview,
    path: PathBuf,
    done: impl FnOnce(bool) + 'static,
) -> Result<()> {
    unsafe {
        let stream = SHCreateStreamOnFileEx(
            &HSTRING::from(path.as_os_str()),
            (STGM_WRITE | STGM_CREATE | STGM_SHARE_EXCLUSIVE).0,
            0,
            true,
            None,
        )?;
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            done(result.is_ok());
            Ok(())
        }));
        view.controller().CoreWebView2()?.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    }
}
