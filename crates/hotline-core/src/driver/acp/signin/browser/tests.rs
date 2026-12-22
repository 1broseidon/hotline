use super::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const STATE: &str = "Z0uCnKi2mD4n0s7aYw3kq1Xb9Rt5Ve8L";

fn launch(env: &[(&str, &str)]) -> Launch {
    Launch {
        command: "agent".into(),
        args: Vec::new(),
        env: env
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    }
}

fn set<'a>(launch: &'a Launch, name: &str) -> Vec<&'a str> {
    launch
        .env
        .iter()
        .filter(|(set, _)| set == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

/// An agent finds a browser as programs do, by `BROWSER` or by `xdg-open` or
/// `open` on `PATH`; each writes the address down and opens nothing.
#[test]
fn whichever_way_a_login_opens_its_browser_the_address_is_read_once() {
    let root = tempfile::tempdir().unwrap();
    let browser = Browser::new(root.path()).unwrap();
    let mut launch = launch(&[("PATH", "/usr/bin:/bin"), ("SSH_TTY", "/dev/pts/0")]);
    browser.open_with(&mut launch);
    assert_eq!(set(&launch, "PATH").len(), 1);
    assert!(set(&launch, "PATH")[0].ends_with(":/usr/bin:/bin"));
    assert_eq!(
        set(&launch, "SSH_TTY"),
        [""],
        "the login offers its browser"
    );
    assert!(browser.asked().is_none(), "nothing asked for yet");

    let back = "http://localhost:4010/callback";
    let url = format!("https://claude.com/authorize?redirect_uri={back}&state={STATE}&x=a%20b");
    let by_name = |program: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &format!("{program} \"$1\""), "sh", &url]);
        command
    };
    let from_env = by_name(set(&launch, "BROWSER")[0]);
    for mut command in [
        by_name("xdg-open"),
        by_name("open"),
        by_name("open -g"),
        from_env,
    ] {
        let ran = command.envs(launch.env.clone()).status().unwrap();
        assert!(ran.success());
        let asked = browser.asked().expect("a web page");
        assert_eq!(asked.url, url);
        assert_eq!(asked.back.expect("a return").redirect(), back);
        assert!(browser.asked().is_none(), "read once, and gone from disk");
    }
}

/// The folder holds a sign-in's address for a moment: the desk's account's
/// alone, and gone with the sign-in however it ends. Its path is one word,
/// since some programs split `BROWSER` at a space.
#[test]
fn the_browser_is_private_one_word_and_gone_with_the_sign_in() {
    let root = tempfile::tempdir().unwrap();
    let spaced = root.path().join("Application Support");
    for root in [root.path(), &spaced] {
        let browser = Browser::new(root).unwrap();
        let folder = browser.0.clone();
        assert!(!folder.to_string_lossy().contains(' '));
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        drop(browser);
        assert!(!folder.exists());
    }
}

#[test]
fn an_address_no_other_computer_could_open_is_passed_over() {
    let root = tempfile::tempdir().unwrap();
    let browser = Browser::new(root.path()).unwrap();
    let long = format!(
        "https://a.example/?{}",
        "a".repeat(LONGEST_ADDRESS as usize)
    );
    for url in [
        "http://auth.example/authorize",
        "file:///etc/passwd",
        "https://",
        "",
        &long,
    ] {
        std::fs::write(browser.0.join("asked"), url).unwrap();
        assert!(browser.asked().is_none(), "{url:.40}");
        assert!(!browser.0.join("asked").exists());
    }
    // A page that shows a code to type has nothing to come back to.
    std::fs::write(browser.0.join("asked"), "https://a.example/device").unwrap();
    assert!(browser.asked().unwrap().back.is_none());
}

#[test]
fn an_agents_own_variables_do_not_put_another_browser_first() {
    let root = tempfile::tempdir().unwrap();
    let browser = Browser::new(root.path()).unwrap();
    let mut asked = std::collections::HashMap::from([
        ("BROWSER".to_string(), "firefox".to_string()),
        ("PATH".to_string(), "/opt/agent".to_string()),
        ("LOGIN".to_string(), "kept".to_string()),
    ]);
    browser.stay_first_in(&mut asked);
    let path = format!("{}:/opt/agent", browser.0.display());
    assert_eq!(asked.get("PATH"), Some(&path));
    assert_eq!(asked.get("BROWSER"), None);
    assert_eq!(asked.get("LOGIN").map(String::as_str), Some("kept"));
}

/// The login may listen on either loopback address; its `Host` is the one
/// its own address named; where it sends the browser next is not followed.
#[tokio::test]
async fn the_return_reaches_the_login_on_either_loopback_and_goes_no_further() {
    for at in ["127.0.0.1:0", "[::1]:0"] {
        let login = TcpListener::bind(at).await.unwrap();
        let port = login.local_addr().unwrap().port();
        let back = LoopbackReturn::asked_by(&format!(
            "https://claude.com/authorize?redirect_uri=http://localhost:{port}/callback&state={STATE}"
        ))
        .unwrap();
        let address = back
            .accept_address(&format!("{}?code=abc&state={STATE}", back.redirect()))
            .unwrap();
        let took = tokio::spawn(async move {
            let (mut socket, _) = login.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(socket.read_u8().await.unwrap());
            }
            socket
                .write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(head).unwrap().to_lowercase()
        });
        assert!(give_back(&back, &address).await, "{at}");
        let head = took.await.unwrap();
        assert!(head.starts_with("get /callback?code=abc&state="), "{head}");
        assert!(
            head.contains(&format!("host: localhost:{port}\r\n")),
            "{head}"
        );
        // Its port closed: nothing there to take another.
        assert!(!give_back(&back, &address).await);
    }
}
