use std::fs;

use uncopy_core::scan_exact;

#[test]
fn groups_identical_content_across_folders_and_extensions() -> std::io::Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let nested = root.join("nested");
    fs::create_dir(&nested)?;
    fs::write(root.join("a.mp4"), b"same")?;
    fs::write(nested.join("b.MKV"), b"same")?;
    fs::write(root.join("different.mp4"), b"diff")?;
    fs::write(root.join("ignored.txt"), b"same")?;

    let report = scan_exact([root, &nested]);
    assert!(report.issues.is_empty());
    assert_eq!(report.groups.len(), 1);
    let canonical = root.canonicalize()?;
    assert_eq!(
        report.groups[0].paths,
        [canonical.join("a.mp4"), canonical.join("nested/b.MKV")]
    );
    assert_eq!(report.groups[0].size_bytes, 4);
    Ok(())
}

#[test]
fn scans_explicit_files_and_reports_missing_roots() -> std::io::Result<()> {
    let directory = tempfile::tempdir()?;
    let a = directory.path().join("a");
    let b = directory.path().join("b");
    let missing = directory.path().join("missing");
    fs::write(&a, b"same")?;
    fs::write(&b, b"same")?;

    let report = scan_exact([&a, &b, &missing]);
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].path, missing);
    assert_eq!(report.issues[0].error.kind(), std::io::ErrorKind::NotFound);
    Ok(())
}
