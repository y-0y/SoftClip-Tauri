use anyhow::Result;
use softclip_rust::{
    location,
    store::{Payload, ticks},
};

#[test]
fn dates_precede_paging_and_selection_is_atomic() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut db = location::open(temp.path())?;
    let now = ticks();
    let mut ids = vec![];
    for i in 0..105 {
        ids.push(db.capture(
            &Payload {
                data: format!("记录 {i}").into_bytes(),
                ..Default::default()
            },
            now + i,
        )?);
    }
    let page = db.filtered(1, false, "记录", 50..100, now + 48..=now + 102, || false)?;
    assert_eq!(page.rows.len(), 5);
    assert_eq!(page.rows[4].id, ids[48]);
    assert!(db.batch(&ids[..99], Some(true), now)?);
    assert!(!db.batch(&ids[98..101], Some(true), now)?);
    assert_eq!(db.stats()?.pinned, 99);
    assert!(!db.batch(&[ids[0], i64::MAX], None, now)?);
    assert!(db.exists(ids[0])?);
    assert_eq!(
        db.copy_selection(&[ids[104], ids[0]], true)?.data,
        "记录 104\r\n记录 0".as_bytes()
    );
    assert!(db.batch(&ids[0..2], None, now)?);
    assert_eq!(db.stats()?.pinned, 97);
    Ok(())
}
#[test]
fn merged_size_includes_newlines() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut db = location::open(temp.path())?;
    let now = ticks();
    let capture = |n| Payload {
        data: vec![b'x'; n],
        ..Default::default()
    };
    let id = db.capture(&capture(65533), now)?;
    let short = db.capture(&capture(1), now)?;
    let long = db.capture(&capture(2), now)?;
    assert_eq!(db.copy_selection(&[id, short], true)?.data.len(), 65536);
    assert!(db.copy_selection(&[id, long], true).is_err());
    Ok(())
}
