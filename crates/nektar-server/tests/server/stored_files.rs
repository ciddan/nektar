//! The files kept with the chats: listed, measured, served, and shown to a model.

use super::*;

#[tokio::test]
async fn the_files_page_reads_the_files_a_page_at_a_time() {
    let nektar = nektar().await;
    // two chats, Garden and Heron, with a document in each of their questions, a minute apart
    let mut hashes = Vec::new();
    for (chat, title) in [("garden", "Garden"), ("heron", "Heron")] {
        let path = format!("/store/conversations/{chat}");
        let meta = json!({"title": title, "created": 1, "updated": 1});
        assert_eq!(
            call(&nektar, "PUT", &path, Some(meta), &PAGE).await.status,
            204
        );
        for n in 0..4 {
            let name = format!("{chat}-{n}.txt");
            let headers = [PAGE[0], ("Content-Type", "text/plain")];
            let stored = call_raw(
                &nektar,
                "POST",
                "/store/files",
                Some(name.as_bytes()),
                &headers,
            )
            .await;
            let hash = stored.json()["hash"].as_str().unwrap().to_owned();
            let created = if chat == "garden" {
                n * 2 + 1
            } else {
                n * 2 + 2
            } * 60_000;
            let parent = (n > 0).then(|| format!("q{}", n - 1));
            let question = json!({"id": format!("q{n}"), "parent": parent, "created": created,
                                  "role": "user", "content": "notes",
                                  "files": [{"name": name, "mime": "text/plain", "size": 11, "hash": hash}]});
            let at = format!("{path}/messages/q{n}");
            assert_eq!(
                call(&nektar, "PUT", &at, Some(question), &PAGE)
                    .await
                    .status,
                204
            );
            hashes.push((created, hash));
        }
    }
    hashes.sort_by(|a, b| b.cmp(a));
    let newest_first: Vec<String> = hashes.into_iter().map(|(_, hash)| hash).collect();
    let names = |page: &Value| -> Vec<String> {
        page["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["hash"].as_str().unwrap().to_owned())
            .collect()
    };

    // only the page reads them
    let first = "/store/files?limit=3";
    assert_eq!(call(&nektar, "GET", first, None, &[]).await.status, 403);
    let page = call(&nektar, "GET", first, None, &PAGE).await;
    assert_eq!(page.status, 200, "{}", page.text());
    let page = page.json();
    assert_eq!(names(&page), newest_first[..3]);
    assert_eq!(
        page["counts"],
        json!({"all": 8, "uploaded": 8, "generated": 0, "downloaded": 0})
    );
    assert_eq!(
        page["size"],
        json!(4 * "garden-0.txt".len() + 4 * "heron-0.txt".len())
    );

    // the next page's first file goes, between the pages: the rest come, each once
    let gone = json!({"hashes": [newest_first[3]]});
    let deleted = call(&nektar, "POST", "/store/files/delete", Some(gone), &PAGE).await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    let mut seen = names(&page);
    let mut next = page["next"].as_str().map(str::to_owned);
    while let Some(after) = next {
        let path = format!("/store/files?limit=3&after={after}");
        let page = call(&nektar, "GET", &path, None, &PAGE).await.json();
        assert_eq!(page["counts"]["all"], 7);
        seen.extend(names(&page));
        next = page["next"].as_str().map(str::to_owned);
    }
    let left: Vec<String> = newest_first
        .iter()
        .filter(|hash| **hash != newest_first[3])
        .cloned()
        .collect();
    assert_eq!(seen, left);

    // searched and filtered on the server, whatever the page
    let herons = call(&nektar, "GET", "/store/files?q=HERON&limit=2", None, &PAGE)
        .await
        .json();
    assert_eq!(herons["counts"]["all"], 4);
    assert_eq!(herons["files"].as_array().unwrap().len(), 2);
    assert!(herons["next"].is_string());
    let named = call(&nektar, "GET", "/store/files?q=garden-1", None, &PAGE)
        .await
        .json();
    assert_eq!(named["files"][0]["name"], "garden-1.txt");
    let generated = call(&nektar, "GET", "/store/files?filter=generated", None, &PAGE)
        .await
        .json();
    assert_eq!(generated["files"], json!([]));
    assert_eq!(generated["counts"]["uploaded"], 7);

    // a cursor that names no file's place, or a filter there isn't, is refused
    for path in [
        "/store/files?after=yesterday",
        "/store/files?filter=everything",
    ] {
        assert_eq!(
            call(&nektar, "GET", path, None, &PAGE).await.status,
            400,
            "{path}"
        );
    }
}

#[tokio::test]
async fn disk_use_shows_each_chat_and_each_kind_and_measures_the_folders_again_when_asked() {
    let nektar = nektar().await;
    let data = nektar.dir.path().join("data");
    let blob = vec![9u8; 40_000];
    let hash = upload_file(&nektar, "application/octet-stream", &blob).await;
    for (chat, title) in [("big", "Big"), ("small", "Small")] {
        let path = format!("/store/conversations/{chat}");
        let meta = json!({"title": title, "created": 1, "updated": 1});
        let saved = call(&nektar, "PUT", &path, Some(meta), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
        let mut question = json!({"id": "q1", "parent": null, "created": 1, "role": "user",
                                  "content": "Hello there"});
        if chat == "big" {
            question["files"] = json!([{"name": "blob.bin", "mime": "application/octet-stream",
                        "size": blob.len(), "hash": hash}]);
        }
        let at = format!("{path}/messages/q1");
        let saved = call(&nektar, "PUT", &at, Some(question), &PAGE).await;
        assert_eq!(saved.status, 204, "{}", saved.text());
    }
    // the big chat's cloned repository
    fs::create_dir_all(data.join("repos/big/tools")).unwrap();
    fs::write(data.join("repos/big/tools/README.md"), vec![1u8; 100_000]).unwrap();
    // llama.cpp's models
    fs::create_dir_all(nektar.dir.path().join("llama-store")).unwrap();
    fs::write(
        nektar.dir.path().join("llama-store/tiny.gguf"),
        vec![2u8; 8000],
    )
    .unwrap();

    // only the page reads it
    assert_eq!(
        call(&nektar, "GET", "/store/disk-use", None, &[])
            .await
            .status,
        403
    );
    let shown = call(&nektar, "GET", "/store/disk-use", None, &PAGE).await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    let shown = shown.json();
    assert_eq!(shown["folder"], data.display().to_string());
    let parts = &shown["parts"];
    let part = |name: &str| parts[name].as_u64().unwrap();
    assert!(part("files") >= 40_000, "{parts}");
    assert!(part("repos") >= 100_000, "{parts}");
    assert!(part("models") >= 8000, "{parts}");
    assert!(part("database") > 0, "{parts}");
    let sum: u64 = ["models", "files", "repos", "code", "database", "other"]
        .iter()
        .map(|name| part(name))
        .sum();
    assert_eq!(shown["total"].as_u64().unwrap(), sum);
    let chats = shown["chats"].as_array().unwrap();
    let ids: Vec<&str> = chats.iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["big", "small"]);
    let big = &chats[0];
    assert_eq!(big["title"], "Big");
    assert_eq!(big["binned"], false);
    assert_eq!(big["files"], 40_000);
    assert!(big["repos"].as_u64().unwrap() >= 100_000, "{big}");
    assert!(big["messages"].as_u64().unwrap() >= "Hello there".len() as u64);
    assert_eq!(chats[1]["files"], 0);
    assert_eq!(chats[1]["repos"], 0);
    let measured = shown["measured"].as_i64().unwrap();

    // scratch files written since: not seen until measured again
    fs::create_dir_all(data.join("scratch/small")).unwrap();
    fs::write(data.join("scratch/small/crop.png"), vec![3u8; 50_000]).unwrap();
    let kept = call(&nektar, "GET", "/store/disk-use", None, &PAGE)
        .await
        .json();
    assert_eq!(kept["measured"].as_i64().unwrap(), measured);
    let small = |shown: &Value| {
        shown["chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "small")
            .unwrap()["code"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(small(&kept), 0);
    let again = call(&nektar, "GET", "/store/disk-use?again=true", None, &PAGE)
        .await
        .json();
    assert!(small(&again) >= 50_000, "{again}");
    assert!(again["parts"]["code"].as_u64().unwrap() >= 50_000);

    // a chat in the bin is still listed, marked as binned
    let binned = call(
        &nektar,
        "POST",
        "/store/conversations/small/bin",
        None,
        &PAGE,
    )
    .await;
    assert!(binned.status < 300, "{}", binned.text());
    let shown = call(&nektar, "GET", "/store/disk-use", None, &PAGE)
        .await
        .json();
    let small_chat = shown["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "small")
        .cloned()
        .unwrap();
    assert_eq!(small_chat["binned"], true);
}

#[tokio::test]
async fn an_original_of_any_type_is_kept_and_served_only_for_saving() {
    let nektar = nektar().await;
    let upload = |bytes: &'static [u8], mime: &'static str| {
        let nektar = &nektar;
        async move {
            let headers = [PAGE[0], ("Content-Type", mime)];
            call_raw(nektar, "POST", "/store/files", Some(bytes), &headers).await
        }
    };
    let html = b"<script>alert(1)</script>";
    let refused = call_raw(
        &nektar,
        "POST",
        "/store/files",
        Some(html),
        &[("Content-Type", "text/html")],
    )
    .await;
    assert_eq!(refused.status, 403, "only the page keeps files");
    assert_eq!(upload(b"", "text/plain").await.status, 400);

    let stored = upload(html, "text/html").await;
    assert_eq!(stored.status, 200);
    let path = format!(
        "/store/attachments/{}",
        stored.json()["hash"].as_str().unwrap()
    );
    let file = call(&nektar, "GET", &path, None, &PAGE).await;
    assert_eq!(file.body, html);
    assert_eq!(file.header("Content-Type"), Some("text/html"));
    assert_eq!(file.header("Content-Disposition"), Some("attachment"));
    assert_eq!(file.header("Content-Security-Policy"), Some("sandbox"));

    let typed = |reply: Reply| {
        let path = format!(
            "/store/attachments/{}",
            reply.json()["hash"].as_str().unwrap()
        );
        let nektar = &nektar;
        async move { call(nektar, "GET", &path, None, &PAGE).await }
    };
    let text = typed(upload(b"notes", "text/plain; charset=utf-8").await).await;
    assert_eq!(text.header("Content-Type"), Some("text/plain"));
    let unknown = typed(upload(b"bytes", "not a type").await).await;
    assert_eq!(
        unknown.header("Content-Type"),
        Some("application/octet-stream")
    );
    let photo = typed(upload(b"a photo", "image/png").await).await;
    assert_eq!(photo.header("Content-Type"), Some("image/png"));
    assert_eq!(
        photo.header("Content-Disposition"),
        None,
        "a picture shows as one"
    );
}

#[tokio::test]
async fn a_stored_file_downloads_from_a_link_under_its_name() {
    let nektar = nektar().await;
    // more than is read at a time
    let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let stored = call_raw(&nektar, "POST", "/store/files", Some(&bytes), &headers).await;
    let hash = stored.json()["hash"].as_str().unwrap().to_owned();
    let path = format!("/store/attachments/{hash}/download?name=Gr%C3%B6%C3%9Fe+%22a%22.png");

    // a picture too is for saving here, not to show
    let file = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(file.status, 200);
    assert!(file.body == bytes);
    for (name, value) in [
        ("content-type", "image/png"),
        ("content-length", "200000"),
        (
            "content-disposition",
            "attachment; filename=\"Gr__e _a_.png\"; \
             filename*=UTF-8''Gr%C3%B6%C3%9Fe%20%22a%22%2Epng",
        ),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "sandbox"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert_eq!(file.header(name), Some(value), "{name}");
    }
    let unnamed = format!("/store/attachments/{hash}/download");
    let file = call(&nektar, "GET", &unnamed, None, &LINK).await;
    assert_eq!(file.header("content-disposition"), Some("attachment"));

    for missing in ["0".repeat(64), "..%2Fnektar.db".to_owned()] {
        let path = format!("/store/attachments/{missing}/download?name=a");
        let reply = call(&nektar, "GET", &path, None, &LINK).await;
        assert_eq!(reply.status, 404, "{missing}");
        assert_eq!(reply.header("content-disposition"), None);
    }
}

/// A link or an `<img>` can't send the page's header: the browser's word on where it is stands in
/// for it.
#[tokio::test]
async fn what_a_link_or_a_picture_fetches_is_closed_to_other_sites() {
    let nektar = nektar().await;
    let paths = [
        format!("/store/attachments/{}", "0".repeat(64)),
        format!("/store/attachments/{}/preview", "0".repeat(64)),
        format!("/store/attachments/{}/thumb", "0".repeat(64)),
        format!("/store/attachments/{}/download", "0".repeat(64)),
        "/store/conversations/none/export?as=json".to_owned(),
        "/store/skills/none/export".to_owned(),
        "/store/document-types/none/export".to_owned(),
    ];
    for path in &paths {
        for refused in [
            &[("Sec-Fetch-Site", "cross-site")][..],
            &[("Sec-Fetch-Site", "same-site")],
            &[("Sec-Fetch-Site", "cross-site"), PAGE[0]],
            &[("Host", "evil.example"), LINK[0]],
            &[("Origin", "http://evil.example")],
        ] {
            let reply = call(&nektar, "GET", path, None, refused).await;
            assert_eq!(reply.status, 403, "{path} with {refused:?}");
        }
        // let in, to find nothing: the page's link, the user's own try, a browser that doesn't say
        for taken in [&LINK[..], &[("Sec-Fetch-Site", "none")], &[]] {
            let reply = call(&nektar, "GET", path, None, taken).await;
            assert_eq!(reply.status, 404, "{path} with {taken:?}");
        }
    }
    // the rest of the store still needs the header
    let list = call(&nektar, "GET", "/store/conversations", None, &LINK).await;
    assert_eq!(list.status, 403);
}

#[tokio::test]
async fn store_picture_is_cached_and_expanded_only_for_a_page_chat() {
    let nektar = nektar().await;
    let bytes = b"picture";
    let headers = [PAGE[0], ("Content-Type", "image/jpeg")];
    let upload = call_raw(&nektar, "POST", "/store/attachments", Some(bytes), &headers).await;
    assert_eq!(upload.status, 200);
    let data = upload.json();
    let hash = data["hash"].as_str().unwrap();
    assert_eq!(
        hash,
        "2cea274d0bedc39ec4ab6ba9e59ec889e3ed6fb56a1cf088a64d9b383378dc97"
    );
    let path = format!("/store/attachments/{hash}");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    // from an <img> on the page, which can't send its header
    let picture = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(picture.status, 200);
    assert_eq!(picture.header("Content-Type"), Some("image/jpeg"));
    assert_eq!(
        picture.header("Cross-Origin-Resource-Policy"),
        Some("same-origin")
    );
    assert!(
        picture
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    assert_eq!(picture.body, bytes);
    assert_eq!(
        call_raw(&nektar, "POST", "/store/attachments", Some(bytes), &headers)
            .await
            .json(),
        data
    );

    let external = "https://example.com/image.jpg";
    let body = with(
        chat_body("look"),
        json!({"messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": &path, "detail": "low"}},
            {"type": "image_url", "image_url": {"url": external}}
        ]}]}),
    );
    assert_eq!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(body.clone()),
            &[]
        )
        .await
        .status,
        403
    );
    assert!(nektar.flm.last().is_none());
    assert_eq!(
        call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE)
            .await
            .status,
        200
    );
    let sent = nektar.flm.last().unwrap();
    assert_eq!(
        sent["messages"][0]["content"],
        json!([
            {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64,cGljdHVyZQ==", "detail": "low"}},
            {"type": "image_url", "image_url": {"url": external}}
        ])
    );
}

#[tokio::test]
async fn a_large_picture_is_shown_and_sent_to_a_model_as_its_preview() {
    let nektar = nektar().await;
    let png = large_picture();
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let upload = call_raw(&nektar, "POST", "/store/attachments", Some(&png), &headers).await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();

    // for the page: a JPEG 1280 wide, never changing, only for the page
    let path = format!("/store/attachments/{hash}/preview");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let preview = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(preview.status, 200);
    assert_eq!(preview.header("Content-Type"), Some("image/jpeg"));
    assert!(
        preview
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    let read = image::load_from_memory(&preview.body).unwrap();
    assert_eq!((read.width(), read.height()), (1280, 720));
    assert!(preview.body.len() < png.len() / 2);
    // for the Files page's tiles: a thumbnail, 480 on its shorter side, also only for the page
    let path = format!("/store/attachments/{hash}/thumb");
    let elsewhere = [("Sec-Fetch-Site", "cross-site")];
    let refused = call(&nektar, "GET", &path, None, &elsewhere).await;
    assert_eq!(refused.status, 403);
    let thumbnail = call(&nektar, "GET", &path, None, &LINK).await;
    assert_eq!(thumbnail.status, 200);
    assert_eq!(thumbnail.header("Content-Type"), Some("image/jpeg"));
    assert!(
        thumbnail
            .header("Cache-Control")
            .unwrap()
            .contains("immutable")
    );
    let read = image::load_from_memory(&thumbnail.body).unwrap();
    assert_eq!((read.width(), read.height()), (853, 480));
    assert!(thumbnail.body.len() < preview.body.len() / 2);
    // the original stays as it was, to enlarge and save
    let original = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{hash}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(original.body, png);

    // and the model is sent the preview, not megabytes again with every message
    let body = with(
        chat_body("look"),
        json!({"messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}}
        ]}]}),
    );
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let sent = nektar.flm.last().unwrap();
    let url = sent["messages"][0]["content"][0]["image_url"]["url"]
        .as_str()
        .unwrap();
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/jpeg;base64,").unwrap())
        .unwrap();
    assert_eq!(data, preview.body);
}

#[tokio::test]
async fn a_stored_picture_reaches_a_llama_cpp_model_as_data() {
    let (nektar, llama) = nektar_with_llama(Options::default()).await;
    let headers = [PAGE[0], ("Content-Type", "image/png")];
    let upload = call_raw(
        &nektar,
        "POST",
        "/store/attachments",
        Some(b"png"),
        &headers,
    )
    .await;
    let hash = upload.json()["hash"].as_str().unwrap().to_owned();

    let mut body = llama_chat("gemma-4-26b-a4b");
    body["messages"] = json!([{"role": "user", "content": [
        {"type": "text", "text": "what's this?"},
        {"type": "image_url", "image_url": {"url": format!("/store/attachments/{hash}")}}
    ]}]);
    let reply = call(&nektar, "POST", "/v1/chat/completions", Some(body), &PAGE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());

    // the router was given the picture itself, as llama-server reads it
    let sent = llama.requests().pop().unwrap();
    assert_eq!(
        sent["messages"][0]["content"][1]["image_url"]["url"],
        "data:image/png;base64,cG5n"
    );
    assert!(nektar.flm.last().is_none());
}
