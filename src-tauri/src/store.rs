//! v0.2 SQLite format. A single worker owns the connection and serializes
//! captures, pruning, reads, and verified location changes.
use crate::text::{TextSummary, summarize};
use anyhow::{Result, bail, ensure};
use hmac::{Hmac, Mac};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, TransactionBehavior,
    backup::{Backup, StepResult},
    params,
};
use sha2::Sha256;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const APP_ID: i64 = 0x53434C50;
const VERSION: i64 = 1;
const MAX_TEXT: usize = 65536;
const MAX_IMAGE: usize = 10 * 1024 * 1024;
const MAX_THUMB: usize = 256 * 1024;
const MAX_BYTES: i64 = 256 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;
const RETENTION: i64 = 30 * 86400 * 10_000_000;

pub fn ticks() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    621_355_968_000_000_000 + (elapsed.as_nanos() / 100) as i64
}

#[derive(Default, Clone)]
pub struct Payload {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub thumbnail: Vec<u8>,
    pub identity: Option<[u8; 32]>,
}

pub struct Row {
    pub id: i64,
    pub last_copied: i64,
    pub pinned: bool,
    pub width: u32,
    pub height: u32,
    pub text: Option<TextSummary>,
}

#[derive(Default)]
pub struct Page {
    pub rows: Vec<Row>,
    pub had_errors: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub count: usize,
    pub pinned: usize,
    pub bytes: u64,
}

pub struct Store {
    pub folder: PathBuf,
    pub(crate) vault_id: String,
    db: Connection,
    key: Zeroizing<Vec<u8>>,
    saw_unreadable: bool,
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], protect: bool) -> Result<Vec<u8>> {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };
    use zeroize::Zeroize;
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input is read only, both blobs live for the synchronous call.
    // With no extra entropy and no MACHINE flag this matches .NET CurrentUser.
    unsafe {
        if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )?;
        }
        ensure!(!out.pbData.is_null(), "Windows 未返回数据");
        let buffer = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = buffer.to_vec();
        buffer.zeroize();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(result)
    }
}

// Test builds on non-Windows use only synthetic temporary stores. No production
// fallback to another protector (or to plaintext) is permitted.
#[cfg(all(test, not(windows)))]
fn dpapi(bytes: &[u8], protect: bool) -> Result<Vec<u8>> {
    use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
    let cipher = Aes256Gcm::new(&[0x93; 32].into());
    if protect {
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("fixture nonce"))?;
        let body = cipher
            .encrypt((&nonce).into(), bytes)
            .map_err(|_| anyhow::anyhow!("fixture encryption"))?;
        Ok([nonce.as_slice(), &body].concat())
    } else {
        ensure!(bytes.len() >= 28, "invalid fixture");
        cipher
            .decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..])
            .map_err(|_| anyhow::anyhow!("invalid fixture"))
    }
}

#[cfg(not(any(windows, test)))]
fn dpapi(_: &[u8], _: bool) -> Result<Vec<u8>> {
    bail!("必须使用 Windows 当前用户保护")
}

fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts arbitrary key lengths");
    for part in parts {
        h.update(part);
    }
    h.finalize().into_bytes().into()
}

fn text_body(data: &[u8]) -> Result<&str> {
    ensure!(
        (1..=MAX_TEXT).contains(&data.len()) && !data.contains(&0),
        "文字数据无效"
    );
    Ok(std::str::from_utf8(data)?)
}

fn image_valid(data: &[u8], width: u32, height: u32) -> bool {
    (1..=MAX_IMAGE).contains(&data.len())
        && (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height)))
}

impl Store {
    pub(crate) fn connect(folder: &Path, expected: Option<&str>) -> Result<Self> {
        let path = folder.join("history.db");
        let exists = crate::location::regular_file(&path)?;
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if !exists && expected.is_none() {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut db = Connection::open_with_flags(path, flags)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY;",
        )?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let app_id: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let fresh = !exists
            && expected.is_none()
            && version == 0
            && app_id == 0
            && db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })? == 0;
        ensure!(
            fresh || (version == VERSION && app_id == APP_ID),
            "不支持的历史库或版本"
        );
        if fresh {
            db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
        let key = if fresh {
            Self::initialize(&mut db)?
        } else {
            let wrapped: Vec<u8> =
                db.query_row("SELECT wrapped_key FROM vault WHERE singleton=1", [], |r| {
                    r.get(0)
                })?;
            Zeroizing::new(dpapi(&wrapped, false)?)
        };
        ensure!(key.len() == 32, "无法验证历史库密钥");
        let id = mac(&key, &[b"SoftClip/vault-id/v1"]);
        let vault_id = id.iter().map(|x| format!("{x:02X}")).collect::<String>();
        ensure!(
            expected.is_none_or(|value| value == vault_id),
            "历史库与已保存的身份不符"
        );
        let store = Self {
            folder: folder.to_owned(),
            db,
            key,
            vault_id,
            saw_unreadable: false,
        };
        store.stats()?;
        Ok(store)
    }

    fn initialize(db: &mut Connection) -> Result<Zeroizing<Vec<u8>>> {
        let mut key = Zeroizing::new(vec![0u8; 32]);
        getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("系统随机数不可用"))?;
        let wrapped = dpapi(&key, true)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(&format!(
            "PRAGMA application_id={APP_ID}; PRAGMA user_version={VERSION};
            CREATE TABLE vault (
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                wrapped_key BLOB NOT NULL CHECK(length(wrapped_key)>0)
            ) STRICT;
            CREATE TABLE clip (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind INTEGER NOT NULL CHECK(kind IN (1,2)),
                content_key BLOB NOT NULL UNIQUE CHECK(length(content_key)=32),
                captured_at_utc INTEGER NOT NULL,
                last_copied_at_utc INTEGER NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0,1)),
                byte_size INTEGER NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                thumbnail BLOB,
                payload BLOB NOT NULL CHECK(length(payload)>0),
                CHECK(byte_size = length(payload) + coalesce(length(thumbnail),0)),
                CHECK((kind=1 AND width=0 AND height=0 AND thumbnail IS NULL)
                    OR (kind=2 AND width>0 AND height>0 AND width*height<={MAX_PIXELS}
                        AND thumbnail IS NOT NULL AND length(thumbnail)>0))
            ) STRICT;
            CREATE INDEX recent ON clip(last_copied_at_utc DESC, id DESC);"
        ))?;
        tx.execute("INSERT INTO vault VALUES(1,?1)", [wrapped])?;
        tx.commit()?;
        Ok(key)
    }

    pub fn capture(&mut self, p: &Payload, now: i64) -> Result<i64> {
        let (kind, hash) = if p.width == 0
            && p.height == 0
            && p.thumbnail.is_empty()
            && p.identity.is_none()
            && text_body(&p.data).is_ok()
        {
            (1, mac(&self.key, &[&[1], &p.data]))
        } else if let Some(identity) = &p.identity
            && image_valid(&p.data, p.width, p.height)
            && (1..=MAX_THUMB).contains(&p.thumbnail.len())
        {
            (
                2,
                mac(
                    &self.key,
                    &[
                        &[2],
                        &p.width.to_le_bytes(),
                        &p.height.to_le_bytes(),
                        identity,
                    ],
                ),
            )
        } else {
            return Ok(0);
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let duplicate: Option<i64> = tx
            .query_row(
                "UPDATE clip SET last_copied_at_utc=?1 WHERE content_key=?2 RETURNING id",
                params![now, hash],
                |r| r.get(0),
            )
            .optional()?;
        let id = if let Some(id) = duplicate {
            id
        } else {
            let body = dpapi(&p.data, true)?;
            let thumb = (kind == 2).then(|| dpapi(&p.thumbnail, true)).transpose()?;
            let size = body.len() + thumb.as_ref().map_or(0, Vec::len);
            tx.execute("INSERT INTO clip(kind,content_key,captured_at_utc,last_copied_at_utc,byte_size,width,height,thumbnail,payload)
                 VALUES (?1,?2,?3,?3,?4,?5,?6,?7,?8)",params![kind,hash,now,i64::try_from(size)?,p.width,p.height,thumb,body])?;
            tx.last_insert_rowid()
        };
        Self::prune_tx(&tx, now)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn set_pinned(&mut self, id: i64, pinned: bool, now: i64) -> Result<bool> {
        self.batch(&[id], Some(pinned), now)
    }

    pub fn batch(&mut self, ids: &[i64], pin: Option<bool>, now: i64) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for &id in ids {
            let changed = if let Some(pinned) = pin {
                tx.execute("UPDATE clip AS c SET pinned=?1 WHERE id=?2 AND
            (?1=0 OR pinned=1 OR (SELECT count(*)<100 AND coalesce(sum(byte_size),0)+c.byte_size<=?3 FROM clip WHERE pinned=1))",
            params![pinned,id,MAX_BYTES/2])?
            } else {
                tx.execute("DELETE FROM clip WHERE id=?", [id])?
            };
            if changed == 0 {
                return Ok(false);
            }
        }
        if pin.is_some() {
            Self::prune_tx(&tx, now)?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn exists(&self, id: i64) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT EXISTS(SELECT 1 FROM clip WHERE id=?)", [id], |r| {
                r.get(0)
            })?)
    }

    pub fn copy_selection(&self, ids: &[i64], merge: bool) -> Result<Payload> {
        ensure!(!ids.is_empty() && (merge || ids.len() == 1));
        let mut result = Payload::default();
        for &id in ids {
            let value = self.get(id)?.ok_or_else(|| anyhow::anyhow!("记录已变化"))?;
            if !merge {
                return Ok(value);
            }
            ensure!(value.width == 0);
            if !result.data.is_empty() {
                result.data.extend_from_slice(b"\r\n");
            }
            ensure!(result.data.len() + value.data.len() <= MAX_TEXT);
            result.data.extend(value.data);
        }
        Ok(result)
    }

    pub fn delete(&self, id: i64) -> Result<bool> {
        Ok(self.db.execute("DELETE FROM clip WHERE id=?", [id])? > 0)
    }

    pub fn clear(&self, all: bool) -> Result<usize> {
        Ok(self
            .db
            .execute("DELETE FROM clip WHERE ? OR pinned=0", [all])?)
    }

    pub fn prune(&mut self, now: i64) -> Result<usize> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count = Self::prune_tx(&tx, now)?;
        tx.commit()?;
        Ok(count)
    }

    fn prune_tx(tx: &rusqlite::Transaction<'_>, now: i64) -> Result<usize> {
        let expired = tx.execute(
            "DELETE FROM clip WHERE pinned=0 AND last_copied_at_utc<=?",
            [now - RETENTION],
        )?;
        let extra = tx.execute("DELETE FROM clip WHERE id IN (
            SELECT id FROM (
                SELECT id,row_number() OVER recent_first AS pos,sum(byte_size) OVER recent_first AS total
                FROM clip WHERE pinned=0
                WINDOW recent_first AS (ORDER BY last_copied_at_utc DESC,id DESC)
            ) WHERE pos>500 OR total> ?-(SELECT coalesce(sum(byte_size),0) FROM clip WHERE pinned=1)
        )",[MAX_BYTES])?;
        Ok(expired + extra)
    }

    pub fn stats(&self) -> Result<Stats> {
        Ok(self.db.query_row(
            "SELECT count(*),coalesce(sum(pinned),0),coalesce(sum(byte_size),0) FROM clip",
            [],
            |r| {
                Ok(Stats {
                    count: r.get::<_, u32>(0)? as usize,
                    pinned: r.get::<_, u32>(1)? as usize,
                    bytes: r.get::<_, u32>(2)?.into(),
                })
            },
        )?)
    }

    pub fn reclaim(&self) -> Result<()> {
        if self
            .db
            .query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))?
            > 256
        {
            self.db.execute_batch("PRAGMA incremental_vacuum(1024);")?;
        }
        self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub fn query(
        &mut self,
        kind: u8,
        pinned: bool,
        query: &str,
        skip: usize,
        take: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Page> {
        self.filtered(
            kind,
            pinned,
            query,
            skip..skip.saturating_add(take),
            0..=i64::MAX,
            cancelled,
        )
    }

    pub fn filtered(
        &mut self,
        kind: u8,
        pinned: bool,
        query: &str,
        page: std::ops::Range<usize>,
        dates: std::ops::RangeInclusive<i64>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Page> {
        let mut skip = page.start;
        let take = page.len();
        ensure!(!cancelled(), "查询已取消");
        let mut page = Page::default();
        if take == 0 || (!query.is_empty() && kind == 2) {
            return Ok(page);
        }
        let filter = if query.is_empty() { kind } else { 1 };
        let offset = if query.is_empty() && !self.saw_unreadable {
            skip
        } else {
            0
        };
        skip -= offset;
        // Never pass plaintext or search terms to SQLite. Image bytes are lazy.
        let mut stmt = self.db.prepare_cached(
            "SELECT id,last_copied_at_utc,pinned,width,height,
            CASE WHEN kind=1 THEN payload END FROM clip
            WHERE (?1=0 OR kind=?1) AND (?2=0 OR pinned=1) AND last_copied_at_utc BETWEEN ?4 AND ?5
            ORDER BY last_copied_at_utc DESC,id DESC LIMIT -1 OFFSET ?3",
        )?;
        let mut rows = stmt.query(params![
            filter,
            pinned,
            i64::try_from(offset)?,
            dates.start(),
            dates.end()
        ])?;
        while page.rows.len() < take {
            ensure!(!cancelled(), "查询已取消");
            let Some(row) = rows.next()? else {
                break;
            };
            let text = if let Some(cipher) = row.get::<_, Option<Vec<u8>>>(5)? {
                let result = dpapi(&cipher, false).and_then(|data| {
                    let original = Zeroizing::new(data);
                    Ok(summarize(text_body(&original)?, query))
                });
                match result {
                    Ok(None) => continue,
                    Ok(found) => found,
                    Err(_) => {
                        self.saw_unreadable = true;
                        page.had_errors = true;
                        continue;
                    }
                }
            } else {
                None
            };
            if skip > 0 {
                skip -= 1;
                continue;
            }
            page.rows.push(Row {
                id: row.get(0)?,
                last_copied: row.get(1)?,
                pinned: row.get(2)?,
                width: row.get(3)?,
                height: row.get(4)?,
                text,
            });
        }
        ensure!(!cancelled(), "查询已取消");
        Ok(page)
    }

    pub fn get(&self, id: i64) -> Result<Option<Payload>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT kind,width,height,payload FROM clip WHERE id=?")?;
        let mut rows = stmt.query([id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let width = row.get(1)?;
        let height = row.get(2)?;
        let mut data = Zeroizing::new(dpapi(row.get_ref(3)?.as_blob()?, false)?);
        match row.get::<_, i32>(0)? {
            1 if width == 0 && height == 0 => {
                text_body(&data)?;
            }
            2 if image_valid(&data, width, height) => (),
            _ => bail!("无效历史条目"),
        }
        Ok(Some(Payload {
            data: std::mem::take(&mut *data),
            width,
            height,
            ..Payload::default()
        }))
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>> {
        let thumb: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT thumbnail FROM clip WHERE id=? AND kind=2",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        thumb
            .map(|encrypted| {
                let mut data = Zeroizing::new(dpapi(&encrypted, false)?);
                ensure!((1..=MAX_THUMB).contains(&data.len()), "无效缩略图");
                Ok(std::mem::take(&mut *data))
            })
            .transpose()
    }

    pub(crate) fn backup(&self, stage: &Path, cancelled: &impl Fn() -> bool) -> Result<()> {
        let path = stage.join("history.db");
        std::fs::File::create_new(&path)?;
        {
            let mut target = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            target.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
            let backup = Backup::new(&self.db, &mut target)?;
            loop {
                ensure!(!cancelled(), "迁移已取消");
                match backup.step(256)? {
                    StepResult::Done => break,
                    StepResult::More => continue,
                    _ => bail!("历史库忙，请稍后再试"),
                }
            }
        }
        let check = Self::connect(stage, Some(&self.vault_id))?;
        let result: String = check
            .db
            .query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        ensure!(
            result == "ok" && check.stats()? == self.stats()?,
            "迁移校验失败"
        );
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::open;
    use tempfile::tempdir;

    fn text(s: &str) -> Payload {
        Payload {
            data: s.as_bytes().to_vec(),
            ..Payload::default()
        }
    }

    fn image(seed: u8) -> Payload {
        Payload {
            data: vec![seed; 256],
            width: 32,
            height: 32,
            thumbnail: vec![seed; 24],
            identity: Some([seed; 32]),
        }
    }

    #[test]
    fn full_count_survives_search_reopen_and_copy() -> Result<()> {
        let root = tempdir()?;
        let value = "甲".repeat(200) + "尾部目标";
        let mut db = open(root.path())?;
        let id = db.capture(&text(&value), ticks())?;
        drop(db);
        let mut db = open(root.path())?;
        let page = db.query(0, false, "目标", 0, 1, || false)?;
        let info = page.rows[0].text.as_ref().unwrap();
        assert_eq!(info.character_count, 204);
        assert!(info.truncated && info.snippet.contains("目标"));
        assert_eq!(db.get(id)?.unwrap().data, value.as_bytes());
        assert_eq!(db.capture(&text(&value), ticks())?, id);
        for (value, count) in [
            ("…正文…", 4),
            ("A\r\n中", 3),
            ("e\u{301}", 1),
            ("👨‍👩‍👧‍👦", 1),
            ("🇨🇳", 1),
            ("   ", 3),
            ("https://a.co", 12),
            (&"x".repeat(65536), 65536),
        ] {
            let id = db.capture(&text(value), ticks())?;
            let page = db.query(1, false, "", 0, 1, || false)?;
            assert_eq!(page.rows[0].text.as_ref().unwrap().character_count, count);
            assert_eq!(db.get(id)?.unwrap().data, value.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn bounds_roundtrip_and_lazy_image_identity() -> Result<()> {
        let root = tempdir()?;
        let mut db = open(root.path())?;
        let now = ticks();
        for invalid in [
            text(""),
            text("a\0b"),
            text(&"x".repeat(65537)),
            Payload {
                data: vec![0xff],
                ..Payload::default()
            },
            Payload {
                width: u32::MAX,
                height: u32::MAX,
                ..image(1)
            },
            Payload {
                identity: None,
                ..image(1)
            },
            Payload {
                thumbnail: vec![],
                ..image(1)
            },
        ] {
            assert_eq!(db.capture(&invalid, now)?, 0);
        }
        let id = db.capture(&image(3), now)?;
        let second = Payload {
            data: vec![4],
            ..image(3)
        };
        assert_eq!(db.capture(&second, now + 1)?, id);
        assert_ne!(
            db.capture(
                &Payload {
                    height: 31,
                    ..second
                },
                now
            )?,
            id
        );
        assert_eq!(db.get(id)?.unwrap().data, image(3).data);
        assert_eq!(db.thumbnail(id)?.unwrap(), image(3).thumbnail);
        assert!(db.query(2, false, "图片", 0, 2, || false)?.rows.is_empty());
        db.db.execute(
            "UPDATE clip SET thumbnail=zeroblob(length(thumbnail)) WHERE id=?",
            [id],
        )?;
        assert!(db.thumbnail(id).is_err());
        assert_eq!(db.query(2, false, "", 0, 2, || false)?.rows.len(), 2);
        Ok(())
    }

    #[test]
    fn unreadable_text_does_not_hide_next_page() -> Result<()> {
        let root = tempdir()?;
        let mut db = open(root.path())?;
        for payload in [text("old"), image(1), text("damaged"), text("new")] {
            db.capture(&payload, ticks())?;
        }
        db.db.execute(
            "UPDATE clip SET payload=zeroblob(length(payload)) WHERE id=3",
            [],
        )?;
        let first = db.query(0, false, "", 0, 2, || false)?;
        assert!(first.had_errors);
        assert_eq!(first.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [4, 2]);
        assert_eq!(db.query(0, false, "", 2, 2, || false)?.rows[0].id, 1);
        assert!(db.query(0, false, "", 0, 10, || true).is_err());
        assert!(db.get(3).is_err());
        assert_eq!(db.stats()?.count, 4);
        assert!(db.delete(3)? && !db.delete(3)?);
        assert!(!db.query(0, false, "", 0, 10, || false)?.had_errors);
        Ok(())
    }

    #[test]
    fn pin_clear_expiry_and_atomic_pruning() -> Result<()> {
        let root = tempdir()?;
        let mut db = open(root.path())?;
        let now = ticks();
        let pin = db.capture(&text("pin"), now)?;
        assert!(db.set_pinned(pin, true, now)?);
        db.capture(&text("normal"), now)?;
        let cutoff = now + RETENTION;
        assert_eq!(db.prune(cutoff - 1)?, 0);
        db.db.execute_batch("CREATE TRIGGER abort_prune BEFORE DELETE ON clip BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(db.capture(&text("after"), cutoff).is_err());
        assert_eq!(db.stats()?.count, 2);
        db.db.execute_batch("DROP TRIGGER abort_prune;")?;
        assert_eq!(db.prune(cutoff)?, 1);
        assert_eq!(db.clear(false)?, 0);
        assert!(db.set_pinned(pin, false, cutoff)?);
        assert!(db.get(pin)?.is_none());
        assert_eq!(db.clear(true)?, 0);
        db.reclaim()?;
        Ok(())
    }

    #[test]
    fn rejects_unknown_schema_and_damaged_key_without_reinitialization() -> Result<()> {
        let root = tempdir()?;
        let mut db = open(root.path())?;
        db.capture(&text("retained"), ticks())?;
        db.db.execute_batch("PRAGMA user_version=50")?;
        drop(db);
        assert!(open(root.path()).is_err());
        let path = root.path().join("history.db");
        Connection::open(&path)?.execute_batch("PRAGMA user_version=1")?;
        let db = open(root.path())?;
        assert_eq!(db.stats()?.count, 1);
        db.db
            .execute_batch("UPDATE vault SET wrapped_key=zeroblob(32);")?;
        drop(db);
        assert!(open(root.path()).is_err());
        let raw = Connection::open(&path)?;
        assert_eq!(
            raw.query_row("SELECT wrapped_key FROM vault", [], |r| r
                .get::<_, Vec<u8>>(0))?,
            vec![0; 32]
        );
        raw.execute_batch("DELETE FROM vault")?;
        drop(raw);
        assert!(open(root.path()).is_err());
        Ok(())
    }

    #[test]
    fn literal_search_and_compound_filters_keep_original_payload() -> Result<()> {
        let dir = tempdir()?;
        let mut db = open(dir.path())?;
        let now = ticks();
        let literal = " \r\nAbC 中文 % _  ";
        let id = db.capture(&text(literal), now)?;
        db.capture(&text("abc 中文 ' OR 1=1 --"), now)?;
        db.capture(&image(1), now)?;
        db.set_pinned(id, true, now)?;
        for query in ["%", "_", "ABC 中文", "  "] {
            let page = db.query(1, true, query, 0, 5, || false)?;
            assert_eq!(page.rows.len(), 1);
            assert_eq!(page.rows[0].id, id);
        }
        assert_eq!(db.query(0, false, "abc", 1, 1, || false)?.rows[0].id, id);
        assert_eq!(
            db.query(0, false, "' OR 1=1 --", 0, 5, || false)?
                .rows
                .len(),
            1
        );
        assert_eq!(db.get(id)?.unwrap().data, literal.as_bytes());
        Ok(())
    }

    #[test]
    #[ignore = "writes >256 MiB to an isolated temporary fixture"]
    fn encrypted_byte_limits() -> Result<()> {
        let dir = tempdir()?;
        let mut db = open(dir.path())?;
        let now = ticks();
        let mut payload = image(1);
        payload.data.resize(MAX_IMAGE, 5);
        for n in 1..=26 {
            payload.identity = Some([n; 32]);
            let id = db.capture(&payload, now)?;
            if n <= 13 {
                assert_eq!(db.set_pinned(id, true, now)?, n <= 12);
            }
        }
        let stats = db.stats()?;
        assert_eq!((stats.count, stats.pinned), (25, 12));
        assert!(stats.bytes <= MAX_BYTES as u64);
        assert!(db.get(1)?.is_some() && db.get(13)?.is_none() && db.get(14)?.is_some());
        Ok(())
    }

    #[test]
    fn evicts_oldest_first_and_preserves_pinned() -> Result<()> {
        let root = tempdir()?;
        let mut db = open(root.path())?;
        let now = ticks();
        for n in 1..=601 {
            let id = db.capture(&text(&n.to_string()), now)?;
            if n <= 101 {
                assert_eq!(db.set_pinned(id, true, now)?, n <= 100);
            }
        }
        let stats = db.stats()?;
        assert_eq!((stats.count, stats.pinned), (600, 100));
        assert!(db.get(101)?.is_none() && db.get(102)?.is_some());
        assert!(db.set_pinned(1, true, now)?);
        assert!(db.set_pinned(1, false, now)? && db.get(1)?.is_none());
        Ok(())
    }
}

#[test]
#[ignore = "requires .NET 10 SDK and SOFTCLIP_V02 pointing to a v0.2 source tree"]
fn legacy_roundtrip() -> Result<()> {
    use crate::{location::open, prefs::Preferences};
    use std::{fs, process::Command};
    let legacy = PathBuf::from(
        std::env::var_os("SOFTCLIP_V02").ok_or_else(|| anyhow::anyhow!("set SOFTCLIP_V02"))?,
    )
    .join("src");
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    for part in [
        "SoftClip.Core/History.cs",
        "SoftClip.Core/HistoryStore.cs",
        "SoftClip.Desktop/Preferences.cs",
        "SoftClip.Desktop/Views/PanelContract.cs",
        "SoftClip.Desktop/HistoryLocation.cs",
    ] {
        fs::copy(
            legacy.join(part),
            root.join(Path::new(part).file_name().unwrap()),
        )?;
    }
    #[cfg(windows)]
    fs::copy(
        legacy.join("SoftClip.Desktop/LocalProtection.cs"),
        root.join("LocalProtection.cs"),
    )?;
    #[cfg(not(windows))]
    fs::write(
        root.join("LocalProtection.cs"),
        include_str!("../tests/interop/Synthetic.cs"),
    )?;
    fs::write(
        root.join("Fixture.csproj"),
        include_str!("../tests/interop/Fixture.csproj"),
    )?;
    fs::write(
        root.join("Program.cs"),
        include_str!("../tests/interop/Program.cs"),
    )?;
    let run = |action: &str| -> Result<()> {
        let status = Command::new("dotnet")
            .current_dir(root)
            .args(["run", "--project", "Fixture.csproj", "--", action])
            .status()?;
        ensure!(status.success(), ".NET legacy fixture failed");
        Ok(())
    };
    run("seed")?;
    let bootstrap = root.join("fixture");
    let mut prefs = Preferences::read(&bootstrap)?;
    assert!(!prefs.recording && prefs.auto_paste && prefs.shortcut == "Ctrl+Shift+B");
    prefs.shortcut = "Ctrl+Alt+N".into();
    prefs.write(&bootstrap)?;
    let mut db = open(&bootstrap)?;
    assert_eq!(db.folder, root.join("旧版/SoftClip History"));
    let page = db.query(0, true, "目标", 0, 1, || false)?;
    assert_eq!(page.rows[0].text.as_ref().unwrap().character_count, 204);
    let text = db.get(1)?.unwrap();
    assert_eq!(text.data, ("甲".repeat(200) + "尾部目标").as_bytes());
    assert_eq!(db.capture(&text, ticks())?, 1);
    let pic = db.get(2)?.unwrap();
    assert_eq!(pic.data, db.thumbnail(2)?.unwrap());
    let recaptured = crate::platform::codec::read_image(&pic.data, true).unwrap();
    assert_eq!(db.capture(&recaptured, ticks())?, 2);
    let added = Payload {
        data: "Rust 回写 e\u{301}\r\n🌏".as_bytes().to_vec(),
        ..Payload::default()
    };
    assert_eq!(db.capture(&added, ticks())?, 3);
    let parent = root.join("新版");
    fs::create_dir(&parent)?;
    db.migrate(&bootstrap, &parent, || false)?;
    drop(db);
    assert_eq!(open(&bootstrap)?.capture(&added, ticks())?, 3);
    let fresh = root.join("fresh");
    fs::create_dir(&fresh)?;
    assert_eq!(open(&fresh)?.capture(&added, ticks())?, 1);
    run("verify")
}
