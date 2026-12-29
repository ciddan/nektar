//! A project's folder given to `install_packages` stands for the manifest in it: the first of
//! those known, in their order.

use super::*;

#[tokio::test]
async fn a_folder_stands_for_the_first_manifest_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    // each folder has the last few of them, and none can be read: what is said names the one
    // that was tried
    let known = [
        "package.json",
        "deno.json",
        "deno.jsonc",
        "pyproject.toml",
        "requirements.txt",
    ];
    let write = "cd out; set -- package.json deno.json deno.jsonc pyproject.toml requirements.txt\n\
                 while mkdir p$#; echo hi > p$#/notes.txt; [ $# -gt 0 ]; do\n\
                 for name; do echo '{ -e' > p$#/$name; done; shift; done";
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": write}));
    for left in (0..=known.len()).rev() {
        let folder = json!({"manifest": format!("/work/out/p{left}")});
        nektar.flm.call_tool("install_packages", folder);
    }
    ask(&nektar, "chat", None, "Set up my apps.", "r1").await;
    let told = tool_answers(&nektar);
    for (told, start) in told[1..].iter().zip([
        "Error: package.json isn't JSON: ",
        "Error: deno.json isn't JSON: ",
        "Error: deno.jsonc isn't JSON: ",
        "Error: ./pyproject.toml isn't TOML: ",
        "Error: None of the packages can be installed: { (not a package's name).",
        "Error: /work/out/p0 has no manifest: none of package.json, deno.json, deno.jsonc, \
         pyproject.toml, requirements.txt.",
    ]) {
        assert!(told.starts_with(start), "{told}");
    }
    assert_eq!(told.len(), 7);
}
