//! Compare native selected frame timestamps at a known candidate alignment.
use std::path::Path;
use uncopy_core::spatial_features::{
    correspondence::Similarity, decode_spatial_batch, timestamps::decode_timestamped_spatial_batch,
    verification::verify_similarity,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 6 {
        return Err(
            "usage: spatial_pts_probe QUERY TARGET QUERY_START TARGET_START COUNT SIZE".into(),
        );
    }
    let query_start: f64 = args[2].to_string_lossy().parse()?;
    let target_start: f64 = args[3].to_string_lossy().parse()?;
    let count: usize = args[4].to_string_lossy().parse()?;
    let size: usize = args[5].to_string_lossy().parse()?;
    let query = Path::new(&args[0]);
    let target = Path::new(&args[1]);
    let left = decode_timestamped_spatial_batch(query, query_start, count, size)?;
    let right = decode_timestamped_spatial_batch(target, target_start, count, size)?;
    let scheduled_left = decode_spatial_batch(query, query_start, count, size)?;
    let scheduled_right = decode_spatial_batch(target, target_start, count, size)?;
    let identity = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    println!("native PTS on normalized FFmpeg timeline; pair by index only, identity geometry");
    println!("query_seek={query_start:.6} target_seek={target_start:.6} count={count} size={size}");
    let mut native_accepted = 0;
    let mut scheduled_accepted = 0;
    let mut exact_native = 0;
    let mut exact_scheduled = 0;
    for (i, (l, r)) in left.iter().zip(&right).enumerate() {
        let native = verify_similarity(&l.frame, &r.frame, identity)?;
        let scheduled = verify_similarity(&scheduled_left[i], &scheduled_right[i], identity)?;
        native_accepted += usize::from(native.accepted);
        scheduled_accepted += usize::from(scheduled.accepted);
        let same = l.frame.width() == r.frame.width()
            && l.frame.height() == r.frame.height()
            && l.frame.pixels() == r.frame.pixels();
        let same_scheduled = scheduled_left[i].width() == scheduled_right[i].width()
            && scheduled_left[i].height() == scheduled_right[i].height()
            && scheduled_left[i].pixels() == scheduled_right[i].pixels();
        exact_native += usize::from(same);
        exact_scheduled += usize::from(same_scheduled);
        println!(
            "sample={i} query_pts={}*{}/{} target_pts={}*{}/{} query_time={:.9} target_time={:.9} observed_offset={:.9} native_corr={:?} scheduled_corr={:?} exact_native={same} exact_scheduled={same_scheduled}",
            l.pts,
            l.time_base_num,
            l.time_base_den,
            r.pts,
            r.time_base_num,
            r.time_base_den,
            l.seconds(),
            r.seconds(),
            r.seconds() - l.seconds(),
            native.correlation,
            scheduled.correlation
        );
    }
    println!(
        "native_pixel_pass={native_accepted}/{count} scheduled_pixel_pass={scheduled_accepted}/{count} exact_native={exact_native}/{count} exact_scheduled={exact_scheduled}/{count}"
    );
    Ok(())
}
