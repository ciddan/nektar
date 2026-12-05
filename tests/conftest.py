import json, os, sys

import pytest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import fake_flm  # noqa: E402
from helpers import start_nektar  # noqa: E402
from nektar import server  # noqa: E402


@pytest.fixture
def flm_fake():
    srv, state = fake_flm.serve()
    state.port = srv.server_address[1]
    yield state
    srv.shutdown()
    srv.server_close()


@pytest.fixture
def catalog(tmp_path, monkeypatch):
    """a model_list.json and a models folder where hauhau and qwen3:0.6b are installed"""
    path = tmp_path / "model_list.json"
    path.write_text(json.dumps(fake_flm.CATALOG))
    models = tmp_path / "models"
    for name in ("Qwen3.6-35B-A3B-Hauhau-NPU2", "Qwen3-0.6B-NPU2"):
        (models / name).mkdir(parents=True)
        (models / name / "config.json").write_text("{}")
    (models / "Qwen3.6-27B_gpuep").mkdir()
    (models / "Qwen3.6-27B_gpuep" / "config.json").write_text("{}")
    (models / "Qwen3.6-27B_gpuep" / "weights.bin.part").write_bytes(b"partial")
    monkeypatch.setenv("FLM_CONFIG_PATH", str(path))
    monkeypatch.setenv("FLM_MODEL_PATH", str(tmp_path))
    return str(path), str(models)


@pytest.fixture
def nektar(flm_fake, catalog):
    srv = start_nektar("http://127.0.0.1:%d" % flm_fake.port, catalog)
    srv.base = "http://127.0.0.1:%d" % srv.server_address[1]
    srv.state = srv.RequestHandlerClass.flm_state
    yield srv
    srv.RequestHandlerClass.model_pulls.close()
    srv.shutdown()
    srv.server_close()


@pytest.fixture
def built_page(tmp_path, monkeypatch):
    """a stand-in for the built web app (static/), so tests don't depend on `pnpm build`;
    returns its files' bytes by path"""
    files = {"index.html": b"<!DOCTYPE html><html><body>nektar</body></html>",
             "assets/app-1a2b.js": b"console.log(1)"}
    root = tmp_path / "static"
    for rel, data in files.items():
        (root / rel).parent.mkdir(parents=True, exist_ok=True)
        (root / rel).write_bytes(data)
    monkeypatch.setattr(server, "STATIC", str(root))
    return files
