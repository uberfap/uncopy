use crate::frame;

// Keep original presentation times even when seeking between frames. The
// wrapped-frame encoder exposes timestamps without encoding video pixels.
pub fn frame_times(path: &str, seconds: f64) -> Result<Vec<f64>, String> {
    let mut command = frame::input(path, seconds)?;
    command.args([
        "-copyts",
        "-start_at_zero",
        "-frames:v",
        "300",
        "-c:v",
        "wrapped_avframe",
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        "1:1000000",
        "-f",
        "framecrc",
    ]);
    let bytes = frame::capture(command, 128 << 10, false)?;
    let data = String::from_utf8_lossy(&bytes);
    if !data.lines().any(|line| line.trim() == "#tb 0: 1/1000000") {
        return Err("Unexpected frame time base.".into());
    }
    let times: Vec<_> = data
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split(',').nth(2)?.trim().parse::<i64>().ok())
        .map(|pts| pts as f64 / 1_000_000.0)
        .collect();
    if times.is_empty() {
        return Err("No presentation timestamps available.".into());
    }
    Ok(times)
}
