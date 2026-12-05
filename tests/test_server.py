"""nektar's server in front of a stand-in flm serve (tests/fake_flm.py)."""
import http.client, json, socket, struct, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Event

import pytest

from helpers import start_nektar
from nektar import flm, server


def call(srv, method, path, body=None, headers=None):
    host, port = srv.server_address[:2]
    c = http.client.HTTPConnection(host, port, timeout=10)
    h = {"Host": "127.0.0.1:%d" % port}
    if body is not None:
        body = json.dumps(body).encode() if not isinstance(body, bytes) else body
        h["Content-Type"] = "application/json"
    h.update(headers or {})
    c.request(method, path, body=body, headers=h)
    r = c.getresponse()
    data = r.read()
    c.close()
    return r.status, data


def jcall(*a, **kw):
    status, data = call(*a, **kw)
    return status, json.loads(data)


def chat_body(text="hi", **kw):
    return dict({"model": "qwen3:0.6b", "messages": [{"role": "user", "content": text}],
                 "temperature": 0.7, "stream": True}, **kw)


def sse_events(data):
    return [json.loads(line[6:]) for line in data.decode().split("\n")
            if line.startswith("data: ") and line != "data: [DONE]"]


def recorded_turns(srv):
    # The client can finish reading the reply before the server publishes its profile.
    deadline = time.monotonic() + 1
    while True:
        turns = jcall(srv, "GET", "/profile")[1]["turns"]
        if turns or time.monotonic() >= deadline:
            return turns
        time.sleep(0.01)


# ---------------------------------------------------------------- /health
def test_health_answers_when_flm_does(nektar):
    status, h = jcall(nektar, "GET", "/health")
    assert status == 200
    assert h["arch"] == "FastFlowLM"
    assert h["kv_slots"] == 1 and h["context_compaction"] is False
    assert h["scheduler"]["capacity"] == 1
    assert h["system"]["ram_total_gb"] > 0


def test_health_is_502_when_flm_is_down(catalog):
    with socket.socket() as s:            # a port nothing listens on
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    srv = start_nektar("http://127.0.0.1:%d" % port, catalog)
    try:
        status, h = jcall(srv, "GET", "/health")
        assert status == 502
        assert "not reachable" in h["error"]["message"]
    finally:
        srv.shutdown()
        srv.server_close()


def test_health_context_follows_the_chosen_model(nektar):
    call(nektar, "POST", "/v1/chat/completions", chat_body(model="qwen3:0.6b"))
    assert jcall(nektar, "GET", "/health")[1]["context_tokens"] == 8192


def test_ctx_option_overrides_the_catalog(flm_fake, catalog):
    srv = start_nektar("http://127.0.0.1:%d" % flm_fake.port, catalog, ctx=65536)
    try:
        assert jcall(srv, "GET", "/health")[1]["context_tokens"] == 65536
    finally:
        srv.shutdown()
        srv.server_close()


# ---------------------------------------------------------------- /v1/models
def test_models_lists_only_installed_ones(nektar):
    status, data = jcall(nektar, "GET", "/v1/models")
    assert status == 200
    assert [m["id"] for m in data["data"]] == ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]


def test_models_lift_input_modalities(nektar):
    data = jcall(nektar, "GET", "/v1/models")[1]["data"]
    assert data[0]["input_modalities"] == ["text", "image"]
    assert data[1]["input_modalities"] == ["text"]


def test_all_models_option_lists_everything(flm_fake, catalog):
    srv = start_nektar("http://127.0.0.1:%d" % flm_fake.port, catalog, all_models=True)
    try:
        assert len(jcall(srv, "GET", "/v1/models")[1]["data"]) == 3
    finally:
        srv.shutdown()
        srv.server_close()


def test_model_library_joins_ready_on_disk_and_loaded_states(nektar):
    call(nektar, "POST", "/v1/chat/completions", chat_body(stream=False))
    status, data = jcall(nektar, "GET", "/flm/models")
    assert status == 200 and data["cli_error"] is None and data["loaded_known"]
    models = {model["tag"]: model for model in data["models"]}
    qwen = models["qwen3:0.6b"]
    partial = models["qwen3.6-oga-hipep:27b"]
    assert qwen["installed"] and qwen["loaded"] and qwen["on_disk"]
    assert partial["vision"] and partial["on_disk"] and not partial["installed"]
    assert partial["disk_bytes"] == len(b"{}partial")
    assert data["disk_bytes"] == len(b"{}{}{}partial")
    assert data["free_bytes"] > 0


def test_chat_picker_uses_the_cli_readiness(nektar, monkeypatch):
    library = nektar.RequestHandlerClass.model_library
    run = library._run

    def report_unready(*args):
        if args == ("version",):
            return run(*args)
        data = json.loads(run(*args))
        next(m for m in data["models"] if m["model"] == "qwen3:0.6b")["installed"] = False
        return json.dumps(data)

    monkeypatch.setattr(library, "_run", report_unready)
    _, models = jcall(nektar, "GET", "/v1/models")
    assert [m["id"] for m in models["data"]] == ["qwen3.6-hauhau:35b-a3b"]
    _, library_data = jcall(nektar, "GET", "/flm/models")
    assert next(m for m in library_data["models"] if m["tag"] == "qwen3:0.6b")["installed"] is False


def test_model_library_shows_the_catalog_when_cli_is_missing(flm_fake, catalog, tmp_path):
    srv = start_nektar(f"http://127.0.0.1:{flm_fake.port}", catalog, flm_bin=str(tmp_path / "missing"))
    try:
        status, data = jcall(srv, "GET", "/flm/models")
        assert status == 200 and "missing" in data["cli_error"]
        assert all(m["installed"] is None for m in data["models"])
        _, models = jcall(srv, "GET", "/v1/models")
        assert [m["id"] for m in models["data"]] == ["qwen3.6-hauhau:35b-a3b", "qwen3:0.6b"]
    finally:
        srv.shutdown()
        srv.server_close()


def test_model_library_is_local(nektar):
    for headers in ({"Host": "example.com"}, {"Origin": "https://example.com"}):
        assert jcall(nektar, "GET", "/flm/models", headers=headers)[0] == 403


PULL_MODEL = {"model": "qwen3.6-oga-hipep:27b"}
PULL_HEADERS = {"X-Nektar-UI": "1"}


def test_model_pull_reports_progress_and_updates_picker(nektar):
    status, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    assert status == 202 and job["phase"] == "downloading"
    _, catalog = jcall(nektar, "GET", "/flm/models")
    assert catalog["pull"]["id"] == job["id"]
    assert catalog["pull_error"] is None
    assert jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)[0] == 409
    status, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    assert status == 200
    events = sse_events(body)
    assert any(job["bytes_done"] < event["bytes_done"] < event["bytes_total"]
               for event in events if event["bytes_total"] is not None)
    assert events[-1]["phase"] == "done"
    assert events[-1]["bytes_done"] == events[-1]["bytes_total"] == 147456
    assert all(event["bytes_done"] <= event["bytes_total"]
               for event in events if event["bytes_total"] is not None)
    _, models = jcall(nektar, "GET", "/v1/models")
    assert PULL_MODEL["model"] in {m["id"] for m in models["data"]}


def test_model_pull_stop_retains_partial_files_and_stale_stop_is_rejected(nektar, catalog):
    _, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    path = f"/flm/pull?id={job['id']}"
    assert jcall(nektar, "DELETE", path, headers=PULL_HEADERS)[0] == 202
    _, body = call(nektar, "GET", path)
    assert sse_events(body)[-1]["phase"] == "cancelled"
    part = Path(catalog[1]) / "Qwen3.6-27B_gpuep" / "weights.bin.part"
    assert part.is_file()
    _, models = jcall(nektar, "GET", "/v1/models")
    assert PULL_MODEL["model"] not in {m["id"] for m in models["data"]}

    _, retry = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    assert retry["id"] != job["id"] and retry["bytes_done"] >= job["bytes_done"]
    assert jcall(nektar, "DELETE", path, headers=PULL_HEADERS)[0] == 404
    _, body = call(nektar, "GET", f"/flm/pull?id={retry['id']}")
    assert sse_events(body)[-1]["phase"] == "done"


def test_model_pull_counts_the_missing_base(nektar, catalog):
    path = Path(catalog[0])
    data = json.loads(path.read_text())
    target = data["models"]["qwen3.6-oga-hipep"]["27b"]
    data["models"]["qwen-base"] = {"27b": {**target, "name": "Qwen-Base"}}
    target["base_model"] = "qwen-base:27b"
    path.write_text(json.dumps(data))

    status, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    assert status == 202
    _, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    events = sse_events(body)
    assert any(event["bytes_done"] > 0 and event["bytes_total"] is None for event in events)
    result = events[-1]
    assert result["phase"] == "done"
    assert result["bytes_done"] == result["bytes_total"] == 294914


def test_model_pull_reports_incompatibility_when_flm_rejects_the_new_config(nektar, catalog):
    path = Path(catalog[0])
    data = json.loads(path.read_text())
    target = data["models"]["qwen3.6-oga-hipep"]["27b"]
    target["files"] = ["config.json"]
    target["fake_config_version"] = "1.0.15"
    path.write_text(json.dumps(data))
    (Path(catalog[1]) / target["name"] / "config.json").unlink()

    status, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    assert status == 202
    _, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    result = sse_events(body)[-1]
    assert result["phase"] == "incompatible"
    assert "downloaded config targets FastFlowLM 1.0.15" in result["message"]
    _, data = jcall(nektar, "GET", "/flm/models")
    model = next(m for m in data["models"] if m["tag"] == PULL_MODEL["model"])
    assert not model["installed"] and model["availability_error"] == result["message"]
    assert jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)[0] == 409
    _, picker = jcall(nektar, "GET", "/v1/models")
    assert PULL_MODEL["model"] not in [item["id"] for item in picker["data"]]


def test_model_pull_requires_an_inventory_refresh_when_flm_list_fails(nektar, catalog):
    path = Path(catalog[0])
    data = json.loads(path.read_text())
    target = data["models"]["qwen3.6-oga-hipep"]["27b"]
    target["files"] = ["config.json"]
    target["fake_inventory_unavailable"] = True
    path.write_text(json.dumps(data))
    (Path(catalog[1]) / target["name"] / "config.json").unlink()
    _, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    _, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    assert sse_events(body)[-1]["phase"] == "unconfirmed"
    _, picker = jcall(nektar, "GET", "/v1/models")
    assert PULL_MODEL["model"] not in {m["id"] for m in picker["data"]}
    (Path(catalog[1]) / ".inventory-unavailable").unlink()
    _, refreshed = jcall(nektar, "GET", "/flm/models?refresh=1")
    assert next(m for m in refreshed["models"] if m["tag"] == PULL_MODEL["model"])["installed"]
    _, picker = jcall(nektar, "GET", "/v1/models")
    assert PULL_MODEL["model"] in {m["id"] for m in picker["data"]}


def test_model_pull_requires_readiness_after_zero_exit(nektar, monkeypatch):
    monkeypatch.setenv("FAKE_FLM_PULL", "unready")
    _, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    _, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    result = sse_events(body)[-1]
    assert result["phase"] == "failed"
    assert "did not report this model as ready" in result["message"]
    assert "the file was left incomplete" in result["message"]


def test_model_pull_keeps_integrity_error_in_the_failure_summary(nektar, monkeypatch, catalog):
    monkeypatch.setenv("FAKE_FLM_PULL", "integrity")
    (Path(catalog[1]) / "Qwen3.6-27B_gpuep" / "config.json").unlink()
    (Path(catalog[1]) / "Qwen3.6-27B_gpuep" / "weights.bin.part").unlink()
    _, job = jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)
    _, body = call(nektar, "GET", f"/flm/pull?id={job['id']}")
    result = sse_events(body)[-1]
    assert result["phase"] == "failed"
    assert "expected size or hash" in result["message"].splitlines()[0]
    assert "[FLM]  Downloaded file size or hash did not match." in result["message"]
    _, data = jcall(nektar, "GET", "/flm/models")
    model = next(m for m in data["models"] if m["tag"] == PULL_MODEL["model"])
    assert not model["on_disk"]


def test_pull_mutations_require_the_local_page_header(nektar):
    assert jcall(nektar, "POST", "/flm/pull", PULL_MODEL)[0] == 403
    assert jcall(nektar, "DELETE", "/flm/pull?id=missing")[0] == 403
    assert jcall(nektar, "POST", "/flm/pull", {"model": "--help"}, PULL_HEADERS)[0] == 404
    assert jcall(nektar, "GET", "/flm/pull")[1] is None


REMOVE_MODEL = {"model": "qwen3:0.6b"}


def test_model_removal_names_shared_and_dependent_models_and_preserves_dependants(nektar, catalog, flm_fake):
    path = Path(catalog[0])
    data = json.loads(path.read_text())
    base = data["models"]["qwen3"]["0.6b"]
    data["models"]["qwen-shared"] = {"0.6b": base}
    data["models"]["qwen-draft"] = {"0.6b": {**base, "name": "Qwen-Draft", "base_model": "qwen3:0.6b"}}
    path.write_text(json.dumps(data))
    models = Path(catalog[1])
    draft = models / "Qwen-Draft"
    draft.mkdir()
    (draft / "config.json").write_text("{}")
    flm_fake.loaded = "qwen-shared:0.6b"

    status, preview = jcall(nektar, "GET", "/flm/remove?model=qwen3%3A0.6b")
    assert status == 200 and preview == {
        "disk_bytes": 2, "shared": ["qwen-shared:0.6b"],
        "dependants": ["qwen-draft:0.6b"], "loaded": ["qwen-shared:0.6b"],
    }
    assert jcall(nektar, "POST", "/flm/remove", REMOVE_MODEL, PULL_HEADERS)[0] == 409
    body = {**REMOVE_MODEL, "affected_models": preview["shared"] + preview["dependants"]}
    assert jcall(nektar, "POST", "/flm/remove", body, PULL_HEADERS)[0] == 409
    status, result = jcall(nektar, "POST", "/flm/remove", {**body, "loaded": True}, PULL_HEADERS)
    assert status == 200 and set(result["affected"]) == {"qwen3:0.6b", "qwen-shared:0.6b", "qwen-draft:0.6b"}
    assert not (models / base["name"]).exists()
    assert (draft / "config.json").read_text() == "{}"
    _, picker = jcall(nektar, "GET", "/v1/models")
    assert REMOVE_MODEL["model"] not in {m["id"] for m in picker["data"]}


@pytest.mark.parametrize(("path", "body"), [
    ("/v1/chat/completions", chat_body("slow reply")),
    ("/v1/responses", {"model": "qwen3:0.6b", "input": "slow reply", "stream": True}),
])
def test_model_removal_refuses_active_chat_and_responses(nektar, catalog, path, body):
    client = http.client.HTTPConnection(*nektar.server_address, timeout=5)
    client.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
    reply = client.getresponse()
    try:
        assert reply.status == 200
        assert jcall(nektar, "POST", "/flm/remove", {**REMOVE_MODEL, "loaded": True}, PULL_HEADERS)[0] == 409
        assert (Path(catalog[1]) / "Qwen3-0.6B-NPU2" / "config.json").is_file()
    finally:
        client.sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        reply.close()
        client.close()


def test_model_removal_blocks_new_conflicts_during_the_command(nektar, monkeypatch):
    removal = nektar.RequestHandlerClass.model_removal
    started, release = Event(), Event()
    remove_files = removal._remove_files

    def wait_then_remove(tag, folder):
        started.set()
        assert release.wait(5)
        remove_files(tag, folder)

    monkeypatch.setattr(removal, "_remove_files", wait_then_remove)
    with ThreadPoolExecutor() as executor:
        deleting = executor.submit(jcall, nektar, "POST", "/flm/remove", REMOVE_MODEL, PULL_HEADERS)
        try:
            assert started.wait(5)
            assert jcall(nektar, "POST", "/flm/pull", PULL_MODEL, PULL_HEADERS)[0] == 409
            assert jcall(nektar, "POST", "/v1/chat/completions", chat_body(model="namespace/qwen3"))[0] == 409
            assert jcall(nektar, "POST", "/v1/responses", {"model": "qwen3:0.6b", "input": "hello"})[0] == 409
            assert jcall(nektar, "POST", "/v1/chat/completions",
                         chat_body(model="qwen3.6-hauhau:35b-a3b", stream=False))[0] == 200
        finally:
            release.set()
        assert deleting.result()[0] == 200


def test_model_removal_refuses_a_loaded_model_during_direct_flm_activity(nektar, flm_fake):
    flm_fake.loaded = REMOVE_MODEL["model"]
    flm_fake.npu_active = 1
    status, result = jcall(nektar, "POST", "/flm/remove", {**REMOVE_MODEL, "loaded": True}, PULL_HEADERS)
    assert status == 409 and "busy" in result["error"]


def test_model_removal_reports_a_folder_left_after_zero_exit(nektar, monkeypatch, catalog):
    monkeypatch.setenv("FAKE_FLM_REMOVE", "failure")
    status, result = jcall(nektar, "POST", "/flm/remove", REMOVE_MODEL, PULL_HEADERS)
    assert status == 502 and "Failed to remove model directory" in result["error"]
    assert (Path(catalog[1]) / "Qwen3-0.6B-NPU2" / "config.json").is_file()


def test_model_removal_checks_header_and_origin(nektar):
    assert jcall(nektar, "POST", "/flm/remove", REMOVE_MODEL)[0] == 403
    assert jcall(nektar, "POST", "/flm/remove", REMOVE_MODEL,
                 {**PULL_HEADERS, "Origin": "https://example.com"})[0] == 403


# ---------------------------------------------------------------- chat
def test_chat_request_is_translated(nektar, flm_fake):
    body = chat_body(enable_thinking=False, max_completion_tokens=256, cache_slot=2,
                     context_compaction="auto")
    status, _ = call(nektar, "POST", "/v1/chat/completions", body)
    assert status == 200
    sent = flm_fake.last
    assert sent["think"] is False and "enable_thinking" not in sent
    assert sent["max_tokens"] == 256 and "max_completion_tokens" not in sent
    assert "cache_slot" not in sent and "context_compaction" not in sent
    assert sent["stream_options"]["include_usage"] is True
    assert sent["messages"] == body["messages"] and sent["temperature"] == 0.7


def test_chat_streams_reasoning_content_and_usage(nektar):
    status, data = call(nektar, "POST", "/v1/chat/completions", chat_body(enable_thinking=True))
    assert status == 200
    events = sse_events(data)
    deltas = [e["choices"][0]["delta"] for e in events if e.get("choices")]
    assert deltas[0]["reasoning_content"] == "Let me think."
    assert "".join(d.get("content", "") for d in deltas) == "Hello there!"
    assert events[-1]["usage"]["decoding_speed_tps"] == 15.0
    assert data.decode().rstrip().endswith("data: [DONE]")


def test_chat_turn_is_recorded_for_profile(nektar):
    call(nektar, "POST", "/v1/chat/completions", chat_body())
    turns = recorded_turns(nektar)
    assert len(turns) == 1
    t = turns[0]
    assert t["model"] == "qwen3:0.6b"
    assert (t["prompt_tokens"], t["completion_tokens"]) == (42, 3)
    assert (t["load_s"], t["prefill_s"], t["decode_s"]) == (0.5, 0.25, 0.2)
    assert (t["prefill_tps"], t["decode_tps"]) == (168.0, 15.0)
    assert t["prefix_cache"]["lookup"] == "hit" and t["cached_tokens"] == 30
    assert t["wall_s"] > 0
    assert jcall(nektar, "GET", "/health")[1]["scheduler"]["completed"] == 1


def test_non_streaming_chat_is_recorded_too(nektar):
    status, reply = jcall(nektar, "POST", "/v1/chat/completions", chat_body(stream=False))
    assert status == 200 and reply["choices"][0]["message"]["content"] == "Hello there"
    assert recorded_turns(nektar)[0]["prompt_tokens"] == 42


def test_bad_chat_body_is_400(nektar):
    status, _ = call(nektar, "POST", "/v1/chat/completions", b"[1, 2]")
    assert status == 400


def test_stopping_a_reply_closes_the_upstream_connection(nektar, flm_fake):
    host, port = nektar.server_address[:2]
    body = json.dumps(chat_body("please be slow")).encode()
    s = socket.create_connection((host, port))
    s.sendall(b"POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:%d\r\n"
              b"Content-Type: application/json\r\nContent-Length: %d\r\n\r\n%s" % (port, len(body), body))
    got = b""
    while got.count(b'"content"') < 3:      # a few tokens in
        got += s.recv(65536)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, b"\x01\x00\x00\x00\x00\x00\x00\x00")
    s.close()                                 # a reset, as a browser's abort sends
    assert flm_fake.stream_ended.wait(5), "flm kept streaming after the page went away"
    assert flm_fake.disconnects == 1
    for _ in range(50):
        if jcall(nektar, "GET", "/health")[1]["scheduler"]["cancelled"] == 1:
            break
        time.sleep(0.05)
    sched = jcall(nektar, "GET", "/health")[1]["scheduler"]
    assert sched["cancelled"] == 1 and sched["active"] == 0


# ---------------------------------------------------------------- other routes and guards
def test_api_ps_is_passed_through(nektar):
    call(nektar, "POST", "/v1/chat/completions", chat_body())
    status, data = jcall(nektar, "GET", "/api/ps")
    assert status == 200 and data["models"][0]["name"] == "qwen3:0.6b"


def test_other_flm_api_routes_are_not_reachable(nektar):
    status, _ = call(nektar, "POST", "/api/pull", {"model": "qwen3:8b"})
    assert status == 405


def test_foreign_origin_is_refused(nektar, flm_fake):
    status, _ = call(nektar, "POST", "/v1/chat/completions", chat_body(),
                     headers={"Origin": "http://evil.example"})
    assert status == 403 and flm_fake.last is None


def test_rebound_host_name_is_refused(nektar):
    status, _ = call(nektar, "GET", "/health", headers={"Host": "evil.example:80"})
    assert status == 403


def test_page_is_served(nektar, built_page):
    status, data = call(nektar, "GET", "/")
    assert status == 200 and data == built_page["index.html"]


def test_built_assets_are_kept_and_the_page_is_not(nektar, built_page):
    host, port = nektar.server_address[:2]
    for path, caching in (("/", "no-store"), ("/assets/app-1a2b.js", "immutable")):
        c = http.client.HTTPConnection(host, port, timeout=10)
        c.request("GET", path, headers={"Host": "127.0.0.1:%d" % port})
        r = c.getresponse()
        r.read()
        c.close()
        assert r.status == 200 and caching in r.getheader("Cache-Control"), path


def test_an_unbuilt_page_says_how_to_build_it(nektar, tmp_path, monkeypatch):
    monkeypatch.setattr(server, "STATIC", str(tmp_path / "missing"))
    status, data = call(nektar, "GET", "/")
    assert status == 503 and b"pnpm --dir web build" in data
    status, _ = jcall(nektar, "GET", "/health")   # the API still answers
    assert status == 200


# ---------------------------------------------------------------- units
def test_usage_sniffer_handles_split_chunks_and_crlf():
    s = flm.UsageSniffer()
    stream = (b'data: {"choices":[{"delta":{"content":"a"}}]}\r\n\r\n'
              b'data: {"choices":[],"usage":{"prompt_tokens":5}}\r\n\r\ndata: [DONE]\r\n\r\n')
    for i in range(0, len(stream), 7):
        s.feed(stream[i:i + 7])
    assert s.finish() == {"prompt_tokens": 5}


def test_usage_sniffer_reads_a_plain_json_reply():
    s = flm.UsageSniffer()
    s.feed(b'{"choices":[],"usage":')
    s.feed(b'{"completion_tokens":2}}')
    assert s.finish() == {"completion_tokens": 2}


def test_translate_keeps_an_explicit_max_tokens():
    out = flm.Flm.translate({"max_tokens": 10, "max_completion_tokens": 99})
    assert out["max_tokens"] == 10 and "max_completion_tokens" not in out


def test_installed_refuses_path_tricks(tmp_path):
    (tmp_path / "m").mkdir()
    (tmp_path / "m" / "config.json").write_text("{}")
    f = flm.Flm([], [str(tmp_path)])
    assert f.installed({"name": "m"})
    assert not f.installed({"name": "../" + tmp_path.name + "/m"})
    assert not f.installed({"name": ".."})


def test_installed_fallback_requires_the_base_and_all_final_files(tmp_path):
    models = {
        "base:1": {"name": "base", "files": ["config.json", "weights.bin"]},
        "draft:1": {"name": "draft", "files": ["config.json"], "base_model": "base:1"},
    }
    for folder in ("base", "draft"):
        (tmp_path / folder).mkdir()
        (tmp_path / folder / "config.json").write_text("{}")
    (tmp_path / "base" / "weights.bin.part").write_bytes(b"unfinished")
    f = flm.Flm([], [str(tmp_path)])
    draft = models["draft:1"]
    assert not f.installed(draft, models)
    (tmp_path / "base" / "weights.bin").write_bytes(b"finished")
    assert f.installed(draft, models)


def test_static_files_cannot_escape_their_folder(nektar, built_page):
    for path in ("/../server.py", "/assets/../../server.py", "/%2e%2e/server.py"):
        status, _ = call(nektar, "GET", path)
        assert status == 404, path


# ---------------------------------------------------------------- /doc/extract
PAGE = {"X-Nektar-UI": "1", "Content-Type": "application/octet-stream"}


def test_doc_extract_reads_a_text_file(nektar):
    status, d = jcall(nektar, "POST", "/doc/extract", b"# Notes\n\nNPU first.\n",
                      headers=dict(PAGE, **{"X-File-Name": "notes%20v2.md"}))
    assert status == 200
    assert (d["name"], d["kind"], d["text"]) == ("notes v2.md", "text", "# Notes\n\nNPU first.")


def test_doc_extract_reads_html_as_text(nektar):
    status, d = jcall(nektar, "POST", "/doc/extract", b"<html><body><h1>Hi</h1><script>x()</script><p>there</p></body></html>",
                      headers=dict(PAGE, **{"X-File-Name": "page.html"}))
    assert status == 200
    assert "Hi" in d["text"] and "there" in d["text"] and "x()" not in d["text"]


def test_doc_extract_is_only_for_the_page(nektar):
    status, _ = jcall(nektar, "POST", "/doc/extract", b"text",
                      headers={"Content-Type": "application/octet-stream", "X-File-Name": "a.txt"})
    assert status == 403


def test_doc_extract_says_why_it_cannot_read_a_file(nektar):
    status, d = jcall(nektar, "POST", "/doc/extract", b"\xd0\xcf\x11\xe0", headers=dict(PAGE, **{"X-File-Name": "old.doc"}))
    assert status == 400
    assert "save it as .docx" in d["error"]
