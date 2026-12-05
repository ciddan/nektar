#!/usr/bin/env python3
"""A stand-in for FastFlowLM's `flm serve`, for tests and for working on the UI without an NPU.

It answers the routes nektar uses with FLM 1.0.14's shapes:

  GET  /v1/version, /api/ps
  GET  /v1/models              every model in MODELS, installed or not, the way FLM lists them
  POST /v1/chat/completions    streamed: reasoning_content, content, a finish chunk, a usage chunk
                               (with FLM's timing fields) and [DONE]; or one JSON reply when
                               "stream" is false. It records each request body.

  python3 tests/fake_flm.py [--port 52625] [--delay 0.05]

A message whose text contains "slow" streams 200 content chunks DELAY seconds apart, so a test
can stop it midway; `disconnects` counts streams whose client went away.
"""
import argparse, json, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODELS = [
    {"id": "qwen3.6-hauhau:35b-a3b", "object": "model", "owned_by": "flm",
     "capabilities": ["completion", "vision", "tools"], "context_length": 32768,
     "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
     "backend": "npu", "device": "npu"},
    {"id": "qwen3:0.6b", "object": "model", "owned_by": "flm", "capabilities": ["completion"],
     "context_length": 32768,
     "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
     "backend": "npu", "device": "npu"},
    {"id": "qwen3.6-oga-hipep:27b", "object": "model", "owned_by": "flm",
     "capabilities": ["completion", "vision"], "context_length": 32768,
     "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
     "backend": "oga", "device": "gpu"},
]

# a catalog in model_list.json's shape for the models above (folder names for "installed")
CATALOG = {"model_path": "models", "models": {
    "qwen3.6-hauhau": {"35b-a3b": {"name": "Qwen3.6-35B-A3B-Hauhau-NPU2", "default_context_length": 32768}},
    "qwen3": {"0.6b": {"name": "Qwen3-0.6B-NPU2", "default_context_length": 8192}},
    "qwen3.6-oga-hipep": {"27b": {"name": "Qwen3.6-27B_gpuep", "default_context_length": 32768,
                                 "files": ["config.json", "weights.bin", "vision.bin"], "vlm": True, "size": 120000}},
}}

# the shape real flm serve 1.0.14 sends (seen with qwen3.6-hauhau:35b-a3b), other numbers
USAGE = {"prompt_tokens": 42, "prompt_tokens_details": {"cached_tokens": 30},
         "completion_tokens": 3, "total_tokens": 45,
         "load_duration": 0.5, "prefill_duration_ttft": 0.25, "decoding_duration": 0.2,
         "prefill_speed_tps": 168.0, "decoding_speed_tps": 15.0,
         "flm_prefix_cache": {"lookup": "hit", "prompt_tokens": 42, "saved": [
             {"slot": 1, "slot_type": "end", "tokens": 42, "kv_from": 30, "bytes": 1048576}],
             "dropped": 0, "slots_used": 1, "slots_max": 8, "bytes_used": 1048576,
             "bytes_budget": 4294967296}}


class State:
    def __init__(self, delay=0.05):
        self.delay = delay
        self.requests = []          # chat request bodies, in order
        self.disconnects = 0
        self.loaded = None
        self.npu_active = 0
        self.lock = threading.Lock()
        self.stream_ended = threading.Event()

    @property
    def last(self):
        with self.lock:
            return self.requests[-1] if self.requests else None


def make_handler(state):
    class H(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *a):
            pass

        def _json(self, obj, status=200):
            b = json.dumps(obj).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(b)))
            self.end_headers()
            self.wfile.write(b)

        def do_GET(self):
            if self.path == "/v1/version":
                return self._json({"version": "v1.0.14"})
            if self.path == "/v1/models":
                return self._json({"object": "list", "data": MODELS})
            if self.path == "/api/ps":
                models = [{"name": state.loaded, "model": state.loaded}] if state.loaded else []
                return self._json({"models": models})
            if self.path == "/api/npu/status":
                return self._json({"active_requests": state.npu_active})
            self._json({"error": "not found"}, 404)

        def do_POST(self):
            n = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(n) if n else b""
            if self.path != "/v1/chat/completions":
                return self._json({"error": "not found"}, 404)
            try:
                req = json.loads(raw)
            except ValueError:
                return self._json({"error": {"message": "bad json"}}, 400)
            with state.lock:
                state.requests.append(req)
            state.loaded = req.get("model")
            text = json.dumps(req.get("messages", []))
            slow = "slow" in text
            if not req.get("stream"):
                return self._json({"id": "c1", "object": "chat.completion", "model": req.get("model"),
                                   "choices": [{"index": 0, "finish_reason": "stop",
                                                "message": {"role": "assistant", "content": "Hello there",
                                                            "reasoning_content": "thinking"}}],
                                   "usage": USAGE})
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()

            def chunk(d):
                body = b"data: " + (d if isinstance(d, bytes) else json.dumps(d).encode()) + b"\n\n"
                self.wfile.write(b"%x\r\n%s\r\n" % (len(body), body))
                self.wfile.flush()

            def delta(**kw):
                return {"id": "c1", "object": "chat.completion.chunk", "model": req.get("model"),
                        "choices": [{"index": 0, "delta": kw, "finish_reason": None}]}
            try:
                if req.get("think", True):
                    chunk(delta(role="assistant", reasoning_content="Let me think."))
                for i, word in enumerate(["Hello", " there", "!"] if not slow else ["x"] * 200):
                    chunk(delta(content=word))
                    if slow:
                        time.sleep(state.delay)
                chunk({"id": "c1", "object": "chat.completion.chunk", "model": req.get("model"),
                       "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
                if (req.get("stream_options") or {}).get("include_usage"):
                    chunk({"id": "c1", "object": "chat.completion.chunk", "choices": [], "usage": USAGE})
                chunk(b"[DONE]")
                self.wfile.write(b"0\r\n\r\n")
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                with state.lock:
                    state.disconnects += 1
                self.close_connection = True
            finally:
                state.stream_ended.set()

    return H


def serve(port=0, delay=0.05):
    """start in a thread; returns (server, state)"""
    state = State(delay)
    srv = ThreadingHTTPServer(("127.0.0.1", port), make_handler(state))
    srv.daemon_threads = True
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    return srv, state


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--port", type=int, default=52625)
    ap.add_argument("--delay", type=float, default=0.05)
    a = ap.parse_args()
    srv, _ = serve(a.port, a.delay)
    print("fake flm serve on http://127.0.0.1:%d" % srv.server_address[1], flush=True)
    try:
        threading.Event().wait()
    except KeyboardInterrupt:
        pass
