//! Only synthetic buffers, sequence numbers and isolated Windows DPAPI stores.
use softclip_rust::store;

#[path = "../src/platform/codec.rs"]
mod codec;
#[path = "../src/platform/gate.rs"]
mod gate;

mod baseline {
    use super::{codec, gate::Gate};
    use anyhow::Result;
    use image::{ImageEncoder, Rgba, RgbaImage, codecs::png::PngEncoder};
    use softclip_rust::{location::open, prefs::Preferences, store::ticks};
    use std::cell::Cell;
    use tempfile::tempdir;

    #[test]
    fn last_write_supersedes_earlier_paste_even_across_sequence_wrap() {
        let gate = Gate::default();
        gate.set_locked(false);
        gate.wrote(u32::MAX);
        gate.wrote(1);
        assert!(!gate.owns(u32::MAX) && !gate.take_paste(u32::MAX));
        assert!(gate.take_paste(1));
        assert!(!gate.take_paste(1));
        gate.wrote(2);
        gate.set_locked(true);
        gate.set_locked(false);
        assert!(!gate.take_paste(2));
    }

    #[test]
    fn no_backfill_after_first_consent_or_restart_while_paused() -> Result<()> {
        let dir = tempdir()?;
        let mut prefs = Preferences::read(dir.path())?;
        assert!(!prefs.auto_paste && !prefs.recording);
        let gate = Gate::default();
        gate.set_locked(false);
        assert!(!gate.observe(10));
        prefs.welcome_done = true;
        prefs.ever_enabled = true;
        prefs.recording = true;
        prefs.write(dir.path())?;
        gate.set_recording(Preferences::read(dir.path())?.recording);
        assert!(!gate.accepts(10) && gate.observe(11));
        prefs.recording = false;
        prefs.write(dir.path())?;
        let resume = Preferences::read(dir.path())?;
        assert!(resume.ever_enabled && !resume.recording && !resume.auto_paste);
        gate.set_recording(resume.recording);
        assert!(!gate.accepts(11) && !gate.observe(12));
        Ok(())
    }

    #[test]
    fn same_tick_pages_and_recapture_keep_pinned_identity() -> Result<()> {
        let dir = tempdir()?;
        let mut db = open(dir.path())?;
        let now = ticks();
        let mut ids = Vec::new();
        for i in 0..53 {
            let bytes = codec::write_text(format!("item-{i}").as_bytes()).unwrap();
            let id = db.capture(&codec::read_text(&bytes).unwrap(), now)?;
            assert!(db.set_pinned(id, true, now)?);
            ids.push(id);
        }
        let duplicate = db.get(ids[0])?.unwrap();
        assert_eq!(db.capture(&duplicate, now + 1)?, ids[0]);
        assert_eq!(db.stats()?.count, 53);
        let mut seen = Vec::new();
        for (offset, size) in [(0, 50), (50, 3), (53, 0)] {
            let page = db.query(1, true, "ITEM-", offset, 50, || false)?;
            assert!(!page.had_errors && page.rows.len() == size);
            seen.extend(page.rows.into_iter().map(|row| row.id));
        }
        ids[1..].reverse();
        assert_eq!(seen, ids);
        Ok(())
    }

    #[test]
    fn cancelled_scan_does_not_return_partial_page_or_poison_next_query() -> Result<()> {
        let dir = tempdir()?;
        let mut db = open(dir.path())?;
        for body in ["old", "new"] {
            let bytes = codec::write_text(body.as_bytes()).unwrap();
            db.capture(&codec::read_text(&bytes).unwrap(), ticks())?;
        }
        let calls = Cell::new(0);
        let cancelled = db.query(0, false, "", 0, 50, || {
            calls.set(calls.get() + 1);
            calls.get() == 3
        });
        assert!(cancelled.is_err());
        let fresh = db.query(1, false, "old", 0, 50, || false)?;
        assert_eq!(fresh.rows.len(), 1);
        assert!(db.get(fresh.rows[0].id)?.unwrap().data == b"old");
        Ok(())
    }

    #[test]
    fn encrypted_literal_text_survives_reopen_and_utf16_writeback() -> Result<()> {
        let dir = tempdir()?;
        let original = " 👨‍👩‍👧‍👦\r\n".repeat(90) + "<script>合成</script>  ";
        let wire = codec::write_text(original.as_bytes()).unwrap();
        let mut db = open(dir.path())?;
        let id = db.capture(&codec::read_text(&wire).unwrap(), ticks())?;
        drop(db);
        let file = dir.path().join("history.db");
        let raw = rusqlite::Connection::open(&file)?;
        let (app, version, key_len, cipher): (i64, i64, i64, Vec<u8>) = raw.query_row(
            "SELECT application_id, user_version, length(content_key), payload
             FROM pragma_application_id, pragma_user_version, clip WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!((app, version, key_len), (0x53434C50, 1, 32));
        assert!(!cipher.windows(8).any(|w| w == b"<script>"));
        drop(raw);
        let mut reopened = open(dir.path())?;
        let page = reopened.query(1, false, "<SCRIPT>", 0, 50, || false)?;
        let summary = page.rows[0].text.as_ref().unwrap();
        assert!(summary.truncated && summary.snippet.contains("<script>"));
        assert_eq!(summary.character_count, 270 + 21);
        let full = reopened.get(id)?.unwrap();
        assert!(codec::write_text(&full.data).unwrap() == wire);
        Ok(())
    }

    #[test]
    fn transparent_png_migrates_and_dib_recapture_keeps_original_and_pin() -> Result<()> {
        let root = tempdir()?;
        let destination = tempdir()?;
        let rgba = RgbaImage::from_fn(448, 112, |x, y| {
            Rgba([x as u8, y as u8, 57, (x % 256) as u8])
        });
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(&rgba, 448, 112, image::ExtendedColorType::Rgba8)?;
        let payload = codec::read_image(&png, true).unwrap();
        let mut db = open(root.path())?;
        let id = db.capture(&payload, ticks())?;
        assert!(db.set_pinned(id, true, ticks())?);
        db.migrate(root.path(), destination.path(), || false)?;
        drop(db);
        let mut reopened = open(root.path())?;
        let full = reopened.get(id)?.unwrap();
        assert!(image::load_from_memory(&full.data)?.to_rgba8() == rgba);
        let thumb = image::load_from_memory(&reopened.thumbnail(id)?.unwrap())?;
        assert_eq!((thumb.width(), thumb.height()), (224, 56));
        let dib = codec::prepare_dib(&full).unwrap();
        assert_eq!(
            reopened.capture(&codec::read_image(&dib, false).unwrap(), ticks())?,
            id
        );
        let page = reopened.query(2, true, "", 0, 50, || false)?;
        assert_eq!(page.rows.len(), 1);
        let row = &page.rows[0];
        assert_eq!((row.id, row.width, row.height), (id, 448, 112));
        assert!(row.text.is_none() && reopened.get(id)?.unwrap().data == payload.data);
        assert_eq!(reopened.clear(false)?, 0);
        assert_eq!(reopened.clear(true)?, 1);
        assert!(reopened.get(id)?.is_none() && reopened.thumbnail(id)?.is_none());
        Ok(())
    }
}
