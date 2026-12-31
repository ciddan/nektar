//! What a run does, in the stand-in podman's containers.

mod real;

use std::fs;

use super::testing::{Fake, wait_for};
use super::*;
use crate::packages::Mounts;

#[tokio::test]
async fn code_reads_the_turn_s_files_and_keeps_what_it_writes_for_the_next_run() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[("notes.txt", "The NPU is fast."), ("notes.txt", "again")]);
    assert_eq!(folder.files(), ["notes.txt", "notes (2).txt"]);

    let code = "import os\n\
                print(open('in/notes.txt').read())\n\
                open('out/count.txt', 'w').write(str(len(os.listdir('in'))))\n";
    let run = fake
        .sandbox
        .run(&folder, Language::Python, code)
        .await
        .unwrap();
    assert_eq!(run.exit, Some(0));
    assert!(!run.timed_out);
    // and the last line's value, as a notebook shows it: what write answers
    assert_eq!(run.stdout, "The NPU is fast.\n1\n");
    assert_eq!(
        run.files,
        [OutFile {
            name: "count.txt".into(),
            size: 1,
            changed: true
        }]
    );

    let code = "cat out/count.txt; mkdir -p out/charts; echo plot > out/charts/a.svg\n\
                echo oops >&2; exit 3";
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, code)
        .await
        .unwrap();
    assert_eq!(
        (run.exit, run.stdout.as_str(), run.stderr.as_str()),
        (Some(3), "2", "oops\n")
    );
    let files: Vec<(&str, bool)> = run
        .files
        .iter()
        .map(|f| (f.name.as_str(), f.changed))
        .collect();
    assert_eq!(files, [("charts/a.svg", true), ("count.txt", false)]);
    assert_eq!(
        fs::read_to_string(folder.out().join("charts/a.svg")).unwrap(),
        "plot\n"
    );

    let path = folder.path.clone();
    drop(folder);
    assert!(!path.exists(), "the turn's folder goes with it");
}

#[tokio::test]
async fn the_scratch_folder_is_kept_apart_from_the_files_for_the_user() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        scratch_mb: 64,
        ..Limits::default()
    });
    // the conversation's, with what an earlier answer left
    let kept = fake.dir.path().join("chat-scratch");
    fs::create_dir_all(kept.join("old")).unwrap();
    fs::write(kept.join("old/note.txt"), "from before").unwrap();
    fs::write(kept.join("gone.txt"), "removed").unwrap();
    TurnFolder::give_scratch(&folder.path, &kept).unwrap();

    let code = "cat scratch/old/note.txt\n\
                mkdir -p scratch/crops && printf one > scratch/crops/1.png\n\
                printf two > scratch/2.png && rm scratch/gone.txt\n\
                printf report > out/report.txt";
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, code)
        .await
        .unwrap();
    assert_eq!((run.exit, run.stdout.as_str()), (Some(0), "from before"));
    // only /work/out's are the user's
    let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["report.txt"]);
    let read = |name: &str| fs::read_to_string(kept.join(name)).ok();
    assert_eq!(read("crops/1.png").as_deref(), Some("one"));
    assert_eq!(read("2.png").as_deref(), Some("two"));
    assert_eq!(read("old/note.txt").as_deref(), Some("from before"));
    assert_eq!(read("gone.txt"), None);

    // a rename keeps the file's bytes, so only the list says where it went
    let code = "mv scratch/2.png scratch/crops/2.png && rm -r scratch/old";
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, code)
        .await
        .unwrap();
    assert_eq!(run.exit, Some(0));
    assert_eq!(read("crops/2.png").as_deref(), Some("two"));
    assert_eq!(read("2.png"), None);
    assert!(!kept.join("old").exists(), "the emptied folder goes too");

    // a fresh sandbox starts from the conversation's
    let run = fake
        .sandbox
        .run_with(
            &folder,
            Language::Bash,
            "find scratch -type f | sort | tr '\\n' ' '",
            true,
        )
        .await
        .unwrap();
    assert_eq!(run.stdout, "scratch/crops/1.png scratch/crops/2.png ");
    let log = fake.log();
    assert!(
        log.contains("--tmpfs /work/scratch:rw,size=64m,mode=1777"),
        "{log}"
    );

    // the turn's folder goes, the conversation's stays
    let path = folder.path.clone();
    drop(folder);
    assert!(!path.exists());
    assert_eq!(read("crops/1.png").as_deref(), Some("one"));
}

#[tokio::test]
async fn the_out_folder_is_as_large_as_the_limit_and_comes_back_whole() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        out_mb: 70,
        scratch_mb: 10,
        tmp_mb: 512,
        ..Limits::default()
    });
    // more than would be read back were the folder still taken to be the default's 50 MB
    let run = fake
        .sandbox
        .run(
            &folder,
            Language::Bash,
            "head -c 67108864 /dev/zero > out/big.bin",
        )
        .await
        .unwrap();
    assert_eq!((run.exit, run.notes.as_slice()), (Some(0), &[][..]));
    let kept = fs::metadata(folder.out().join("big.bin")).unwrap();
    assert_eq!(kept.len(), 64 << 20);
    let log = fake.log();
    assert!(
        log.contains("--tmpfs /work/out:rw,size=70m,mode=1777"),
        "{log}"
    );
    assert!(log.contains("--tmpfs /tmp:rw,size=512m,mode=1777"), "{log}");
}

#[tokio::test]
async fn a_run_is_shut_off_from_the_network_and_the_machine() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    fake.sandbox
        .run(&folder, Language::Bash, "true")
        .await
        .unwrap();
    let log = fake.log();
    let run = log.lines().find(|line| line.starts_with("run ")).unwrap();
    for option in [
        "--detach",
        "--init",
        "--rm",
        "--network=none",
        "--read-only",
        "--cap-drop=all",
        "--security-opt no-new-privileges",
        "--userns=keep-id",
        "--memory=2g",
        "--memory-swap=3g",
        "--cpus=2",
        "--pids-limit=256",
        &format!("--label={}", fake.sandbox.label),
        "--tmpfs /tmp:rw,size=256m,mode=1777",
        "--tmpfs /work/out:rw,size=50m,mode=1777",
        "--tmpfs /work/run:rw,size=16m,mode=1777",
        "--tmpfs /work/scratch:rw,size=200m,mode=1777",
    ] {
        assert!(run.contains(option), "{option} in {run}");
    }
    let in_dir = folder.path.join("in");
    assert!(run.contains(&format!("-v {}:/work/in:ro,z", in_dir.display())));
    assert!(run.contains(&format!("-v {}:/work/prev:ro,z", folder.out().display())));
    let scratch = folder.scratch().canonicalize().unwrap();
    assert!(run.contains(&format!("-v {}:/work/.scratch:ro,z", scratch.display())));
    assert!(
        run.ends_with("localhost/nektar-sandbox:4 wait 660"),
        "{run}"
    );
    // the run itself, in it
    let exec = log.lines().find(|line| line.starts_with("exec ")).unwrap();
    assert!(exec.contains("-e NEKTAR_TIME=298"), "{exec}");
    assert!(exec.ends_with(" /usr/local/bin/nektar-run bash"), "{exec}");
}

#[tokio::test]
async fn a_run_takes_the_time_and_memory_the_settings_give_it() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        time: Duration::from_secs(90),
        memory: 6,
        swap: 0,
        ..Limits::default()
    });
    fake.sandbox
        .run(&folder, Language::Bash, "true")
        .await
        .unwrap();
    let log = fake.log();
    let run = log.lines().find(|line| line.starts_with("run ")).unwrap();
    assert!(run.contains("--memory=6g"), "{run}");
    assert!(run.contains("--memory-swap=6g"), "no swap: {run}");
    let exec = log.lines().find(|line| line.starts_with("exec ")).unwrap();
    assert!(exec.contains("-e NEKTAR_TIME=88"), "{exec}");
    assert_eq!(spoken(Duration::from_secs(90)), "90 seconds");
    assert_eq!(spoken(Duration::from_secs(60)), "1 minute");
    assert_eq!(spoken(Duration::from_secs(300)), "5 minutes");
}

#[tokio::test]
async fn javascript_runs_as_a_module_from_the_run_folder() {
    // Node from this machine's PATH, as the fake runs nektar-run outside a container
    let has_node = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_node {
        eprintln!("no node on PATH: skipped");
        return;
    }
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let code = "const answer: number = 6 * 7;\n\
                await Promise.resolve();\n\
                console.log(answer, import.meta.url);";
    let run = fake
        .sandbox
        .run(&folder, Language::Node, code)
        .await
        .unwrap();
    assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
    assert!(run.stdout.starts_with("42 file://"), "{}", run.stdout);
    assert!(run.stdout.ends_with("/run/main.mts\n"), "{}", run.stdout);
    let log = fake.log();
    assert!(log.lines().any(|l| l.ends_with("nektar-run node")));
}

#[tokio::test]
async fn slow_code_is_stopped_with_its_output_and_a_stuck_run_by_the_server() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        time: Duration::from_secs(3),
        ..Limits::default()
    });
    let run = fake
        .sandbox
        .run(
            &folder,
            Language::Bash,
            "echo begun; echo x > out/a.txt; sleep 10",
        )
        .await
        .unwrap();
    assert!(run.timed_out);
    assert_eq!(run.exit, Some(137));
    assert_eq!(run.stdout, "begun\n");
    assert_eq!(run.files.len(), 1);

    // the container lives on: the next run is in it
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, "ls out")
        .await
        .unwrap();
    assert_eq!(run.stdout, "a.txt\n");
    assert_eq!(fake.started(), 1);

    fs::write(fake.state("hang"), "").unwrap();
    let started = Instant::now();
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, "true")
        .await
        .unwrap();
    // its time, and the server's margin
    assert!(started.elapsed() < Duration::from_secs(9));
    assert!(run.timed_out);
    assert_eq!(run.exit, None);
    assert_eq!(run.files.len(), 1, "the files from before stay");
    assert!(
        run.notes[0].contains("the sandbox was restarted"),
        "{run:?}"
    );
    wait_for(|| {
        fake.log()
            .lines()
            .any(|line| line.starts_with("rm --force --time 0 nektar-sandbox-"))
    })
    .await;
    // and the next run is in another, with the files
    fs::remove_file(fake.state("hang")).unwrap();
    wait_for(|| fake.containers().is_empty()).await;
    let run = fake
        .sandbox
        .run(&folder, Language::Bash, "ls out")
        .await
        .unwrap();
    assert_eq!(run.stdout, "a.txt\n");
    assert_eq!(fake.started(), 2);
}

#[tokio::test]
async fn an_answer_s_runs_share_python_s_variables_the_shell_s_state_and_tmp() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |language, code: &'static str| fake.sandbox.run(&folder, language, code);

    // like notebook cells: the last expression's value is shown, unless it ends with `;`
    let first = run(
        Language::Python,
        "import math\nrows = [1, 2, 3]\nsum(rows) * 7",
    )
    .await
    .unwrap();
    assert_eq!(
        (first.exit, first.stdout.as_str()),
        (Some(0), "42\n"),
        "{first:?}"
    );
    let second = run(
        Language::Python,
        "rows.append(4)\nprint(math.prod(rows))\nlen(rows);",
    )
    .await
    .unwrap();
    assert_eq!(second.stdout, "24\n", "{second:?}");
    // a script's own guard still runs; sys.exit is the exit code, and the variables stay
    let third = run(
        Language::Python,
        "if __name__ == '__main__':\n    print('main', len(rows))\nimport sys\nsys.exit(3)",
    )
    .await
    .unwrap();
    assert_eq!((third.exit, third.stdout.as_str()), (Some(3), "main 4\n"));
    let fourth = run(Language::Python, "def f():\n    return 1 / 0\nf()")
        .await
        .unwrap();
    assert_eq!(fourth.exit, Some(1));
    assert!(
        fourth.stderr.contains("File \"<run 4>\", line 2, in f"),
        "{}",
        fourth.stderr
    );
    assert!(
        !fourth.stderr.contains("nektar-kernel"),
        "{}",
        fourth.stderr
    );
    assert!(fourth.notes.is_empty(), "{fourth:?}");

    // the shell keeps its folder and exports, not its other variables; /tmp stays
    run(
        Language::Bash,
        // the stand-in's /tmp
        "cd \"$NEKTAR_TMP\"; mkdir -p shell; cd shell\n\
         export GREETING=hello; LOCAL=gone; echo kept > note.txt; exit 0",
    )
    .await
    .unwrap();
    let shell = run(
        Language::Bash,
        "basename \"$PWD\"; echo \"$GREETING ${LOCAL:-unset}\"; cat note.txt",
    )
    .await
    .unwrap();
    assert_eq!(shell.stdout, "shell\nhello unset\nkept\n", "{shell:?}");
    // and Python doesn't take the shell's folder
    let python = run(Language::Python, "import os\nos.path.basename(os.getcwd())")
        .await
        .unwrap();
    assert_ne!(python.stdout, "'shell'\n");
    assert_eq!(fake.started(), 1, "one container for the answer");
}

#[tokio::test]
async fn python_keeps_its_variables_however_deep_the_folders_are() {
    // the page's tests keep the stand-in's state deep in their output: the kernel's socket
    // there is longer than a socket's address may be
    let fake = Fake::with_state(&"deep-folder-".repeat(10));
    let fake = fake.built();
    let folder = fake.folder(&[]);
    let first = fake
        .sandbox
        .run(&folder, Language::Python, "x = 6")
        .await
        .unwrap();
    assert_eq!(
        (first.exit, first.stderr.as_str()),
        (Some(0), ""),
        "{first:?}"
    );
    let second = fake
        .sandbox
        .run(&folder, Language::Python, "x * 7")
        .await
        .unwrap();
    assert_eq!(second.stdout, "42\n", "{second:?}");
}

#[tokio::test]
async fn python_stopped_at_the_time_limit_keeps_its_variables_and_one_that_won_t_stop_is_restarted()
{
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        time: Duration::from_secs(3),
        memory: 2,
        ..Limits::default()
    });
    let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);

    let slow = run("total = 41\nprint('begun', flush=True)\nimport time\ntime.sleep(30)")
        .await
        .unwrap();
    assert!(slow.timed_out, "{slow:?}");
    assert_eq!(slow.exit, Some(124));
    assert_eq!(slow.stdout, "begun\n");
    assert!(slow.stderr.contains("KeyboardInterrupt"), "{slow:?}");
    assert_eq!(
        slow.notes,
        [
            "Python was interrupted at the time limit (KeyboardInterrupt): its variables and \
          imports are kept."
        ]
    );
    let after = run("total + 1").await.unwrap();
    assert_eq!(
        (after.exit, after.stdout.as_str()),
        (Some(0), "42\n"),
        "{after:?}"
    );

    // code that ignores the interrupt is killed, and Python with it
    let stuck = run(
        "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\n\
         time.sleep(30)",
    )
    .await
    .unwrap();
    assert!(stuck.timed_out, "{stuck:?}");
    assert_eq!(stuck.exit, Some(137));
    assert!(stuck.notes[0].starts_with("Python didn't stop when interrupted, so it was restarted"));
    let after = run("print(total)").await.unwrap();
    assert!(after.stderr.contains("NameError"), "{after:?}");
    assert!(after.notes.is_empty(), "said once: {after:?}");
    assert_eq!(fake.started(), 1, "the container lived on");
}

#[tokio::test]
async fn a_first_python_run_that_won_t_stop_is_killed_in_time() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    folder.set_limits(Limits {
        time: Duration::from_secs(3),
        memory: 2,
        ..Limits::default()
    });
    let began = Instant::now();
    let stuck = fake
        .sandbox
        .run(
            &folder,
            Language::Python,
            "import signal, time\nsignal.signal(signal.SIGINT, signal.SIG_IGN)\n\
             print('begun', flush=True)\ntime.sleep(30)",
        )
        .await
        .unwrap();
    // the time, then the 2 seconds it is given to stop: not the server's margin too
    let took = began.elapsed();
    assert!(took < Duration::from_millis(6500), "{took:?}");
    assert!(stuck.timed_out, "{stuck:?}");
    assert_eq!((stuck.exit, stuck.stdout.as_str()), (Some(137), "begun\n"));
    assert!(
        stuck.notes[0].starts_with("Python didn't stop when interrupted, so it was restarted"),
        "{stuck:?}"
    );
    let after = fake
        .sandbox
        .run(&folder, Language::Python, "print('again')")
        .await
        .unwrap();
    assert_eq!(after.stdout, "again\n", "{after:?}");
    assert_eq!(fake.started(), 1);
}

#[tokio::test]
async fn a_file_kept_open_in_out_and_a_background_writer_go_on_writing_there() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |language, code: &'static str| fake.sandbox.run(&folder, language, code);
    run(
        Language::Python,
        "log = open('out/log.txt', 'w')\nlog.write('a\\n')\nlog.flush()",
    )
    .await
    .unwrap();
    run(
        Language::Bash,
        "(for i in 1 2 3; do echo $i >> out/count.txt; sleep 0.2; done) &",
    )
    .await
    .unwrap();
    let more = run(Language::Python, "log.write('b\\n')\nlog.flush()")
        .await
        .unwrap();
    assert_eq!(more.exit, Some(0), "{more:?}");
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let read = run(Language::Bash, "cat out/log.txt out/count.txt")
        .await
        .unwrap();
    assert_eq!(read.stdout, "a\nb\n1\n2\n3\n", "{read:?}");
    // and the server keeps them as they are
    assert_eq!(
        fs::read_to_string(folder.out().join("log.txt")).unwrap(),
        "a\nb\n"
    );
}

#[tokio::test]
async fn a_full_tmp_or_run_folder_is_said_so() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
    run("x = 5").await.unwrap();

    // the code runs, which may be what makes room, but its output is lost
    fs::write(fake.state("full-tmp"), "").unwrap();
    let lost = run("x += 1\nprint('lost')").await.unwrap();
    assert_eq!((lost.exit, lost.stdout.as_str()), (Some(0), ""));
    assert_eq!(
        lost.notes,
        [
            "The sandbox's /tmp is full, so this run's output was lost: free space in /tmp \
             (rm in a bash run), or run with fresh: true."
        ]
    );
    fs::remove_file(fake.state("full-tmp")).unwrap();
    assert_eq!(run("print(x)").await.unwrap().stdout, "6\n");

    // with no room for the code, it isn't run
    fs::write(fake.state("full-run"), "").unwrap();
    let error = run("x += 1").await.unwrap_err();
    let RunError::NoRoom(why) = &error else {
        panic!("{error}");
    };
    assert!(why.contains("/work/run is full"), "{why}");
    assert_eq!(
        error.to_string(),
        format!(
            "The sandbox had no room for the code: {why}. Run with fresh: true to start a new \
             sandbox, with the files kept in /work/out."
        )
    );
    fs::remove_file(fake.state("full-run")).unwrap();
    assert_eq!(run("print(x)").await.unwrap().stdout, "6\n");
    assert_eq!(fake.started(), 1);
}

#[tokio::test]
async fn python_s_code_runs_as_main_for_pickle_and_multiprocessing() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
    let pickled = run("import pickle, sys\n\
         class Point:\n    def __init__(self, x):\n        self.x = x\n\
         p = pickle.loads(pickle.dumps(Point(3)))\n\
         print(p.x, Point.__module__, sys.modules['__main__'].Point is Point)")
    .await
    .unwrap();
    assert_eq!(pickled.stdout, "3 __main__ True\n", "{pickled:?}");
    let pooled = run("import multiprocessing\n\
         def square(n):\n    return n * n\n\
         with multiprocessing.get_context('fork').Pool(2) as pool:\n    \
         print(pool.map(square, [1, 2, 3]))\n\
         print(pickle.loads(pickle.dumps(Point(4))).x)")
    .await
    .unwrap();
    assert_eq!(pooled.stdout, "[1, 4, 9]\n4\n", "{pooled:?}");
}

#[tokio::test]
async fn python_s_last_value_and_its_streams_are_as_a_notebook_s() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
    // `;` after text that isn't ASCII
    assert_eq!(
        run("print('x')\n\"Försäljning\";").await.unwrap().stdout,
        "x\n"
    );
    assert_eq!(
        run("\"Försäljning\"  # en kommentar").await.unwrap().stdout,
        "'Försäljning'\n"
    );
    // streams the code closed are new the next run, and an error still gets out
    let closed = run("import sys\nsys.stderr.close()\n1 / 0").await.unwrap();
    assert_eq!(closed.exit, Some(1));
    assert!(closed.stderr.contains("ZeroDivisionError"), "{closed:?}");
    let next = run("sys.stdout.close()\nint('a')").await.unwrap();
    assert!(next.stderr.contains("ValueError"), "{next:?}");
    assert_eq!(run("print('back')").await.unwrap().stdout, "back\n");
}

#[tokio::test]
async fn python_that_died_is_said_to_have_lost_its_variables() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let run = |code: &'static str| fake.sandbox.run(&folder, Language::Python, code);
    run("kept = 1").await.unwrap();

    // during a run, as when it runs out of memory
    let died = run("import os, signal\nos.kill(os.getpid(), signal.SIGKILL)")
        .await
        .unwrap();
    assert_eq!(died.exit, Some(137));
    assert!(!died.timed_out);
    assert!(
        died.notes[0].starts_with(
            "Python itself stopped during the run, killed or out of memory (the sandbox has 2 GB)"
        ),
        "{died:?}"
    );
    run("kept = 2").await.unwrap();

    // between runs: by a background process's memory, say
    let pid = fs::read_to_string(fake.container().join("work/run/.nektar/kernel.pid")).unwrap();
    std::process::Command::new("kill")
        .args(["-KILL", pid.trim()])
        .status()
        .unwrap();
    let after = run("print(kept)").await.unwrap();
    assert!(after.stderr.contains("NameError"), "{after:?}");
    assert_eq!(
        after.notes,
        [
            "Python had stopped since the last run, so this run began without its variables \
          and imports; the files in /work/out are kept."
        ]
    );
}

#[tokio::test]
async fn a_fresh_run_starts_a_new_container_with_the_files_alone() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    fake.sandbox
        .run(
            &folder,
            Language::Python,
            "x = 1\nopen('out/a.txt', 'w').write('a')",
        )
        .await
        .unwrap();
    let old = fake.containers();
    let fresh = fake
        .sandbox
        .run_with(
            &folder,
            Language::Python,
            "print(open('out/a.txt').read())\nx",
            true,
        )
        .await
        .unwrap();
    assert_eq!(fresh.stdout, "a\n");
    assert!(fresh.stderr.contains("NameError"), "{fresh:?}");
    assert_eq!(
        fresh.notes,
        [
            "This run began in a fresh sandbox: Python's variables and imports, the shell's \
          folder and exports, /tmp and background processes are gone; the files kept in \
          /work/out remain."
        ]
    );
    assert_eq!(fake.started(), 2);
    wait_for(|| fake.containers().len() == 1).await;
    assert_ne!(fake.containers(), old);
}

#[tokio::test]
async fn figures_left_open_are_saved_to_out_unless_the_code_saved_them() {
    let fake = Fake::new().built();
    let mut folder = fake.folder(&[]);
    // a stand-in for Matplotlib, as a package of the conversation's: this machine may have
    // none
    let packages = fake.dir.path().join("packages/chat");
    let set = packages.join("python/matplotlib");
    fs::create_dir_all(&set).unwrap();
    fs::write(set.join("__init__.py"), "").unwrap();
    fs::write(
        set.join("figure.py"),
        "class Figure:\n    def savefig(self, path, **kwargs):\n        open(path, 'w').write('png')\n",
    )
    .unwrap();
    fs::write(
        set.join("pyplot.py"),
        "from matplotlib.figure import Figure\n\
         figures = {}\n\
         def figure(number=None):\n    \
             number = number or len(figures) + 1\n    \
             return figures.setdefault(number, Figure())\n\
         def get_fignums():\n    return sorted(figures)\n\
         def close(which):\n    figures.clear()\n",
    )
    .unwrap();
    folder.give_packages(Mounts {
        folder: Some(packages),
        env: Vec::new(),
    });
    let run = fake
        .sandbox
        .run(
            &folder,
            Language::Python,
            "import matplotlib.pyplot as plt\n\
             plt.figure()\n\
             plt.figure().savefig('out/mine.png');",
        )
        .await
        .unwrap();
    assert_eq!((run.exit, run.stderr.as_str()), (Some(0), ""), "{run:?}");
    let names: Vec<&str> = run.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["figure-1.png", "mine.png"]);
    assert_eq!(
        run.notes,
        ["The figures left open were saved to /work/out and closed: figure-1.png."]
    );
    let next = fake
        .sandbox
        .run(&folder, Language::Python, "plt.figure()\nNone")
        .await
        .unwrap();
    let written: Vec<&str> = next
        .files
        .iter()
        .filter(|f| f.changed)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(written, ["figure-2.png"], "a name of its own");
}

#[tokio::test]
async fn an_answer_s_runs_take_turns_in_its_container() {
    let fake = Fake::new().built();
    let folder = fake.folder(&[]);
    let (a, b) = tokio::join!(
        fake.sandbox.run(
            &folder,
            Language::Bash,
            "echo a >> out/order.txt; sleep 1; echo a >> out/order.txt"
        ),
        fake.sandbox
            .run(&folder, Language::Bash, "echo b >> out/order.txt"),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!((a.exit, b.exit), (Some(0), Some(0)));
    let order = fs::read_to_string(folder.out().join("order.txt")).unwrap();
    assert!(order == "a\na\nb\n" || order == "b\na\na\n", "{order}");
    assert_eq!(fake.started(), 1);
}
