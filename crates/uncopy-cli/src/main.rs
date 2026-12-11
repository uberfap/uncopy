use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use uncopy_core::{FileSelection, ScanReport, scan};

#[derive(Parser)]
#[command(name = "uncopy", version, about = "Find duplicate media files")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Find exact matches in local folders or among explicitly named files.
    Scan {
        /// Include every regular file in scanned directories.
        #[arg(long)]
        all_files: bool,
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    let Command::Scan { paths, all_files } = Cli::parse().command;
    let report = scan(
        paths,
        if all_files {
            FileSelection::All
        } else {
            FileSelection::Media
        },
    );
    for issue in &report.issues {
        eprintln!("uncopy: {:?}: {}", issue.path, issue.error);
    }

    match write_matches(&report, io::stdout().lock()) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
        Err(error) => {
            eprintln!("uncopy: could not write results: {error}");
            return ExitCode::FAILURE;
        }
    }

    if report.issues.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn write_matches(report: &ScanReport, mut output: impl Write) -> io::Result<()> {
    for group in &report.groups {
        writeln!(
            output,
            "{} matching paths ({} bytes each)",
            group.paths.len(),
            group.size_bytes
        )?;
        if let Some(count) = group.distinct_files
            && count < group.paths.len()
        {
            writeln!(output, "  Hard links present ({count} distinct files)")?;
        }
        for path in &group.paths {
            writeln!(output, "  {path:?}")?;
        }
    }
    if report.groups.is_empty() && report.issues.is_empty() {
        writeln!(output, "No exact matches found.")?;
    }
    Ok(())
}
