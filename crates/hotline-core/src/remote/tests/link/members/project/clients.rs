//! Optional integration trial with the installed clients. The model is a
//! loopback fixture. No real profile, project, credentials or provider.
use super::*;
use std::process::Stdio;
use tokio::{io::AsyncWriteExt, process::Command};

async fn check(client: &str) {
    let t = Trial::new().await;
    t.allow(DeskMode::Always);
    let tools = t.begin().await;
    assert!(t.listed(&tools).await);
    let mcp = crate::mcp::server::serve(tools).await.unwrap();
    let mut read = t.read();
    read.as_object_mut().unwrap().remove("tool");
    let config = json!({"url":mcp.url(),"token":mcp.token(),"read":read});
    let mut process = Command::new("python3")
        .args(["-I", "tests/fixtures/acp/desk_client.py", client])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", std::env::var_os("HOME").unwrap())
        .env("TMPDIR", t.home.root.path())
        .env(
            "HOTLINE_TEST_ADAPTER",
            std::env::var_os("HOTLINE_TEST_ADAPTER").expect(
                "Set HOTLINE_TEST_ADAPTER to the locally installed adapter JS entry point.",
            ),
        )
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(90), process.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(result.success());
    assert_eq!(
        fs::read_to_string(t.project.path().join(FILE)).unwrap(),
        ".padding(16)"
    );
    assert_eq!(
        fs::read_to_string(t.home.root.path().join("decoy").join(FILE)).unwrap(),
        "home copy"
    );
    assert!(!t.studio.room.has_session("ada"));
    t.gate.add_permits(2);
    until("the direct turn ended", || {
        t.home.room.desk_turn("bob").is_err()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the Codex ACP client and CLI installed on a Mac"]
async fn codex_uses_only_the_granted_copy() {
    check("codex").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the Claude ACP client and CLI installed on a Mac"]
async fn claude_uses_only_the_granted_copy() {
    check("claude").await;
}
