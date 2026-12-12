//! CI contract check for evidence emitted by the actual CLI.
use std::path::PathBuf;

fn main() {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("evidence JSON path"));
    let evidence = uncopy_review::model::load(&path).expect("read CLI-produced schema-1 report");
    assert_eq!(evidence.videos.len(), 2);
    assert!(evidence.incomplete.is_empty());
    assert!(!evidence.matches.is_empty());
    assert!(!evidence.pairs.is_empty());
    assert!(evidence.group_count > 0);
    println!(
        "Read {} videos, {} matches and {} review groups",
        evidence.videos.len(),
        evidence.matches.len(),
        evidence.group_count
    );
}
