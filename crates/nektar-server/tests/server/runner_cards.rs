//! What Settings is sent of the servers Nektar runs (llama.cpp's router, Kokoro and flm serve),
//! in each state one can be in, and why it says a start, a save or something to speak was
//! refused. The page draws its cards from the first and shows the others as they are, so each must
//! stay the same to the byte (`runner_cards.txt`; written anew with `NEKTAR_WRITE_CARDS=1`,
//! which only a change to what a card says calls for).

use super::*;

const KEPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/server/runner_cards.txt");

/// A runner: its name in the kept file, its routes, its table in the config file and its log.
#[derive(Clone, Copy)]
struct Runner {
    name: &'static str,
    serve: &'static str,
    table: &'static str,
    log: &'static str,
}

const LLAMA: Runner = Runner {
    name: "llama-server",
    serve: "/llama/serve",
    table: "llama_server",
    log: "llama-server.log",
};
const KOKORO: Runner = Runner {
    name: "Kokoro",
    serve: "/kokoro/serve",
    table: "kokoro_server",
    log: "kokoro.log",
};
const FLM: Runner = Runner {
    name: "flm serve",
    serve: "/flm/serve",
    table: "flm_serve",
    log: "flm-serve.log",
};

/// What was seen, as the kept file has it.
#[derive(Default)]
struct Seen(String);

impl Seen {
    /// Adds what `method` at `path` answers, under `title`.
    async fn ask(
        &mut self,
        nektar: &Nektar,
        title: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) {
        let reply = call(nektar, method, path, body, &PAGE).await;
        self.add(nektar, title, reply.status, &reply.text());
    }

    fn add(&mut self, nektar: &Nektar, title: &str, status: u16, text: &str) {
        let text = steady(nektar, text);
        self.0.push_str(&format!("## {title}\n{status} {text}\n\n"));
    }

    async fn card(&mut self, nektar: &Nektar, runner: Runner, title: &str) {
        let title = format!("{}: {title}", runner.name);
        self.ask(nektar, &title, "GET", runner.serve, None).await;
    }

    async fn restart(&mut self, nektar: &Nektar, runner: Runner, title: &str) {
        let title = format!("{}: {title}, started", runner.name);
        let path = format!("{}/restart", runner.serve);
        self.ask(nektar, &title, "POST", &path, Some(json!({})))
            .await;
    }

    async fn save(&mut self, nektar: &Nektar, runner: Runner, title: &str, settings: Value) {
        let title = format!("{}: {title}", runner.name);
        let path = format!("{}/settings", runner.serve);
        self.ask(nektar, &title, "POST", &path, Some(settings))
            .await;
    }

    /// What someone who wants something read aloud is told.
    async fn speech(&mut self, nektar: &Nektar, title: &str) {
        let title = format!("Kokoro: {title}, asked to speak");
        let asked = json!({"input": "Hello."});
        self.ask(nektar, &title, "POST", "/v1/audio/speech", Some(asked))
            .await;
    }

    /// Why the Models page says the router doesn't answer.
    async fn router(&mut self, nektar: &Nektar, title: &str) {
        let listing = nektar.llama_listing().await;
        let title = format!("llama-server: {title}, on the Models page");
        self.add(nektar, &title, 200, &listing["router_error"].to_string());
    }
}

/// `text` without what differs from run to run: the test's folder, where the stand-ins are
/// built, and the ports.
fn steady(nektar: &Nektar, text: &str) -> String {
    let mut text = text.replace(&nektar.dir.path().display().to_string(), "DIR");
    for (bin, name) in [
        (fake_llama_server(), "LLAMA-SERVER"),
        (fake_kokoro(), "KOKORO"),
    ] {
        text = text.replace(&bin.display().to_string(), name);
    }
    for before in ["http://127.0.0.1:", "--port "] {
        let mut parts = text.split(before);
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let digits = part.bytes().take_while(u8::is_ascii_digit).count();
            out.push_str(before);
            out.push_str(if digits > 0 { "PORT" } else { "" });
            out.push_str(&part[digits..]);
        }
        text = out;
    }
    text
}

/// A Nektar that may start all three, with `config` as its config file: one that gives
/// llama-server a command, or doesn't start it, so no test looks for a real one.
async fn managing(config: String, flm_url: Option<String>) -> Nektar {
    nektar_with(Options {
        flm_cli: true,
        start_flm: flm_url.is_some(),
        flm_url,
        start_llama: true,
        start_kokoro: true,
        config_file: Some(Box::leak(config.into_boxed_str())),
        ..Options::default()
    })
    .await
}

/// Waits until `runner` is in `state`.
async fn until(nektar: &Nektar, runner: Runner, state: &str) {
    eventually(format!("{} is {state}", runner.name), async || {
        let last = call(nektar, "GET", runner.serve, None, &PAGE).await.json();
        found_if(last["state"] == state, last)
    })
    .await;
}

/// Waits until `runner`'s log says `text`: the stand-in writes what it was started with first,
/// and a card may be asked for before that.
async fn logged(nektar: &Nektar, runner: Runner, text: &str) {
    eventually(format!("{} logs {text:?}", runner.name), async || {
        let log = fs::read_to_string(nektar.dir.path().join(runner.log)).unwrap_or_default();
        found_if(log.contains(text), log)
    })
    .await;
}

/// The port a runner's card says it is reached at.
async fn port_of(nektar: &Nektar, runner: Runner) -> u16 {
    let card = call(nektar, "GET", runner.serve, None, &PAGE).await.json();
    let url = card["url"].as_str().unwrap().to_owned();
    url.rsplit(':').next().unwrap().parse().unwrap()
}

/// Neither started by Nektar nor elsewhere.
async fn off(seen: &mut Seen) {
    let nektar = nektar_with_cli().await;
    for runner in [LLAMA, KOKORO, FLM] {
        seen.card(&nektar, runner, "off").await;
        seen.restart(&nektar, runner, "off").await;
    }
    seen.speech(&nektar, "off").await;
}

/// Started elsewhere, at an address given, or on flm serve's own port.
async fn elsewhere(seen: &mut Seen) {
    let kokoro = fake_flm::FakeKokoro::start(0).await.unwrap();
    let (nektar, _llama) = nektar_with_llama(Options {
        flm_cli: true,
        start_flm: true,
        start_llama: true,
        start_kokoro: true,
        kokoro_url: Some(kokoro.url()),
        ..Options::default()
    })
    .await;
    for runner in [LLAMA, KOKORO, FLM] {
        seen.card(&nektar, runner, "started elsewhere").await;
        seen.restart(&nektar, runner, "started elsewhere").await;
    }
}

/// Nektar's to start, and not started; then with something else on its port, which isn't it.
async fn stopped(seen: &mut Seen) {
    let config = format!(
        "[llama_server]\nstart = false\ncommand = \"{}\"\nidle_minutes = 5\n\
         [kokoro_server]\nstart = false\ncommand = \"{} --port {{port}}\"\n\
         [flm_serve]\nstart = false\nctx_len = 4096\n",
        fake_llama_server().display(),
        fake_kokoro().display()
    );
    let nektar = managing(config, Some(nowhere())).await;
    for runner in [LLAMA, KOKORO, FLM] {
        seen.card(&nektar, runner, "stopped").await;
    }
    seen.speech(&nektar, "stopped").await;
    seen.router(&nektar, "stopped").await;
    for runner in [LLAMA, KOKORO] {
        let other = std::net::TcpListener::bind(("127.0.0.1", port_of(&nektar, runner).await));
        let _other = other.unwrap();
        seen.card(&nektar, runner, "something else on its port")
            .await;
    }
}

/// Started by Nektar: as it starts, as it runs, and with settings saved since.
async fn running(seen: &mut Seen) {
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\n\
         [kokoro_server]\ncommand = \"{} --port {{port}}\"\nthreads = 3\n\
         [flm_serve]\nmodel = \"qwen3:0.6b\"\n",
        fake_llama_server().display(),
        fake_kokoro().display()
    );
    let nektar = managing(config, Some(nowhere())).await;
    for (runner, settings) in [
        (LLAMA, json!({"keep_cache": false})),
        (KOKORO, json!({"threads": 3, "voice": "am_michael"})),
        (FLM, json!({"ctx_len": 8192})),
    ] {
        until(&nektar, runner, "running").await;
        seen.card(&nektar, runner, "running").await;
        let title = "saved while it runs";
        seen.save(&nektar, runner, title, settings).await;
        seen.save(&nektar, runner, "not JSON", json!("no")).await;
    }
    for (runner, settings) in [
        (LLAMA, json!({"command": "/bin/sh"})),
        (KOKORO, json!({"command": "/bin/sh {port}"})),
        (FLM, json!({"extra_args": "--log-file x"})),
    ] {
        let title = "saved with what only the file sets";
        seen.save(&nektar, runner, title, settings).await;
    }

    // one that never answers
    let config = format!(
        "[llama_server]\nstart = false\n\
         [kokoro_server]\ncommand = \"{} --port {{port}} --ready-after 600\"\n",
        fake_kokoro().display()
    );
    let nektar = managing(config, None).await;
    logged(&nektar, KOKORO, "fake kokoro on").await;
    seen.card(&nektar, KOKORO, "starting").await;
}

/// One that ended by itself, one whose command isn't there, and one without a command.
async fn failed(seen: &mut Seen) {
    let config = format!(
        "[llama_server]\ncommand = \"{}\"\nextra_args = \"--fake-fail\"\n\
         [kokoro_server]\ncommand = \"{} --fake-fail --port {{port}}\"\n\
         [flm_serve]\nextra_args = \"--fake-fail\"\n",
        fake_llama_server().display(),
        fake_kokoro().display()
    );
    let nektar = managing(config, Some(nowhere())).await;
    for runner in [LLAMA, KOKORO, FLM] {
        until(&nektar, runner, "failed").await;
        seen.card(&nektar, runner, "ended by itself").await;
    }
    seen.speech(&nektar, "ended by itself").await;
    seen.router(&nektar, "ended by itself").await;

    let config = "[llama_server]\ncommand = \"/nowhere/no-llama-server\"\n\
                  [kokoro_server]\ncommand = \"/nowhere/no-kokoro {port}\"\n";
    let nektar = managing(config.to_owned(), None).await;
    for runner in [LLAMA, KOKORO] {
        until(&nektar, runner, "failed").await;
        seen.card(&nektar, runner, "no such command").await;
        seen.restart(&nektar, runner, "no such command").await;
    }
    seen.speech(&nektar, "no such command").await;

    let nektar = managing("[llama_server]\nstart = false\n".to_owned(), None).await;
    seen.card(&nektar, KOKORO, "no command").await;
    seen.speech(&nektar, "no command").await;
    seen.restart(&nektar, KOKORO, "no command").await;
    seen.card(&nektar, KOKORO, "no command, once started").await;
}

/// A config file that can't be read, and then can. Only Kokoro is Nektar's to start here: the
/// default command, which stands then, may be on the machine's PATH for the others.
async fn unread(seen: &mut Seen) {
    for runner in [LLAMA, KOKORO, FLM] {
        let config = format!(
            "[llama_server]\nstart = false\n[kokoro_server]\nstart = false\n\
             [flm_serve]\nstart = false\n[{}]\n",
            runner.table
        );
        let nektar = nektar_with(Options {
            start_kokoro: true,
            config_file: Some(Box::leak(config.into_boxed_str())),
            ..Options::default()
        })
        .await;
        seen.card(&nektar, runner, "a file it can't read").await;
        let file = nektar.dir.path().join("config.toml");
        let settings = json!({"start": false});
        seen.save(&nektar, runner, "saved to that file", settings.clone())
            .await;
        fs::write(&file, "").unwrap();
        seen.save(&nektar, runner, "saved once it's mended", settings)
            .await;
    }
}

#[tokio::test]
async fn a_server_whose_port_something_else_took_is_started_and_asked_on_another() {
    let config = format!(
        "[llama_server]\nstart = false\ncommand = \"{}\"\n\
         [kokoro_server]\nstart = false\ncommand = \"{} --port {{port}}\"\n",
        fake_llama_server().display(),
        fake_kokoro().display()
    );
    let nektar = managing(config, None).await;
    for (runner, asked) in [(LLAMA, "/llama/models"), (KOKORO, "/v1/audio/voices")] {
        let picked = port_of(&nektar, runner).await;
        let _other = std::net::TcpListener::bind(("127.0.0.1", picked)).unwrap();
        let path = format!("{}/restart", runner.serve);
        let started = call(&nektar, "POST", &path, Some(json!({})), &PAGE).await;
        assert_eq!(started.status, 200, "{}", started.text());
        until(&nektar, runner, "running").await;
        assert_ne!(port_of(&nektar, runner).await, picked);
        let answer = call(&nektar, "GET", asked, None, &PAGE).await;
        assert_eq!(answer.status, 200, "{}", answer.text());
        let router_error = &answer.json()["router_error"];
        assert_eq!(*router_error, Value::Null, "of llama.cpp's alone");
    }
}

/// Checks that a router Nektar doesn't run is down to everyone who would ask it, for the reason
/// `why`, and that what answers on its port instead is asked nothing.
async fn nothing_is_asked_in_its_place(nektar: &Nektar, why: &str) {
    let port = port_of(nektar, LLAMA).await;
    let other = fake_flm::FakeLlama::start(port).await.unwrap();
    // (flm serve doesn't run either, so nothing else answers for it)
    for path in ["/health", "/v1/models"] {
        let answer = call(nektar, "GET", path, None, &PAGE).await;
        assert_eq!(answer.status, 502, "{path}: {}", answer.text());
    }
    let listing = nektar.llama_listing().await;
    assert_eq!(listing["router_models"], json!([]));
    assert_eq!(listing["router_error"], why);
    let model = fake_flm::LLAMA_MODELS[0];
    let chat = json!({"model": model, "messages": [{"role": "user", "content": "Hello."}]});
    let answer = call(nektar, "POST", "/v1/chat/completions", Some(chat), &PAGE).await;
    assert_eq!(answer.status, 502, "{}", answer.text());
    assert_eq!(other.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn what_answers_on_the_port_of_a_router_nektar_doesn_t_run_is_never_asked() {
    let config = "[llama_server]\nstart = false\ncommand = \"/nowhere/no-llama-server\"\n\
                  [flm_serve]\nstart = false\n";
    let nektar = managing(config.to_owned(), Some(nowhere())).await;
    let why = "llama-server isn't running. Start it in Settings → llama.cpp.";
    nothing_is_asked_in_its_place(&nektar, why).await;

    let path = format!("{}/restart", LLAMA.serve);
    let failed = call(&nektar, "POST", &path, Some(json!({})), &PAGE).await;
    assert_eq!(failed.status, 500, "{}", failed.text());
    let card = call(&nektar, "GET", LLAMA.serve, None, &PAGE).await.json();
    let why = format!(
        "{} Settings → llama.cpp has more.",
        card["error"].as_str().unwrap()
    );
    nothing_is_asked_in_its_place(&nektar, &why).await;
}

#[tokio::test]
async fn a_runner_s_card_says_what_it_did_in_every_state() {
    let mut seen = Seen::default();
    off(&mut seen).await;
    elsewhere(&mut seen).await;
    stopped(&mut seen).await;
    running(&mut seen).await;
    failed(&mut seen).await;
    unread(&mut seen).await;
    let now = seen.0;
    if std::env::var_os("NEKTAR_WRITE_CARDS").is_some() {
        fs::write(KEPT, &now).unwrap();
    }
    let kept = fs::read_to_string(KEPT).unwrap();
    for (n, (now, kept)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(now, kept, "line {}", n + 1);
    }
    assert_eq!(now.len(), kept.len());
}
