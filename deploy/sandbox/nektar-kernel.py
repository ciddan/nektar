"""Python that keeps its variables through an answer, the way a notebook's cells share them.

nektar-run runs `nektar-kernel.py run CODE OUTPUT STATE TIME` for each Python run. That starts
the kernel the first time, a process of its own in the container (`serve`), or finds the one
running, and has it run the code. The kernel runs each run's code in one module, a real
`__main__` (sys.modules has it), so script-style code still runs, pickle and multiprocessing find
what it defines, and its imports and variables are there for the next run.

Each run:
- its stdout and stderr go to OUTPUT/stdout and OUTPUT/stderr, the files nektar-run reads;
- its exit code is 0, 1 with the traceback on stderr, or what `sys.exit` was given;
- the value of its last expression, if it's one and not None, is printed, cut short, as a
  notebook shows it (not when the line ends with `;`);
- Matplotlib figures it left open are saved to /work/out and closed, unless the code saved
  them itself.

Threads the code leaves running print into whichever run is going when they print.

At TIME seconds the code is interrupted (KeyboardInterrupt), and its variables are kept. If it
is still going 2 seconds later, the kernel is killed, and the next run starts a fresh one.

What happened is added to the file STATE for the server, a line each:
- `timeout`: the run was stopped at its time limit;
- `python kept`: interrupted, its variables kept;
- `python restarted`: killed after it didn't stop, its variables gone;
- `python lost`: the kernel died during the run (out of memory, os._exit, a kill);
- `python fresh`: a kernel was there before and had died since, so this one is new;
- `figure NAME`: a figure left open, saved as /work/out/NAME.

The kernel's socket and process id are in /work/run/.nektar (NEKTAR_WORK moves /work, for the
tests). It uses only the standard library.
"""

import ast
import builtins
import select
import importlib.abc
import importlib.util
import json
import linecache
import os
import signal
import socket
import sys
import time
import traceback
import types
import warnings

WORK = os.environ.get("NEKTAR_WORK", "/work")
STATE = os.path.join(WORK, "run", ".nektar")
SOCKET = os.path.join(STATE, "kernel.sock")
PID = os.path.join(STATE, "kernel.pid")
PACKAGES = os.path.join(WORK, "python-packages")
OUT = os.path.join(WORK, "out")
# how long a run gets to stop once interrupted, and to start the kernel
GRACE = 2.0
START = 15.0
# the most of a last expression's value that is printed
MOST_VALUE = 4000


# ---- the client: one run, from nektar-run


def kernel_pid():
    """The running kernel's process id, or None."""
    try:
        with open(PID) as file:
            pid = int(file.read().strip())
    except (OSError, ValueError):
        return None
    return None if gone(pid) else pid


def start_kernel():
    """Starts the kernel in a session of its own, so a run's time limit doesn't reach it, and
    not as this run's child: forked twice, it is the container's init's, which reaps it when it
    is killed. A child of a client that ended would be left a zombie no one waits for, which a
    kill never seems to end."""
    for stale in (SOCKET, PID):
        try:
            os.unlink(stale)
        except FileNotFoundError:
            pass
    log_path = os.path.join(STATE, "kernel.log")
    # the kernel holds this pipe's end open until it listens, or it ends
    ready, told = os.pipe()
    child = os.fork()
    if child == 0:
        try:
            os.close(ready)
            os.setsid()
            if os.fork() != 0:
                os._exit(0)
            os.chdir(WORK)
            stdin = os.open(os.devnull, os.O_RDONLY)
            log = os.open(log_path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            os.dup2(stdin, 0)
            os.dup2(log, 1)
            os.dup2(log, 2)
            os.set_inheritable(told, True)
            os.environ["NEKTAR_KERNEL_READY"] = str(told)
            # -P: not this script's folder on its path; it gets '' instead, as a notebook has
            os.execv(sys.executable, [sys.executable, "-P", os.path.abspath(__file__), "serve"])
        finally:
            os._exit(1)
    os.close(told)
    os.waitpid(child, 0)
    with os.fdopen(ready, "rb") as pipe:
        select.select([pipe], [], [], START)
    pid = kernel_pid()
    if pid and os.path.exists(SOCKET):
        return pid
    with open(log_path, errors="replace") as log:
        why = log.read()[-2000:].strip()
    raise RuntimeError("the Python kernel didn't start" + (f":\n{why}" if why else ""))


def unix_socket(action):
    """A Unix socket, bound or connected by its name in STATE, from there: a path to it may be
    longer than the 108 bytes a socket's address takes (the tests' stand-in for /work is deep)."""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    here = os.getcwd()
    os.chdir(STATE)
    try:
        action(sock, os.path.basename(SOCKET))
    except BaseException:
        sock.close()
        raise
    finally:
        os.chdir(here)
    return sock


def gone(pid):
    """Whether the process has ended: not there, or a zombie not yet reaped."""
    try:
        with open(f"/proc/{pid}/stat") as file:
            return file.read().rsplit(") ", 1)[1].startswith("Z")
    except (OSError, IndexError):
        return True


def kill(pid):
    """Kills the kernel and what it started."""
    for target in (lambda: os.killpg(pid, signal.SIGKILL), lambda: os.kill(pid, signal.SIGKILL)):
        try:
            target()
        except OSError:
            pass
    deadline = time.monotonic() + GRACE
    while not gone(pid) and time.monotonic() < deadline:
        time.sleep(0.02)
    # the run says it went; the next needn't say so again
    for stale in (SOCKET, PID):
        try:
            os.unlink(stale)
        except FileNotFoundError:
            pass


def client(code, output, state_path, limit):
    os.makedirs(STATE, exist_ok=True)
    state = []

    def finish(exit_code):
        with open(state_path, "a") as file:
            file.write("".join(line + "\n" for line in state))
        sys.exit(exit_code)

    pid = kernel_pid()
    if pid is None:
        if os.path.exists(PID):
            state.append("python fresh")
        try:
            pid = start_kernel()
        except RuntimeError as error:
            with open(os.path.join(output, "stderr"), "a") as file:
                file.write(f"nektar: {error}\n")
            finish(1)

    try:
        connection = unix_socket(socket.socket.connect)
    except OSError:
        # there, but not answering: a new one
        kill(pid)
        state.append("python fresh")
        pid = start_kernel()
        connection = unix_socket(socket.socket.connect)
    request = {"code": code, "output": output}
    connection.sendall(json.dumps(request).encode() + b"\n")
    reply = b""
    deadline = time.monotonic() + limit
    interrupted = False
    while True:
        left = deadline - time.monotonic()
        if left <= 0:
            if interrupted:
                # it didn't stop: kill it, and with it the variables
                kill(pid)
                state.append("python restarted")
                finish(137)
            state.append("timeout")
            try:
                os.kill(pid, signal.SIGINT)
            except ProcessLookupError:
                # it went just then
                kill(pid)
                state.append("python lost")
                finish(137)
            interrupted = True
            deadline = time.monotonic() + GRACE
            continue
        connection.settimeout(left)
        try:
            chunk = connection.recv(65536)
        except TimeoutError:
            continue
        except OSError:
            chunk = b""
        if not chunk:
            break
        reply += chunk
        if reply.endswith(b"\n"):
            break
    try:
        answer = json.loads(reply)
    except ValueError:
        # the kernel went during the run
        kill(pid)
        state.append("python lost")
        finish(137)
    if interrupted:
        state.append("python kept")
    state += [f"figure {name}" for name in answer.get("figures", [])]
    finish(124 if interrupted else answer["exit"])


# ---- the kernel


class Kernel:
    def __init__(self):
        # the code's own module, a real __main__: pickle, multiprocessing and typing look for
        # what it defines there. The kernel's module, this script, is kept apart from it.
        self.main = types.ModuleType("__main__")
        self.main.__dict__["__builtins__"] = builtins
        self.globals = self.main.__dict__
        self.runs = 0
        self.running = False
        self.figures = 0
        self.saved = set()

    def interrupt(self, signum, frame):
        # only while code runs: between runs it would stop the kernel itself
        if self.running:
            raise KeyboardInterrupt

    def packages(self):
        """The conversation's packages, when they came after the kernel started, before the
        sandbox's own; and what an install replaced, found again."""
        if os.path.isdir(PACKAGES) and PACKAGES not in sys.path:
            sys.path.insert(1 if sys.path and sys.path[0] == "" else 0, PACKAGES)
        importlib.invalidate_caches()

    def run(self, code_path, output):
        self.runs += 1
        self.packages()
        with open(code_path, encoding="utf-8", errors="replace") as file:
            source = file.read()
        name = f"<run {self.runs}>"
        # the source, for tracebacks and inspect, as long as the kernel lives
        linecache.cache[name] = (len(source), None, source.splitlines(True), name)
        out = os.open(os.path.join(output, "stdout"), os.O_WRONLY | os.O_CREAT | os.O_TRUNC)
        err = os.open(os.path.join(output, "stderr"), os.O_WRONLY | os.O_CREAT | os.O_TRUNC)
        for stream in (sys.stdout, sys.stderr):
            try:
                stream.flush()
            except Exception:
                # closed by the code
                pass
        os.dup2(out, 1)
        os.dup2(err, 2)
        os.close(out)
        os.close(err)
        # streams of their own each run: an earlier run may have closed or replaced them
        sys.stdout = open(1, "w", encoding="utf-8", errors="backslashreplace", closefd=False)
        sys.stderr = open(2, "w", encoding="utf-8", errors="backslashreplace", closefd=False)
        sys.stdout.reconfigure(line_buffering=True)
        sys.stderr.reconfigure(line_buffering=True)
        exit_code = 0
        try:
            exit_code = self.execute(source, name)
        finally:
            figures = self.save_figures()
            for stream in (sys.stdout, sys.stderr):
                try:
                    stream.flush()
                except Exception:
                    pass
            null = os.open(os.devnull, os.O_WRONLY)
            os.dup2(null, 1)
            os.dup2(null, 2)
            os.close(null)
        return {"exit": exit_code, "figures": figures}

    def execute(self, source, name):
        sys.argv = [""]
        try:
            tree = ast.parse(source, name)
            last = None
            if tree.body and isinstance(tree.body[-1], ast.Expr) and not silenced(source, tree):
                last = ast.Expression(tree.body.pop().value)
            body = compile(tree, name, "exec")
            value = compile(last, name, "eval") if last else None
            self.running = True
            try:
                exec(body, self.globals)
                if value is not None:
                    shown = eval(value, self.globals)
                    if shown is not None:
                        print(cut(repr(shown)))
            finally:
                self.running = False
            return 0
        except SystemExit as exit:
            if exit.code is None or isinstance(exit.code, int):
                return exit.code or 0
            print(exit.code, file=sys.stderr)
            return 1
        except BaseException:
            self.running = False
            # the traceback from the run's own code on, without the kernel's frames (where it
            # interrupted the code); a syntax error has none
            report = traceback.TracebackException(*sys.exc_info())
            frames = list(report.stack)
            while frames and not frames[0].filename.startswith("<run "):
                frames.pop(0)
            report.stack = traceback.StackSummary.from_list(
                [frame for frame in frames if frame.filename != __file__]
            )
            text = "".join(report.format())
            try:
                print(text, end="", file=sys.stderr, flush=True)
            except Exception:
                # the code broke sys.stderr: to the file, as it is
                os.write(2, text.encode("utf-8", "backslashreplace"))
            return 1

    def save_figures(self):
        """Saves the Matplotlib figures the run left open, which it didn't save itself, to
        /work/out, and closes them all. Answers their names."""
        pyplot = sys.modules.get("matplotlib.pyplot")
        if pyplot is None:
            return []
        names = []
        # interrupted at the time limit as the rest of the run is
        self.running = True
        try:
            for number in pyplot.get_fignums():
                figure = pyplot.figure(number)
                if id(figure) in self.saved:
                    continue
                while True:
                    self.figures += 1
                    name = f"figure-{self.figures}.png"
                    if not os.path.exists(os.path.join(OUT, name)):
                        break
                figure.savefig(os.path.join(OUT, name), dpi=150)
                names.append(name)
        except KeyboardInterrupt:
            print("Stopped saving the figures left open: the time limit.", file=sys.stderr)
        except Exception:
            traceback.print_exc()
        finally:
            self.running = False
        try:
            pyplot.close("all")
        except Exception:
            pass
        self.saved.clear()
        return names

    def serve(self):
        os.makedirs(STATE, exist_ok=True)
        signal.signal(signal.SIGINT, self.interrupt)
        # what a run prints is in its files even if the kernel is killed
        sys.stdout.reconfigure(line_buffering=True)
        warnings.filterwarnings("ignore", message=".*non-interactive, and thus cannot be shown")
        sys.meta_path.insert(0, MarkSaved(self.saved))
        listener = unix_socket(socket.socket.bind)
        listener.listen(1)
        listener.settimeout(5)
        with open(PID + ".new", "w") as file:
            file.write(str(os.getpid()))
        os.replace(PID + ".new", PID)
        # listening: the client that started it may go on
        told = os.environ.pop("NEKTAR_KERNEL_READY", None)
        if told:
            os.close(int(told))
        # the code's __main__ from now on; this script's module stays with the kernel
        self.kernel_module = sys.modules["__main__"]
        sys.modules["__main__"] = self.main
        while True:
            try:
                try:
                    connection, _ = listener.accept()
                except TimeoutError:
                    # its folder gone: the tests' stand-in for a container, which ends
                    if not os.path.isdir(STATE):
                        return
                    continue
                connection.settimeout(None)
                with connection:
                    request = b""
                    while not request.endswith(b"\n"):
                        chunk = connection.recv(65536)
                        if not chunk:
                            break
                        request += chunk
                    if not request.endswith(b"\n"):
                        continue
                    asked = json.loads(request)
                    answer = self.run(asked["code"], asked["output"])
                    connection.sendall(json.dumps(answer).encode() + b"\n")
            except KeyboardInterrupt:
                # a time limit reached as the run ended: nothing to stop
                continue
            except Exception:
                # a request it couldn't read, or a client gone: the next one
                continue


def silenced(source, tree):
    """Whether the last expression's line ends with `;`, which a notebook takes for "don't show
    the value"."""
    last = tree.body[-1]
    lines = source.splitlines()
    if last.end_lineno is None or last.end_lineno > len(lines):
        return False
    # the offset counts the line's bytes in UTF-8, not its characters
    line = lines[last.end_lineno - 1].encode("utf-8")
    rest = line[last.end_col_offset :].decode("utf-8", "replace")
    return rest.split("#", 1)[0].strip().startswith(";")


def cut(text):
    if len(text) <= MOST_VALUE:
        return text
    return f"{text[:MOST_VALUE]}\n[cut: {len(text) - MOST_VALUE} more characters]"


class MarkSaved(importlib.abc.MetaPathFinder):
    """Marks each Matplotlib figure the code saves itself, once matplotlib.figure is imported, so
    the kernel doesn't save it again."""

    def __init__(self, saved):
        self.saved = saved

    def find_spec(self, name, path, target=None):
        if name != "matplotlib.figure":
            return None
        sys.meta_path.remove(self)
        try:
            spec = importlib.util.find_spec(name)
        finally:
            sys.meta_path.insert(0, self)
        if spec is None or spec.loader is None:
            return spec
        loader, saved = spec.loader, self.saved

        class Marking(importlib.abc.Loader):
            def create_module(self, spec):
                return loader.create_module(spec)

            def exec_module(self, module):
                loader.exec_module(module)
                savefig = module.Figure.savefig

                def marked(figure, *args, **kwargs):
                    saved.add(id(figure))
                    return savefig(figure, *args, **kwargs)

                module.Figure.savefig = marked

        spec.loader = Marking()
        return spec


if __name__ == "__main__":
    if sys.argv[1:2] == ["serve"]:
        if sys.path and sys.path[0] != "":
            sys.path.insert(0, "")
        Kernel().serve()
    elif sys.argv[1:2] == ["run"] and len(sys.argv) == 6:
        client(sys.argv[2], sys.argv[3], sys.argv[4], float(sys.argv[5]))
    else:
        print("nektar-kernel.py serve | run CODE OUTPUT STATE SECONDS", file=sys.stderr)
        sys.exit(2)
