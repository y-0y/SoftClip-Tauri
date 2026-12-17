use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use softclip_rust::prefs;
use std::collections::HashSet;
use tauri::State;

type Reply = Result<Value, &'static str>;
const DENIED: &str = "此窗口当前不可执行该操作";
const MISSING: &str = "记录已变化或无法读取，请刷新。";
const DISK: &str = "历史库不可用，请检查位置、磁盘空间与权限后重试。";
fn png(data: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(data))
}
fn access(w: &WebviewWindow, s: &Session) -> Result<(), &'static str> {
    if w.label() == "main"
        && s.visible.load(SeqCst)
        && !s.busy.load(SeqCst)
        && (s.options.preview || s.live())
    {
        Ok(())
    } else {
        Err(DENIED)
    }
}

#[tauri::command]
pub async fn init(window: WebviewWindow) -> Reply {
    if window.label() == "main" {
        return Ok(window.state::<Session>().info());
    }
    let id = window
        .label()
        .strip_prefix("image-")
        .and_then(|id| id.parse::<i64>().ok())
        .ok_or(DENIED)?;
    tauri::async_runtime::spawn_blocking(move || {
        let s = window.state::<Session>();
        if s.options.preview {
            return Ok(json!({"sticker":id,"preview":true}));
        }
        if !s.live() {
            return Err(DENIED);
        }
        let img = s
            .data(|db| db.get(id))
            .map_err(|_| MISSING)?
            .filter(|p| platform::valid_png(&p.data, Some((p.width, p.height))) && s.live())
            .ok_or(MISSING)?;
        Ok(json!({"sticker":id,"image":png(&img.data)}))
    })
    .await
    .map_err(|_| MISSING)?
}

#[tauri::command]
pub fn dismiss(window: WebviewWindow, s: State<Session>) -> Result<(), &'static str> {
    if window.label() != "main" {
        return window.destroy().map_err(|_| DENIED);
    }
    if s.options.preview {
        window.app_handle().exit(0)
    } else {
        s.hide(&window)
    }
    Ok(())
}

#[tauri::command]
pub fn ready(window: WebviewWindow, s: State<Session>) -> Result<(), &'static str> {
    if !s.options.preview || window.label() != "main" {
        return Err(DENIED);
    }
    let path = s
        .options
        .snapshot
        .clone()
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .ok_or(DENIED)?;
    let app = window.app_handle().clone();
    window
        .with_webview(move |view| {
            let handle = app.clone();
            if platform::snapshot(view, path, move |ok| handle.exit(i32::from(!ok))).is_err() {
                app.exit(1)
            }
        })
        .map_err(|_| DISK)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Edit {
    Consent { enable: bool },
    Toggle,
    Auto,
    Shortcut { key: String },
    Rules { names: Vec<String> },
    Choose,
    Save { id: i64 },
}
pub fn edit(s: &Session, action: Edit) -> Reply {
    let mut p = s.prefs.lock().unwrap().clone();
    let shortcut = matches!(action, Edit::Shortcut { .. });
    match action {
        Edit::Consent { enable } => {
            p.welcome_done = true;
            p.ever_enabled |= enable;
            p.recording = enable;
        }
        Edit::Toggle if p.ever_enabled => p.recording = !p.recording,
        Edit::Auto => p.auto_paste = !p.auto_paste,
        Edit::Rules { names } => {
            p.exclusions =
                prefs::exclusions(&names).map_err(|_| "请输入有效的应用名，最多排除 32 项。")?
        }
        Edit::Shortcut { key } => {
            p.shortcut = prefs::shortcut(&key)
                .map_err(|_| "请使用两个或三个修饰键加一个英文字母。")?
                .0
        }
        _ => return Err(DENIED),
    }
    if shortcut {
        native(|n| n.change_key(&p.shortcut, || p.write(&s.root).is_ok()))?;
    } else {
        p.write(&s.root).map_err(|_| "保存设置失败，原设置不变。")?;
    }
    s.epoch.fetch_add(1, SeqCst);
    *s.prefs.lock().unwrap() = p;
    s.status();
    Ok(s.info())
}

#[tauri::command]
pub async fn control(window: WebviewWindow, action: Edit) -> Reply {
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    let panel = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = tx.try_send(control_on_ui(panel, action));
        })
        .map_err(|_| DENIED)?;
    rx.recv().await.ok_or(DENIED)?
}

fn control_on_ui(window: WebviewWindow, action: Edit) -> Reply {
    let s = window.state::<Session>();
    access(&window, &s)?;
    if s.options.preview {
        return Err(DENIED);
    }
    match action {
        Edit::Choose => {
            let path = platform::choose_folder();
            let label = json!(path);
            *s.folder.lock().unwrap() = path;
            Ok(label)
        }
        Edit::Save { id } if id > 0 => {
            let visit = s.visit.load(SeqCst);
            let Some(path) = platform::choose_png() else {
                return Ok(Value::Null);
            };
            tauri::async_runtime::spawn_blocking(move || {
                let s = window.state::<Session>();
                let ok = s
                    .data(|db| {
                        let p = db.get(id)?.context(MISSING)?;
                        anyhow::ensure!(
                            platform::valid_png(&p.data, Some((p.width, p.height)))
                                && s.current(visit)
                        );
                        std::fs::write(path, p.data)?;
                        Ok(())
                    })
                    .is_ok();
                let _ = window.emit_to("main", "panel", json!({"action":"saved","ok":ok}));
            });
            Ok(Value::Null)
        }
        other => edit(&s, other),
    }
}

#[tauri::command]
pub async fn stick(window: WebviewWindow, id: i64) -> Reply {
    let s = window.state::<Session>();
    access(&window, &s)?;
    if id <= 0 || s.options.preview && !matches!(id, 2 | 7 | 11 | 12) {
        return Err(DENIED);
    }
    if !s.options.preview {
        let panel = window.clone();
        tauri::async_runtime::spawn_blocking(move || {
            panel.state::<Session>().data(|db| {
                anyhow::ensure!(db.thumbnail(id)?.is_some());
                Ok(())
            })
        })
        .await
        .map_err(|_| MISSING)?
        .map_err(|_| MISSING)?;
    }
    let label = format!("image-{id}");
    let app = window.app_handle();
    if let Some(old) = app.get_webview_window(&label) {
        old.unminimize()
            .and_then(|_| old.set_focus())
            .map_err(|_| MISSING)?;
    } else {
        let w = super::window(app, &label, (520, 340)).map_err(|_| "无法打开贴图窗口")?;
        if !s.options.preview && !s.live() {
            let _ = w.destroy();
            return Err(DENIED);
        }
        w.show().map_err(|_| MISSING)?;
    }
    Ok(Value::Null)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Job {
    List {
        kind: u8,
        pinned: bool,
        text: String,
        offset: usize,
        take: usize,
        since: i64,
    },
    Read {
        id: i64,
        thumb: bool,
    },
    Batch {
        ids: Vec<i64>,
        operation: Operation,
    },
    Copy {
        ids: Vec<i64>,
        mode: Mode,
    },
    Stats,
    Reveal,
    Clear {
        all: bool,
    },
    Move,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Copy,
    Use,
    Merge,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Pin,
    Unpin,
    Delete,
}

#[tauri::command]
pub async fn job(window: WebviewWindow, action: Job) -> Reply {
    let s = window.state::<Session>();
    access(&window, &s)?;
    if s.options.preview || !s.prefs.lock().unwrap().welcome_done {
        return Err(DENIED);
    }
    match &action {
        Job::List {
            kind,
            text,
            offset,
            take,
            since,
            ..
        } if *kind > 2
            || text.len() > 65536
            || *offset > 600
            || !(1..=600).contains(take)
            || !(0..=253402300799999).contains(since) =>
        {
            return Err(DENIED);
        }
        Job::Read { id, .. } if *id <= 0 => return Err(DENIED),
        Job::Batch { ids, .. } | Job::Copy { ids, .. }
            if ids.is_empty()
                || ids.len() > 600
                || ids.iter().any(|&id| id <= 0)
                || ids.iter().collect::<HashSet<_>>().len() != ids.len() =>
        {
            return Err(DENIED);
        }
        _ => {}
    }
    let token = if matches!(action, Job::List { .. }) {
        s.query.fetch_add(1, SeqCst) + 1
    } else {
        s.query.load(SeqCst)
    };
    let visit = s.visit.load(SeqCst);
    let exclusive = matches!(action, Job::Move | Job::Clear { .. });
    if exclusive {
        if s.busy.swap(true, SeqCst) {
            return Err(DENIED);
        }
        s.epoch.fetch_add(1, SeqCst);
        let w = window.clone();
        window
            .run_on_main_thread(move || w.state::<Session>().status())
            .map_err(|_| DISK)?;
    }
    let w = window.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || execute(&w, action, visit, token)).await;
    if exclusive {
        s.busy.store(false, SeqCst);
        let w = window.clone();
        window
            .run_on_main_thread(move || w.state::<Session>().status())
            .map_err(|_| DISK)?;
    }
    result.map_err(|_| DISK)?
}

fn execute(w: &WebviewWindow, action: Job, visit: u64, token: u64) -> Reply {
    let s = w.state::<Session>();
    let valid = || s.current(visit);
    let stale = || !valid() || s.query.load(SeqCst) != token;
    if !valid() {
        return Err(DENIED);
    }
    if let Job::Read { id, thumb: false } = action {
        // Keep full-size decodes serial without blocking list and thumbnail queries.
        static FULL_READ: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _read = FULL_READ.lock().unwrap();
        let p = s
            .data(|db| {
                anyhow::ensure!(!stale());
                db.get(id)?.context(MISSING)
            })
            .map_err(|_| MISSING)?;
        let body = if p.width == 0 {
            String::from_utf8(p.data).map_err(|_| MISSING)?
        } else if platform::valid_png(&p.data, Some((p.width, p.height))) {
            png(&p.data)
        } else {
            return Err(MISSING);
        };
        return if valid() {
            Ok(Value::String(body))
        } else {
            Err(DENIED)
        };
    }
    if let Job::Copy { ids, mode } = action {
        let payload = s
            .data(|db| db.copy_selection(&ids, mode == Mode::Merge))
            .map_err(|_| "请确认记录仍存在，合并仅支持 64 KiB 以内的文字。")?;
        let clip = s.clip.as_ref().unwrap();
        if !is_foreground(w) || stale() {
            return Err(DENIED);
        }
        let automatic = mode == Mode::Use && s.prefs.lock().unwrap().auto_paste;
        let seq = clip
            .write(&payload, || valid() && is_foreground(w))
            .ok_or("系统剪贴板暂时无法写入，请重试。")?;
        if valid() {
            let target = s
                .target
                .lock()
                .unwrap()
                .take()
                .filter(|_| automatic && is_foreground(w));
            s.visible.store(false, SeqCst);
            let _ = w.hide();
            let _ = w.emit_to("main", "panel", json!({"action":"hide"}));
            if let Some(target) = target
                && !clip.paste(target, seq, valid)
                && valid()
            {
                let msg = if platform::sequence() == seq {
                    "已复制，请手动粘贴。"
                } else {
                    "剪贴板已变化，请重新选择。"
                };
                let _ = w.run_on_main_thread(move || native(|n| n.notice(msg)));
            }
        }
        return Ok(Value::Null);
    }
    let mut error = DISK;
    let perform = |db: &mut Store| -> Result<Value> {
        anyhow::ensure!(valid());
        let result = match action {
            Job::List {
                kind,
                pinned,
                text,
                offset,
                take,
                since,
            } => {
                let dates = if since == 0 {
                    0..=i64::MAX
                } else {
                    (621355968000000000 + since * 10000)..=store::ticks()
                };
                let mut page =
                    db.filtered(kind, pinned, &text, offset..offset + take + 1, dates, stale)?;
                let more = page.rows.len() > take;
                let rows = page
                    .rows
                    .drain(..)
                    .take(take)
                    .map(|r| {
                        let mut item = json!({
                            "id":r.id, "time":(r.last_copied-621355968000000000)/10000,
                            "pinned":r.pinned,"width":r.width,"height":r.height
                        });
                        if let Some(t) = r.text {
                            item["text"] = json!(history::display_excerpt(&t.snippet).0);
                            item["count"] = json!(t.character_count);
                            item["bytes"] = json!(t.bytes);
                        }
                        item
                    })
                    .collect::<Vec<_>>();
                json!({"rows":rows,"more":more,"errors":page.had_errors})
            }
            Job::Read { id, thumb: true } => {
                error = MISSING;
                anyhow::ensure!(!stale());
                let bytes = db.thumbnail(id)?.context(MISSING)?;
                anyhow::ensure!(platform::valid_png(&bytes, None));
                Value::String(png(&bytes))
            }
            Job::Batch { ids, operation } => {
                let pin = match operation {
                    Operation::Pin => Some(true),
                    Operation::Unpin => Some(false),
                    Operation::Delete => None,
                };
                error = "记录已变化或超过固定上限，整批未修改。";
                anyhow::ensure!(db.batch(&ids, pin, store::ticks())?);
                close_stickers(w.app_handle(), Some(db));
                Value::Null
            }
            Job::Stats => {
                let stats = db.stats()?;
                json!({"folder":db.folder,"count":stats.count,"bytes":stats.bytes,"pinned":stats.pinned})
            }
            Job::Reveal => {
                db.reveal()?;
                Value::Null
            }
            Job::Clear { all } => {
                db.clear(all)?;
                close_stickers(w.app_handle(), Some(db));
                Value::Null
            }
            Job::Move => {
                error = "未切换位置，请检查目标是否已存在、磁盘空间和写入权限。";
                let folder = s.folder.lock().unwrap().take().context(DENIED)?;
                db.migrate(&s.root, &folder, || !valid())?;
                Value::Null
            }
            Job::Copy { .. } | Job::Read { thumb: false, .. } => unreachable!(),
        };
        anyhow::ensure!(valid());
        Ok(result)
    };
    s.data(perform).map_err(|_| error)
}

#[tauri::command]
pub fn prune_demo(
    window: WebviewWindow,
    s: State<Session>,
    ids: Vec<i64>,
) -> Result<(), &'static str> {
    if !s.options.preview || window.label() != "main" {
        return Err(DENIED);
    }
    for id in ids {
        if let Some(w) = window
            .app_handle()
            .get_webview_window(&format!("image-{id}"))
        {
            let _ = w.destroy();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ipc_rejects_forged_target_path_and_implicit_delete() {
        for value in [
            json!({"op":"copy","ids":[1],"mode":"use","target":1}),
            json!({"op":"copy","ids":[1],"mode":"copy","sequence":1}),
            json!({"op":"batch","ids":[1]}),
        ] {
            assert!(serde_json::from_value::<Job>(value).is_err());
        }
        assert!(
            serde_json::from_value::<Edit>(json!({"op":"save","id":1,"path":"fake.png"})).is_err()
        );
    }
    #[test]
    fn static_image_requires_real_png_with_matching_dimensions() {
        let image = include_bytes!("../assets/demo-transparent.png");
        assert!(platform::valid_png(image, Some((220, 220))));
        assert!(!platform::valid_png(image, Some((1, 1))));
        assert!(!platform::valid_png(b"<svg onload='alert(1)'/>", None));
    }
}
