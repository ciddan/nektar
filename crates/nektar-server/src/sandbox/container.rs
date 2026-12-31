//! An answer's container: how it is confined, started, given a run and removed.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::folder::TurnFolder;
use super::image::IMAGE;
use super::{IDLE, IDLE_IN_CONTAINER, Language, Limits, Sandbox};
use crate::child::read_at_most;
use crate::num::spoken;
use crate::podman;

/// marks the containers nektar starts, to find those left behind: the label's name, whose value
/// says which server's they are (`Sandbox::label`)
const LABEL: &str = "nektar-sandbox";

/// the in-memory folder Node, bun and Deno run the code from, in MB
const RUN_MB: usize = 16;

/// The most read of a run's tar: the out folder, what changed in the scratch folder, and at most
/// 64 KB of each output, with the scratch folder's list of names.
pub(super) fn max_tar(limits: &Limits) -> usize {
    (limits.out_mb + limits.scratch_mb + 3) << 20
}

/// Podman's option for a folder in the container's memory, of at most `mb` MB.
fn in_memory(folder: &str, mb: usize) -> [String; 2] {
    [
        "--tmpfs".to_owned(),
        format!("{folder}:rw,size={mb}m,mode=1777"),
    ]
}

/// the most kept of podman's own errors
const MAX_PODMAN_ERROR: usize = 4000;

/// nektar-run in the image, which each run execs
const RUN_COMMAND: &str = "/usr/local/bin/nektar-run";

/// Numbers the containers, across every sandbox in the process: two containers can't share a
/// name, and the tests make sandboxes of their own side by side.
static COUNT: AtomicU64 = AtomicU64::new(0);

impl Sandbox {
    /// Removes the turns' folders and the containers a server before this one left: one with
    /// this data folder, as another Nektar running beside this one (a debug build beside the
    /// installed app) has containers of its own, which may be running code now.
    pub async fn clean_up(&self) {
        let root = self.root.clone();
        let removed = tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&root) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        })
        .await;
        if let Ok(Err(error)) = removed {
            tracing::warn!("could not remove the sandbox's folders: {error}");
        }
        self.remove_containers().await;
    }

    /// Removes this server's containers, as it stops: the answers going on end with it, and
    /// their containers would otherwise wait out their idle time, holding their memory.
    pub async fn shut_down(&self) {
        if tokio::time::timeout(Duration::from_secs(10), self.remove_containers())
            .await
            .is_err()
        {
            tracing::warn!("the sandbox's containers weren't all removed in 10 seconds");
        }
    }

    /// Removes the containers labelled as this server's, whatever they run.
    async fn remove_containers(&self) {
        let Ok(mut command) = self.podman.command() else {
            return;
        };
        let filter = format!("label={}", self.label);
        let Ok(listed) = command
            .args(["ps", "--all", "--quiet", "--filter", &filter])
            .output()
            .await
        else {
            return;
        };
        let ids: Vec<String> = String::from_utf8_lossy(&listed.stdout)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        if ids.is_empty() {
            return;
        }
        if let Ok(mut command) = self.podman.command() {
            let _ = command
                .args(podman::REMOVE)
                .args(&ids)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }

    /// Starts the answer's container: the same confinement for every run in it, its main
    /// process waiting for them.
    pub(super) async fn start(&self, folder: &TurnFolder) -> Result<Container, String> {
        let mut command = self.podman.command()?;
        let podman = self.podman.path().expect("installed");
        let name = format!(
            "{LABEL}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        // the conversation's packages, there before any is installed, so the mount has
        // something to show the sets in as they come
        if let Some(packages) = folder.packages.folder.clone() {
            tokio::task::spawn_blocking(move || std::fs::create_dir_all(packages))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("Couldn't make the packages' folder: {e}"))?;
        }
        let Limits {
            memory,
            swap,
            out_mb,
            scratch_mb,
            tmp_mb,
            ..
        } = folder.limits;
        let mount = |from: &Path, to: &str| format!("{}:{to}:ro,z", from.display());
        // the conversation's, which the turn's folder links to: Podman is given the folder itself
        let scratch = folder.scratch();
        let scratch = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&scratch)?;
            scratch.canonicalize()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't make the scratch folder: {e}"))?;
        command
            .args(["run", "--detach", "--init", "--rm", "--name", &name])
            .arg(format!("--label={}", self.label))
            .args(["--network=none", "--read-only"])
            .args(in_memory("/tmp", tmp_mb))
            .args(in_memory("/work/out", out_mb))
            .args(in_memory("/work/scratch", scratch_mb))
            .args(in_memory("/work/run", RUN_MB))
            .args(["--cap-drop=all", "--security-opt", "no-new-privileges"])
            .args([
                "--userns=keep-id",
                &format!("--memory={memory}g"),
                // memory and swap together: without it, Podman allows as much swap as memory
                &format!("--memory-swap={}g", memory + swap),
                "--cpus=2",
                "--pids-limit=256",
            ])
            .args(["-v", &mount(&folder.path.join("in"), "/work/in")])
            .args(["-v", &mount(&folder.out(), "/work/prev")])
            .args(["-v", &mount(&scratch, "/work/.scratch")]);
        if let Some(packages) = &folder.packages.folder {
            command.args(["-v", &mount(packages, "/work/.packages")]);
        }
        command
            .args([
                IMAGE,
                "wait",
                &self.idle_in_container().as_secs().to_string(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // In a task of its own, which goes on should the run be given up on: the container is
        // either handed over, or dropped there, which removes it. Killing podman midway instead
        // could leave a container behind it.
        let container = Container {
            name,
            podman,
            used: Instant::now(),
        };
        let start_time = self.start_time;
        let (started, answer) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let stderr = child.stderr.take().expect("piped");
            let finished = tokio::time::timeout(start_time, async {
                tokio::join!(read_at_most(stderr, MAX_PODMAN_ERROR), child.wait())
            })
            .await;
            let result = match finished {
                Err(_) => {
                    // stopped before the container is removed, so it can't come after
                    let _ = child.kill().await;
                    Err(format!(
                        "The sandbox didn't start in {}.",
                        spoken(start_time)
                    ))
                }
                Ok((_, Err(e))) => Err(format!("Couldn't start podman: {e}")),
                Ok((errors, Ok(status))) if !status.success() => {
                    let errors = String::from_utf8_lossy(&errors).trim().to_owned();
                    Err(format!("The sandbox didn't start: {errors}"))
                }
                Ok(_) => Ok(container),
            };
            // a container not handed over is dropped here, and removed
            let _ = started.send(result);
        });
        answer
            .await
            .map_err(|_| "The sandbox didn't start.".to_owned())?
    }

    /// How long the container waits for a run before it stops itself.
    fn idle_in_container(&self) -> Duration {
        self.idle + (IDLE_IN_CONTAINER - IDLE)
    }

    /// Runs `code` in the container `name`: the code stopped after `code_time`, and podman
    /// after `limit`. Answers what came back on its standard output and error, and podman's
    /// exit code; none when it was still going at `limit`.
    pub(super) async fn exec(
        &self,
        folder: &TurnFolder,
        name: &str,
        language: Language,
        code: &str,
        code_time: Duration,
        limit: Duration,
    ) -> Result<Option<(Vec<u8>, Vec<u8>, Option<i32>)>, String> {
        let mut command = self.podman.command()?;
        command
            .args(["exec", "--interactive"])
            .args(["-e", &format!("NEKTAR_TIME={}", code_time.as_secs())]);
        for (key, value) in &folder.packages.env {
            command.args(["-e", &format!("{key}={value}")]);
        }
        command
            .args([name, RUN_COMMAND, language.as_str()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Couldn't start podman: {e}"))?;
        // a run given up on (the reply stopped) takes the container with it: its state is half
        // made. The next run finds it gone, and starts another
        let mut running = Running {
            podman: self.podman.path(),
            name: name.to_owned(),
        };
        let mut stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let code = code.to_owned();
        let finished = tokio::time::timeout(limit, async {
            let write = async move {
                // the code may not read it all: what it leaves isn't an error
                let _ = stdin.write_all(code.as_bytes()).await;
                drop(stdin);
            };
            let ((), tar, errors, status) = tokio::join!(
                write,
                read_at_most(stdout, max_tar(&folder.limits)),
                read_at_most(stderr, MAX_PODMAN_ERROR),
                child.wait()
            );
            (tar, errors, status)
        })
        .await;
        let Ok((tar, errors, status)) = finished else {
            // stuck: the caller lets the container go, which removes it
            running.podman = None;
            return Ok(None);
        };
        running.podman = None;
        Ok(Some((tar, errors, status.ok().and_then(|s| s.code()))))
    }
}

/// A container that lasts an answer, removed when it is dropped.
pub(super) struct Container {
    pub(super) name: String,
    podman: PathBuf,
    /// when its last run ended, or it started
    pub(super) used: Instant,
}

impl Drop for Container {
    fn drop(&mut self) {
        remove_container(self.podman.clone(), std::mem::take(&mut self.name));
    }
}

/// Removes a container, whatever it runs, without waiting for it: on a thread of its own,
/// which waits for podman whether or not there is a runtime to spawn on.
fn remove_container(podman: PathBuf, name: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new(podman)
            .args(podman::REMOVE)
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

/// The label of the containers started by a server whose turns' folders are in `root`: the
/// same for each server with that data folder, and for no other.
pub(crate) fn label_for(root: &Path) -> String {
    let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
    format!("{LABEL}={}", &hex::encode(hash)[..16])
}

/// A run in the answer's container, which removes the container when this is dropped before the
/// run ends.
struct Running {
    /// none once the run has ended
    podman: Option<PathBuf>,
    name: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(podman) = self.podman.take() {
            remove_container(podman, std::mem::take(&mut self.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::sandbox::START_TIME;
    use crate::sandbox::testing::{Fake, wait_for};

    #[tokio::test]
    async fn a_start_that_hangs_is_given_up_on_and_its_container_removed() {
        let fake = Fake::new().built().with_times(Duration::from_secs(1), IDLE);
        fs::write(fake.state("start-seconds"), "60").unwrap();
        let folder = fake.folder(&[]);
        let began = Instant::now();
        let error = fake
            .sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap_err();
        assert!(began.elapsed() < Duration::from_secs(5));
        let error = error.to_string();
        assert!(error.starts_with("The sandbox didn't start in"), "{error}");
        let removed = || {
            fake.log()
                .lines()
                .any(|l| l.starts_with("rm --force --time 0 nektar-sandbox-"))
        };
        wait_for(removed).await;
        assert!(fake.containers().is_empty());
    }

    #[tokio::test]
    async fn a_run_given_up_on_as_its_container_starts_leaves_no_container() {
        let fake = Fake::new().built();
        fs::write(fake.state("start-seconds"), "1").unwrap();
        let folder = fake.folder(&[]);
        let run = fake.sandbox.run(&folder, Language::Bash, "true");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), run)
                .await
                .is_err()
        );
        // it started after all, and was removed then
        let removed = || {
            fake.log()
                .lines()
                .any(|l| l.starts_with("rm --force --time 0 nektar-sandbox-"))
        };
        wait_for(|| removed() && fake.containers().is_empty()).await;
        assert_eq!(fake.started(), 1);
    }

    #[tokio::test]
    async fn a_container_that_waited_too_long_for_a_run_is_stopped_and_the_model_told() {
        let fake = Fake::new()
            .built()
            .with_times(START_TIME, Duration::from_secs(1));
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
        run("x = 1").await.unwrap();
        let started = fake.log();
        let line = started.lines().find(|l| l.starts_with("run ")).unwrap();
        assert!(line.ends_with(" wait 61"), "{line}");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let after = run("print(x)").await.unwrap();
        assert!(after.stderr.contains("NameError"), "{after:?}");
        assert_eq!(after.notes.len(), 1, "{after:?}");
        assert!(
            after.notes[0]
                .starts_with("The sandbox had waited 1 second for a run, so it was stopped"),
            "{after:?}"
        );
        assert_eq!(fake.started(), 2);
        // the old one removed
        wait_for(|| fake.containers().len() == 1).await;
    }

    #[tokio::test]
    async fn shutting_down_removes_the_containers() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Bash, "sleep 100 &")
            .await
            .unwrap();
        assert_eq!(fake.containers().len(), 1);
        fake.sandbox.shut_down().await;
        assert!(fake.containers().is_empty());
    }

    #[tokio::test]
    async fn a_container_that_went_away_is_started_again_and_the_model_told() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        let run = |code: &'static str| fake.sandbox.run(&folder, Language::Bash, code);
        run("export A=1; echo x > out/x.txt").await.unwrap();
        fs::remove_dir_all(fake.container()).unwrap();
        let again = run("echo \"${A:-unset}\"; ls out").await.unwrap();
        assert_eq!(again.stdout, "unset\nx.txt\n");
        assert!(
            again.notes[0].starts_with("The sandbox had stopped, so it was started again"),
            "{again:?}"
        );
        assert_eq!(fake.started(), 2);
    }

    #[tokio::test]
    async fn the_container_goes_with_the_turn_and_one_a_stopped_server_left_with_the_next() {
        let fake = Fake::new().built();
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Python, "x = 1")
            .await
            .unwrap();
        let [name] = &fake.containers()[..] else {
            panic!("one container");
        };
        let kernel = fs::read_to_string(fake.container().join("work/run/.nektar/kernel.pid"))
            .unwrap()
            .trim()
            .to_owned();
        drop(folder);
        wait_for(|| fake.containers().is_empty()).await;
        assert!(
            fake.log()
                .lines()
                .any(|l| l == format!("rm --force --time 0 {name}")),
            "{}",
            fake.log()
        );
        // gone, or a zombie no one has reaped yet
        let alive = || {
            fs::read_to_string(format!("/proc/{kernel}/stat")).is_ok_and(|stat| {
                !stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, s)| s.starts_with('Z'))
            })
        };
        wait_for(|| !alive()).await;

        // a server that stopped: its turn's folder isn't dropped, its container left
        let folder = fake.folder(&[]);
        fake.sandbox
            .run(&folder, Language::Bash, "true")
            .await
            .unwrap();
        let [left] = &fake.containers()[..] else {
            panic!("one container");
        };
        let left = left.clone();
        std::mem::forget(folder);
        fake.sandbox.clean_up().await;
        assert!(fake.containers().is_empty());
        assert!(
            fake.log()
                .lines()
                .any(|l| l == format!("rm --force --time 0 {left}"))
        );
    }

    #[tokio::test]
    async fn starting_removes_what_a_server_before_left() {
        let fake = Fake::new();
        let left = fake.sandbox.turn_folder("old-turn", &[]).unwrap();
        let path = left.path.clone();
        std::mem::forget(left); // as if the server had stopped
        fs::write(fake.state("leftovers"), "abc123\ndef456\n").unwrap();
        fake.sandbox.clean_up().await;
        assert!(!path.exists());
        let log = fake.log();
        assert!(
            log.lines()
                .any(|line| line == "rm --force --time 0 abc123 def456")
        );
        // only its own: those labelled as this server's runs are
        let listed = log.lines().find(|line| line.starts_with("ps ")).unwrap();
        let own = format!("--filter label={}", fake.sandbox.label);
        assert!(listed.ends_with(&own), "{listed}");
    }

    #[test]
    fn each_data_folder_s_containers_are_labelled_apart() {
        let label = |root: &str| Sandbox::new(None, PathBuf::from(root)).label;
        let installed = label("/home/me/.local/share/nektar/sandbox");
        assert_eq!(installed, label("/home/me/.local/share/nektar/sandbox"));
        assert_ne!(installed, label("/src/nektar/.dev-data/sandbox"));
        let (name, value) = installed.split_once('=').unwrap();
        assert_eq!(name, "nektar-sandbox");
        assert_eq!(value.len(), 16);
        assert!(value.chars().all(|c| c.is_ascii_hexdigit()), "{value}");
    }
}
