//! The browser of a sign-in asked for from another computer.
//!
//! An agent's login opens its sign-in page in a browser on the computer it
//! runs on, then waits on that computer's loopback for the browser to come
//! back. When the person is at another computer neither is any use: a
//! server has no browser, and a desktop would open one nobody is looking at.
//! So the login is started with a browser of Hotline's, a script that opens
//! nothing and writes the address down. The desk hands the address to the
//! window, whose own computer opens it and catches the return
//! (`hotline-app`'s `signin_return.rs`), and the desk gives that return to
//! the login on its loopback, where it has been waiting all along.
//!
//! The script stands where a program looks for one: `BROWSER`, and
//! `xdg-open` and `open` ahead of everything else on `PATH`. Only on Unix:
//! an agent on Windows opens a browser another way.

use crate::driver::acp::registry::Launch;
use hotline_room::loopback_return::LoopbackReturn;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longer than any sign-in address; more than this is not one.
const LONGEST_ADDRESS: u64 = 8192;
/// How long the login has to take its return and answer: some exchange the
/// code with the provider before they do.
const TAKE_BOUND: Duration = Duration::from_secs(30);

/// Written whole before it takes the name that is read. The address is the
/// last argument: some callers put flags before it.
const SCRIPT: &str = "#!/bin/sh
for address; do :; done
umask 077
here=${0%/*}
printf '%s' \"$address\" > \"$here/writing.$$\" && mv \"$here/writing.$$\" \"$here/asked\"
";

/// What says a login is being run where no browser can be reached, which
/// makes an agent offer another sign-in than its browser one. The browser
/// here can be reached, so they are blank for this login.
const REMOTE: [&str; 5] = [
    "NO_BROWSER",
    "SSH_CONNECTION",
    "SSH_CLIENT",
    "SSH_TTY",
    "CLAUDE_CODE_REMOTE",
];

/// An address the login asked its browser to open.
pub(super) struct Asked {
    pub url: String,
    /// The return it waits for on this computer, when it waits for one. A
    /// login that shows a code to type in the browser waits for none.
    pub back: Option<LoopbackReturn>,
}

/// Whether `url` is an https address, short enough to be one.
pub(super) fn web_page(url: &str) -> bool {
    url.len() as u64 <= LONGEST_ADDRESS
        && url::Url::parse(url)
            .is_ok_and(|parsed| parsed.scheme() == "https" && parsed.host().is_some())
}

/// The folder holding the script, private to the desk's own account and
/// gone with the sign-in.
pub(super) struct Browser(PathBuf);

impl Browser {
    pub(super) fn new(root: &Path) -> std::io::Result<Self> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        // Some programs split what BROWSER says at a space or a colon, and
        // the Mac's own data folder has a space in it.
        let cache = root.join("cache").join("signin");
        let whole = |path: &Path| !path.to_string_lossy().contains([' ', ':', '%']);
        let folder = if whole(&cache) {
            cache
        } else {
            std::env::temp_dir()
        }
        .join(format!("hotline-signin-{}", uuid::Uuid::new_v4()));
        let mut private = std::fs::DirBuilder::new();
        let mut script = std::fs::OpenOptions::new();
        script.write(true).create_new(true);
        #[cfg(unix)]
        {
            private.mode(0o700);
            script.mode(0o700);
        }
        private.recursive(true).create(&folder)?;
        let browser = Self(folder);
        for name in ["xdg-open", "open"] {
            script
                .open(browser.0.join(name))?
                .write_all(SCRIPT.as_bytes())?;
        }
        Ok(browser)
    }

    /// `launch`, opening this browser and no other.
    pub(super) fn open_with(&self, launch: &mut Launch) {
        let path = launch
            .env
            .iter()
            .rev()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.clone())
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();
        let mut set = vec![
            ("PATH", format!("{}:{path}", self.0.display())),
            ("BROWSER", self.0.join("xdg-open").display().to_string()),
        ];
        set.extend(REMOTE.map(|name| (name, String::new())));
        launch
            .env
            .retain(|(name, _)| !set.iter().any(|(ours, _)| ours == name));
        launch
            .env
            .extend(set.into_iter().map(|(name, value)| (name.into(), value)));
    }

    /// An environment the agent asks its login be given on top of `launch`'s,
    /// which would otherwise put another browser before this one.
    pub(super) fn stay_first_in(&self, asked: &mut std::collections::HashMap<String, String>) {
        asked.remove("BROWSER");
        if let Some(path) = asked.get_mut("PATH") {
            *path = format!("{}:{path}", self.0.display());
        }
    }

    /// The web page asked for since the last look, if any, which is then gone
    /// from disk. Anything but an https address is no page a browser on
    /// another computer could open, and is passed over.
    pub(super) fn asked(&self) -> Option<Asked> {
        use std::io::Read;
        let file = self.0.join("asked");
        let mut url = String::new();
        let read = std::fs::File::open(&file)
            .ok()?
            .take(LONGEST_ADDRESS + 1)
            .read_to_string(&mut url);
        let _ = std::fs::remove_file(&file);
        (read.is_ok() && web_page(&url)).then(|| Asked {
            back: LoopbackReturn::asked_by(&url),
            url,
        })
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Gives the login the return it waits for, as the browser would have had
/// they been on one computer: one `GET` to its own loopback port, through no
/// proxy and following nothing it answers. `false` when nothing there took
/// it. What it answered is not read: the login itself says how it went.
pub(super) async fn give_back(back: &LoopbackReturn, address: &str) -> bool {
    let here = [
        std::net::SocketAddr::from(([127, 0, 0, 1], back.port)),
        std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, back.port)),
    ];
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TAKE_BOUND)
        .resolve_to_addrs("localhost", &here)
        .build()
    else {
        return false;
    };
    match client.get(address).send().await {
        Ok(_) => true,
        // It took the request and is slow to answer: not lost.
        Err(error) => !error.is_connect(),
    }
}

#[cfg(all(test, unix))]
mod tests;
