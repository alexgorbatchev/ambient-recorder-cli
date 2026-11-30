use crate::{Context, Error, Result};
use std::{
    ffi::{OsStr, OsString},
    fs::OpenOptions,
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(600);
const POLL: Duration = Duration::from_millis(20);

pub struct Completed {
    pub path: PathBuf,
    pub error: Option<Error>,
}

/// One serial worker running the configured program for each finalized file.
/// Results return to the recorder, which alone writes its journal.
pub struct Commands {
    jobs: Option<Sender<PathBuf>>,
    results: Receiver<Completed>,
    worker: Option<JoinHandle<()>>,
}
impl Commands {
    /// No worker runs when the command is empty.
    pub fn new(args: Vec<String>) -> Option<Self> {
        Self::with_timeout(args, TIMEOUT)
    }
    pub fn with_timeout(args: Vec<String>, timeout: Duration) -> Option<Self> {
        if args.is_empty() {
            return None;
        }
        let (jobs, queue) = mpsc::channel::<PathBuf>();
        let (done, results) = mpsc::channel();
        let worker = thread::spawn(move || {
            for path in queue {
                let error = run(&args, &path, timeout).err();
                if done.send(Completed { path, error }).is_err() {
                    return;
                }
            }
        });
        Some(Self {
            jobs: Some(jobs),
            results,
            worker: Some(worker),
        })
    }
    pub fn enqueue(&self, path: PathBuf) {
        if let Some(jobs) = &self.jobs {
            // The worker outlives the sender; a failed send has no job to lose.
            let _ = jobs.send(path);
        }
    }
    pub fn completed(&self) -> Vec<Completed> {
        self.results.try_iter().collect()
    }
    /// Accept no further jobs and report whether every queued one has finished.
    pub fn finished(&mut self) -> bool {
        self.jobs.take();
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }
}
impl Drop for Commands {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Replace both placeholders in one pass, so substituted text is never expanded.
fn expand(argument: &str, file: &OsStr, stem: &OsStr) -> OsString {
    let mut output = OsString::new();
    let mut rest = argument;
    while let Some(at) = rest.find('{') {
        output.push(&rest[..at]);
        rest = &rest[at..];
        if let Some(tail) = rest.strip_prefix("{file}") {
            output.push(file);
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix("{stem}") {
            output.push(stem);
            rest = tail;
        } else {
            output.push("{");
            rest = &rest[1..];
        }
    }
    output.push(rest);
    output
}
fn run(args: &[String], path: &Path, timeout: Duration) -> Result<()> {
    let stem = if path.extension() == Some(OsStr::new("opus")) {
        path.with_extension("")
    } else {
        path.to_owned()
    };
    let mut log = stem.clone().into_os_string();
    log.push(".command.log");
    let log = PathBuf::from(log);
    let output = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&log)
        .with_context(|| format!("open command log {}", log.display()))?;
    execute(args, path, &stem, output, timeout)
        .with_context(|| format!("run recording command (see {})", log.display()))
}
fn execute(
    args: &[String],
    file: &Path,
    stem: &Path,
    output: std::fs::File,
    timeout: Duration,
) -> Result<()> {
    let mut args = args
        .iter()
        .map(|arg| expand(arg, file.as_os_str(), stem.as_os_str()));
    let program = args.next().expect("nonempty command");
    let mut child = Command::new(&program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .process_group(0)
        .spawn()
        .with_context(|| format!("start {}", program.display()))?;
    let deadline = Instant::now() + timeout;
    let mut expired = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if !expired && Instant::now() >= deadline {
            // Scripts can start children; the timeout must end their whole group.
            // SAFETY: kill has no memory preconditions, and the child leads a group
            // created for it that is not reaped before this loop observes its exit.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            expired = true;
        }
        thread::sleep(POLL);
    };
    if status.success() {
        return Ok(());
    }
    let mut message = crate::display_status(&status);
    if expired {
        message.push_str("; the command exceeded its time limit");
    }
    Err(Error::Invalid(message))
}
