//! What is reachable, by whom and under which name: other sites, other machines, the routes only
//! the page has, and the page's own files.

use super::*;

/// A stand-in for the built page, so the tests don't depend on `pnpm build`.
fn build_page(dir: &Path) -> Vec<(&'static str, &'static [u8])> {
    let files: Vec<(&str, &[u8])> = vec![
        (
            "index.html",
            b"<!DOCTYPE html><html><body>nektar</body></html>",
        ),
        ("assets/app-1a2b.js", b"console.log(1)"),
    ];
    for (path, bytes) in &files {
        let file = dir.join("static").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    files
}

#[tokio::test]
async fn api_ps_is_passed_through() {
    let nektar = nektar().await;
    call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &[],
    )
    .await;
    let reply = call(&nektar, "GET", "/api/ps", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["models"][0]["name"], "qwen3:0.6b");
}

#[tokio::test]
async fn other_flm_api_routes_are_not_reachable() {
    let nektar = nektar().await;
    let reply = call(
        &nektar,
        "POST",
        "/api/pull",
        Some(json!({"model": "qwen3:8b"})),
        &[],
    )
    .await;
    assert_eq!(reply.status, 405);
}

#[tokio::test]
async fn foreign_origin_is_refused() {
    let nektar = nektar().await;
    let headers = [("Origin", "http://evil.example")];
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &headers,
    )
    .await;
    assert_eq!(reply.status, 403);
    assert!(nektar.flm.last().is_none());
}

#[tokio::test]
async fn the_page_own_origin_is_accepted() {
    let nektar = nektar().await;
    let origin = format!("http://localhost:{}", nektar.port());
    let headers = [("Origin", origin.as_str())];
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(chat_body("hi")),
        &headers,
    )
    .await;
    assert_eq!(reply.status, 200);
}

#[tokio::test]
async fn rebound_host_name_is_refused() {
    let nektar = nektar().await;
    let reply = call(
        &nektar,
        "GET",
        "/health",
        None,
        &[("Host", "evil.example:80")],
    )
    .await;
    assert_eq!(reply.status, 403);
}

#[tokio::test]
async fn page_is_served() {
    let nektar = nektar().await;
    let files = build_page(nektar.dir.path());
    let reply = call(&nektar, "GET", "/", None, &[]).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, files[0].1);
}

#[tokio::test]
async fn built_assets_are_kept_and_the_page_is_not() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    for (path, caching) in [("/", "no-store"), ("/assets/app-1a2b.js", "immutable")] {
        let reply = call(&nektar, "GET", path, None, &[]).await;
        assert_eq!(reply.status, 200, "{path}");
        assert!(
            reply.header("cache-control").unwrap().contains(caching),
            "{path}"
        );
    }
}

#[tokio::test]
async fn the_page_cant_be_framed_and_its_files_arent_guessed_at() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    let page = call(&nektar, "GET", "/", None, &[]).await;
    let policy = page.header("content-security-policy").unwrap();
    for rule in [
        "frame-ancestors 'none'",
        "object-src 'none'",
        "base-uri 'none'",
    ] {
        assert!(policy.contains(rule), "{rule} in {policy}");
    }
    assert_eq!(page.header("referrer-policy").unwrap(), "no-referrer");
    for path in ["/", "/assets/app-1a2b.js"] {
        let reply = call(&nektar, "GET", path, None, &[]).await;
        assert_eq!(
            reply.header("x-content-type-options").unwrap(),
            "nosniff",
            "{path}"
        );
    }
}

/// The routes behind `require_page` take what the page sends, and nothing less: every request
/// needs the page's address and its header, a read too, and a change a JSON body as well,
/// whichever route it is. Another site's `<img src>` can't read the answer, but without the
/// header a read would still make the server act: search the web, look up Hugging Face, or
/// fetch FLM's catalog again.
#[tokio::test]
async fn every_page_only_route_is_closed_to_others() {
    let nektar = nektar().await;
    let rebound = [("Host", "evil.example"), ("X-Nektar-UI", "1")];
    let reads = [
        "/web/providers",
        "/web/status",
        "/web/search?q=nektar",
        "/web/page?url=http://127.0.0.1:9/",
        "/sandbox",
        "/flm/models",
        "/flm/models?refresh=1",
        "/flm/pull",
        "/flm/pull?id=x",
        "/flm/remove?model=qwen3:0.6b",
        "/flm/serve",
        "/models/sampling",
        "/remote",
        "/runpod",
        "/runpod/account",
        "/runpod/pods",
        "/trainings",
        "/llama/serve",
        "/llama/models",
        "/llama/files",
        "/llama/hf?repo=a/b",
        "/llama/pull",
        "/llama/pull?id=x",
    ];
    for path in reads {
        let reply = call(&nektar, "GET", path, None, &rebound).await;
        assert_eq!(reply.status, 403, "GET {path} under another name");
        for method in ["GET", "HEAD"] {
            let reply = call(&nektar, method, path, None, &[]).await;
            assert_eq!(
                reply.status, 403,
                "{method} {path} without the page's header"
            );
        }
    }
    let changes = [
        "/web/providers",
        "/sandbox/build",
        "/flm/pull",
        "/flm/remove",
        "/flm/serve/settings",
        "/flm/serve/restart",
        "/remote/settings",
        "/runpod/settings",
        "/runpod/pods",
        "/runpod/pods/x/end",
        "/trainings",
        "/trainings/x/stop",
        "/llama/serve/settings",
        "/llama/serve/restart",
        "/llama/models/add",
        "/llama/models/remove",
        "/llama/models/options",
        "/llama/pull",
    ];
    for path in changes {
        // a JSON body, as `call` sends it, but not the page's header
        let reply = call(&nektar, "POST", path, Some(json!({})), &[]).await;
        assert_eq!(reply.status, 403, "POST {path} without the page's header");
        // the header, but a form's body, which another site can send without asking
        let form = [("X-Nektar-UI", "1"), ("Content-Type", "text/plain")];
        let reply = call_raw(&nektar, "POST", path, Some(b"{}"), &form).await;
        assert_eq!(reply.status, 403, "POST {path} without a JSON body");
    }
    for path in ["/flm/pull?id=x", "/llama/pull?id=x"] {
        let reply = call(&nektar, "DELETE", path, None, &[]).await;
        assert_eq!(reply.status, 403, "DELETE {path} without the page's header");
    }
    // and the page itself is let in: refused, if at all, for what it asked
    let reply = call(&nektar, "GET", "/sandbox", None, &PAGE).await;
    assert_eq!(reply.status, 200);
    let reply = call(&nektar, "POST", "/flm/pull", Some(json!({})), &PAGE).await;
    assert_eq!(reply.status, 400, "{}", reply.text());
}

#[tokio::test]
async fn an_unbuilt_page_says_how_to_build_it() {
    let nektar = nektar().await;
    let reply = call(&nektar, "GET", "/", None, &[]).await;
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("pnpm --dir web build"));
    // the API still answers
    assert_eq!(call(&nektar, "GET", "/health", None, &[]).await.status, 200);
}

#[tokio::test]
async fn static_files_cannot_escape_their_folder() {
    let nektar = nektar().await;
    build_page(nektar.dir.path());
    fs::write(nektar.dir.path().join("secret.txt"), "secret").unwrap();
    for path in [
        "/../secret.txt",
        "/assets/../../secret.txt",
        "/%2e%2e/secret.txt",
    ] {
        assert_eq!(
            call(&nektar, "GET", path, None, &[]).await.status,
            404,
            "{path}"
        );
    }
}

/// An address of this machine's other than loopback, which a test can call it at as another
/// machine would; none where there's no route out. Nothing is sent: a UDP socket only picks the
/// address it would send from.
fn own_address() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[tokio::test]
async fn served_on_every_interface_other_machines_reach_the_api_but_not_the_page_s_routes() {
    let own = own_address();
    let nektar = nektar_with(Options {
        listen: Some(Ipv4Addr::UNSPECIFIED.into()),
        allowed_hosts: own.iter().map(ToString::to_string).collect(),
        ..Options::default()
    })
    .await;
    // this machine still has all of it, on loopback, where the server says it is
    let url = nektar.server.url();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let reply = call(
        &nektar,
        "GET",
        "/store/settings",
        None,
        &[("X-Nektar-UI", "1")],
    )
    .await;
    assert_eq!(reply.status, 200);

    let Some(ip) = own else {
        eprintln!("no address but loopback: another machine's calls aren't tried");
        return;
    };
    let at = SocketAddr::new(ip, nektar.port());
    let host = at.to_string();
    // from another machine, with an app's key only
    let reply = call_at(at, "GET", "/v1/models", None, &[("Host", &host)]).await;
    assert_eq!(reply.status, 401, "{}", reply.text());
    let reply = call_at(at, "GET", "/health", None, &[("Host", &host)]).await;
    assert_eq!(reply.status, 401);
    let auth = bearer(&nektar, "Phone", &[]).await;
    let keyed = [("Host", host.as_str()), ("Authorization", auth.as_str())];
    let reply = call_at(at, "GET", "/v1/models", None, &keyed).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let reply = call_at(at, "GET", "/health", None, &keyed).await;
    assert_ne!(reply.status, 401);
    // the page's routes, under the allowed name and with the page's header: still not
    for path in ["/store/settings", "/web/status"] {
        let reply = call_at(
            at,
            "GET",
            path,
            None,
            &[("Host", &host), ("X-Nektar-UI", "1")],
        )
        .await;
        assert_eq!(reply.status, 403, "{path}");
    }
    // a name the config doesn't allow, as on loopback
    let reply = call_at(at, "GET", "/v1/models", None, &[("Host", "evil.example")]).await;
    assert_eq!(reply.status, 403);

    // by default nothing answers there
    let plain = nektar_with(Options::default()).await;
    assert!(TcpStream::connect((ip, plain.port())).await.is_err());
}

#[tokio::test]
async fn the_page_is_remote_under_a_name_the_config_allows_and_local_under_this_machine_s_own() {
    let nektar = nektar_with(Options {
        allowed_hosts: vec!["nektar.example.dev".to_owned()],
        ..Options::default()
    })
    .await;
    build_page(nektar.dir.path());
    let proxied = [("Host", "nektar.example.dev")];
    let own_name = format!("localhost:{}", nektar.port());
    let own = [("Host", own_name.as_str())];

    // what the desktop app asks before it opens a window on a server elsewhere, as the page
    let as_page = [("Host", "nektar.example.dev"), ("X-Nektar-UI", "1")];
    let reply = call(&nektar, "GET", "/server", None, &as_page).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    // through the proxy, anything else needs an app's key
    assert_eq!(
        call(&nektar, "GET", "/server", None, &proxied).await.status,
        401
    );
    assert_eq!(reply.json()["place"], "remote");
    assert!(reply.json()["hostname"].is_string());
    for headers in [&own[..], &[]] {
        let reply = call(&nektar, "GET", "/server", None, headers).await;
        assert_eq!(reply.json()["place"], "local", "{headers:?}");
    }
    let reply = call(&nektar, "GET", "/server", None, &[("Host", "evil.example")]).await;
    assert_eq!(reply.status, 403);

    // the page says so itself, before any script runs, so the bird is blue from the start
    let page = call(&nektar, "GET", "/", None, &proxied).await;
    assert!(
        page.text().contains("<html data-place=\"remote\""),
        "{}",
        page.text()
    );
    for headers in [&own[..], &[]] {
        let page = call(&nektar, "GET", "/", None, headers).await;
        assert!(!page.text().contains("data-place"), "{headers:?}");
    }
}
