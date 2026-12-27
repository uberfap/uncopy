use serde_json::json;
use std::{path::PathBuf, process::ExitCode};
use uncopy_core::{DetailPatch, DetailSource, VisualRegion, VisualTransform, compare_detail_map};

#[derive(clap::Args)]
pub(super) struct Args {
    left: PathBuf,
    right: PathBuf,
    /// Start and end are per-file seek positions, in seconds.
    #[arg(long, default_value_t = 0.)]
    left_from: f64,
    #[arg(long)]
    left_to: f64,
    #[arg(long, default_value_t = 0.)]
    right_from: f64,
    #[arg(long)]
    right_to: f64,
    /// Explicit left matched rectangle x,y,w,h in the displayed 64×64 grid.
    #[arg(long, default_value="0,0,64,64", value_parser=parse_region)]
    left_region: VisualRegion,
    /// Explicit right matched rectangle x,y,w,h in the displayed 64×64 grid.
    #[arg(long, default_value="0,0,64,64", value_parser=parse_region)]
    right_region: VisualRegion,
}

fn parse_region(s: &str) -> Result<VisualRegion, String> {
    let parts: Vec<_> = s
        .split(',')
        .map(str::parse::<u8>)
        .collect::<Result<_, _>>()
        .map_err(|_| "expected x,y,w,h on a 64×64 displayed-frame grid")?;
    let [x, y, w, h] = parts.as_slice() else {
        return Err("expected x,y,w,h".into());
    };
    if *w == 0
        || *h == 0
        || u16::from(*x) + u16::from(*w) > 64
        || u16::from(*y) + u16::from(*h) > 64
    {
        return Err("rectangle must be nonempty and inside the 64×64 grid".into());
    }
    Ok(VisualRegion {
        x: *x,
        y: *y,
        width: *w,
        height: *h,
    })
}

fn rows(cells: &[DetailPatch]) -> Vec<String> {
    use DetailPatch::*;
    cells
        .chunks_exact(32)
        .map(|row| {
            row.iter()
                .map(|p| match p {
                    Left => 'L',
                    Right => 'R',
                    Similar => '=',
                    Outside => '-',
                    LowSignal => '.',
                    Uncorrelated => 'x',
                    Unverified => '?',
                })
                .collect()
        })
        .collect()
}

pub(super) fn run(args: Args) -> ExitCode {
    let l = DetailSource {
        path: &args.left,
        from: args.left_from,
        to: args.left_to,
        region: args.left_region,
        transform: VisualTransform::Identity,
    };
    let r = DetailSource {
        path: &args.right,
        from: args.right_from,
        to: args.right_to,
        region: args.right_region,
        transform: VisualTransform::Identity,
    };
    let report = match compare_detail_map(l, r) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("uncopy: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rect = |r: VisualRegion| [r.x, r.y, r.width, r.height];
    let samples: Vec<_> = report.samples.iter().zip(report.requested_seconds).map(|(m,(a,b))|
        json!({"left_requested_seconds":a,"right_requested_seconds":b,"rows":rows(m)})).collect();
    println!(
        "{}",
        json!({
            "format":"uncopy.sampled-detail-map","version":1,"columns":32,"rows":18,
            "plane":"centered 1920x1080 display plane; top-left origin, equal aspect scale; specified crop on each side",
            "left":{"blake3":blake3::Hash::from(report.left_digest).to_hex().as_str(),"region_64":rect(l.region),"from":l.from,"to":l.to},
            "right":{"blake3":blake3::Hash::from(report.right_digest).to_hex().as_str(),"region_64":rect(r.region),"from":r.from,"to":r.to},
            "legend":{"L":"stronger correlated fine-to-broad luma edges on left","R":"stronger on right","=":"comparable measured edges","-":"insufficient sampled overlap",".":"low signal","x":"poor correspondence","?":"uncorroborated or mixed"},
            "samples":samples,"consensus_rows":rows(&report.consensus()),
            "limitations":"User-supplied alignment, first video stream, sparse requested seeks (not certified native PTS). No automatic registration. Not color, provenance, whole-file quality, unique-content, or deletion evidence."
        })
    );
    ExitCode::SUCCESS
}
