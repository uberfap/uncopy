//! Test-only bridge for the browser archive smoke test. Reuses the real
//! archive and session modules; no native dialog or media access is mocked here.
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    path::Path,
    time::Instant,
};
use uncopy_desktop::{library_input, review_scope::ReviewScope, sessions, strict_json};

#[derive(Serialize)]
struct Opened {
    report: uncopy_review::model::Evidence,
    path: String,
    key: String,
    evidence_hash: String,
    saved: Option<sessions::Stored>,
    review_issue: Option<String>,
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
            let scope = ReviewScope::library(&report)?;
            let read = scope.read_saved(Path::new(&args[2]), &key);
            let saved = read.saved;
            let review_issue = read.issue;
            let session_ms = started.elapsed().as_secs_f64() * 1000.0;
            let opened = Opened {
                report,
                path: path.to_string_lossy().into_owned(),
                key,
                evidence_hash,
                saved,
                review_issue,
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
        (Some("save_scoped"), 5) => {
            let (report, actual_key, _) = library_input::load(Path::new(&args[1]))?;
            let key = args[3].to_str().ok_or("Invalid key argument.")?;
            if actual_key != key {
                return Err("Review source identity differs.".into());
            }
            let scope = ReviewScope::library(&report)?;
            let revision = args[4]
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
            scope.validate(key, &data)?;
            let revision =
                sessions::save_checked(Path::new(&args[2]), key, revision, data, |stored| {
                    scope.validate(key, &stored.data)
                })?;
            println!("{revision}");
        }
        (Some("recover"), 5) => {
            let (report, actual_key, _) = library_input::load(Path::new(&args[1]))?;
            let key = args[3].to_str().ok_or("Invalid key argument.")?;
            if actual_key != key {
                return Err("Recovery source identity differs.".into());
            }
            let scope = ReviewScope::library(&report)?;
            let root = Path::new(&args[2]);
            if scope.read_saved(root, key).issue.is_none() {
                return Err("Saved review is available; no recovery copy required.".into());
            }
            sessions::copy_recovery(root, key, Path::new(&args[4]))?;
            println!("true");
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
