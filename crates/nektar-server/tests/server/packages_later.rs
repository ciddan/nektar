//! What a later turn is told of the packages an earlier one installed.

use super::*;

#[tokio::test]
async fn a_later_turn_is_told_node_s_packages_are_there() {
    need("npm");
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::start();
    let nektar = installing(dir.path(), &registry, 2048).await;
    let manifest = json!({"name": "app", "packageManager": "npm@11.0.0",
                          "dependencies": {"nektar-left-pad": "*"}});
    let write = format!("cat > out/package.json <<'EOF'\n{manifest}\nEOF");
    nektar
        .flm
        .call_tool("run", json!({"language": "bash", "code": write}));
    nektar.flm.call_tool(
        "install_packages",
        json!({"manifest": "/work/out/package.json"}),
    );
    let reply = ask(&nektar, "chat", None, "Set up my app.", "r1").await;
    assert_eq!(reply["steps"][1]["language"], "node", "{reply}");
    ask(&nektar, "chat", Some("r1"), "And now?", "r2").await;
    let told = tool_answers(&nektar);
    assert!(
        told[1].starts_with("Installed 1 package") && told[1].contains(": in /work/node_modules."),
        "{told:?}"
    );
    // and once they are gone, to install them again
    fs::remove_dir_all(nektar.dir.path().join("data/packages/chat/node_modules")).unwrap();
    ask(&nektar, "chat", Some("r2"), "And now?", "r3").await;
    let told = tool_answers(&nektar);
    assert!(
        told[1].contains("isn't there now: install them again"),
        "{told:?}"
    );
}
