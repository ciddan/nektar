//! Speech through Kokoro: a text read aloud, a reply spoken as it is written, and a chat whose
//! replies are read aloud.

use super::*;

/// A nektar speaking through a stand-in Kokoro started elsewhere, with `[kokoro_server]` set
/// as `table` has it (its lines, without the heading).
async fn nektar_with_kokoro(table: &str) -> (Nektar, fake_flm::FakeKokoro) {
    let kokoro = fake_flm::FakeKokoro::start(0).await.unwrap();
    let config: &'static str = Box::leak(
        format!("[kokoro_server]\nurl = \"{}\"\n{table}\n", kokoro.url()).into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        ..Options::default()
    })
    .await;
    (nektar, kokoro)
}

/// Bytes of raw audio for `chars` characters said by the stand-in.
fn audio_bytes(chars: usize) -> usize {
    chars * 24_000 * fake_flm::AUDIO_PER_CHAR.as_millis() as usize / 1000 * 2
}

/// `count` sentences, each long enough to be a piece of its own, with `tag` in them.
fn sentences(tag: &str, count: usize, words: usize) -> Vec<String> {
    (1..=count)
        .map(|n| {
            format!(
                "{tag} sentence {n} {}.",
                vec!["goes on and on"; words].join(" ")
            )
        })
        .collect()
}

#[tokio::test]
async fn speech_reads_a_text_aloud_through_kokoro() {
    let (nektar, kokoro) = nektar_with_kokoro("voice = \"bm_george\"\nspeed = 0.8").await;
    let text = "# The mill\n\nRain had followed them from the coast. **She** didn't answer!\n\n\
                ```\nlet x = 1;\n```\n\nThe wheel was turning, slow and steady, in the rain.";
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(
            json!({"model": "tts-1", "input": text, "voice": "am_michael",
                    "response_format": "wav", "speed": 1.1}),
        ),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("audio/wav"));
    let pieces = [
        "The mill.",
        "Rain had followed them from the coast. She didn't answer!",
        "The wheel was turning, slow and steady, in the rain.",
    ];
    assert_eq!(kokoro.inputs(), pieces);
    let said: usize = pieces.iter().map(|p| audio_bytes(p.chars().count())).sum();
    assert_eq!(reply.body.len(), 44 + said);
    assert_eq!(&reply.body[..4], b"RIFF");
    for request in kokoro.requests() {
        assert_eq!(request["voice"], "am_michael");
        assert_eq!(request["response_format"], "pcm");
        assert_eq!(request["stream"], true);
        assert_eq!(request["speed"], 1.1);
    }

    // raw audio, in the settings' voice, when the request names neither
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello there."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("content-type"), Some("audio/pcm"));
    assert_eq!(reply.header("x-sample-rate"), Some("24000"));
    assert_eq!(reply.body.len(), audio_bytes("Hello there.".len()));
    assert_eq!(kokoro.requests().last().unwrap()["voice"], "bm_george");
    assert_eq!(kokoro.requests().last().unwrap()["speed"], 0.8);

    // the voices, the default marked
    let reply = call(&nektar, "GET", "/v1/audio/voices", None, &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json(),
        json!({"voices": [{"id": "af_heart", "default": false},
                          {"id": "af_nicole", "default": false},
                          {"id": "am_michael", "default": false},
                          {"id": "bm_george", "default": true}],
               "default": "bm_george"})
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn speech_says_what_it_can_t_do() {
    let (nektar, kokoro) = nektar_with_kokoro("max_chars = 100").await;
    let speak = |body: Value| call(&nektar, "POST", "/v1/audio/speech", Some(body), &[]);
    for (body, status, says) in [
        (json!({"voice": "af_heart"}), 400, "input"),
        (
            json!({"input": "Hi.", "response_format": "mp3"}),
            400,
            "pcm",
        ),
        (json!({"input": "Hi.", "speed": 5}), 400, "speed"),
        (json!({"input": "a".repeat(101)}), 400, "at most 100"),
        (
            json!({"input": "```\ncode only\n```"}),
            400,
            "nothing to say",
        ),
        (
            json!({"input": "Hi.", "voice": "zz_nobody"}),
            502,
            "Voice 'zz_nobody' not found",
        ),
        (json!({"input": "Then kokoro fails."}), 502, "500"),
    ] {
        let reply = speak(body.clone()).await;
        assert_eq!(reply.status, status, "{body}: {}", reply.text());
        let message = reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains(says), "{body}: {message}");
    }
    assert_eq!(
        kokoro.requests().len(),
        2,
        "only the last two reached Kokoro"
    );
    nektar.server.shutdown().await;

    // no Kokoro at all
    let plain = crate::nektar().await;
    let reply = call(
        &plain,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("--start-kokoro"), "{}", reply.text());
    plain.server.shutdown().await;
}

/// Sends a speech request on a connection of its own, and reads its head only.
async fn open_speech(nektar: &Nektar, body: Value) -> TcpStream {
    let body = body.to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "POST",
        "/v1/audio/speech",
        Some(body.as_bytes()),
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        let more = stream.read_exact(&mut byte);
        in_time("the speech begins", more).await.unwrap();
        head.push(byte[0]);
    }
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    stream
}

/// How many pieces Kokoro was asked for, once it has been asked for no more for `still`.
async fn at_rest(kokoro: &fake_flm::FakeKokoro, still: Duration) -> usize {
    let asked = async || kokoro.inputs().len();
    comes_to_rest("what Kokoro is asked for", still, asked).await
}

#[tokio::test]
async fn kokoro_keeps_just_ahead_of_the_listener() {
    let (nektar, kokoro) = nektar_with_kokoro("ahead_seconds = 2").await;
    // twenty pieces of about 150 characters: 1.5 s of audio each, 30 s in all
    let text = sentences("Paced", 20, 9).join(" ");
    let stream = open_speech(&nektar, json!({"input": text})).await;
    let heard = std::time::Instant::now();
    // it goes on as the audio plays: the fifth piece is for 4 s of listening
    eventually("five pieces are made", async || kokoro.inputs().len() >= 5).await;
    // the audio began to play after the first piece was asked for, and before `heard`
    let came = kokoro.came();
    let mut there = Duration::ZERO;
    for (n, (input, came_at)) in kokoro.inputs().iter().zip(&came).enumerate() {
        // none is made before the audio there is lasts no more than 2 s on
        let ahead = there.saturating_sub(*came_at - came[0]);
        assert!(
            ahead <= Duration::from_secs(2),
            "piece {n}: {ahead:?} ahead"
        );
        // nor after it has run out, which the listener would hear: those 2 s are the server's
        let late = came_at.saturating_duration_since(heard + there);
        assert_eq!(late, Duration::ZERO, "piece {n}: too late by this");
        there += fake_flm::AUDIO_PER_CHAR * u32::try_from(input.chars().count()).unwrap();
    }

    // hanging up stops it
    let made = kokoro.inputs().len();
    drop(stream);
    let left = at_rest(&kokoro, Duration::from_secs(3)).await;
    assert!(
        left <= made + 1,
        "Kokoro went on after the listener left: {left} pieces, {made} before"
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn kokoro_makes_one_piece_at_a_time_in_turn() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    kokoro.set_delay(Duration::from_millis(100));
    let speak = |tag: &'static str| {
        let text = sentences(tag, 4, 3).join(" ");
        call(
            &nektar,
            "POST",
            "/v1/audio/speech",
            Some(json!({"input": text})),
            &[],
        )
    };
    let held = kokoro.hold();
    let first = speak("First");
    let second = async {
        eventually("the first is being made", async || {
            !kokoro.inputs().is_empty()
        })
        .await;
        let second = speak("Second");
        let let_go = async {
            // sent after it, and answered: the server has read the second by then
            for _ in 0..3 {
                call(&nektar, "GET", "/health", None, &[]).await;
            }
            drop(held);
        };
        tokio::join!(second, let_go).0
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!((first.status, second.status), (200, 200));
    assert_eq!(kokoro.most_at_once(), 1);
    // the second text had its first piece before the first text was done
    let order: Vec<String> = kokoro
        .inputs()
        .iter()
        .map(|input| input.split(' ').next().unwrap().to_owned())
        .collect();
    let second_starts = order.iter().position(|t| t == "Second").unwrap();
    let first_ends = order.iter().rposition(|t| t == "First").unwrap();
    assert!(second_starts < first_ends, "{order:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn kokoro_runs_once_its_voices_answer_without_being_asked_to_speak() {
    let config: &'static str = Box::leak(
        format!(
            "[kokoro_server]\ncommand = \"{} --port {{port}} --ready-after 1\"\n",
            fake_kokoro().display()
        )
        .into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        start_kokoro: true,
        ..Options::default()
    })
    .await;
    let mut seen = Vec::new();
    eventually("Kokoro runs", async || {
        let status = call(&nektar, "GET", "/kokoro/serve", None, &PAGE).await;
        let state = status.json()["state"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if seen.last() != Some(&state) {
            seen.push(state.clone());
        }
        found_if(state == "running", state)
    })
    .await;
    // its port answers at once, its voices a second later
    assert_eq!(seen.last().map(String::as_str), Some("running"), "{seen:?}");
    assert!(seen.contains(&"starting".to_owned()), "{seen:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn nektar_starts_kokoro_with_its_command() {
    let config: &'static str = Box::leak(
        format!(
            "[kokoro_server]\ncommand = \"{} --port {{port}} --ready-after 1\"\nthreads = 2\n",
            fake_kokoro().display()
        )
        .into_boxed_str(),
    );
    let nektar = nektar_with(Options {
        config_file: Some(config),
        start_kokoro: true,
        ..Options::default()
    })
    .await;
    // asked at once, it waits for Kokoro to start and answer
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello there."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.body.len(), audio_bytes("Hello there.".len()));
    let log = fs::read_to_string(nektar.dir.path().join("kokoro.log")).unwrap();
    assert!(log.contains("started with --port "), "{log}");
    assert!(log.contains("--ready-after 1"), "{log}");
    assert!(log.contains("OMP_NUM_THREADS=2"), "{log}");

    let status = call(&nektar, "GET", "/kokoro/serve", None, &PAGE)
        .await
        .json();
    assert_eq!(status["state"], "running", "{status}");
    assert_eq!(status["applied"], true, "{status}");

    // the command is the config file's alone
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"command": "/bin/sh -c 'echo {port}'", "threads": 2})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("config file"), "{}", reply.text());

    // turned off, it stops
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"start": false, "threads": 2, "voice": "am_michael"})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let status = reply.json();
    assert_eq!(status["state"], "stopped", "{status}");
    assert_eq!(status["settings"]["voice"], "am_michael");
    let config = fs::read_to_string(nektar.dir.path().join("config.toml")).unwrap();
    assert!(
        config.contains("start = false") && config.contains("command = "),
        "{config}"
    );
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("isn't running"), "{}", reply.text());

    // and on again, it starts
    let reply = call(
        &nektar,
        "POST",
        "/kokoro/serve/settings",
        Some(json!({"start": true, "threads": 2})),
        &PAGE,
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call(
        &nektar,
        "POST",
        "/v1/audio/speech",
        Some(json!({"input": "Hello again."})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    nektar.server.shutdown().await;
}

/// The pieces Kokoro is given for [`fake_flm::RECITAL`].
const RECITAL_PIECES: [&str; 6] = [
    "The mill stood where the river bent,",
    "and nobody spoke of it. Rain had followed them from the coast.",
    "Mara stopped at the bridge and listened for a while.",
    "Somewhere upstream, a dog was barking at nothing at all.",
    "The wheel turned slowly in the dark water below them.",
    "Then the lamp in the upper window went out.",
];

/// The `nektar.speech` object of a streamed reply's events.
fn speech_object(events: &[Value]) -> Value {
    let found: Vec<&Value> = events
        .iter()
        .filter(|event| event["object"] == "nektar.speech")
        .collect();
    assert_eq!(found.len(), 1, "{events:?}");
    found[0].clone()
}

#[tokio::test]
async fn a_spoken_reply_says_where_its_audio_is() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let events = sse_events(&reply);
    let speech = speech_object(&events);
    let id = speech["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("sp_") && id.len() > 30, "{speech}");
    assert_eq!(
        (&speech["format"], &speech["sample_rate"]),
        (&json!("pcm"), &json!(24000))
    );
    // before the reply's first piece, and the text goes on
    assert_eq!(events[0]["object"], "nektar.speech", "{events:?}");
    assert_eq!(content_of(&reply), fake_flm::RECITAL);
    assert!(nektar.flm.last().unwrap().get("speak").is_none());

    let audio = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    assert_eq!(audio.header("content-type"), Some("audio/pcm"));
    let said: usize = RECITAL_PIECES
        .iter()
        .map(|p| audio_bytes(p.chars().count()))
        .sum();
    assert_eq!(audio.body.len(), said);
    assert_eq!(kokoro.inputs(), RECITAL_PIECES);
    let spoken = kokoro.requests();
    assert_eq!(
        (&spoken[0]["voice"], &spoken[0]["speed"]),
        (&json!("af_nicole"), &json!(1.2))
    );

    // listened to once
    let again = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(again.status, 404);

    // a voice and a speed of its own, as a WAV file
    let asked = with(
        chat_body("Please recite again."),
        json!({"speak": {"voice": "bm_george", "speed": 0.9}}),
    );
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/v1/audio/speech/{id}?response_format=wav");
    let audio = call(&nektar, "GET", &path, None, &[]).await;
    assert_eq!(audio.header("content-type"), Some("audio/wav"));
    assert_eq!(audio.body.len(), 44 + said);
    let last = kokoro.requests().last().unwrap().clone();
    assert_eq!(
        (&last["voice"], &last["speed"]),
        (&json!("bm_george"), &json!(0.9))
    );
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn a_reply_s_audio_is_the_app_s_that_asked_for_it() {
    let (nektar, _kokoro) = nektar_with_kokoro("").await;
    let loom = bearer(&nektar, "Loom", &[]).await;
    let other = bearer(&nektar, "Other", &[]).await;
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(asked),
        &[("Authorization", loom.as_str())],
    )
    .await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/v1/audio/speech/{id}");
    for caller in [&[("Authorization", other.as_str())][..], &[]] {
        assert_eq!(call(&nektar, "GET", &path, None, caller).await.status, 404);
    }
    let mine = call(
        &nektar,
        "GET",
        &path,
        None,
        &[("Authorization", loom.as_str())],
    )
    .await;
    assert_eq!(mine.status, 200, "{}", mine.text());
    assert!(!mine.body.is_empty());
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn without_kokoro_a_spoken_reply_says_why_and_goes_on() {
    let plain = crate::nektar().await;
    let asked = with(
        chat_body("Please recite."),
        json!({"speak": {"voice": "bm_george"}}),
    );
    let reply = call(&plain, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let events = sse_events(&reply);
    let speech = speech_object(&events);
    assert!(speech.get("id").is_none(), "{speech}");
    let why = speech["error"]["message"].as_str().unwrap();
    assert!(why.contains("Speech is off"), "{why}");
    assert_eq!(content_of(&reply), fake_flm::RECITAL);

    // speak needs a stream, and makes sense
    for (body, says) in [
        (
            with(chat_body("Hi."), json!({"speak": {}, "stream": false})),
            "stream",
        ),
        (
            with(chat_body("Hi."), json!({"speak": {"speed": 9}})),
            "speed",
        ),
        (with(chat_body("Hi."), json!({"speak": "yes"})), "object"),
    ] {
        let reply = call(&plain, "POST", "/v1/chat/completions", Some(body), &[]).await;
        assert_eq!(reply.status, 400, "{}", reply.text());
        assert!(reply.text().contains(says), "{}", reply.text());
    }
    // a reply that isn't spoken says nothing of speech
    let reply = call(
        &plain,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("Hi.")),
        &[],
    )
    .await;
    assert!(!reply.text().contains("nektar.speech"));
    let unknown = call(&plain, "GET", "/v1/audio/speech/sp_nothing", None, &[]).await;
    assert_eq!(unknown.status, 404);
    plain.server.shutdown().await;
}

/// Sends a streamed chat request on a connection of its own, and reads it until its text says
/// `until`: what it read, and the connection, open.
async fn chat_until(nektar: &Nektar, body: Value, until: &str) -> (String, TcpStream) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "POST",
        "/v1/chat/completions",
        Some(body.as_bytes()),
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut read = Vec::new();
    let mut text = String::new();
    while !text.contains(until) {
        let mut buffer = [0u8; 4096];
        let more = stream.read(&mut buffer);
        let n = in_time("the reply comes on", more).await.unwrap();
        assert!(n > 0, "the reply ended before {until:?}");
        read.extend_from_slice(&buffer[..n]);
        // the words, without the events' JSON around them
        text = String::from_utf8_lossy(&read)
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|data| serde_json::from_str::<Value>(data).ok())
            .filter_map(|event| {
                event["choices"][0]["delta"]["content"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect();
    }
    (String::from_utf8_lossy(&read).into_owned(), stream)
}

#[tokio::test]
async fn a_stopped_reply_ends_its_speech() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    nektar.flm.set_delay(Duration::from_millis(60));
    let asked = with(chat_body("Please recite, slowly."), json!({"speak": {}}));
    let (read, stream) = chat_until(&nektar, asked, "coast.").await;
    let id = read
        .split("\"id\":\"")
        .find_map(|rest| rest.split('"').next().filter(|id| id.starts_with("sp_")))
        .expect("the speech object came first")
        .to_owned();
    // the reader stops the reply, whose first sentence is being said
    eventually("a piece is made", async || !kokoro.inputs().is_empty()).await;
    drop(stream);
    assert!(nektar.flm.stream_ended(PATIENCE).await);

    // what was made stays playable, to its end, and nothing more is made
    let audio = call(&nektar, "GET", &format!("/v1/audio/speech/{id}"), None, &[]).await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    let inputs = kokoro.inputs();
    assert!(
        !inputs.is_empty() && inputs.len() <= 2,
        "{inputs:?} made of a reply stopped after its second sentence"
    );
    let said: usize = inputs.iter().map(|p| audio_bytes(p.chars().count())).sum();
    assert_eq!(audio.body.len(), said);
    let more = async || kokoro.inputs() != inputs;
    never_within("more is made", Duration::from_millis(500), more).await;
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn hanging_up_a_reply_s_audio_stops_its_making() {
    let (nektar, kokoro) = nektar_with_kokoro("ahead_seconds = 2").await;
    kokoro.set_delay(Duration::from_millis(300));
    let asked = with(chat_body("Please recite."), json!({"speak": {}}));
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(asked), &[]).await;
    let id = speech_object(&sse_events(&reply))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // the reply has ended; its audio is opened, and left
    let mut stream = TcpStream::connect(nektar.server.addr).await.unwrap();
    let request = request_bytes(
        nektar.port(),
        "GET",
        &format!("/v1/audio/speech/{id}"),
        None,
        &[],
    );
    stream.write_all(&request).await.unwrap();
    let mut head = [0u8; 12];
    let begun = stream.read_exact(&mut head);
    in_time("the audio begins", begun).await.unwrap();
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    let before = kokoro.inputs().len();
    drop(stream);
    let made = at_rest(&kokoro, Duration::from_millis(1500)).await;
    assert!(
        made <= before + 1,
        "Kokoro went on after the listener left: {made} pieces, {before} before"
    );
    assert!(made < RECITAL_PIECES.len(), "{made}");
    nektar.server.shutdown().await;
}

/// Starts a turn in `conversation`, whose entry has `fields` besides its own, and follows it.
async fn spoken_turn(nektar: &Nektar, conversation: &str, fields: Value, q: &str) -> Vec<Value> {
    let mut start = turn_request(
        conversation,
        question(q, None, "Please recite."),
        &format!("r{q}"),
        json!({"model": "qwen3:0.6b"}),
    );
    start["conversation"]
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    let started = call(nektar, "POST", "/turns", Some(start), &PAGE).await;
    assert_eq!(started.status, 200, "{}", started.text());
    let turn = started.json()["turn"].as_str().unwrap().to_owned();
    followed(nektar, &turn).await
}

#[tokio::test]
async fn a_chat_that_reads_aloud_speaks_each_reply() {
    let (nektar, kokoro) = nektar_with_kokoro("").await;
    let events = spoken_turn(&nektar, "aloud", json!({"speak": true}), "q1").await;
    let at = |kind: &str| events.iter().position(|e| e["type"] == kind);
    let speech = &events[at("speech").expect("a speech event")];
    assert!(
        at("start") < at("speech") && at("speech") < at("content"),
        "{events:?}"
    );
    let id = speech["id"].as_str().unwrap();
    let audio = call(
        &nektar,
        "GET",
        &format!("/v1/audio/speech/{id}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(audio.status, 200, "{}", audio.text());
    let said: usize = RECITAL_PIECES
        .iter()
        .map(|p| audio_bytes(p.chars().count()))
        .sum();
    assert_eq!(audio.body.len(), said);
    assert_eq!(kokoro.inputs(), RECITAL_PIECES);

    // kept with the chat: a turn whose page says nothing of it speaks too
    let listed = call(&nektar, "GET", "/store/conversations", None, &PAGE)
        .await
        .json();
    let aloud = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "aloud")
        .unwrap();
    assert_eq!(aloud["speak"], true);
    let events = spoken_turn(&nektar, "aloud", json!({}), "q2").await;
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "speech" && e["id"].is_string())
    );

    // turned off, and in another chat: no speech
    let events = spoken_turn(&nektar, "aloud", json!({"speak": false}), "q3").await;
    assert!(!events.iter().any(|e| e["type"] == "speech"), "{events:?}");
    let events = spoken_turn(&nektar, "quiet", json!({}), "q4").await;
    assert!(!events.iter().any(|e| e["type"] == "speech"), "{events:?}");
    nektar.server.shutdown().await;
}

#[tokio::test]
async fn without_kokoro_a_chat_that_reads_aloud_says_why_and_writes_on() {
    let plain = crate::nektar().await;
    let events = spoken_turn(&plain, "aloud", json!({"speak": true}), "q1").await;
    let speech = events
        .iter()
        .find(|e| e["type"] == "speech")
        .expect("a speech event");
    assert!(speech.get("id").is_none(), "{speech}");
    assert!(
        speech["error"].as_str().unwrap().contains("Speech is off"),
        "{speech}"
    );
    let reply = finished_reply(&plain, "aloud", "rq1").await;
    assert_eq!(reply["content"], fake_flm::RECITAL);
    plain.server.shutdown().await;
}

#[tokio::test]
async fn text_being_read_aloud_isn_t_taken_back_for_another_try() {
    let (nektar, _kokoro) = nektar_with_kokoro("").await;
    // broken off while it still thinks, which is tried again, and then in its fourth word
    nektar.flm.go_wrong(&[Fault::Cut(1), Fault::Short(4)]);
    let events = spoken_turn(&nektar, "aloud", json!({"speak": true}), "q1").await;
    assert_eq!(retried(&events), 1);
    let reply = finished_reply(&nektar, "aloud", "rq1").await;
    assert_eq!(reply["content"], "The mill stood ");
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        "Error: the reply broke off before it was done"
    );
    assert_eq!(nektar.flm.requests().len(), 2);
    nektar.server.shutdown().await;
}
