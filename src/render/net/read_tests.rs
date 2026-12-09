use super::*;
use crate::runtime::FetchPool;

#[test]
fn files_read_at_once_share_one_total() {
    let dir = std::env::temp_dir().join(format!("acde-reads-{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.bin");
    std::fs::write(&file, b"abcdef").unwrap();
    let reading: &'static FetchPool = Box::leak(Box::new(FetchPool::new(10)));
    let other = reading.lend(6).expect("another read in flight");
    let refused = read_capped_from(reading, &file, 100);
    drop(other);
    let read = read_capped_from(reading, &file, 100);
    let held = reading.held();
    _ = std::fs::remove_dir_all(&dir);
    assert_eq!(refused, None, "6 + 6 bytes read at once are past the 10 all reads may take");
    assert_eq!(read.as_deref(), Some(&b"abcdef"[..]));
    assert_eq!(held, 0, "a finished read gives its bytes back");
}
