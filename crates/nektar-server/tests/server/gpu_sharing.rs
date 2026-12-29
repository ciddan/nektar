//! The GPU, shared with ComfyUI: handed over, or used side by side.

use super::*;

#[tokio::test]
async fn handing_over_a_chat_waits_for_comfyui_s_work_then_frees_its_models() {
    let (nektar, llama, comfy) = nektar_sharing_the_gpu("hand_over = true\n").await;
    comfy.set_busy(true, 8 << 30);
    let (reply, ()) = tokio::join!(
        call(
            &nektar,
            "POST",
            "/v1/chat/completions",
            Some(llama_chat("gemma-4-26b-a4b")),
            &[],
        ),
        async {
            // the chat has asked for its work, and asked again
            eventually("ComfyUI is asked again", async || comfy.asked() >= 4).await;
            assert!(llama.loads().is_empty(), "no load while ComfyUI works");
            assert_eq!(comfy.frees(), 0);
            comfy.set_busy(false, 8 << 30);
        }
    );
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(content_of(&reply), "Hello from llama");
    let states: Vec<Value> = sse_events(&reply)
        .iter()
        .filter(|event| event["object"] == "nektar.load")
        .map(|event| event["state"].clone())
        .collect();
    assert_eq!(states, ["waiting", "loading", "loaded"]);
    assert_eq!(sse_events(&reply)[0]["for"], "ComfyUI");
    assert_eq!(comfy.frees(), 1, "ComfyUI freed its models before the load");
    assert_eq!(llama.loads(), ["gemma-4-26b-a4b"]);

    // loaded, and ComfyUI idle: the next chat neither waits nor frees anything
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(content_of(&reply), "Hello from llama");
    assert_eq!(comfy.frees(), 1);
}

#[tokio::test]
async fn handing_over_comfyui_gets_the_gpu_once_the_reply_being_written_ends() {
    let (nektar, llama, _comfy) = nektar_sharing_the_gpu("hand_over = true\n").await;
    llama.set_loaded("gemma-4-26b-a4b");
    llama.set_reply_pause(Duration::from_millis(200));
    let (chat_ended, (freed, free_ended)) = tokio::join!(
        async {
            let reply = call(
                &nektar,
                "POST",
                "/v1/chat/completions",
                Some(llama_chat("gemma-4-26b-a4b")),
                &[],
            )
            .await;
            assert_eq!(content_of(&reply), "Hello from llama");
            std::time::Instant::now()
        },
        async {
            // once the reply is on its way
            eventually("llama.cpp is asked", async || !llama.requests().is_empty()).await;
            let freed = call(&nektar, "POST", "/gpu/free", None, &[]).await;
            (freed, std::time::Instant::now())
        }
    );
    assert_eq!(freed.status, 200, "{}", freed.text());
    assert_eq!(freed.json(), json!({"freed": true}));
    assert!(free_ended >= chat_ended, "the reply ended first");
    assert_eq!(llama.unloads(), ["gemma-4-26b-a4b"]);
    assert!(llama.loaded().is_empty());
}

#[tokio::test]
async fn side_by_side_neither_waits_for_the_other() {
    let (nektar, llama, comfy) = nektar_sharing_the_gpu("").await;
    comfy.set_busy(true, 8 << 30);
    let reply = call(
        &nektar,
        "POST",
        "/v1/chat/completions",
        Some(llama_chat("gemma-4-26b-a4b")),
        &[],
    )
    .await;
    assert_eq!(content_of(&reply), "Hello from llama");
    assert!(
        sse_events(&reply)
            .iter()
            .all(|event| event["state"] != "waiting"),
        "{}",
        reply.text()
    );
    assert_eq!(comfy.frees(), 0);

    let freed = call(&nektar, "POST", "/gpu/free", None, &[]).await;
    assert_eq!(freed.json(), json!({"freed": false}));
    assert!(llama.unloads().is_empty());
    assert_eq!(llama.loaded(), ["gemma-4-26b-a4b"]);
}
