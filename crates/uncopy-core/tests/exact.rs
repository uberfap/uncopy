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

#[cfg(unix)]
#[test]
fn distinguishes_hard_links_from_independent_copies() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let original = dir.path().join("a.mp4");
    fs::write(&original, b"example")?;
    fs::hard_link(&original, dir.path().join("b.mp4"))?;
    fs::copy(&original, dir.path().join("c.mp4"))?;
    let report = scan_exact([dir.path()]);
    assert!(report.issues.is_empty());
    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].paths.len(), 3);
    assert_eq!(report.groups[0].distinct_files, Some(2));
    Ok(())
}

#[test]
fn all_files_includes_extensionless_files_in_directories() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("original"), b"media")?;
    fs::write(dir.path().join("copy.mp4"), b"media")?;
    assert!(scan_exact([dir.path()]).groups.is_empty());
    let report = uncopy_core::scan([dir.path()], uncopy_core::FileSelection::All);
    assert!(report.issues.is_empty());
    assert_eq!(report.groups.len(), 1);
    Ok(())
}
