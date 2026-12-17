//! Validated v0.2 location pointer. Missing, inaccessible and wrong databases
//! must never be confused with an absent pointer or a first run.
use crate::{
    prefs::{read_json, write_json},
    store::Store,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path, PathBuf},
};

const POINTER: &str = "history-location.json";
const LIMIT: usize = 256 * 1024;
const CHILD: &str = "SoftClip History";
const FILES: [&str; 4] = [
    "history.db",
    "history.db-wal",
    "history.db-shm",
    "history.db-journal",
];

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Location {
    folder: PathBuf,
    vault_id: String,
}

fn plain(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 == 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        !metadata.is_symlink()
    }
}

pub(crate) fn regular_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                plain(&meta) && meta.is_file(),
                "历史库或设置文件不是普通文件"
            );
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn normalized(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().replace('/', "\\").to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

fn local_dir(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && !path.as_os_str().to_string_lossy().starts_with("//"),
        "请选择本机绝对路径"
    );
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::GetDriveTypeW, core::HSTRING};
        let root = path.ancestors().last().unwrap();
        let drive = root.to_str().unwrap_or_default();
        ensure!(
            drive.len() == 3
                && drive.as_bytes()[0].is_ascii_alphabetic()
                && drive.as_bytes()[1] == b':',
            "不支持网络或设备路径"
        );
        // SAFETY: the UTF-16 drive root is valid until the synchronous call returns.
        ensure!(
            unsafe { GetDriveTypeW(&HSTRING::from(root.as_os_str())) } == 3,
            "请选择本机固定磁盘"
        );
        for variable in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
            if let Some(cloud) = std::env::var_os(variable).filter(|p| !p.is_empty()) {
                ensure!(
                    !normalized(path).starts_with(normalized(Path::new(&cloud))),
                    "不能选择 OneDrive 同步位置"
                );
            }
        }
    }
    let mut dir = PathBuf::new();
    for part in path.components() {
        ensure!(!matches!(part, Component::ParentDir), "路径不能包含 ..");
        dir.push(part);
        if let Component::Normal(name) = part {
            let name = name.to_str().ok_or_else(|| anyhow::anyhow!("无效路径"))?;
            ensure!(
                !name.ends_with(['.', ' ']) && !name.contains(':'),
                "路径包含无效字符"
            );
            let meta = fs::symlink_metadata(&dir)?;
            ensure!(plain(&meta) && meta.is_dir(), "请选择非链接目录");
        }
    }
    Ok(())
}

fn check_files(folder: &Path, required: bool) -> Result<()> {
    local_dir(folder)?;
    let main = regular_file(&folder.join(FILES[0]))?;
    ensure!(main || !required, "已配置的历史库不存在");
    for file in &FILES[1..] {
        let sidecar = regular_file(&folder.join(file))?;
        ensure!(main || !sidecar, "历史库主文件缺失，不能新建空库");
    }
    Ok(())
}

pub fn open(bootstrap: &Path) -> Result<Store> {
    ensure!(cfg!(any(windows, test)), "历史库仅支持 Windows");
    local_dir(bootstrap)?;
    let Some(saved) = read_json::<Location>(&bootstrap.join(POINTER), LIMIT)? else {
        check_files(bootstrap, false)?;
        return Store::connect(bootstrap, None);
    };
    ensure!(
        saved.vault_id.len() == 64
            && normalized(&saved.folder).file_name() == normalized(Path::new(CHILD)).file_name(),
        "历史库位置配置无效"
    );
    check_files(&saved.folder, true)?;
    Store::connect(&saved.folder, Some(&saved.vault_id))
}

fn publish(stage: &Path, destination: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
        // SAFETY: Paths are alive for this synchronous rename. MoveFileW never
        // replaces a destination that appeared after the initial existence test.
        unsafe {
            MoveFileW(
                &HSTRING::from(stage.as_os_str()),
                &HSTRING::from(destination.as_os_str()),
            )?;
        }
    }
    #[cfg(not(windows))]
    {
        // Non-Windows builds only use synthetic test stores.
        ensure!(
            fs::symlink_metadata(destination).is_err_and(|e| e.kind() == ErrorKind::NotFound),
            "目标已存在"
        );
        fs::rename(stage, destination)?;
    }
    Ok(())
}

impl Store {
    pub fn reveal(&self) -> Result<()> {
        check_files(&self.folder, true)?;
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(&self.folder)
                .spawn()?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("仅适用于 Windows")
        }
    }

    pub fn migrate(
        &mut self,
        bootstrap: &Path,
        parent: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<()> {
        ensure!(!cancelled(), "迁移已取消");
        local_dir(parent)?;
        let dest = parent.join(CHILD);
        let current = normalized(&self.folder);
        let selected = normalized(parent);
        if selected == current || normalized(&dest) == current {
            return Ok(());
        }
        ensure!(
            !selected.starts_with(current)
                && selected.file_name() != normalized(Path::new(CHILD)).file_name(),
            "请选择其它上级目录"
        );
        ensure!(
            fs::symlink_metadata(&dest).is_err_and(|e| e.kind() == ErrorKind::NotFound),
            "已有 SoftClip History，不会覆盖。请另选文件夹"
        );
        let stage = tempfile::Builder::new()
            .prefix(".softclip-")
            .tempdir_in(parent)?;
        local_dir(stage.path())?;
        self.backup(stage.path(), &cancelled)?;
        ensure!(!cancelled(), "迁移已取消");
        local_dir(parent)?;
        publish(stage.path(), &dest)?;
        let _ = stage.keep();
        let next = (|| -> Result<Self> {
            check_files(&dest, true)?;
            let next = Self::connect(&dest, Some(&self.vault_id))?;
            ensure!(!cancelled(), "迁移已取消");
            local_dir(bootstrap)?;
            let saved = Location {
                folder: dest.clone(),
                vault_id: self.vault_id.clone(),
            };
            write_json(&bootstrap.join(POINTER), &saved, LIMIT)?;
            Ok(next)
        })();
        match next {
            Ok(new_store) => {
                *self = new_store;
                Ok(())
            }
            Err(error) => {
                // Never remove the user-selected directory or unrelated files.
                if check_files(&dest, true).is_ok()
                    && Self::connect(&dest, Some(&self.vault_id)).is_ok()
                {
                    for name in FILES {
                        let _ = fs::remove_file(dest.join(name));
                    }
                    let _ = fs::remove_dir(dest);
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Preferences;
    use crate::store::{Payload, ticks};
    use std::cell::Cell;

    fn capture(store: &mut Store, text: &str) -> Result<i64> {
        store.capture(
            &Payload {
                data: text.as_bytes().to_vec(),
                ..Payload::default()
            },
            ticks(),
        )
    }

    #[test]
    fn orphaned_sidecar_never_initializes_a_blank_database() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("history.db-wal"), b"orphan")?;
        assert!(open(dir.path()).is_err());
        assert!(!dir.path().join("history.db").exists());
        Ok(())
    }

    #[test]
    fn invalid_and_occupied_destinations_cannot_replace_history() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bootstrap = dir.path().join("app");
        let parent = dir.path().join("other");
        fs::create_dir(&bootstrap)?;
        fs::create_dir(&parent)?;
        let mut db = open(&bootstrap)?;
        capture(&mut db, "old")?;
        db.migrate(&bootstrap, &bootstrap, || false)?;
        assert!(!bootstrap.join(POINTER).exists());
        let nested = bootstrap.join("nested");
        fs::create_dir(&nested)?;
        for invalid in [
            Path::new("relative"),
            Path::new("//server/share"),
            &nested,
            &dir.path().join("missing"),
        ] {
            assert!(db.migrate(&bootstrap, invalid, || false).is_err());
        }
        #[cfg(unix)]
        {
            let linked = dir.path().join("link");
            std::os::unix::fs::symlink(dir.path(), &linked)?;
            assert!(
                db.migrate(&bootstrap, &linked.join("other"), || false)
                    .is_err()
            );
        }
        let dest = parent.join(CHILD);
        fs::create_dir(&dest)?;
        fs::write(dest.join("history.db"), b"external")?;
        assert!(db.migrate(&bootstrap, &parent, || false).is_err());
        assert_eq!(fs::read(dest.join("history.db"))?, b"external");
        assert_eq!(db.folder, bootstrap);
        Ok(())
    }

    #[test]
    fn cancellation_and_late_pointer_failure_leave_source_usable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bootstrap = dir.path().join("app");
        let parent = dir.path().join("other");
        fs::create_dir(&bootstrap)?;
        fs::create_dir(&parent)?;
        let mut db = open(&bootstrap)?;
        let id = capture(&mut db, "source")?;
        for cancel_at in [1, 2, 3, 4] {
            let calls = Cell::new(0);
            assert!(
                db.migrate(&bootstrap, &parent, || {
                    calls.set(calls.get() + 1);
                    calls.get() >= cancel_at
                })
                .is_err()
            );
            assert_eq!(fs::read_dir(&parent)?.count(), 0);
            assert_eq!(db.folder, bootstrap);
        }
        fs::create_dir(bootstrap.join(POINTER))?;
        assert!(db.migrate(&bootstrap, &parent, || false).is_err());
        assert_eq!(fs::read_dir(&parent)?.count(), 0);
        assert_eq!(db.get(id)?.unwrap().data, b"source");
        assert_eq!(db.folder, bootstrap);
        Ok(())
    }

    #[test]
    fn wal_migration_then_restart_and_second_move_leave_old_copies_intact() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bootstrap = dir.path().join("app");
        let parent = dir.path().join("新位置");
        let second = dir.path().join("磁盘二");
        for path in [&bootstrap, &parent, &second] {
            fs::create_dir(path)?;
        }
        Preferences::default().write(&bootstrap)?;
        let prefs = fs::read(bootstrap.join("preferences.json"))?;
        let mut db = open(&bootstrap)?;
        let id = capture(&mut db, "SYNTHETIC-秘密-123")?;
        assert!(db.set_pinned(id, true, ticks())?);
        let img = Payload {
            data: vec![15; 300],
            thumbnail: vec![44; 50],
            width: 48,
            height: 3,
            identity: Some([4; 32]),
        };
        let pic = db.capture(&img, ticks())?;
        db.migrate(&bootstrap, &parent, || false)?;
        let target = parent.join(CHILD);
        assert_eq!(db.folder, target);
        assert_eq!(db.get(pic)?.unwrap().data, img.data);
        assert_eq!(db.thumbnail(pic)?.unwrap(), img.thumbnail);
        assert_eq!(db.stats()?.pinned, 1);
        assert_eq!(db.capture(&img, ticks())?, pic);
        assert_eq!(capture(&mut db, "SYNTHETIC-秘密-123")?, id);
        db.migrate(&bootstrap, &parent, || false)?;
        db.migrate(&bootstrap, &target, || false)?;
        capture(&mut db, "post move")?;
        drop(db);
        let mut db = open(&bootstrap)?;
        assert_eq!(db.stats()?.count, 3);
        assert_eq!(db.folder, target);
        db.migrate(&bootstrap, &second, || false)?;
        assert_eq!(db.clear(false)?, 2);
        assert_eq!(Store::connect(&bootstrap, None)?.stats()?.count, 2);
        assert_eq!(Store::connect(&target, None)?.stats()?.count, 3);
        assert_eq!(fs::read(bootstrap.join("preferences.json"))?, prefs);
        let marker = "SYNTHETIC-秘密-123".as_bytes();
        for item in fs::read_dir(&db.folder)? {
            assert!(
                !fs::read(item?.path())?
                    .windows(marker.len())
                    .any(|w| w == marker)
            );
        }
        Ok(())
    }

    #[test]
    fn missing_empty_or_swapped_target_and_broken_pointer_never_open_old_backup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let bootstrap = dir.path().join("app");
        let parent = dir.path().join("other");
        fs::create_dir(&bootstrap)?;
        fs::create_dir(&parent)?;
        let mut db = open(&bootstrap)?;
        capture(&mut db, "source")?;
        db.migrate(&bootstrap, &parent, || false)?;
        drop(db);
        let dest = parent.join(CHILD);
        let offline = parent.join("offline");
        fs::rename(&dest, &offline)?;
        assert!(open(&bootstrap).is_err() && !dest.exists());
        fs::create_dir(&dest)?;
        let file = dest.join("history.db");
        assert!(open(&bootstrap).is_err() && !file.exists());
        fs::write(&file, [])?;
        assert!(open(&bootstrap).is_err() && fs::metadata(&file)?.len() == 0);
        fs::remove_file(&file)?;
        capture(&mut open(&dest)?, "unrelated")?;
        assert!(open(&bootstrap).is_err());
        fs::rename(&dest, parent.join("unrelated"))?;
        fs::rename(&offline, &dest)?;
        assert_eq!(open(&bootstrap)?.get(1)?.unwrap().data, b"source");
        fs::write(bootstrap.join(POINTER), "{")?;
        assert!(open(&bootstrap).is_err());
        Ok(())
    }
}
