use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::utils::{get_available_port, get_cache_folder, get_program_folder};

const CHECK_INTERVAL: Duration = Duration::from_secs(2);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(60);

pub struct LoginServer {
    command: Command,
    running: Option<RunningServer>,
    retry_delay: Duration,
}

struct RunningServer {
    child: Child,
    port: u16,
    started: Instant,
}

impl LoginServer {
    pub fn new() -> anyhow::Result<Self> {
        let mut command = Command::new(dump_server_exe()?);
        let folder = get_program_folder();
        command
            .current_dir(&folder)
            .stdin(Stdio::null())
            .env("XDWLAN_LOGIN_CONFIG_PATH", folder.join("config.yaml"));

        #[cfg(not(debug_assertions))]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command
                .creation_flags(CREATE_NO_WINDOW)
                .env("XDWLAN_LOGIN_LOG_PATH", folder.join("log.txt"))
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        Ok(Self::from_command(command))
    }

    fn from_command(command: Command) -> Self {
        Self {
            command,
            running: None,
            retry_delay: CHECK_INTERVAL,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn start(&mut self) -> io::Result<()> {
        let port = get_available_port()?;
        let child = self
            .command
            .env("XDWLAN_LOGIN_SERVER_PORT", port.to_string())
            .spawn()?;
        self.running = Some(RunningServer {
            child,
            port,
            started: Instant::now(),
        });
        Ok(())
    }

    // Called only by the tray event loop. Never spawn while the previous child
    // is alive or its state is unknown. A rapid crash loop backs off to 60 s.
    pub fn poll(&mut self) -> Duration {
        if let Some(server) = &mut self.running {
            match server.child.try_wait() {
                Ok(Some(status)) => {
                    eprintln!("Login server exited unexpectedly: {status}");
                    if server.started.elapsed() >= MAX_RETRY_DELAY {
                        self.retry_delay = CHECK_INTERVAL;
                    }
                    self.running = None;
                }
                Ok(None) => return CHECK_INTERVAL,
                Err(err) => {
                    eprintln!("Cannot query login server: {err}");
                    return CHECK_INTERVAL;
                }
            }
        } else {
            match self.start() {
                Ok(()) => return CHECK_INTERVAL,
                Err(err) => eprintln!("Cannot start login server: {err}"),
            }
        }

        let delay = self.retry_delay;
        self.retry_delay = (delay * 2).min(MAX_RETRY_DELAY);
        delay
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let url = format!("http://127.0.0.1:{}/quit", self.port);
        let requested = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .and_then(|client| client.post(url).send());
        if requested.is_ok() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if !matches!(self.child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // The local endpoint may not be listening yet during a quick quit.
        // Terminate only the child we spawned, never another instance by name.
        if self.child.kill().is_ok() {
            let _ = self.child.wait();
        }
    }
}

fn dump_server_exe() -> anyhow::Result<PathBuf> {
    const EXE: &[u8] =
        include_bytes!("../../../packages/xdwlan-login/build/xdwlan-login-windows-server.exe");
    let path = get_cache_folder().join("xdwlan-login-server.exe");
    std::fs::write(&path, EXE)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_are_bounded_when_launch_fails() {
        let mut server = LoginServer::from_command(Command::new(""));
        for seconds in [2, 4, 8, 16, 32, 60, 60] {
            assert_eq!(server.poll(), Duration::from_secs(seconds));
            assert!(server.running.is_none());
        }
    }

    #[test]
    fn watches_one_child_and_recovers_from_an_unexpected_exit() {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "server::tests::test_child", "--ignored"]);
        let mut server = LoginServer::from_command(command);

        server.poll();
        let first_pid = server.running.as_ref().unwrap().child.id();
        server.poll();
        let first = server.running.as_mut().unwrap();
        assert_eq!(first.child.id(), first_pid);
        first.child.kill().unwrap();
        first.child.wait().unwrap();

        assert_eq!(server.poll(), CHECK_INTERVAL);
        assert!(server.running.is_none());
        server.poll();
        let mut second = server.running.take().unwrap();
        assert!(second.child.try_wait().unwrap().is_none());
        second.child.kill().unwrap();
        second.child.wait().unwrap();
    }

    #[test]
    #[ignore = "spawned as a stand-in for the login process"]
    fn test_child() {
        std::thread::sleep(Duration::from_secs(15));
    }
}
