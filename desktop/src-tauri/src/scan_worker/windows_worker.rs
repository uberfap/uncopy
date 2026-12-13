//! Windows process-tree supervision. The same-version CLI is launched with
//! a closed startup gate; only after successful Job Object assignment and
//! protocol handshake may it begin spawning FFmpeg/ffprobe. Kill-on-close
//! also covers unexpected supervisor termination.
use super::{ScanOutput, ScanPlan, Stream, WorkerExit, bounded_lines};
use std::{
    io::{self, Write},
    mem::{size_of, zeroed},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Child, ChildStdin},
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        },
        Threading::CREATE_NO_WINDOW,
    },
};

const POLL: Duration = Duration::from_millis(50);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

struct Job(HANDLE);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: null attributes/name create a private, non-inheritable job.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        // SAFETY: this Windows POD structure accepts zero for unused fields.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: valid job handle and correctly sized initialized structure.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn attach(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles remain owned and valid throughout the call.
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle().cast()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn active(&self) -> io::Result<u32> {
        // SAFETY: this Windows POD structure is an output buffer.
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        // SAFETY: valid job handle and writable, correctly sized output buffer.
        let ok = unsafe {
            QueryInformationJobObject(
                self.0,
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ActiveProcesses)
    }

    fn stop_and_wait(&self) -> io::Result<()> {
        if self.active()? == 0 {
            return Ok(());
        }
        // SAFETY: the handle names only the private job created above.
        if unsafe { TerminateJobObject(self.0, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let started = Instant::now();
        while self.active()? != 0 {
            if started.elapsed() >= STOP_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Scan process tree did not terminate in time.",
                ));
            }
            thread::sleep(POLL);
        }
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: this is the unique owned handle, closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

fn supervise(
    child: &mut Child,
    mut input: ChildStdin,
    handshake: mpsc::Receiver<bool>,
    cancel: &AtomicBool,
) -> Result<WorkerExit, String> {
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(WorkerExit::Canceled);
        }
        if started.elapsed() >= HANDSHAKE_TIMEOUT {
            return Err("Scan worker startup handshake timed out.".into());
        }
        match handshake.recv_timeout(POLL) {
            Ok(true) => break,
            Ok(false) => return Err("Scan worker protocol or version mismatch.".into()),
            Err(RecvTimeoutError::Disconnected) => {
                return Err("Scan worker exited before its startup handshake.".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Ok(WorkerExit::Canceled);
    }
    input.write_all(b"1").map_err(|e| e.to_string())?;
    drop(input);
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(WorkerExit::Exited {
                success: status.success(),
                code: status.code(),
            });
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(WorkerExit::Canceled);
        }
        thread::sleep(POLL);
    }
}

pub fn run(
    executable: &Path,
    plan: &ScanPlan,
    cancel: &AtomicBool,
    output: &Mutex<ScanOutput>,
) -> Result<WorkerExit, String> {
    if cancel.load(Ordering::Acquire) {
        return Ok(WorkerExit::Canceled);
    }
    let job = Job::new().map_err(|e| format!("Could not create scan process job: {e}"))?;
    let mut child = plan
        .command(executable)?
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = job.attach(&child) {
        // The trusted worker is still gated. Never start an uncontained scan.
        drop(child.stdin.take());
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not contain scan process tree: {e}"));
    }
    let input = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (send, receive) = mpsc::channel();
    let expected = concat!("uncopy-worker-v1 ", env!("CARGO_PKG_VERSION")).as_bytes();
    thread::scope(|scope| {
        let out = scope.spawn(move || {
            bounded_lines(stdout, |line, truncated| {
                output
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .ingest(Stream::Stdout, line, truncated);
            })
        });
        let err = scope.spawn(move || {
            let mut handshake = Some(send);
            bounded_lines(stderr, |line, truncated| {
                if let Some(send) = handshake.take() {
                    let valid = !truncated && line == expected;
                    let _ = send.send(valid);
                    if valid {
                        return;
                    }
                }
                output
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .ingest(Stream::Stderr, line, truncated);
            })
        });
        let result = supervise(&mut child, input, receive, cancel);
        // On every exit path terminate any remaining media descendants
        // before waiting for the two output readers. Closing the job is the
        // fallback even if the termination/query API reports an error.
        let cleanup = job.stop_and_wait();
        drop(job);
        let reaped = child.wait();
        let stdout = out.join().map_err(|_| "Scan stdout reader panicked.")?;
        let stderr = err.join().map_err(|_| "Scan stderr reader panicked.")?;
        cleanup.map_err(|e| format!("Scan process tree cleanup failed: {e}"))?;
        reaped.map_err(|e| e.to_string())?;
        stdout.map_err(|e| e.to_string())?;
        stderr.map_err(|e| e.to_string())?;
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        process::{Command, Stdio},
    };

    #[test]
    #[ignore = "invoked by contained process tree test"]
    fn descendant_fixture() {
        if std::env::var_os("UNCOPY_JOB_DESCENDANT").is_some() {
            thread::sleep(Duration::from_secs(15));
        }
    }

    #[test]
    #[ignore = "invoked by contained process tree test"]
    fn child_fixture() {
        if std::env::var_os("UNCOPY_JOB_CHILD").is_none() {
            return;
        }
        let mut gate = [0];
        if std::io::stdin().read_exact(&mut gate).is_err() || gate != [b'1'] {
            return;
        }
        let mut descendant = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "scan_worker::windows_worker::tests::descendant_fixture",
            ])
            .env("UNCOPY_JOB_DESCENDANT", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        descendant.wait().unwrap();
    }

    #[test]
    fn job_terminates_worker_and_descendant() {
        let job = Job::new().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "scan_worker::windows_worker::tests::child_fixture",
            ])
            .env("UNCOPY_JOB_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        if let Err(error) = job.attach(&child) {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
            panic!("Could not attach fixture: {error}");
        }
        child.stdin.take().unwrap().write_all(b"1").unwrap();
        let start = Instant::now();
        while job.active().unwrap() < 2 && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(POLL);
        }
        assert!(job.active().unwrap() >= 2);
        job.stop_and_wait().unwrap();
        assert_eq!(job.active().unwrap(), 0);
        assert!(!child.wait().unwrap().success());
    }
}
