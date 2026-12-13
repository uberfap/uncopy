//! Test-only bridge for the browser archive smoke test. Reuses the real
//! archive and session modules; no native dialog or media access is mocked here.
#[path = "../src/library_input.rs"]
mod library_input;
#[allow(dead_code)]
#[path = "../src/sessions.rs"]
mod sessions;
#[path = "../src/strict_json.rs"]
mod strict_json;

use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    path::Path,
    time::Instant,
};

#[derive(Serialize)]
struct Opened {
    report: uncopy_review::model::Evidence,
    path: String,
    key: String,
    evidence_hash: String,
    saved: Option<sessions::Stored>,
    nearby_review: Option<Value>,
    warning: Option<String>,
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match (args.first().and_then(|v| v.to_str()), args.len()) {
        (Some("open"), 3) => {
            let path = Path::new(&args[1]);
            let started = Instant::now();
            let (report, key, evidence_hash) = library_input::load(path)?;
            let load_ms = started.elapsed().as_secs_f64() * 1000.0;
            let started = Instant::now();
            let saved = sessions::read(Path::new(&args[2]), &key)?;
            let session_ms = started.elapsed().as_secs_f64() * 1000.0;
            let opened = Opened {
                report,
                path: path.to_string_lossy().into_owned(),
                key,
                evidence_hash,
                saved,
                nearby_review: None,
                warning: None,
            };
            let started = Instant::now();
            let bytes = serde_json::to_vec(&opened).map_err(|e| e.to_string())?;
            let serialize_ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "{}",
                json!({
                    "load_ms": load_ms,
                    "session_ms": session_ms,
                    "serialize_ms": serialize_ms,
                    "projection_response_bytes": bytes.len(),
                })
            );
            io::stdout()
                .lock()
                .write_all(&bytes)
                .map_err(|e| e.to_string())?;
        }
        (Some("compress"), 4) => {
            let expected = args[3].to_str().ok_or("Invalid digest argument.")?;
            let started = Instant::now();
            let source = Path::new(&args[1]);
            let destination = Path::new(&args[2]);
            let size = library_input::compress(source, destination, expected)?;
            eprintln!(
                "{}",
                json!({"compress_ms": started.elapsed().as_secs_f64() * 1000.0})
            );
            println!("{size}");
        }
        (Some("save"), 4) => {
            let key = args[2].to_str().ok_or("Invalid key argument.")?;
            let revision = args[3]
                .to_str()
                .ok_or("Invalid revision argument.")?
                .parse::<u64>()
                .map_err(|e| e.to_string())?;
            let mut input = Vec::new();
            io::stdin()
                .take(64 * 1024 * 1024 + 1)
                .read_to_end(&mut input)
                .map_err(|e| e.to_string())?;
            if input.len() > 64 * 1024 * 1024 {
                return Err("Review input exceeds limit.".into());
            }
            let data = strict_json::parse(&input)?;
            let revision = sessions::save(Path::new(&args[1]), key, revision, data)?;
            println!("{revision}");
        }
        _ => return Err("Invalid archive bridge command or argument count.".into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
