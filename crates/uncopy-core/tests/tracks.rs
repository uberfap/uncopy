use std::{fs, process::Command};
use uncopy_core::tracks::{Kind, inspect};

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn inventory_multistream_fixture_and_source_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multiple.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=32x32:rate=4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-t",
            "1",
            "-threads",
            "1",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    let inventory = inspect(&path).unwrap();
    assert_eq!(
        inventory
            .streams()
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>(),
        vec![Kind::Video, Kind::Audio, Kind::Audio]
    );
    assert_eq!(inventory.byte_len(), fs::metadata(&path).unwrap().len());
    inventory.revalidate().unwrap();
    let copy = dir.path().join("copy.mkv");
    fs::copy(&path, &copy).unwrap();
    let copy_inventory = inspect(&copy).unwrap();
    let compared = uncopy_core::track_analysis::compare(&inventory, &copy_inventory).unwrap();
    assert!(compared.same_file_content);
    assert!(
        compared.left.iter().all(|track| {
            track.finding == uncopy_core::track_analysis::Finding::SameFileContent
        })
    );
    fs::write(&path, b"changed generated fixture").unwrap();
    assert!(inventory.revalidate().is_err());
    assert!(uncopy_core::track_analysis::compare(&inventory, &copy_inventory).is_err());
    assert!(inspect(&path).is_err());
}
