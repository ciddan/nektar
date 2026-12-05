"""What nektar knows about FastFlowLM (`flm serve`), so the page can talk to it as it is.

FLM 1.0.14 speaks the OpenAI API but has no /health or /profile, lists every catalog model
whether it is installed or not, and names a few request fields differently from the page.
This module closes those gaps for server.py:

  health()        /health: reachability is checked by the caller; here the context size, a
                  one-request scheduler, the machine's RAM and the flm process's RSS and CPU
  turns()         /profile: one record per chat turn, from FLM's usage chunk and our own clock
  filter_models() /v1/models: only installed models (choosing another makes FLM download it,
                  possibly 20 GB), with input_modalities where the page looks for it
  translate()     /v1/chat/completions: enable_thinking -> think, max_completion_tokens ->
                  max_tokens, the page's engine-only fields dropped, usage always requested
  UsageSniffer    finds the usage object in a streamed (SSE) or plain JSON reply

Standard library only. Based on flm_colibri_shim.py."""
import json, os, threading, time

BUILTIN_MODEL_LIST = "/opt/fastflowlm/share/flm/model_list.json"
MAX_TURNS = 200
PAGE_ONLY_FIELDS = ("cache_slot", "context_compaction")   # colibri engine fields FLM does not know


def default_model_lists():
    """FLM's built-in catalog, then the user catalog flm-add writes (FLM reads it only when
    FLM_CONFIG_PATH names it); a later list overrides an earlier one, tag by tag"""
    out = [BUILTIN_MODEL_LIST]
    user = os.environ.get("FLM_CONFIG_PATH")
    if user and user not in out:
        out.append(user)
    return out


def default_models_dirs():
    """where FLM keeps model folders: $FLM_MODEL_PATH (with or without a models/ folder in it),
    else ~/.config/flm/models"""
    out = []
    env = os.environ.get("FLM_MODEL_PATH")
    if env:
        out += [env, os.path.join(env, "models")]
    out.append(os.path.join(os.path.expanduser("~"), ".config", "flm", "models"))
    return out


class Flm:
    def __init__(self, model_lists=None, models_dirs=None, ctx=0, all_models=False):
        self.model_lists = list(model_lists or default_model_lists())
        self.models_dirs = list(models_dirs or default_models_dirs())
        self.ctx = ctx
        self.all_models = all_models
        self.lock = threading.Lock()
        self.model = None          # the last model a chat asked for
        self.active = 0
        self.completed = self.failed = self.cancelled = 0
        self._turns = []
        self._cpu = None           # (monotonic time, flm's utime+stime ticks) at the last /health
        self._catalog = (None, {})

    # ------------------------------------------------------------------ catalog
    def catalog(self):
        """tag ("family:size") -> catalog entry, re-read when a list file changes"""
        key = []
        for path in self.model_lists:
            try:
                key.append((path, os.stat(path).st_mtime_ns))
            except OSError:
                key.append((path, None))
        key = tuple(key)
        with self.lock:
            if self._catalog[0] == key:
                return self._catalog[1]
        out = {}
        for path, mtime in key:
            if mtime is None:
                continue
            try:
                with open(path, encoding="utf-8") as f:
                    data = json.load(f)
            except (OSError, ValueError):
                continue
            models = data.get("models", data) if isinstance(data, dict) else {}
            for family, sizes in models.items():
                if isinstance(sizes, dict):
                    for size, entry in sizes.items():
                        if isinstance(entry, dict):
                            out["%s:%s" % (family, size)] = entry
        with self.lock:
            self._catalog = (key, out)
        return out

    def installed(self, entry):
        """a model is installed when its folder holds a config.json"""
        name = (entry or {}).get("name")
        if not name or os.sep in name or name in (".", ".."):
            return False
        return any(os.path.isfile(os.path.join(d, name, "config.json")) for d in self.models_dirs)

    def filter_models(self, data):
        """FLM's /v1/models reply, narrowed to installed models and with input_modalities lifted
        from architecture to the top level, where the page reads it"""
        if not isinstance(data, dict) or not isinstance(data.get("data"), list):
            return data
        cat = self.catalog()
        keep = []
        for m in data["data"]:
            if not isinstance(m, dict):
                continue
            if not self.all_models and not self.installed(cat.get(m.get("id"))):
                continue
            mods = (m.get("architecture") or {}).get("input_modalities")
            if mods and "input_modalities" not in m:
                m = dict(m, input_modalities=mods)
            keep.append(m)
        return dict(data, data=keep)

    # ------------------------------------------------------------------ requests
    @staticmethod
    def translate(req):
        """the page's chat request, in the names FLM reads"""
        req = dict(req)
        if "enable_thinking" in req:
            req["think"] = bool(req.pop("enable_thinking"))
        if "max_completion_tokens" in req:
            n = req.pop("max_completion_tokens")
            req.setdefault("max_tokens", n)
        for k in PAGE_ONLY_FIELDS:
            req.pop(k, None)
        if req.get("stream"):
            opts = req.get("stream_options")
            req["stream_options"] = dict(opts if isinstance(opts, dict) else {}, include_usage=True)
        return req

    def begin(self, req):
        with self.lock:
            self.model = req.get("model") or self.model
            self.active += 1

    def end(self, outcome, usage, wall_s, model=None):
        """outcome: "completed", "failed" or "cancelled"; usage: FLM's usage object or None"""
        with self.lock:
            self.active -= 1
            setattr(self, outcome, getattr(self, outcome) + 1)
            if usage:
                self._turns.append(turn_record(usage, wall_s, model))
                del self._turns[:-MAX_TURNS]

    def turns(self):
        with self.lock:
            return list(self._turns)

    # ------------------------------------------------------------------ /health
    def health(self):
        entry = self.catalog().get(self.model or "", {})
        ctx = self.ctx or entry.get("default_context_length") or 32768
        with self.lock:
            sched = {"active": self.active, "queued": 0, "capacity": 1, "max_queue": 0,
                     "completed": self.completed, "failed": self.failed, "cancelled": self.cancelled}
        h = {"status": "ok", "arch": "FastFlowLM", "model": self.model, "context_tokens": ctx,
             "kv_slots": 1, "context_compaction": False, "scheduler": sched}
        mem = meminfo()
        if mem:
            rss, cpu = self._flm_usage()
            h["system"] = {"ram_total_gb": mem[0], "ram_avail_gb": mem[1], "engine_rss_gb": rss,
                           "cores": os.cpu_count()}
            if cpu is not None:
                h["system"]["engine_cpu_pct"] = cpu
        return h

    def _flm_usage(self):
        """(RSS in GB, CPU % summed over cores since the last call) of the flm processes. Work
        on the NPU does not show as CPU."""
        rss, ticks = 0, 0
        for pid in flm_pids():
            try:
                with open("/proc/%d/status" % pid) as f:
                    for line in f:
                        if line.startswith("VmRSS:"):
                            rss += int(line.split()[1]) * 1024
                with open("/proc/%d/stat" % pid) as f:
                    fields = f.read().rsplit(")", 1)[1].split()
                ticks += int(fields[11]) + int(fields[12])      # utime + stime
            except (OSError, IndexError, ValueError):
                pass
        now = time.monotonic()
        with self.lock:
            prev, self._cpu = self._cpu, (now, ticks)
        cpu = None
        if prev and now > prev[0] and ticks >= prev[1]:
            cpu = 100.0 * (ticks - prev[1]) / os.sysconf("SC_CLK_TCK") / (now - prev[0])
        return rss / 1e9, cpu


def turn_record(u, wall_s, model=None):
    """one /profile turn from FLM's usage object (its durations are in seconds)"""
    def num(k):
        try:
            return float(u.get(k) or 0)
        except (TypeError, ValueError):
            return 0.0
    out = int(num("completion_tokens"))
    rec = {
        "at": time.time(), "model": model,
        "prompt_tokens": int(num("prompt_tokens")), "completion_tokens": out, "wall_s": wall_s,
        "load_s": num("load_duration"), "prefill_s": num("prefill_duration_ttft"),
        "decode_s": num("decoding_duration"),
        "prefill_tps": num("prefill_speed_tps"), "decode_tps": num("decoding_speed_tps"),
        "cached_tokens": int((u.get("prompt_tokens_details") or {}).get("cached_tokens") or 0)
        if isinstance(u.get("prompt_tokens_details"), dict) else 0,
        "prefix_cache": u.get("flm_prefix_cache") if isinstance(u.get("flm_prefix_cache"), dict) else None,
        # The fields colibri's page reads, so the old page still draws while it is replaced:
        # FLM decodes one token per step and reports no per-phase engine times.
        "forwards": out, "expert_wait_s": 0.0, "expert_matmul_s": 0.0, "attention_s": 0.0,
        "lm_head_s": 0.0, "expert_disk_s": 0.0,
    }
    return rec


class UsageSniffer:
    """fed the reply's bytes as they pass; .usage is the last usage object seen, from an SSE
    stream (`data: {...}` events) or, for a reply that is not a stream, its whole JSON body"""
    MAX_PLAIN = 4 << 20

    def __init__(self):
        self.usage = None
        self._buf = b""
        self._plain = b""
        self._sse = False

    def feed(self, chunk):
        if len(self._plain) < self.MAX_PLAIN:
            self._plain += chunk
        self._buf += chunk.replace(b"\r\n", b"\n")
        *events, self._buf = self._buf.split(b"\n\n")
        for ev in events:
            self._event(ev)

    def _event(self, ev):
        for line in ev.split(b"\n"):
            if not line.startswith(b"data:"):
                continue
            self._sse = True
            if b'"usage"' not in line:
                continue
            try:
                u = json.loads(line[5:].strip()).get("usage")
            except (ValueError, AttributeError):
                continue
            if isinstance(u, dict) and u:
                self.usage = u

    def finish(self):
        if self._buf.strip():
            self._event(self._buf)
            self._buf = b""
        if not self._sse and self.usage is None and self._plain:
            try:
                u = json.loads(self._plain).get("usage")
                if isinstance(u, dict) and u:
                    self.usage = u
            except (ValueError, AttributeError):
                pass
        return self.usage


# ---------------------------------------------------------------------- the machine
def meminfo():
    """(total, available) RAM in GB, or None off Linux"""
    vals = {}
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                k, v = line.split(":", 1)
                vals[k] = int(v.split()[0]) * 1024
    except (OSError, ValueError):
        return None
    return vals.get("MemTotal", 0) / 1e9, vals.get("MemAvailable", 0) / 1e9


def flm_pids():
    pids = []
    try:
        names = os.listdir("/proc")
    except OSError:
        return pids
    for p in names:
        if p.isdigit():
            try:
                with open("/proc/%s/comm" % p) as f:
                    if f.read().strip() == "flm":
                        pids.append(int(p))
            except OSError:
                pass
    return pids
