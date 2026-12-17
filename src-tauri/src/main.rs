#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use anyhow::{Context, Result};
use std::path::PathBuf;

struct Options {
    preview: bool,
    view: String,
    theme: String,
    size: Option<(u32, u32)>,
    snapshot: Option<PathBuf>,
}

impl Options {
    fn from_args() -> Result<Self> {
        let mut options = Self {
            preview: cfg!(feature = "preview-only"),
            view: "history".into(),
            theme: "system".into(),
            size: None,
            snapshot: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--preview" => options.preview = true,
                "--settings" => options.view = "settings".into(),
                "--storage" => options.view = "storage".into(),
                "--view" => options.view = args.next().context("--view requires a fixture name")?,
                "--theme" => {
                    options.theme = args
                        .next()
                        .context("--theme requires light, dark or high-contrast")?
                }
                "--size" => {
                    let raw = args.next().context("--size requires WIDTHxHEIGHT")?;
                    let (width, height) = raw
                        .split_once('x')
                        .context("--size requires WIDTHxHEIGHT")?;
                    options.size = Some((width.parse()?, height.parse()?));
                }
                "--snapshot" => {
                    options.snapshot = Some(
                        args.next()
                            .context("--snapshot requires a file path")?
                            .into(),
                    )
                }
                _ => anyhow::bail!("未识别的参数：{arg}"),
            }
        }
        Ok(options)
    }
}

mod commands;
mod history;

use serde_json::{Value, json};
use softclip_rust::{
    location,
    platform::{self, Clipboard, Event, Platform, Target},
    prefs::Preferences,
    store::{self, Store},
};
use std::{
    cell::OnceCell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::Duration,
};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

thread_local! { static NATIVE:OnceCell<Platform>=const{OnceCell::new()}; }
fn native<R>(f: impl FnOnce(&Platform) -> R) -> R {
    NATIVE.with(|slot| f(slot.get().unwrap()))
}

struct Session {
    options: Options,
    root: PathBuf,
    clip: Option<Clipboard>,
    prefs: Mutex<Preferences>,
    db: Mutex<Option<Store>>,
    target: Mutex<Option<Target>>,
    folder: Mutex<Option<PathBuf>>,
    visit: AtomicU64,
    query: AtomicU64,
    epoch: AtomicU64,
    busy: AtomicBool,
    visible: AtomicBool,
    stop: AtomicBool,
}
impl Session {
    fn live(&self) -> bool {
        self.clip.as_ref().is_some_and(|c| !c.locked()) && !self.stop.load(SeqCst)
    }
    fn current(&self, v: u64) -> bool {
        self.live() && self.visit.load(SeqCst) == v
    }
    fn data<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut slot = self.db.lock().unwrap();
        if slot.is_none() {
            let mut db = location::open(&self.root)?;
            db.prune(store::ticks())?;
            *slot = Some(db);
        }
        f(slot.as_mut().unwrap())
    }
    fn status(&self) {
        let p = self.prefs.lock().unwrap().clone();
        let on = self.live() && p.recording && !self.busy.load(SeqCst);
        native(|n| {
            n.update(
                p.ever_enabled,
                on,
                if !p.ever_enabled {
                    "未启用"
                } else if on {
                    "记录中"
                } else {
                    "已暂停"
                },
            )
        });
    }
    fn info(&self) -> Value {
        let p = self.prefs.lock().unwrap();
        json!({"preview":self.options.preview,"view":self.options.view,"theme":self.options.theme,
            "prefs":*p,"paste":p.auto_paste && self.target.lock().unwrap().is_some(),
            "locked":!self.visible.load(SeqCst),"snapshot":self.options.snapshot.is_some()})
    }
    fn invalidate(&self) {
        self.visit.fetch_add(1, SeqCst);
        self.query.fetch_add(1, SeqCst);
        self.target.lock().unwrap().take();
        self.folder.lock().unwrap().take();
    }
    fn hide(&self, w: &WebviewWindow) {
        self.invalidate();
        self.visible.store(false, SeqCst);
        let _ = w.hide();
        let _ = w.emit_to("main", "panel", json!({"action":"hide"}));
    }
    fn show(&self, w: &WebviewWindow, page: &str, target: Option<Target>) -> tauri::Result<()> {
        if !self.live() || self.busy.load(SeqCst) {
            return Ok(());
        }
        self.invalidate();
        *self.target.lock().unwrap() = target;
        if w.is_minimized()? {
            w.unminimize()?
        } else if !self.visible.load(SeqCst) && !w.is_maximized()? {
            let size = w.inner_size()?.to_logical::<i32>(w.scale_factor()?);
            if let Some((x, y, width, height)) = platform::place(target, (size.width, size.height))
            {
                w.set_position(PhysicalPosition::new(x, y))?;
                w.set_size(PhysicalSize::new(width, height))?;
            }
        }
        self.visible.store(true, SeqCst);
        w.show()?;
        w.set_focus()?;
        w.emit_to(
            "main",
            "panel",
            json!({"action":"open","view":page,"info":self.info()}),
        )
    }
}

fn window(app: &AppHandle, label: &str, size: (u32, u32)) -> tauri::Result<WebviewWindow> {
    let main = label == "main";
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::default())
        .title(if main && cfg!(feature = "trial") {
            "轻笺 SoftClip 体验版"
        } else if main {
            "轻笺 SoftClip"
        } else {
            "轻笺 · 贴到桌面"
        })
        .inner_size(size.0 as f64, size.1 as f64)
        .center()
        .visible(false)
        .incognito(true)
        .devtools(false)
        .on_navigation(|url| url.host_str() == Some("tauri.localhost") && url.scheme() == "http")
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
    let w = if main {
        builder.min_inner_size(440., 340.)
    } else {
        builder.always_on_top(true).min_inner_size(140., 100.)
    }
    .build()?;
    w.with_webview(|view| {
        let _ = platform::configure_webview(view);
    })?;
    Ok(w)
}

fn close_stickers(app: &AppHandle, db: Option<&Store>) {
    for (label, w) in app.webview_windows() {
        if let Some(id) = label.strip_prefix("image-").and_then(|x| x.parse().ok())
            && !db.is_some_and(|s| s.exists(id).unwrap_or(false))
        {
            let _ = w.destroy();
        }
    }
}
fn is_foreground(w: &WebviewWindow) -> bool {
    w.hwnd()
        .is_ok_and(|hwnd| platform::is_foreground(hwnd.0 as isize))
}
fn event(w: WebviewWindow, event: Event) {
    let s = w.state::<Session>();
    match event {
        Event::Exit => {
            s.stop.store(true, SeqCst);
            s.hide(&w);
            s.status();
            close_stickers(w.app_handle(), None);
            let panel = w.clone();
            tauri::async_runtime::spawn_blocking(move || {
                panel.state::<Session>().db.lock().unwrap().take();
                panel.app_handle().exit(0);
            });
        }
        Event::Locked(locked) => {
            s.epoch.fetch_add(1, SeqCst);
            if locked {
                s.hide(&w);
                close_stickers(w.app_handle(), None);
            } else if !s.visible.load(SeqCst) && !s.prefs.lock().unwrap().welcome_done {
                let _ = s.show(&w, "welcome", None);
            }
            s.status();
        }
        Event::Changed { seq, at, snapshot } if s.live() && !s.busy.load(SeqCst) => {
            let p = s.prefs.lock().unwrap().clone();
            if !p.recording {
                return;
            }
            let epoch = s.epoch.load(SeqCst);
            let panel = w.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let s = panel.state::<Session>();
                let valid = || s.epoch.load(SeqCst) == epoch && s.live();
                if !valid() {
                    return;
                }
                let result = s.data(|db| {
                    if valid()
                        && let Some(payload) =
                            s.clip
                                .as_ref()
                                .unwrap()
                                .capture(seq, at, snapshot, &p.exclusions)
                        && valid()
                        && db.capture(&payload, store::ticks())? != 0
                    {
                        close_stickers(panel.app_handle(), Some(db));
                        if s.visible.load(SeqCst) {
                            panel.emit_to("main", "panel", json!({"action":"refresh"}))?;
                        }
                    }
                    Ok(())
                });
                if result.is_err() {
                    let _ = panel.emit_to("main", "panel", json!({"action":"error"}));
                }
            });
        }
        Event::Toggle if s.live() && !s.busy.load(SeqCst) => {
            if s.prefs.lock().unwrap().ever_enabled {
                if commands::edit(&s, commands::Edit::Toggle).is_err() {
                    native(|n| n.notice("无法保存设置"));
                }
                let _ = w.emit_to("main", "panel", json!({"action":"status","info":s.info()}));
            } else {
                let _ = s.show(&w, "welcome", None);
            }
        }
        Event::Hotkey(_) if is_foreground(&w) && !w.is_minimized().unwrap_or(false) => s.hide(&w),
        Event::Hotkey(target) => {
            let _ = s.show(&w, "history", target);
        }
        Event::Open | Event::Settings | Event::Storage => {
            let page = match event {
                Event::Settings => "settings",
                Event::Storage => "storage",
                _ => "history",
            };
            let _ = s.show(&w, page, None);
        }
        _ => {}
    }
}

fn setup(app: &mut tauri::App, options: Options) -> Result<()> {
    let preview = options.preview;
    let mut root = PathBuf::new();
    let (tx, rx) = mpsc::channel();
    let (prefs, clip) = if preview {
        (Preferences::default(), None)
    } else {
        let folder = if cfg!(feature = "trial") {
            "SoftClip-Trial"
        } else {
            "SoftClip-Rust"
        };
        root =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("未找到用户目录")?).join(folder);
        let Some(n) = Platform::acquire(&root)? else {
            app.handle().exit(0);
            return Ok(());
        };
        let p = Preferences::read(&root)?;
        let clip = n.clipboard();
        n.start(move |e| {
            let _ = tx.send(e);
        })?;
        if let Err(msg) = n.change_key(&p.shortcut, || true) {
            n.notice(msg)
        }
        NATIVE.with(|slot| {
            let _ = slot.set(n);
        });
        (p, Some(clip))
    };
    let size = options.size.unwrap_or((860, 660));
    app.manage(Session {
        options,
        root,
        clip,
        prefs: Mutex::new(prefs),
        db: Mutex::default(),
        target: Mutex::default(),
        folder: Mutex::default(),
        visit: AtomicU64::default(),
        query: AtomicU64::default(),
        epoch: AtomicU64::default(),
        busy: AtomicBool::default(),
        visible: AtomicBool::new(preview),
        stop: AtomicBool::default(),
    });
    let w = window(app.handle(), "main", size)?;
    if preview {
        let app = app.handle().clone();
        w.on_window_event(move |event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                app.exit(0)
            }
        });
        w.show()?;
        w.set_focus()?;
        return Ok(());
    }
    let s = app.state::<Session>();
    s.status();
    if !s.prefs.lock().unwrap().welcome_done {
        s.show(&w, "welcome", None)?;
    } else {
        let panel = w.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let session = panel.state::<Session>();
            if session.live() {
                let _ = session.data(|db| db.reclaim());
            }
        });
    }
    let panel = w.clone();
    w.on_window_event(move |e| {
        let s = panel.state::<Session>();
        match e {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                s.hide(&panel);
            }
            WindowEvent::Focused(false) if s.visible.load(SeqCst) => {
                let w = panel.clone();
                let visit = s.visit.load(SeqCst);
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(110));
                    let panel = w.clone();
                    let _ = w.run_on_main_thread(move || {
                        let s = panel.state::<Session>();
                        if s.current(visit)
                            && s.visible.load(SeqCst)
                            && !s.busy.load(SeqCst)
                            && !platform::foreground_ours()
                            && !panel.is_minimized().unwrap_or(false)
                        {
                            s.hide(&panel);
                        }
                    });
                });
            }
            WindowEvent::Resized(_) if panel.is_minimized().unwrap_or(false) => {
                s.invalidate();
                let _ = panel.emit_to("main", "panel", json!({"action":"status","info":s.info()}));
            }
            _ => {}
        }
    });
    let panel = w.clone();
    thread::spawn(move || {
        while let Ok(e) = rx.recv() {
            let win = panel.clone();
            if panel.run_on_main_thread(move || event(win, e)).is_err() {
                break;
            }
        }
    });
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(1200));
            let s = w.state::<Session>();
            if s.stop.load(SeqCst) {
                break;
            }
            if !s.visible.load(SeqCst) && s.live() && s.prefs.lock().unwrap().welcome_done {
                let _ = s.data(|db| {
                    db.prune(store::ticks())?;
                    close_stickers(w.app_handle(), Some(db));
                    db.reclaim()
                });
            }
        }
    });
    Ok(())
}

fn main() -> Result<()> {
    let options = Options::from_args()?;
    anyhow::ensure!(
        options.preview || options.snapshot.is_none(),
        "截图仅限预览"
    );
    tauri::Builder::default()
        .setup(move |app| Ok(setup(app, options)?))
        .invoke_handler(tauri::generate_handler![
            commands::init,
            commands::control,
            commands::job,
            commands::stick,
            commands::dismiss,
            commands::ready,
            commands::prune_demo
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}
