"""What the tests share besides fixtures: nektar started in a thread, in front of a given FLM."""
import os, sys, threading, urllib.parse
from http.server import ThreadingHTTPServer

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

from nektar import flm, model_library, model_pulls, model_removal, server  # noqa: E402


def start_nektar(backend, catalog, all_models=False, ctx=0, flm_bin=None):
    model_list, models_dir = catalog

    class H(server.Handler):
        pass
    H.backend = urllib.parse.urlparse(backend)
    H.flm_state = flm.Flm([model_list], [models_dir], ctx, all_models)
    H.model_library = model_library.ModelLibrary(H.flm_state, flm_bin or os.path.join(ROOT, "tests", "fake_flm_cli.py"))
    H.model_pulls = model_pulls.ModelPulls(H.model_library)
    H.model_removal = model_removal.ModelRemoval(H.model_library, H.model_pulls)
    H.bind_host = "127.0.0.1"
    H.allowed_hosts = ()
    H.api_key = ""
    H.log_message = lambda *a: None
    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    srv.daemon_threads = True
    H.port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    return srv
