//! Sessions that run in directories of their own.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Pid, Signal, kill_process};

/// How long anything may take before a test gives up.
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);

/// The directories of one or more sessions.
pub(crate) struct Home(pub(crate) PathBuf);

impl Home {
    pub(crate) fn new(name: &str) -> Self {
        let path = Path::new("/tmp").join(format!("transom-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("run")).expect("the directory can be created");
        Self(path)
    }

    pub(crate) fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).expect("the file can be written");
        path
    }

    /// Starts a session with these arguments.
    pub(crate) fn start(&self, arguments: &[&str]) -> Session {
        let child = Command::new(env!("CARGO_BIN_EXE_transom"))
            .env_remove("WAYLAND_DISPLAY")
            .env("DISPLAY", ":77")
            .env("HOME", &self.0)
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .arg("--headless")
            .args(arguments)
            .stdin(Stdio::null())
            .spawn()
            .expect("the program can be started");
        Session(child)
    }

    /// Waits for a program to write a whole line into a file.
    pub(crate) fn line(&self, name: &str) -> String {
        let path = self.0.join(name);
        wait_for(&format!("a line in {name}"), || {
            let text = fs::read_to_string(&path).ok()?;
            Some(text.strip_suffix('\n')?.to_owned())
        })
    }

    pub(crate) fn socket(&self, name: &str) -> PathBuf {
        self.0.join("run").join(name)
    }

    pub(crate) fn log(&self, socket: &str) -> String {
        let path = self.0.join(format!("state/transom/{socket}.log"));
        fs::read_to_string(path).expect("there is a log")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Session(pub(crate) Child);

impl Session {
    pub(crate) fn signal(&mut self, signal: Signal) -> ExitStatus {
        kill_process(Pid::from_child(&self.0), signal).expect("the program is running");
        self.end()
    }

    pub(crate) fn end(&mut self) -> ExitStatus {
        wait_for("the end of the program", || {
            self.0.try_wait().expect("the program is a child")
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(result) = check() {
            return result;
        }
        assert!(start.elapsed() < PATIENCE, "waited too long for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}
