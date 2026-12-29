//! A server that nektar may start itself, with the settings it starts it with: what the runners
//! have in common above [`Supervisor`]. llama.cpp's router (llama_serve.rs), Kokoro
//! (kokoro_serve.rs) and flm serve (flm_serve.rs) each hold one, and add their command line and
//! what is theirs alone.
//!
//! The settings are a table of nektar's config file. Whether nektar starts the server is settled
//! once, as nektar starts ([`Mode`]). One start, restart or stop goes on at a time.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::timeout;

use crate::supervisor::{Ready, ServeState, StartError, Supervisor, Target, answers, free_port};
use crate::upstream::{Served, Upstream};

/// Where a server nektar starts answers.
pub enum Place {
    /// at an address it has to have: whatever answers there is one started elsewhere
    Fixed(Target),
    /// on a free loopback port nektar picked, and picks anew when something else has taken it
    /// before the server starts
    Picked {
        port: Mutex<u16>,
        pick: fn() -> io::Result<u16>,
    },
}

impl Place {
    /// On a port `pick` gives.
    pub fn picked(pick: fn() -> io::Result<u16>) -> io::Result<Self> {
        let port = Mutex::new(pick()?);
        Ok(Self::Picked { port, pick })
    }

    /// Where it is now.
    fn target(&self) -> Target {
        match self {
            Self::Fixed(target) => target.clone(),
            Self::Picked { port, .. } => Target::loopback(*port.lock()),
        }
    }
}

/// How nektar reaches a server.
pub enum Mode {
    /// nektar starts it, there
    Managed(Arc<Place>),
    /// it was started elsewhere, at this address
    External(String),
    /// nektar has none: why
    Off(String),
}

impl Mode {
    /// The mode of server `name`: at `external`, when one was started elsewhere; else nektar's
    /// to start, on a free loopback port, if it is `enabled`, as `flag` does it.
    pub fn of(name: &str, flag: &str, enabled: bool, external: Option<String>) -> Self {
        match external {
            Some(url) => Self::External(url),
            None if enabled => match Place::picked(free_port) {
                Ok(place) => Self::Managed(Arc::new(place)),
                Err(e) => Self::Off(format!("Nektar found no free port for {name}: {e}")),
            },
            None => Self::not_enabled(name, flag),
        }
    }

    /// The mode of a server nektar wasn't told to start.
    pub fn not_enabled(name: &str, flag: &str) -> Self {
        Self::Off(format!(
            "Nektar starts {name} only in the desktop app, or with {flag}."
        ))
    }
}

/// How a server's settings `S` are read from its table of the config file, and saved there.
pub struct Table<S> {
    pub read: fn(&Path) -> Result<S, String>,
    pub write: fn(&Path, &S) -> Result<(), String>,
    /// whether they have nektar start the server as it starts itself
    pub at_launch: fn(&S) -> bool,
}

/// The starts asked for or under way, each counted for as long as its [`Start`] is held.
#[derive(Default)]
struct Starts(watch::Sender<usize>);

/// A start asked for or under way.
struct Start(watch::Sender<usize>);

impl Starts {
    fn begin(&self) -> Start {
        self.0.send_modify(|count| *count += 1);
        Start(self.0.clone())
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

/// A server with the settings `S`, whose process stands for `P`: what it was started with.
pub struct Managed<S, P = S> {
    /// for messages: `flm serve`, `llama-server`
    name: &'static str,
    mode: Mode,
    table: Table<S>,
    /// nektar's config file; none: the settings last only while nektar runs
    config_file: Option<PathBuf>,
    settings: Mutex<S>,
    /// why the config file couldn't be read, when it was last
    settings_error: Mutex<Option<String>>,
    pub supervisor: Supervisor<P>,
    /// one start, restart or stop at a time
    busy: tokio::sync::Mutex<()>,
    starts: Starts,
    /// the start at launch, from before it has begun, when there is to be one
    launch: Mutex<Option<Start>>,
}

/// Where a server stands, as its card shows it: nothing but why for one nektar has none of, and
/// nothing but that it is external for one started elsewhere.
#[derive(Default)]
pub struct Standing {
    /// why nektar has none
    pub reason: Option<String>,
    pub state: Option<ServeState>,
    /// it runs with the saved settings
    pub applied: Option<bool>,
    /// why the one nektar started ended
    pub error: Option<Option<String>>,
}

impl<S: Clone + Default + Send + 'static, P: Send + 'static> Managed<S, P> {
    /// Server `name`, its settings read from the config file, and its `mode` made from them.
    pub fn new(
        name: &'static str,
        table: Table<S>,
        config_file: Option<PathBuf>,
        log_file: PathBuf,
        mode: impl FnOnce(&S) -> Mode,
    ) -> Self {
        let (settings, settings_error) = match &config_file {
            Some(path) => match (table.read)(path) {
                Ok(settings) => (settings, None),
                Err(why) => (S::default(), Some(why)),
            },
            None => (S::default(), None),
        };
        let mode = mode(&settings);
        let starts = Starts::default();
        // whoever wants the server at once waits for the start at launch ([`Managed::started`])
        let expected = matches!(mode, Mode::Managed(_)) && (table.at_launch)(&settings);
        let launch = expected.then(|| starts.begin());
        Self {
            name,
            mode,
            table,
            config_file,
            settings: Mutex::new(settings),
            settings_error: Mutex::new(settings_error),
            supervisor: Supervisor::new(name, log_file),
            busy: tokio::sync::Mutex::new(()),
            starts,
            launch: Mutex::new(launch),
        }
    }

    /// How nektar reaches it.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// Where nektar reaches it, when it has one; one nektar starts, on loopback.
    pub fn url(&self) -> Option<String> {
        match &self.mode {
            Mode::Managed(place) => Some(format!("http://127.0.0.1:{}", place.target().port)),
            Mode::External(url) => Some(url.clone()),
            Mode::Off(_) => None,
        }
    }

    /// Where the requests to it go, when nektar has one: there where [`Self::url`] says. While
    /// one that is nektar's to start doesn't run, they go nowhere and fail with the reason
    /// ([`Self::trouble`], its card being at `card`): something else may answer on its port.
    pub fn upstream(self: &Arc<Self>, card: &'static str) -> Result<Option<Upstream>, String> {
        let place = match &self.mode {
            Mode::Managed(place) => place.clone(),
            Mode::External(url) => return Upstream::new(url, self.name).map(Some),
            Mode::Off(_) => return Ok(None),
        };
        let server = self.clone();
        let served = move || {
            let runs = server.supervisor.state().is_some();
            Served {
                port: place.target().port,
                down: (!runs).then(|| server.trouble(card)),
            }
        };
        Upstream::served(self.name, served).map(Some)
    }

    /// nektar starts it, rather than using one started elsewhere.
    pub fn is_managed(&self) -> bool {
        matches!(self.mode, Mode::Managed(_))
    }

    pub fn config_file(&self) -> Option<&Path> {
        self.config_file.as_deref()
    }

    pub fn settings(&self) -> S {
        self.settings.lock().clone()
    }

    /// Why the config file couldn't be read, when it was last.
    pub fn settings_error(&self) -> Option<String> {
        self.settings_error.lock().clone()
    }

    /// Takes up the config file again, before a start the page asks for: what only the file may
    /// set (the command, and the arguments that could run or write something) is edited
    /// there, and this is how it's applied without quitting nektar. A file that can't be read
    /// leaves the settings as they are, and says why.
    pub fn read_again(&self) {
        let Some(path) = &self.config_file else {
            return;
        };
        match (self.table.read)(path) {
            Ok(settings) => {
                *self.settings.lock() = settings;
                *self.settings_error.lock() = None;
            }
            Err(why) => *self.settings_error.lock() = Some(why),
        }
    }

    /// Saves new settings. Answers those they replace.
    pub fn save(&self, settings: S) -> Result<S, String> {
        if let Some(path) = &self.config_file {
            (self.table.write)(path, &settings)?;
        }
        Ok(std::mem::replace(&mut *self.settings.lock(), settings))
    }

    /// Where it stands. `applies`: whether what it was started with is what the settings say now.
    pub async fn standing(&self, applies: impl FnOnce(&P) -> bool) -> Standing {
        let place = match &self.mode {
            Mode::Managed(place) => place,
            Mode::External(_) => {
                return Standing {
                    state: Some(ServeState::External),
                    ..Standing::default()
                };
            }
            Mode::Off(why) => {
                return Standing {
                    reason: Some(why.clone()),
                    ..Standing::default()
                };
            }
        };
        let applied = self.supervisor.with_started(|started| applies(started));
        let error = self.supervisor.failure();
        let started = self.supervisor.state();
        // (what answers on a port nektar picked isn't the server)
        let answers = match &**place {
            Place::Fixed(target) => started.is_none() && answers(&target.addresses).await,
            Place::Picked { .. } => false,
        };
        let state = match ServeState::of(started, error.is_some(), answers) {
            // one that is to be started says so from before the start has begun: a page that
            // reads "stopped" as nektar starts would not look again
            ServeState::Stopped if self.is_starting() => ServeState::Starting,
            state => state,
        };
        Standing {
            reason: None,
            state: Some(state),
            applied: Some(applied.unwrap_or(false)),
            error: Some(error.filter(|_| state == ServeState::Failed)),
        }
    }

    /// Why the one nektar runs doesn't answer, when none runs; its card is at `card`.
    pub fn trouble(&self, card: &str) -> String {
        match self.supervisor.failure() {
            Some(failure) => {
                let first = failure.lines().next().unwrap_or_default();
                format!("{first} {card} has more.")
            }
            None => format!("{} isn't running. Start it in {card}.", self.name),
        }
    }

    /// Starts it as nektar starts, with `start`, if the settings say to and it is nektar's to
    /// start.
    pub async fn launch(&self, start: impl Future<Output = Result<(), StartError>>) {
        let _start = self.launch.lock().take();
        if !(self.table.at_launch)(&self.settings()) || !self.is_managed() {
            return;
        }
        let _busy = self.busy.lock().await;
        if let Err(StartError::Failed(why)) = start.await {
            tracing::warn!("{why}");
        }
    }

    /// Stops it, if nektar started it, and starts it with `start`.
    pub async fn restart(
        &self,
        start: impl Future<Output = Result<(), StartError>>,
    ) -> Result<(), StartError> {
        let _start = self.starts.begin();
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
        start.await
    }

    /// Stops the one nektar started and starts it with `start`; one that doesn't run is left so.
    pub async fn restart_running(
        &self,
        start: impl Future<Output = Result<(), StartError>>,
    ) -> Result<(), StartError> {
        let _busy = self.busy.lock().await;
        if self.supervisor.state().is_none() {
            return Ok(());
        }
        self.supervisor.stop().await;
        start.await
    }

    /// Stops it, if nektar started it.
    pub async fn stop(&self) {
        let _busy = self.busy.lock().await;
        self.supervisor.stop().await;
    }

    /// Whether a start is asked for or under way.
    pub fn is_starting(&self) -> bool {
        *self.starts.0.borrow() > 0
    }

    /// Waits until no start is asked for or under way.
    pub async fn started(&self) {
        let mut starts = self.starts.0.subscribe();
        let _ = starts.wait_for(|count| *count == 0).await;
    }

    /// Waits for the start, restart or stop under way, if one is.
    pub async fn settled(&self) {
        drop(self.busy.lock().await);
    }

    /// Waits, up to `limit`, for one nektar starts, or starts again, to be ready: the start at
    /// launch too, before it has begun.
    pub async fn wait_ready(&self, limit: Duration) {
        let waiting = async {
            self.started().await;
            // a restart that empties it isn't counted among the starts
            self.settled().await;
            self.supervisor.wait_ready(limit).await;
        };
        let _ = timeout(limit, waiting).await;
    }

    /// Where to start it, if it is to be: none when the one nektar started still runs. Why it
    /// can't be, when it isn't nektar's to start or something else has its port. When that is a
    /// port nektar picked, it picks one other.
    pub async fn to_start(&self) -> Result<Option<Target>, StartError> {
        let place = match &self.mode {
            Mode::Managed(place) => place,
            Mode::External(url) => {
                return Err(StartError::Unavailable(format!(
                    "{} at {url} was started outside Nektar, so Nektar leaves it alone.",
                    self.name
                )));
            }
            Mode::Off(why) => return Err(StartError::Unavailable(why.clone())),
        };
        if self.supervisor.state().is_some() {
            return Ok(None);
        }
        let target = place.target();
        if !answers(&target.addresses).await {
            return Ok(Some(target));
        }
        let name = self.name;
        let Place::Picked { port, pick } = &**place else {
            return Err(StartError::Unavailable(format!(
                "{name} was started outside Nektar, so Nektar leaves it alone. Stop it there, \
                 and Nektar can start it with these settings."
            )));
        };
        let taken = target.port;
        let taken =
            format!("Something else answers on port {taken}, which Nektar chose for {name}");
        let other = pick().map_err(|e| {
            self.failed(format!(
                "{taken}, and Nektar found no other that is free: {e}"
            ))
        })?;
        *port.lock() = other;
        let target = Target::loopback(other);
        if answers(&target.addresses).await {
            return Err(self.failed(format!(
                "{taken}, and on {other}, which it tried next. Start it again to try another."
            )));
        }
        tracing::warn!("{taken}, so it starts on {other}.");
        Ok(Some(target))
    }

    /// Notes why it couldn't be started, for its card, and answers it.
    pub fn failed(&self, why: String) -> StartError {
        self.supervisor.fail(why.clone());
        StartError::Failed(why)
    }

    /// Runs `command`, which stands for `started`, until it is `ready`.
    pub fn run(&self, command: Command, ready: Ready, started: P) -> Result<(), StartError> {
        self.supervisor
            .start(command, ready, started)
            .map_err(StartError::Failed)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures_util::poll;

    use super::*;
    use crate::supervisor::State;

    /// Settings that are the config file's text, which can't be read when it says so.
    const TEXT: Table<String> = Table {
        read: |path| match fs::read_to_string(path) {
            Ok(text) if text == "broken" => Err("the file is broken".to_owned()),
            Ok(text) => Ok(text),
            Err(e) => Err(e.to_string()),
        },
        write: |path, text| fs::write(path, text).map_err(|e| e.to_string()),
        at_launch: |text| text != "not at launch",
    };

    fn sleeper(config: &Path) -> Managed<String> {
        sleeper_at(config, Place::picked(free_port).unwrap())
    }

    fn sleeper_at(config: &Path, place: Place) -> Managed<String> {
        Managed::new(
            "sleeper",
            TEXT,
            Some(config.to_owned()),
            config.with_extension("log"),
            |_| Mode::Managed(Arc::new(place)),
        )
    }

    fn port_of(sleeper: &Managed<String>) -> u16 {
        let url = sleeper.url().unwrap();
        url.rsplit(':').next().unwrap().parse().unwrap()
    }

    /// Something else, which answers on `port`.
    fn other_on(port: u16) -> TcpListener {
        TcpListener::bind(("127.0.0.1", port)).unwrap()
    }

    /// Starts `sleep`, as the text the settings are now.
    async fn start(sleeper: &Managed<String>) -> Result<(), StartError> {
        let Some(target) = sleeper.to_start().await? else {
            return Ok(());
        };
        let mut command = Command::new("sleep");
        command.arg("30");
        let ready = Ready::Port(target.addresses.clone());
        sleeper.run(command, ready, sleeper.settings())
    }

    #[test]
    fn a_config_file_that_can_t_be_read_leaves_the_settings_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "one").unwrap();
        let sleeper = sleeper(&config);
        assert_eq!(sleeper.settings(), "one");
        fs::write(&config, "broken").unwrap();
        sleeper.read_again();
        assert_eq!(sleeper.settings(), "one");
        let why = sleeper.settings_error();
        assert_eq!(why.as_deref(), Some("the file is broken"));
        fs::write(&config, "two").unwrap();
        sleeper.read_again();
        assert_eq!(sleeper.settings(), "two");
        assert_eq!(sleeper.settings_error(), None);
    }

    #[test]
    fn one_started_elsewhere_is_used_whether_or_not_nektar_may_start_one() {
        for enabled in [true, false] {
            let mode = Mode::of("sleeper", "--sleep", enabled, Some("http://nas:1".into()));
            assert!(matches!(mode, Mode::External(url) if url == "http://nas:1"));
        }
    }

    #[tokio::test]
    async fn a_start_and_a_stop_wait_for_the_one_under_way() {
        let dir = tempfile::tempdir().unwrap();
        let sleeper = sleeper(&dir.path().join("config"));
        let under_way = sleeper.busy.lock().await;
        let settled = sleeper.settled();
        let stop = sleeper.stop();
        let restart = sleeper.restart(start(&sleeper));
        let restart_running = sleeper.restart_running(start(&sleeper));
        let launch = sleeper.launch(start(&sleeper));
        tokio::pin!(settled, stop, restart, restart_running, launch);
        let early = Duration::from_millis(100);
        let waits = tokio::time::timeout(early, async {
            tokio::select! {
                () = &mut settled => "settled",
                () = &mut stop => "stop",
                _ = &mut restart => "restart",
                _ = &mut restart_running => "restart_running",
                () = &mut launch => "launch",
            }
        });
        assert!(waits.await.is_err(), "each waits its turn");
        assert!(sleeper.supervisor.state().is_none());
        drop(under_way);
        let all = async { tokio::join!(settled, stop, restart, restart_running, launch) };
        let done = tokio::time::timeout(Duration::from_secs(20), all).await;
        let (_, _, restarted, restarted_running, _) = done.expect("each has its turn");
        restarted.unwrap();
        restarted_running.unwrap();
        sleeper.stop().await;
        assert!(sleeper.supervisor.state().is_none());
    }

    #[tokio::test]
    async fn whoever_waits_for_it_waits_for_the_start_at_launch_too() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "at launch").unwrap();
        let sleeper = sleeper(&config);
        let long = Duration::from_secs(20);
        let wait = sleeper.wait_ready(long);
        tokio::pin!(wait);
        // asked for before the start has begun, when nothing runs yet
        assert!(poll!(&mut wait).is_pending());
        sleeper.launch(start(&sleeper)).await;
        assert!(poll!(&mut wait).is_pending(), "nothing answers yet");
        let _answers = other_on(port_of(&sleeper));
        wait.await;
        assert_eq!(sleeper.supervisor.state(), Some(State::Running));
        sleeper.stop().await;
    }

    #[tokio::test]
    async fn one_to_be_started_at_launch_is_starting_from_before_the_start_has_begun() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "at launch").unwrap();
        let due = sleeper(&config);
        assert!(due.supervisor.state().is_none(), "nothing is started yet");
        let standing = due.standing(|_| true).await;
        assert_eq!(standing.state, Some(ServeState::Starting));
        fs::write(&config, "not at launch").unwrap();
        let left = sleeper(&config);
        let standing = left.standing(|_| true).await;
        assert_eq!(standing.state, Some(ServeState::Stopped));
    }

    #[tokio::test]
    async fn nobody_waits_when_none_is_to_be_started_at_launch() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "not at launch").unwrap();
        let not_started = sleeper(&config);
        assert!(!not_started.is_starting());
        // turned off between nektar's start and the server's
        fs::write(&config, "at launch").unwrap();
        let turned_off = sleeper(&config);
        assert!(turned_off.is_starting());
        turned_off.save("not at launch".into()).unwrap();
        turned_off.launch(start(&turned_off)).await;
        for sleeper in [not_started, turned_off] {
            let wait = sleeper.wait_ready(Duration::from_secs(20));
            tokio::pin!(wait);
            assert!(poll!(wait).is_ready());
            assert!(sleeper.supervisor.state().is_none());
        }
    }

    #[tokio::test]
    async fn why_a_start_failed_is_shown_until_one_started_elsewhere_has_its_address() {
        let dir = tempfile::tempdir().unwrap();
        let place = Place::Fixed(Target::loopback(free_port().unwrap()));
        let sleeper = sleeper_at(&dir.path().join("config"), place);
        assert!(
            matches!(sleeper.failed("no bed".into()), StartError::Failed(why) if why == "no bed")
        );
        let standing = sleeper.standing(|_| true).await;
        assert_eq!(standing.error, Some(Some("no bed".to_owned())));
        let _other = other_on(port_of(&sleeper));
        let standing = sleeper.standing(|_| true).await;
        assert_eq!(standing.state, Some(ServeState::External));
        assert_eq!(standing.error, Some(None));
        let refused = start(&sleeper).await;
        let left_alone = "sleeper was started outside Nektar, so Nektar leaves it alone. Stop it \
                          there, and Nektar can start it with these settings.";
        assert!(
            matches!(&refused, Err(StartError::Unavailable(why)) if why == left_alone),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn one_whose_port_was_taken_since_it_was_picked_starts_on_another() {
        let dir = tempfile::tempdir().unwrap();
        let sleeper = sleeper(&dir.path().join("config"));
        let picked = port_of(&sleeper);
        let _other = other_on(picked);
        let standing = sleeper.standing(|_| true).await;
        assert_eq!(
            standing.state,
            Some(ServeState::Starting),
            "it isn't the server, which nektar is yet to start"
        );
        sleeper.save("at launch".into()).unwrap();
        sleeper.launch(start(&sleeper)).await;
        assert_ne!(port_of(&sleeper), picked);
        // it is waited for there: what answers on the first port says nothing of it
        assert_eq!(sleeper.supervisor.state(), Some(State::Starting));
        let _answers = other_on(port_of(&sleeper));
        sleeper.wait_ready(Duration::from_secs(20)).await;
        assert_eq!(sleeper.supervisor.state(), Some(State::Running));
        sleeper.stop().await;
    }

    #[tokio::test]
    async fn one_whose_next_port_is_taken_too_says_why_it_didn_t_start() {
        let dir = tempfile::tempdir().unwrap();
        // each port picked has been taken by the time the server is to start
        let place = Place::picked(|| {
            let other = TcpListener::bind(("127.0.0.1", 0))?;
            let port = other.local_addr()?.port();
            std::mem::forget(other);
            Ok(port)
        });
        let sleeper = sleeper_at(&dir.path().join("config"), place.unwrap());
        let picked = port_of(&sleeper);
        let failed = start(&sleeper).await;
        let next = port_of(&sleeper);
        let expected = format!(
            "Something else answers on port {picked}, which Nektar chose for sleeper, and on \
             {next}, which it tried next. Start it again to try another."
        );
        assert!(
            matches!(&failed, Err(StartError::Failed(why)) if *why == expected),
            "{failed:?}"
        );
        assert!(sleeper.supervisor.state().is_none());
        let standing = sleeper.standing(|_| true).await;
        assert_eq!(standing.state, Some(ServeState::Failed));
        assert_eq!(standing.error, Some(Some(expected)));
    }

    #[tokio::test]
    async fn the_requests_to_it_go_where_it_was_started_and_nowhere_while_it_doesn_t_run() {
        let dir = tempfile::tempdir().unwrap();
        // the first two ports picked have been taken by the time the server is to start
        static PICKED: AtomicUsize = AtomicUsize::new(0);
        let place = Place::picked(|| {
            let port = free_port()?;
            if PICKED.fetch_add(1, Ordering::Relaxed) < 2 {
                std::mem::forget(other_on(port));
            }
            Ok(port)
        });
        let sleeper = Arc::new(sleeper_at(&dir.path().join("config"), place.unwrap()));
        let upstream = sleeper.upstream("its card").unwrap().unwrap();
        // the port the card says is the one a message names, and the one asked
        let is_named = || {
            let url = sleeper.url().unwrap();
            let expected = url.replace("http://", "sleeper not reachable on ") + ": no";
            assert_eq!(upstream.unreachable_message("no"), expected);
        };
        let asked = async || {
            upstream
                .get_json("/", Duration::from_millis(100), None)
                .await
        };
        is_named();
        let stopped = "sleeper isn't running. Start it in its card.";
        assert_eq!(asked().await, Err(stopped.to_owned()));

        let first = port_of(&sleeper);
        sleeper.launch(start(&sleeper)).await;
        assert!(sleeper.supervisor.failure().is_some());
        assert_ne!(port_of(&sleeper), first);
        is_named();
        assert_eq!(asked().await, Err(sleeper.trouble("its card")));

        start(&sleeper).await.unwrap();
        is_named();
        let page = axum::Router::new().route("/", axum::routing::get(async || "\"it\""));
        let page = fake_flm::serve(port_of(&sleeper), page).await.unwrap();
        sleeper.wait_ready(Duration::from_secs(120)).await;
        let answer = upstream.get_json("/", Duration::from_secs(120), None).await;
        assert_eq!(answer, Ok((axum::http::StatusCode::OK, "it".into())));
        sleeper.stop().await;
        assert_eq!(asked().await, Err(stopped.to_owned()));
        drop(page);
    }

    #[tokio::test]
    async fn one_that_runs_isn_t_started_again_and_one_that_doesn_t_isn_t_restarted() {
        let dir = tempfile::tempdir().unwrap();
        let sleeper = sleeper(&dir.path().join("config"));
        // to empty one that isn't running is to do nothing
        sleeper.restart_running(start(&sleeper)).await.unwrap();
        assert!(sleeper.supervisor.state().is_none());

        sleeper.save("one".into()).unwrap();
        start(&sleeper).await.unwrap();
        assert_eq!(sleeper.save("two".into()).unwrap(), "one");
        start(&sleeper).await.unwrap();
        let runs_as = async |text: &str| {
            let standing = sleeper.standing(|started| started == text).await;
            standing.applied == Some(true)
        };
        assert!(runs_as("one").await, "it goes on as it was started");
        sleeper.restart_running(start(&sleeper)).await.unwrap();
        assert!(runs_as("two").await);
        sleeper.stop().await;
    }
}
