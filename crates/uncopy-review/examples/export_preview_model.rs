//! Render the actual shared review projection for documentation captures.
use std::path::PathBuf;

fn main() {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("evidence JSON path"));
    let evidence = uncopy_review::model::load(&path).expect("valid CLI report");
    assert!(
        !evidence.matches.is_empty(),
        "fixture has no matching footage"
    );
    assert!(
        evidence.incomplete.is_empty(),
        "fixture did not decode completely"
    );
    serde_json::to_writer(std::io::stdout().lock(), &evidence).expect("write review model");
}
