#!/usr/bin/env python3
"""nektar's server: serves the chat page (index.html) and passes the API calls through
to FastFlowLM (`flm serve`), so the page and the API share one origin. Standard library only.

    python3 -m nektar [--port 8790] [--backend http://127.0.0.1:52625]

Besides the proxy it answers /v1/responses (responses_shim.py: the Responses API over the
chat API, for agents that speak only that), /web/ (web.py: the chat's web search, SearXNG
with --searx, else DuckDuckGo) and /doc/extract (docs.py: a document's text for the chat).

Streams (chat in SSE) are passed through chunk by chunk. A confirmed client reset
or failed response write closes upstream. A client that only closes its request
write side can still read its response.

Adapted from colibri's ui/server.py (https://github.com/JustVugg/colibri, Apache-2.0)."""
import argparse, hmac, ipaddress, json, os, secrets, sys, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

if __package__:
    from . import docs, responses_shim, web
else:   # run as a script: python3 nektar/server.py
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    import docs, responses_shim, web   # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
PROXIED = ("/v1/", "/health", "/profile", "/experts", "/power")
HOP = {"connection", "keep-alive", "transfer-encoding", "te", "trailer", "upgrade", "proxy-authorization", "proxy-authenticate", "host", "content-length"}
LOOPBACK = ("127.0.0.1", "localhost", "::1")
SESSION_COOKIE = "nektar_session"


def host_name(value):
    """the name in a Host header, lower case: `name`, `name:port`, `ipv4:port` or `[ipv6]:port`"""
    value = (value or "").strip().lower()
    if value.startswith("["):
        return value[1:].split("]", 1)[0]
    if value.count(":") == 1:
        return value.rsplit(":", 1)[0]
    return value


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    backend = None
    port = 8790
    bind_host = "127.0.0.1"  # what this server listens on (--host)
    allowed_hosts = ()       # more Host names the API paths accept (--allowed-host)
    allow_remote = False     # let a peer on another machine use the page-only routes (--allow-remote-ui)
    api_key = ""             # gateway API key (NEKTAR_API_KEY); never sent to the browser (#2063)
    session_token = secrets.token_urlsafe(32)   # per-process HttpOnly cookie token for local dashboard loads

    def _gateway_key(self):
        return self.api_key

    def _cookie_value(self, name):
        raw = self.headers.get("Cookie") or ""
        for part in raw.split(";"):
            k, sep, v = part.strip().partition("=")
            if sep and k.strip() == name:
                return v.strip()
        return ""

    def _session_auth_header(self):
        """Loopback-only session cookie -> gateway Bearer header (#2063). Keeps the real API
        key out of browser JS/storage while letting the bundled local dashboard talk to an
        API-key-protected gateway on this machine. Never overrides explicit credentials and
        never grants access to remote peers or cross-site origins."""
        if self.headers.get("Authorization") or self.headers.get("x-api-key"):
            return None
        if not self._peer_local():
            return None
        if host_name(self.headers.get("Host")) not in LOOPBACK:
            return None
        origin = self.headers.get("Origin")
        if origin is not None:
            try:
                o = urllib.parse.urlparse(origin)
            except ValueError:
                return None
            if (o.hostname or "").lower() not in LOOPBACK:
                return None
            if o.netloc.lower() != (self.headers.get("Host") or "").strip().lower():
                return None
        tok = self._cookie_value(SESSION_COOKIE)
        if not tok or not self.session_token or not hmac.compare_digest(tok, self.session_token):
            return None
        key = self._gateway_key()
        return ("Bearer " + key) if key else None

    def _json(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(b)

    def _peer_local(self):
        """the caller is on this machine: its address, which a client cannot choose, and not a header"""
        try:
            ip = ipaddress.ip_address(str(self.client_address[0]).split("%")[0])
            if ip.version == 6 and ip.ipv4_mapped:
                ip = ip.ipv4_mapped
            return ip.is_loopback
        except (ValueError, IndexError, TypeError):
            return False

    def _local_ok(self, post):
        """page-only routes (/web/, /doc/extract) only for this page: its own Host and Origin (no DNS rebinding, no other site),
        and on a POST a header of its own, which a page elsewhere cannot send without a CORS
        preflight this server never grants. The caller must also be on this machine: those
        headers are the caller's to write, so once the server listens beyond loopback a remote
        client sends them too (--allow-remote-ui lifts this, for a UI reached through Docker's
        port mapping or a reverse proxy, where the peer is not loopback)"""
        if not (self.allow_remote or self._peer_local()):
            self.log_error("page-only route refused for %s: this server answers only a caller on this machine "
                           "(--allow-remote-ui, or NEKTAR_ALLOW_REMOTE_UI=1, lifts it)", self.client_address[0])
            return False
        hosts = {"127.0.0.1:%d" % self.port, "localhost:%d" % self.port}
        if self.headers.get("Host") not in hosts:
            return False
        origin = self.headers.get("Origin")
        if origin is not None and origin not in {"http://" + h for h in hosts}:
            return False
        if post and (self.headers.get("X-Colibri-UI") != "1" or not (self.headers.get("Content-Type") or "").startswith("application/json")):
            return False
        return True

    def _api_host_ok(self):
        """DNS-rebinding guard for the paths this server passes on to the gateway. The gateway
        refuses a Host that is not loopback, but it sees only the Host this proxy writes (the
        client's is dropped, see HOP), so without this a page on another site that re-points its
        name at 127.0.0.1 reaches the gateway through the UI port. Applies only to a server bound
        to this machine: once it listens on 0.0.0.0 or a LAN address the exposure is already
        chosen, as in the gateway's own guard."""
        if (self.bind_host or "").strip("[]").lower() not in LOOPBACK:
            return True
        name = host_name(self.headers.get("Host"))
        return name in LOOPBACK or name in self.allowed_hosts or "*" in self.allowed_hosts

    def _origin_ok(self):
        """A page on another site can POST to the API paths without a preflight, and this proxy drops
        the Origin before the gateway could look at it. So a request that names an Origin runs only
        for this machine's names, this request's own Host or one added with --allowed-host."""
        origin = self.headers.get("Origin")
        if origin is None:
            return True
        try:
            name = (urllib.parse.urlparse(origin).hostname or "").lower()
        except ValueError:
            return False
        return bool(name) and (name == host_name(self.headers.get("Host")) or name in LOOPBACK
                               or name in self.allowed_hosts or "*" in self.allowed_hosts)

    def _origin_refused(self):
        origin = self.headers.get("Origin")
        self.close_connection = True   # a body may be unread
        self._json(403, {"error": "Origin %r not allowed. Add its host with --allowed-host (or NEKTAR_ALLOWED_HOSTS) "
                                  "if a page there should call this server." % origin})

    def _host_refused(self):
        name = host_name(self.headers.get("Host"))
        self.close_connection = True   # a body may be unread
        self._json(403, {"error": "Host header %r not allowed. Add it with --allowed-host %s (or NEKTAR_ALLOWED_HOSTS), "
                                  "or --allowed-host '*' to accept any host when the UI is reached by a name it "
                                  "cannot predict." % (name, name)})

    def log_message(self, fmt, *args):
        sys.stderr.write("[ui] %s - %s\n" % (self.address_string(), fmt % args))

    def _static(self):
        path = urllib.parse.urlparse(self.path).path
        name = "index.html" if path in ("/", "/index.html") else None
        if name is None:
            self.send_error(404)
            return
        with open(os.path.join(HERE, name), "rb") as f:
            body = f.read()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        if (self._peer_local() and host_name(self.headers.get("Host")) in LOOPBACK
                and self.session_token and self._gateway_key()):
            self.send_header("Set-Cookie",
                             "%s=%s; HttpOnly; SameSite=Strict; Path=/" % (SESSION_COOKIE, self.session_token))
        self.end_headers()
        self.wfile.write(body)

    def _proxy(self, u=None):
        is_gateway = u is None
        u = u or self.backend
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else None
        headers = {k: v for k, v in self.headers.items()
                   if k.lower() not in HOP and k.lower() not in ("origin", "cookie")}
        if is_gateway:
            auth = self._session_auth_header()
            if auth:
                headers["Authorization"] = auth
        conn = responses_shim.gateway_connection(u)

        def unavailable(error):
            msg = ('{"error":{"message":"flm serve not reachable on %s: %s"}}' % (u.netloc, error)).encode()
            self.send_response(502)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(msg)))
            self.end_headers()
            self.wfile.write(msg)

        try:
            conn.request(self.command, self.path, body=body, headers=headers)
        except OSError as error:
            conn.close()
            return unavailable(error)
        with responses_shim._cancel_on_disconnect(self, conn) as disconnected:
            try:
                resp = conn.getresponse()
            except OSError as error:
                if disconnected.is_set():
                    self.close_connection = True
                    return
                return unavailable(error)
            try:
                self.send_response(resp.status, resp.reason)
                for k, v in resp.getheaders():
                    if k.lower() not in HOP:
                        self.send_header(k, v)
                self.send_header("Transfer-Encoding", "chunked")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                while True:
                    chunk = resp.read1(65536)
                    if not chunk:
                        break
                    self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
                    self.wfile.flush()
                self.wfile.write(b"0\r\n\r\n")
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                self.close_connection = True
            finally:
                resp.close()
        if disconnected.is_set():
            self.close_connection = True

    def _web(self, path):
        """the chat's web search: /web/status, /web/search?q=&n=, /web/page?url=&max="""
        if not self._local_ok(False):
            return self._json(403, {"error": "only for the nektar page on this machine"})
        q = dict(urllib.parse.parse_qsl(urllib.parse.urlparse(self.path).query))
        try:
            if path == "/web/status":
                return self._json(200, web.status())
            if path == "/web/search":
                return self._json(200, web.search(q.get("q", ""), int(q.get("n", 6))))
            if path == "/web/page":
                return self._json(200, web.page(q.get("url", ""), int(q.get("max", 5000))))
        except ValueError as e:
            return self._json(400, {"error": str(e)})
        except Exception as e:   # noqa: BLE001 - the network's errors, said to the page
            return self._json(502, {"error": "%s: %s" % (type(e).__name__, e)})
        return self._json(404, {"error": "no such route"})

    def _doc(self):
        """a document's text for the chat (docs.py): only this page, which sends X-Colibri-UI (a
        page elsewhere cannot without a CORS preflight this server never grants)"""
        if not self._local_ok(False) or self.headers.get("X-Colibri-UI") != "1":
            return self._json(403, {"error": "only for the nektar page on this machine"})
        n = int(self.headers.get("Content-Length") or 0)
        if n <= 0:
            return self._json(400, {"error": "empty file"})
        if n > docs.MAX_BYTES:
            self.close_connection = True   # the body stays unread
            return self._json(413, {"error": "file too large (at most %d MB)" % (docs.MAX_BYTES >> 20)})
        data = self.rfile.read(n)
        name = urllib.parse.unquote(self.headers.get("X-File-Name") or "document")
        try:
            return self._json(200, docs.extract(name, data))
        except Exception as e:   # noqa: BLE001 - a file it cannot read, said to the page
            return self._json(400, {"error": str(e) or type(e).__name__})

    def _route(self):
        path = urllib.parse.urlparse(self.path).path
        if (path.startswith(PROXIED) or path == "/v1/responses") and not self._api_host_ok():
            return self._host_refused()
        if ((path.startswith(PROXIED) or path == "/v1/responses") and self.command not in ("GET", "HEAD")
                and not self._origin_ok()):
            return self._origin_refused()
        if path == "/doc/extract" and self.command == "POST":
            self._doc()
        elif path.startswith("/web/") and self.command == "GET":
            self._web(path)
        elif path == "/v1/responses" and self.command == "POST":
            responses_shim.serve(self, self.backend, auth=self._session_auth_header())   # Codex: the Responses API over the chat API
        elif path.startswith(PROXIED):
            self._proxy()
        elif self.command == "GET":
            self._static()
        else:
            self.send_error(405)

    do_GET = do_POST = do_DELETE = do_PUT = _route

    def do_OPTIONS(self):
        self.send_response(204)
        self.send_header("Content-Length", "0")
        self.end_headers()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=8790)
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--backend", default=os.environ.get("NEKTAR_BACKEND", "http://127.0.0.1:52625"),
                    help="FastFlowLM's server (flm serve)")
    ap.add_argument("--searx", default=os.environ.get("NEKTAR_SEARX", ""),
                    help="a SearXNG instance for web search (default: DuckDuckGo's HTML results)")
    ap.add_argument("--allowed-host", action="append",
                    default=[h.strip() for h in os.environ.get("NEKTAR_ALLOWED_HOSTS", "").split(",") if h.strip()],
                    help="a Host name the gateway's API paths accept besides loopback, for a UI reached through a "
                         "reverse proxy or a tunnel name (repeatable; or NEKTAR_ALLOWED_HOSTS; '*' accepts any)")
    ap.add_argument("--allow-remote-ui", action="store_true",
                    default=os.environ.get("NEKTAR_ALLOW_REMOTE_UI") == "1",
                    help="let a caller on another machine use the page-only routes (/web/, /doc/extract): "
                         "they fetch web pages and read files, and are answered only to this machine unless "
                         "this is set (or NEKTAR_ALLOW_REMOTE_UI=1)")
    a = ap.parse_args()
    web.SEARX = a.searx
    Handler.backend = urllib.parse.urlparse(a.backend)
    Handler.port = a.port
    Handler.bind_host = a.host
    Handler.allowed_hosts = tuple(h.strip().lower() for h in a.allowed_host if h and h.strip())
    if "*" in Handler.allowed_hosts:
        print("WARNING: --allowed-host '*' accepts ANY Host header (DNS-rebinding guard disabled)", file=sys.stderr)
    Handler.allow_remote = a.allow_remote_ui
    Handler.api_key = os.environ.get("NEKTAR_API_KEY") or ""
    Handler.session_token = secrets.token_urlsafe(32)
    if a.allow_remote_ui and a.host.strip("[]").lower() not in LOOPBACK:
        print("WARNING: --allow-remote-ui: any machine that can reach %s:%d can use the web search "
              "and document reader here, with no key" % (a.host, a.port), file=sys.stderr)
    srv = ThreadingHTTPServer((a.host, a.port), Handler)
    srv.daemon_threads = True
    print("nektar: http://%s:%d  (flm serve: %s)" % (a.host, a.port, a.backend), flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
