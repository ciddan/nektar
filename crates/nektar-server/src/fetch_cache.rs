//! The download cache the installs share (fetch.rs): a folder for each package manager's, within
//! a size. When it passes that, the one used longest ago goes, whole: the package managers'
//! caches keep indexes of their own, which a file taken out from under them breaks. One an
//! install is writing to stays, whichever chat's it is.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::Mutex;

use crate::fs_util::folder_size;

pub struct Cache {
    folder: PathBuf,
    /// the folders the installs going on write to, each once for each install. Held while the
    /// cache is pruned, so that none begins to write to one that goes.
    in_use: Mutex<Vec<&'static str>>,
}

/// An install's use of its folders of the cache, until it is dropped.
pub struct InUse {
    cache: Arc<Cache>,
    names: &'static [&'static str],
}

impl InUse {
    /// Ends it, and answers the cache, to be pruned. Waits for a pruning going on: not for a
    /// worker of the runtime.
    pub fn end(mut self) -> Arc<Cache> {
        no_longer(
            &mut self.cache.in_use.lock(),
            std::mem::take(&mut self.names),
        );
        self.cache.clone()
    }
}

impl Drop for InUse {
    /// Doesn't wait, wherever it is dropped: a pruning going on may have gigabytes to remove.
    fn drop(&mut self) {
        let names = std::mem::take(&mut self.names);
        if names.is_empty() {
            return;
        }
        if let Some(mut in_use) = self.cache.in_use.try_lock() {
            no_longer(&mut in_use, names);
            return;
        }
        let cache = self.cache.clone();
        std::thread::spawn(move || no_longer(&mut cache.in_use.lock(), names));
    }
}

/// Takes one use of each of `names` out of those `in_use`.
fn no_longer(in_use: &mut Vec<&'static str>, names: &[&'static str]) {
    for name in names {
        if let Some(at) = in_use.iter().position(|used| used == name) {
            in_use.swap_remove(at);
        }
    }
}

impl Cache {
    pub fn new(folder: PathBuf) -> Self {
        Cache {
            folder,
            in_use: Mutex::default(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Keeps the folders `names` from being pruned for as long as the answer is held. Waits for
    /// a pruning going on: not for a worker of the runtime.
    pub fn use_folders(self: &Arc<Self>, names: &'static [&'static str]) -> InUse {
        self.in_use.lock().extend(names);
        InUse {
            cache: self.clone(),
            names,
        }
    }

    /// What the folders `names` take.
    pub fn size_of(&self, names: &[&str]) -> u64 {
        let size = |name: &&str| folder_size(&self.folder.join(name));
        names.iter().map(size).sum()
    }

    /// Prunes the folders but `own` to `most` bytes, leaving those an install writes to.
    /// Answers what all but `own` take then: more than `most`, when what is in use does.
    pub fn prune(&self, most: u64, own: &[&str]) -> u64 {
        let in_use = self.in_use.lock();
        let mut others: Vec<&str> = Vec::new();
        for name in in_use.iter() {
            if !own.contains(name) && !others.contains(name) {
                others.push(name);
            }
        }
        let busy = self.size_of(&others);
        others.extend(own);
        busy + prune(&self.folder, most.saturating_sub(busy), &others)
    }
}

/// The download cache's folders but those `kept` within `most` bytes: while they take more,
/// the cache of the package manager used longest ago goes, whole. nektar-fetch touches each
/// one's folder as it uses it. Answers what they take then.
fn prune(cache: &Path, most: u64, kept: &[&str]) -> u64 {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return 0;
    };
    let mut caches: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !kept.iter().any(|k| e.file_name() == *k))
        .map(|e| {
            let used = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (used, folder_size(&e.path()), e.path())
        })
        .collect();
    caches.sort();
    let mut total: u64 = caches.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in caches {
        if total <= most {
            break;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => total -= size,
            Err(error) if error.kind() == io::ErrorKind::NotFound => total -= size,
            Err(error) => {
                tracing::warn!(target: crate::telemetry::LOCAL, "could not remove {}: {error}", path.display())
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;
    use crate::fetch::{Fetcher, Installer, Registries, Room};

    /// How long a test waits for anything before it fails, as those in `tests/server` do
    /// (waiting.rs): far longer than the slowest machine takes.
    const PATIENCE: Duration = Duration::from_mins(2);

    async fn until(what: &str, so: impl Fn() -> bool) {
        let looks = async {
            while !so() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = tokio::time::timeout(PATIENCE, looks).await;
        assert!(waited.is_ok(), "never {what}");
    }

    #[test]
    fn the_cache_keeps_to_its_size_the_one_used_longest_ago_going_first() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, age) in [("npm", 30), ("uv", 10), ("pnpm", 20)] {
            let folder = dir.path().join(name);
            fs::create_dir_all(folder.join("deep")).unwrap();
            fs::write(folder.join("deep/blob"), vec![0u8; 1000]).unwrap();
            let used = now - Duration::from_secs(age * 60);
            fs::File::open(&folder).unwrap().set_modified(used).unwrap();
        }
        assert_eq!(prune(dir.path(), 2500, &[]), 2000);
        let mut left: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["pnpm", "uv"]);
        prune(dir.path(), 1000, &[]);
        assert!(dir.path().join("uv").exists() && !dir.path().join("pnpm").exists());
        // the folders an install writes to stay, the others going for them
        fs::create_dir_all(dir.path().join("npm")).unwrap();
        fs::write(dir.path().join("npm/blob"), vec![0u8; 1000]).unwrap();
        assert_eq!(prune(dir.path(), 0, &["uv"]), 0);
        assert!(dir.path().join("uv").exists() && !dir.path().join("npm").exists());
    }

    /// A cache whose folders `names` hold a blob of 1000 bytes each, the first used longest ago.
    fn cache_of(root: &Path, names: &[&str]) -> Arc<Cache> {
        let start = SystemTime::now() - Duration::from_secs(3600);
        for (n, name) in (0..).zip(names) {
            let folder = root.join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("blob"), [0; 1000]).unwrap();
            let used = start + Duration::from_secs(n);
            fs::File::open(&folder).unwrap().set_modified(used).unwrap();
        }
        Arc::new(Cache::new(root.to_owned()))
    }

    #[test]
    fn what_an_install_writes_to_stays_whoever_prunes() {
        let dir = tempfile::tempdir().unwrap();
        let there = |name: &str| dir.path().join(name).exists();
        let cache = cache_of(dir.path(), &["npm", "uv", "yarn"]);
        let (first, second) = (cache.use_folders(&["npm"]), cache.use_folders(&["npm"]));
        // npm's was used longest ago; uv's goes for it
        assert_eq!(cache.prune(2000, &[]), 2000);
        assert!(there("npm") && !there("uv") && there("yarn"));
        // in use it takes its room, more than there is even
        assert_eq!(cache.prune(500, &["yarn"]), 1000);
        assert!(there("npm") && there("yarn"));
        // to who writes to it too, it is their own
        assert_eq!(cache.prune(1000, &["npm"]), 1000);
        assert!(there("yarn"));

        // another still writes to it
        drop(first);
        cache.prune(0, &[]);
        assert!(there("npm") && !there("yarn"));
        assert_eq!(second.end().prune(0, &[]), 0);
        assert!(!there("npm"));
    }

    /// An install that can't start gives its use of the cache back on a worker of the runtime.
    #[tokio::test]
    async fn a_use_given_back_while_the_cache_is_pruned_doesn_t_wait_for_that() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Arc::new(Cache::new(dir.path().to_owned()));
        let (npm, uv) = (cache.use_folders(&["npm"]), cache.use_folders(&["uv"]));
        let (gave_back, has) = std::sync::mpsc::channel();
        {
            let pruning = cache.in_use.lock();
            std::thread::spawn(move || {
                drop(npm);
                gave_back.send(()).unwrap();
            });
            let given_back = has.recv_timeout(PATIENCE);
            assert_eq!(given_back, Ok(()), "it waits for the pruning");
            assert_eq!(*pruning, ["npm", "uv"]);
        }
        until("given back", || *cache.in_use.lock() == ["uv"]).await;
        drop(uv);
        assert!(cache.in_use.lock().is_empty());
    }

    /// The container's part in these tests: `does` it, then goes on until it is removed. Its
    /// folders are `$out` and `$cache`, on this machine. Answers the podman command, and the
    /// file it writes its calls to.
    fn container(dir: &Path, does: &str) -> (PathBuf, PathBuf) {
        let (podman, log) = (dir.join("podman"), dir.join("log"));
        let folder = |name: &str| {
            format!("{name}=$(echo \" $* \" | sed 's|.* \\([^ ]*\\):/fetch/{name}:.*|\\1|')")
        };
        let lines = [
            "#!/bin/sh".to_owned(),
            format!("echo \"$*\" >> '{}'", log.display()),
            format!("pid='{}'", dir.join("pid").display()),
            "if [ \"$1\" = rm ]; then kill $(cat \"$pid\") 2>/dev/null; exit 0; fi".to_owned(),
            "echo $$ > \"$pid\"".to_owned(),
            folder("out"),
            folder("cache"),
            does.to_owned(),
            "exec sleep 60\n".to_owned(),
        ];
        crate::commands::testing::script(&podman, &lines.join("\n"));
        (podman, log)
    }

    fn fetcher(podman: PathBuf, cache: &Path) -> Fetcher {
        let label = "nektar-sandbox=test".to_owned();
        Fetcher::new(Some(podman), label, cache.to_owned(), Registries::default())
    }

    /// The cache within its size before an install, its own folder too, and after it.
    #[tokio::test]
    async fn the_cache_is_pruned_before_an_install_and_after_it() {
        let dir = tempfile::tempdir().unwrap();
        // it fails unless the cache's old folder has gone, and leaves another too large
        let does = "[ ! -e \"$cache/uv\" ] || exit 1\nmkdir \"$cache/uv\" || exit 1\n\
                    head -c 1000 /dev/zero > \"$cache/uv/blob\"\nexit 0";
        let (podman, _) = container(dir.path(), does);
        let cache = dir.path().join("cache");
        cache_of(&cache, &["uv"]);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let room = Room {
            set: 1 << 20,
            cache: 500,
        };
        let fetched = fetcher(podman, &cache)
            .fetch(Installer::Uv, &out, &out, room, false)
            .await
            .unwrap();
        assert!(fetched.installed(), "{fetched:?}");
        until("pruned", || !cache.join("uv").exists()).await;
    }

    /// An install past its size is stopped as it goes on, not told of it once it has ended.
    #[tokio::test]
    async fn an_install_that_goes_on_past_its_size_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let does = "head -c 2000000 /dev/zero > \"$out/blob\"";
        let (podman, log) = container(dir.path(), does);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let room = Room {
            set: 1 << 20,
            cache: 1 << 30,
        };
        let fetcher = fetcher(podman, &dir.path().join("cache"));
        let fetched = fetcher.fetch(Installer::Uv, &out, &out, room, false);
        let refused = tokio::time::timeout(Duration::from_secs(20), fetched)
            .await
            .expect("it is stopped")
            .unwrap_err();
        assert_eq!(
            refused,
            "The packages took more than 1 MB, the most a set may take: the install was stopped."
        );
        assert!(fs::read_to_string(log).unwrap().contains("\nrm --force"));
    }

    /// Two installs at once with a cache past its size: the second makes room before it starts,
    /// and leaves what the first is writing to. Looked at while the first still runs: once it
    /// has ended nothing is in use, and the cache is pruned to its size.
    #[tokio::test]
    async fn an_install_leaves_the_folder_another_is_writing_to() {
        let dir = tempfile::tempdir().unwrap();
        let (podman, log) = container(dir.path(), "");
        let started = async |times: usize| {
            let runs = || {
                let log = fs::read_to_string(&log).unwrap_or_default();
                log.lines().filter(|l| l.starts_with("run ")).count()
            };
            until(&format!("started {times} times"), || runs() >= times).await;
        };
        let cache = dir.path().join("cache");
        let fetcher = fetcher(podman, &cache);
        let room = Room {
            set: 1 << 20,
            cache: 500,
        };
        let folder = dir.path().join("empty");
        fs::create_dir_all(&folder).unwrap();
        let install = |installer| fetcher.fetch(installer, &folder, &folder, room, false);
        let both = async {
            started(1).await;
            cache_of(&cache, &["uv", "yarn"]);
            tokio::select! {
                ended = install(Installer::Npm) => panic!("it ended: {ended:?}"),
                () = started(2) => {}
            }
            assert!(cache.join("uv").exists() && !cache.join("yarn").exists());
        };
        tokio::select! {
            ended = install(Installer::Uv) => panic!("it ended: {ended:?}"),
            () = both => {}
        }
    }
}
