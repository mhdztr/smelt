//! LibreOffice/soffice bounded worker pool and preconditions.
//!
//! Each worker thread owns an isolated `UserInstallation` profile directory so
//! concurrent headless `soffice` conversions never collide on LibreOffice's
//! global profile lock. Workers are recycled after `MAX_WORKER_FAILURES`
//! consecutive failures and shut down cleanly on drop.

use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::pool::{EnginePool, PoolHealth};
use crate::{PoolError, PoolResult};

const DEFAULT_MAX_WORKERS: usize = 4;
const DEFAULT_QUEUE_CAP: usize = 64;
const MAX_WORKER_FAILURES: u32 = 3;

struct Job {
    input: Vec<u8>,
    input_ext: String,
    output_ext: String,
    reply: mpsc::Sender<PoolResult<Vec<u8>>>,
}

#[derive(Debug)]
struct WorkerSlot {
    child: Option<Child>,
    last_used: Instant,
    failures: u32,
}

#[derive(Debug)]
struct PoolState {
    workers: Vec<WorkerSlot>,
    max_workers: usize,
    idle_timeout: Duration,
    queue: VecDeque<()>,
}

struct Dispatcher {
    tx: SyncSender<Job>,
    handles: Vec<JoinHandle<()>>,
}

#[derive(Debug)]
pub struct SofficePool {
    state: Arc<Mutex<PoolState>>,
    soffice_path: Option<PathBuf>,
    dispatcher: Mutex<Option<Dispatcher>>,
    in_flight: Arc<Mutex<usize>>,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher")
            .field("workers", &self.handles.len())
            .finish()
    }
}

impl Default for SofficePool {
    fn default() -> Self {
        Self::new()
    }
}

impl SofficePool {
    pub fn new() -> Self {
        Self::with_workers(DEFAULT_MAX_WORKERS)
    }

    pub fn with_workers(max_workers: usize) -> Self {
        let pre = check_soffice_preconditions();
        Self {
            state: Arc::new(Mutex::new(PoolState {
                workers: Vec::new(),
                max_workers: max_workers.max(1),
                idle_timeout: Duration::from_secs(300),
                queue: VecDeque::new(),
            })),
            soffice_path: pre.path,
            dispatcher: Mutex::new(None),
            in_flight: Arc::new(Mutex::new(0)),
        }
    }

    /// Ensure bounded worker threads are running for queue-backed conversions.
    pub fn start(&self, workers: usize) -> PoolResult<()> {
        let max_workers = {
            let mut state = self.state.lock().unwrap();
            let to_start = workers.min(state.max_workers).max(1);
            for _ in 0..to_start {
                state.workers.push(WorkerSlot {
                    child: None,
                    last_used: Instant::now(),
                    failures: 0,
                });
            }
            to_start
        };

        let mut disp = self.dispatcher.lock().unwrap();
        if disp.is_some() {
            return Ok(());
        }
        let Some(soffice) = self.soffice_path.clone() else {
            return Ok(());
        };

        let (tx, rx) = mpsc::sync_channel::<Job>(DEFAULT_QUEUE_CAP);
        let shared_rx = Arc::new(Mutex::new(rx));
        let mut handles = Vec::with_capacity(max_workers);
        for id in 0..max_workers {
            let rx = Arc::clone(&shared_rx);
            let bin = soffice.clone();
            let in_flight = Arc::clone(&self.in_flight);
            handles.push(thread::spawn(move || {
                worker_loop(id, bin, rx, in_flight);
            }));
        }
        *disp = Some(Dispatcher { tx, handles });
        Ok(())
    }

    pub fn stop(&self) {
        let disp = self.dispatcher.lock().unwrap().take();
        if let Some(d) = disp {
            drop(d.tx);
            for h in d.handles {
                let _ = h.join();
            }
        }
        let mut state = self.state.lock().unwrap();
        for w in state.workers.iter_mut() {
            if let Some(ref mut child) = w.child {
                let _ = child.kill();
                let _ = child.wait();
            }
            w.child = None;
        }
        state.workers.clear();
    }

    pub fn health_check(&self) -> PoolResult<PoolHealth> {
        self.health()
    }

    pub fn shutdown_idle(&self) {
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        let timeout = state.idle_timeout;
        state.workers.retain(|w| {
            if w.child.is_none() {
                return now.duration_since(w.last_used) < timeout;
            }
            true
        });
        if state.workers.is_empty() {
            state.queue.clear();
        }
    }

    pub fn recycle_unhealthy(&self) {
        let mut state = self.state.lock().unwrap();
        for w in state.workers.iter_mut() {
            if w.failures >= MAX_WORKER_FAILURES {
                if let Some(ref mut child) = w.child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                w.child = None;
                w.failures = 0;
            }
        }
        state
            .workers
            .retain(|w| w.child.is_some() || w.failures < MAX_WORKER_FAILURES);
    }

    pub fn enqueue_request(&self) {
        let mut state = self.state.lock().unwrap();
        state.queue.push_back(());
    }

    pub fn queue_depth(&self) -> usize {
        let state = self.state.lock().unwrap();
        let inflight = *self.in_flight.lock().unwrap();
        state.queue.len() + inflight
    }

    /// Submit a conversion through the bounded worker pool with isolated
    /// per-worker LibreOffice user profiles.
    pub fn convert(&self, input: &[u8], input_ext: &str, output_ext: &str) -> PoolResult<Vec<u8>> {
        if self.soffice_path.is_none() {
            return Err(PoolError::Message(
                "soffice pool: soffice not found in PATH".to_string(),
            ));
        }

        // Lazy start so constructing a pool in `smelt doctor` never spawns threads.
        if self.dispatcher.lock().unwrap().is_none() {
            let max = self.state.lock().unwrap().max_workers;
            self.start(max)?;
        }

        let tx = self
            .dispatcher
            .lock()
            .unwrap()
            .as_ref()
            .map(|d| d.tx.clone())
            .ok_or_else(|| PoolError::Message("soffice pool: no workers".to_string()))?;

        let (reply_tx, reply_rx) = mpsc::channel();
        {
            let mut n = self.in_flight.lock().unwrap();
            *n += 1;
        }
        tx.send(Job {
            input: input.to_vec(),
            input_ext: input_ext.to_string(),
            output_ext: output_ext.to_string(),
            reply: reply_tx,
        })
        .map_err(|_| {
            let mut n = self.in_flight.lock().unwrap();
            *n = n.saturating_sub(1);
            PoolError::Message("soffice pool: worker queue closed".to_string())
        })?;

        reply_rx
            .recv()
            .map_err(|_| PoolError::Message("soffice pool: worker dropped reply".to_string()))?
    }
}

impl Drop for SofficePool {
    fn drop(&mut self) {
        self.stop();
    }
}

fn worker_loop(
    _id: usize,
    soffice: PathBuf,
    rx: Arc<Mutex<Receiver<Job>>>,
    in_flight: Arc<Mutex<usize>>,
) {
    let mut profile: Option<TempDir> = tempfile::tempdir().ok();
    let mut consecutive_failures = 0u32;

    loop {
        let job = {
            let guard = rx.lock().unwrap();
            guard.recv()
        };
        let Ok(job) = job else {
            break;
        };

        if profile.is_none() || consecutive_failures >= MAX_WORKER_FAILURES {
            // Recycle the isolated UserInstallation profile after repeated failures.
            profile = tempfile::tempdir().ok();
            consecutive_failures = 0;
        }

        let result = run_soffice_job(
            &soffice,
            profile.as_ref(),
            &job.input,
            &job.input_ext,
            &job.output_ext,
        );
        if result.is_ok() {
            consecutive_failures = 0;
        } else {
            consecutive_failures += 1;
        }

        {
            let mut n = in_flight.lock().unwrap();
            *n = n.saturating_sub(1);
        }
        let _ = job.reply.send(result);
    }
}

fn run_soffice_job(
    soffice: &PathBuf,
    profile: Option<&TempDir>,
    input: &[u8],
    input_ext: &str,
    output_ext: &str,
) -> PoolResult<Vec<u8>> {
    let tmpdir = tempfile::tempdir().map_err(PoolError::Io)?;
    let in_path = tmpdir.path().join(format!("in.{input_ext}"));
    let mut file = fs::File::create(&in_path).map_err(PoolError::Io)?;
    file.write_all(input).map_err(PoolError::Io)?;

    let outdir = tmpdir.path().join("out");
    fs::create_dir_all(&outdir).map_err(PoolError::Io)?;

    let mut cmd = Command::new(soffice);
    cmd.args([
        "--headless",
        "--invisible",
        "--nologo",
        "--nofirststartwizard",
    ]);
    if let Some(prof) = profile {
        let uri = path_to_file_uri(&prof.path().to_string_lossy());
        cmd.arg(format!("-env:UserInstallation={uri}"));
    }
    cmd.args(["--convert-to", output_ext, "--outdir"])
        .arg(&outdir)
        .arg(&in_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // shortcut: invokes headless soffice with a persistent per-worker UserInstallation profile
    // instead of a UNO socket listener; upgrade to a persistent soffice UNO listener if batch
    // latency exceeds target on 100+ docx files.
    let output = cmd.output().map_err(PoolError::Io)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PoolError::Message(format!(
            "soffice conversion failed: {}",
            stderr.trim()
        )));
    }
    let out_path = outdir.join(format!("in.{output_ext}"));
    if out_path.exists() {
        return fs::read(&out_path).map_err(PoolError::Io);
    }
    for entry in fs::read_dir(&outdir).map_err(PoolError::Io)? {
        let entry = entry.map_err(PoolError::Io)?;
        if entry.file_type().map_err(PoolError::Io)?.is_file() {
            return fs::read(entry.path()).map_err(PoolError::Io);
        }
    }
    Err(PoolError::Message("soffice produced no output".to_string()))
}

#[derive(Debug)]
pub struct Preconditions {
    pub ok: bool,
    pub message: String,
    pub path: Option<PathBuf>,
    pub user: Option<String>,
}

fn path_to_file_uri(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        format!("file://{normalized}")
    } else {
        format!("file:///{normalized}")
    }
}

pub fn check_soffice_preconditions() -> Preconditions {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok();
    if let Ok(path) = which::which("soffice") {
        return Preconditions {
            ok: true,
            message: "soffice found".to_string(),
            path: Some(path),
            user,
        };
    }
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/Applications/LibreOffice.app/Contents/MacOS/soffice"]
    } else if cfg!(windows) {
        &[
            r"C:\Program Files\LibreOffice\program\soffice.exe",
            r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
        ]
    } else {
        &["/usr/bin/soffice", "/usr/lib/libreoffice/program/soffice"]
    };
    for candidate in candidates {
        if std::path::Path::new(candidate).exists() {
            return Preconditions {
                ok: true,
                message: "soffice found".to_string(),
                path: Some(PathBuf::from(candidate)),
                user,
            };
        }
    }
    Preconditions {
        ok: false,
        message: "soffice not found in PATH".to_string(),
        path: None,
        user,
    }
}

impl EnginePool for SofficePool {
    fn name(&self) -> &'static str {
        "soffice"
    }

    fn health(&self) -> PoolResult<PoolHealth> {
        let pre = check_soffice_preconditions();
        if !pre.ok {
            return Ok(PoolHealth {
                ok: false,
                workers: 0,
                message: Some(format!("soffice pool: no workers. {}", pre.message)),
            });
        }
        let state = self.state.lock().unwrap();
        let workers = state.workers.len().max(1);
        Ok(PoolHealth {
            ok: true,
            workers,
            message: Some("ready".to_string()),
        })
    }

    fn shutdown(&self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::path_to_file_uri;

    #[test]
    fn path_to_file_uri_handles_unix_and_windows_paths() {
        assert_eq!(
            path_to_file_uri("/tmp/smelt-prof"),
            "file:///tmp/smelt-prof"
        );
        assert_eq!(
            path_to_file_uri(r"C:\Users\dev\AppData\Local\Temp\smelt"),
            "file:///C:/Users/dev/AppData/Local/Temp/smelt"
        );
    }
}
