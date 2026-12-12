//! Native UTF-8 text logging for the visual scan commands.
use std::{
    fmt,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{Mutex, OnceLock},
};

struct Log {
    file: File,
    error: Option<io::Error>,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();
static TERMINAL_ERROR: Mutex<Option<io::Error>> = Mutex::new(None);

pub(super) fn start(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    LOG.set(Mutex::new(Log { file, error: None }))
        .map_err(|_| io::Error::other("log already initialized"))
}

pub(super) fn line(stderr: bool, args: fmt::Arguments<'_>) {
    if let Some(log) = LOG.get() {
        let mut log = log.lock().unwrap();
        let line = args.to_string();
        if log.error.is_none()
            && let Err(error) = writeln!(log.file, "{line}")
        {
            log.error = Some(error);
        }
        terminal(stderr, format_args!("{line}"));
    } else {
        terminal(stderr, args);
    }
}

fn terminal(stderr: bool, args: fmt::Arguments<'_>) {
    let result = if stderr {
        writeln!(io::stderr().lock(), "{args}")
    } else {
        writeln!(io::stdout().lock(), "{args}")
    };
    if let Err(error) = result
        && error.kind() != io::ErrorKind::BrokenPipe
    {
        let mut stored = TERMINAL_ERROR.lock().unwrap();
        if stored.is_none() {
            *stored = Some(error);
        }
    }
}

pub(super) fn finish() -> io::Result<()> {
    finish_log()?;
    if let Some(error) = TERMINAL_ERROR.lock().unwrap().take() {
        return Err(error);
    }
    Ok(())
}

fn finish_log() -> io::Result<()> {
    let Some(log) = LOG.get() else {
        return Ok(());
    };
    let mut log = log.lock().unwrap();
    if let Some(error) = log.error.take() {
        return Err(error);
    }
    log.file.flush()
}
