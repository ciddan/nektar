//! The sandbox as it is, with the real podman and image.

use std::fs;

use crate::packages::Mounts;
use crate::sandbox::*;

/// The real image under the machine's own Podman, built first (deploy/sandbox): only when
/// asked for, `cargo test -p nektar-server -- --ignored real_sandbox`.
#[tokio::test]
#[ignore = "needs Podman and the sandbox's image"]
async fn real_sandbox_runs_code_shut_off_from_the_network_and_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
    assert!(
        sandbox.ready().await,
        "podman build -t {IMAGE} deploy/sandbox"
    );
    let inventory = sandbox.inventory().await.unwrap();
    println!("{inventory}");
    assert!(inventory.starts_with("Python 3.13"));
    let stored = dir.path().join("stored");
    fs::write(&stored, "The NPU is fast.").unwrap();
    let folder = sandbox
        .turn_folder("real-turn", &[("notes.txt".into(), stored)])
        .unwrap();
    let python = |code: &'static str| sandbox.run(&folder, Language::Python, code);
    let bash = |code: &'static str| sandbox.run(&folder, Language::Bash, code);

    let run = python(
        "from PIL import Image\n\
         import numpy, pandas, matplotlib, docx, pypdf, lxml, bs4, yaml, openpyxl\n\
         print(open('in/notes.txt').read())\n\
         Image.new('RGB', (8, 8)).save('out/dot.png')",
    )
    .await
    .unwrap();
    assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
    assert_eq!(run.stdout, "The NPU is fast.\n");
    assert_eq!(run.files[0].name, "dot.png");

    let run = bash(
        "id -u; ls out; for c in rg fd jq magick ffmpeg exiftool pdftotext qpdf sqlite3 git; \
         do command -v $c >/dev/null || echo missing $c; done",
    )
    .await
    .unwrap();
    assert_eq!(run.exit, Some(0), "{run:?}");
    let uid = unsafe { libc::getuid() }.to_string();
    assert_eq!(
        run.stdout,
        format!("{uid}\ndot.png\n"),
        "the same user, the earlier file"
    );

    // JavaScript and TypeScript, run from /work/run as modules
    let js = |language, code: &'static str| sandbox.run(&folder, language, code);
    for language in [Language::Node, Language::Bun, Language::Deno] {
        let run = js(
            language,
            "const n: number = 6 * 7;\nawait Promise.resolve();\nconsole.log(n, import.meta.url);",
        )
        .await
        .unwrap();
        assert!(
            run.stdout.starts_with("42 file:///work/run/main."),
            "{language:?}: {run:?}"
        );
    }

    // nothing outside: no network, no writing but out
    let run = python(
        "import socket\n\
         try:\n    socket.create_connection(('1.1.1.1', 53), timeout=3); print('reached')\n\
         except OSError as e: print('no network')",
    )
    .await
    .unwrap();
    assert_eq!(run.stdout, "no network\n", "{run:?}");
    let run = bash("touch /etc/x 2>&1; touch in/x 2>&1; touch /work/x 2>&1; echo done")
        .await
        .unwrap();
    assert_eq!(
        run.stdout.matches("Read-only file system").count(),
        3,
        "{run:?}"
    );

    // at most 2 GB of memory, and 1 GB of swap
    let run = python("b = bytearray(4 * 1024**3); print('allocated')")
        .await
        .unwrap();
    assert_ne!(run.exit, Some(0), "{run:?}");
    assert!(!run.stdout.contains("allocated"));
    // and 50 MB of files
    let run = bash("head -c 60000000 /dev/zero > out/big; echo $?")
        .await
        .unwrap();
    assert_ne!(run.stdout.trim(), "0", "{run:?}");
}

/// The sandbox's folders in the real image, as large as Settings say: only when asked for,
/// `cargo test -p nektar-server -- --ignored real_sandbox`.
#[tokio::test]
#[ignore = "needs Podman and the sandbox's image"]
async fn real_sandbox_folders_are_as_large_as_their_limits() {
    let dir = tempfile::tempdir().unwrap();
    let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
    assert!(
        sandbox.ready().await,
        "podman build -t {IMAGE} deploy/sandbox"
    );
    let mut folder = sandbox.turn_folder("real-sizes", &[]).unwrap();
    folder.set_limits(Limits {
        out_mb: 120,
        scratch_mb: 40,
        tmp_mb: 400,
        ..Limits::default()
    });
    let code = "df --output=size -BM /tmp out scratch | tail -n 3 | tr -d ' \\n'\n\
                head -c 100000000 /dev/zero > out/big";
    let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
    assert_eq!(run.exit, Some(0), "{run:?}");
    assert_eq!(run.stdout, "400M120M40M", "{run:?}");
    // more than the default's 50 MB, back whole
    assert_eq!(run.notes, Vec::<String>::new());
    let kept = fs::metadata(folder.out().join("big")).unwrap();
    assert_eq!(kept.len(), 100_000_000);
}

/// The conversation's scratch folder in the real image, under the machine's own Podman: only
/// when asked for, `cargo test -p nektar-server -- --ignored real_sandbox`.
#[tokio::test]
#[ignore = "needs Podman and the sandbox's image"]
async fn real_sandbox_keeps_the_scratch_folder_for_the_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
    assert!(
        sandbox.ready().await,
        "podman build -t {IMAGE} deploy/sandbox"
    );
    let kept = dir.path().join("chat-scratch");
    let answer = |turn: &str| {
        let mut folder = sandbox.turn_folder(turn, &[]).unwrap();
        folder.set_limits(Limits {
            time: Duration::from_secs(20),
            scratch_mb: 32,
            ..Limits::default()
        });
        TurnFolder::give_scratch(&folder.path, &kept).unwrap();
        folder
    };

    let folder = answer("real-scratch-1");
    let code = "from PIL import Image\n\
                import os\n\
                os.makedirs('scratch/crops', exist_ok=True)\n\
                Image.new('RGB', (40, 30), 'red').save('scratch/crops/1.png')\n\
                open('scratch/a.txt', 'w').write('a')\n\
                open('scratch/gone.txt', 'w').write('gone')\n\
                open('out/report.txt', 'w').write('for the user')";
    let run = sandbox.run(&folder, Language::Python, code).await.unwrap();
    assert_eq!(run.exit, Some(0), "{}", run.stderr);
    let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["report.txt"]);
    assert!(kept.join("crops/1.png").is_file());

    // a rename and a removal, which change no file's bytes
    let code = "mv scratch/a.txt scratch/crops/a.txt && rm scratch/gone.txt";
    let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
    assert_eq!(run.exit, Some(0), "{}", run.stderr);
    assert_eq!(fs::read_to_string(kept.join("crops/a.txt")).unwrap(), "a");
    assert!(!kept.join("a.txt").exists());
    assert!(!kept.join("gone.txt").exists());

    // too much for the folder: the run says so, and what fitted is kept
    let code = "head -c 40000000 /dev/zero > scratch/big.bin; echo $?";
    let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
    assert_ne!(run.stdout.trim(), "0", "{}", run.stdout);
    assert!(
        run.stderr.contains("No space left on device"),
        "{}",
        run.stderr
    );
    let run = sandbox
        .run(&folder, Language::Bash, "rm scratch/big.bin")
        .await
        .unwrap();
    assert_eq!(run.exit, Some(0), "{}", run.stderr);
    drop(folder);

    // the next answer, in a new container, finds the folder as the last run left it
    let folder = answer("real-scratch-2");
    let code = "find scratch -type f | sort | tr '\\n' ' '; cat scratch/crops/a.txt";
    let run = sandbox.run(&folder, Language::Bash, code).await.unwrap();
    assert_eq!(run.exit, Some(0), "{}", run.stderr);
    assert_eq!(run.stdout, "scratch/crops/1.png scratch/crops/a.txt a");
    assert!(run.files.is_empty(), "{:?}", run.files);
    drop(folder);
    sandbox.shut_down().await;
}

/// The answer's state in the real image, under the machine's own Podman: only when asked
/// for, `cargo test -p nektar-server -- --ignored real_sandbox`.
#[tokio::test]
#[ignore = "needs Podman and the sandbox's image"]
#[expect(
    clippy::too_many_lines,
    reason = "one answer's runs, in order, each building on the last"
)]
async fn real_sandbox_keeps_an_answer_s_state_and_lets_it_go_with_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let sandbox = Sandbox::new(Some("podman".into()), dir.path().join("sandbox"));
    assert!(
        sandbox.ready().await,
        "podman build -t {IMAGE} deploy/sandbox"
    );
    let mut folder = sandbox.turn_folder("real-state", &[]).unwrap();
    folder.set_limits(Limits {
        time: Duration::from_secs(6),
        memory: 2,
        ..Limits::default()
    });
    let packages = dir.path().join("packages/real");
    folder.give_packages(Mounts {
        folder: Some(packages.clone()),
        env: Vec::new(),
    });
    let run = |language, code: &'static str| sandbox.run(&folder, language, code);
    let names = || async {
        let listed = std::process::Command::new("podman")
            .args(["ps", "--all", "--format", "{{.Names}}", "--filter"])
            .arg(format!("label={}", sandbox.label))
            .output()
            .unwrap();
        String::from_utf8_lossy(&listed.stdout).trim().to_owned()
    };

    // Python's variables, the last value, and the shell's folder and exports
    let first = run(
        Language::Python,
        "import numpy as np\na = np.arange(5)\na.sum()",
    )
    .await
    .unwrap();
    assert_eq!(first.stdout, "np.int64(10)\n", "{first:?}");
    let started = names().await;
    assert!(started.starts_with("nektar-sandbox-"), "{started}");
    let shell = run(
        Language::Bash,
        "mkdir -p /tmp/w && cd /tmp/w && export GREETING=hi && echo x > f\n\
         sleep 300 > /dev/null 2>&1 &\necho $! > bg.pid",
    )
    .await
    .unwrap();
    assert_eq!(shell.exit, Some(0), "{shell:?}");
    let shell = run(
        Language::Bash,
        "pwd; echo $GREETING; cat f; kill -0 $(cat bg.pid) && echo running",
    )
    .await
    .unwrap();
    assert_eq!(shell.stdout, "/tmp/w\nhi\nx\nrunning\n", "{shell:?}");
    let again = run(Language::Python, "print(a * 2)").await.unwrap();
    assert_eq!(again.stdout, "[0 2 4 6 8]\n", "{again:?}");

    // the code is __main__: pickle and multiprocessing find what it defines
    let main = run(
        Language::Python,
        "import multiprocessing, pickle\n\
         class Point:\n    def __init__(self, x):\n        self.x = x\n\
         def square(n):\n    return n * n\n\
         with multiprocessing.Pool(2) as pool:\n    print(pool.map(square, [1, 2, 3]))\n\
         print(pickle.loads(pickle.dumps(Point(3))).x)\n\
         \"Försäljning\";",
    )
    .await
    .unwrap();
    assert_eq!(main.stdout, "[1, 4, 9]\n3\n", "{main:?}");
    // a file kept open in out, written to from run to run
    run(
        Language::Python,
        "log = open('out/log.txt', 'w')\nlog.write('a\\n')\nlog.flush()",
    )
    .await
    .unwrap();
    run(Language::Python, "log.write('b\\n')\nlog.flush()")
        .await
        .unwrap();
    let log = run(Language::Bash, "cat /work/out/log.txt").await.unwrap();
    assert_eq!(log.stdout, "a\nb\n", "{log:?}");
    // stopping every sleep stops the code's, not the container
    let killed = run(
        Language::Bash,
        "for p in /proc/[0-9]*; do\n\
         [ \"$(cat $p/comm 2>/dev/null)\" = sleep ] && kill ${p#/proc/}\ndone\necho done",
    )
    .await
    .unwrap();
    assert_eq!(killed.stdout, "done\n", "{killed:?}");

    // figures left open are saved, not those the code saved itself
    let figures = run(
        Language::Python,
        "import matplotlib.pyplot as plt\nplt.plot([1, 3, 2]); plt.show()\n\
         mine = plt.figure(); plt.plot([2, 1]); mine.savefig('out/mine.png')",
    )
    .await
    .unwrap();
    assert_eq!(
        (figures.exit, figures.stderr.as_str()),
        (Some(0), ""),
        "{figures:?}"
    );
    let names_out: Vec<&str> = figures.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names_out,
        ["figure-1.png", "log.txt", "mine.png"],
        "{figures:?}"
    );

    // a time limit interrupts Python and keeps it; code that won't stop restarts it
    let slow = run(Language::Python, "b = 7\nimport time\ntime.sleep(60)")
        .await
        .unwrap();
    assert!(slow.timed_out && slow.exit == Some(124), "{slow:?}");
    assert!(
        slow.notes[0].starts_with("Python was interrupted"),
        "{slow:?}"
    );
    let kept = run(Language::Python, "b + a.sum()").await.unwrap();
    assert_eq!(kept.stdout, "np.int64(17)\n", "{kept:?}");
    let began = Instant::now();
    let stuck = run(
        Language::Python,
        "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\ntime.sleep(60)",
    )
    .await
    .unwrap();
    assert_eq!(stuck.exit, Some(137), "{stuck:?}");
    // killed at the limit, before the server would give up on it
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
    assert!(
        stuck.notes[0].starts_with("Python didn't stop"),
        "{stuck:?}"
    );
    let gone = run(Language::Python, "b").await.unwrap();
    assert!(gone.stderr.contains("NameError"), "{gone:?}");
    // and one that runs out of memory
    let big = run(Language::Python, "c = 1\nb = bytearray(4 * 1024**3)")
        .await
        .unwrap();
    assert_eq!(big.exit, Some(137), "{big:?}");
    assert!(big.notes[0].starts_with("Python itself stopped"), "{big:?}");
    // a full /tmp: the code runs, which may make room, its output lost, and the model told
    run(Language::Bash, "head -c 300M /dev/zero > /tmp/fill")
        .await
        .unwrap();
    let lost = run(Language::Python, "print('lost')").await.unwrap();
    assert_eq!(lost.stdout, "", "{lost:?}");
    assert!(
        lost.notes
            .iter()
            .any(|n| n.starts_with("The sandbox's /tmp is full")),
        "{lost:?}"
    );
    run(Language::Bash, "rm /tmp/fill").await.unwrap();
    let room = run(Language::Bash, "echo room").await.unwrap();
    assert_eq!(room.stdout, "room\n", "{room:?}");
    assert_eq!(names().await, started, "the same container all along");

    // what comes in during the answer: packages, renamed into place as an install does,
    // and a repository's files, linked into `in` (their label is the store's)
    let staging = packages.join(".installing-python");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("late.py"), "def hi(): return 'hi'\n").unwrap();
    fs::rename(&staging, packages.join("python")).unwrap();
    let store = dir.path().join("repos/real/tools");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("README"), "a tool\n").unwrap();
    TurnFolder::give_repos(folder.path(), &[("tools".to_owned(), store)]).unwrap();
    let late = run(
        Language::Python,
        "import late\nprint(late.hi(), open('/work/in/repos/tools/README').read().strip())",
    )
    .await
    .unwrap();
    assert_eq!(late.stdout, "hi a tool\n", "{late:?}");

    // a fresh run: a new container, with the out folder's files alone
    let fresh = sandbox
        .run_with(
            &folder,
            Language::Bash,
            "pwd; echo ${GREETING:-unset}; ls out",
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        fresh.stdout, "/work\nunset\nfigure-1.png\nlog.txt\nmine.png\n",
        "{fresh:?}"
    );
    let second = names().await;
    assert!(second.starts_with("nektar-sandbox-") && second != started);

    // the turn's end takes its container; so does the next server, for one a server left
    drop(folder);
    for _ in 0..100 {
        if names().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(names().await, "", "removed with the turn");
    let folder = sandbox.turn_folder("real-left", &[]).unwrap();
    sandbox.run(&folder, Language::Bash, "true").await.unwrap();
    assert!(!names().await.is_empty());
    std::mem::forget(folder);
    sandbox.clean_up().await;
    assert_eq!(names().await, "", "swept");
}
