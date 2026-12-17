//! Where a window of the desk's own page may go: nowhere but that page.
//!
//! The window draws what teammates send, a picture, a video or a sound,
//! through `blob:` addresses, and links a teammate wrote. A link opens in the
//! system browser through the opener plugin and never in the window, so the
//! window itself never has to leave its page: a top-level move to a blob or
//! data document, a file, another site or another port is refused, and so is
//! a new window, which `desk_window` answers with
//! [`NewWindowResponse::Deny`](tauri::webview::NewWindowResponse::Deny).

use tauri::Url;
use tauri::utils::config::{BuildConfig, FrontendDist};

/// Scheme, host and port, compared by hand: `Url::origin` is opaque for
/// `tauri://`, and two opaque origins are never equal.
pub(crate) fn place(url: &Url) -> (String, Option<String>, Option<u16>) {
    (
        url.scheme().to_string(),
        url.host_str().map(str::to_string),
        url.port_or_known_default(),
    )
}

/// Where a window of the desk's own page starts, as Tauri resolves
/// `WebviewUrl::App`: the configured dev server in a dev build, the address
/// the page is served from when the build names one, and otherwise the app's
/// own protocol, `tauri://localhost`, which wry serves as
/// `http://tauri.localhost` on Windows. A dev server is home only in a dev
/// build: a release never goes to one, whatever the configuration says.
pub(crate) fn page_home(dev: bool, build: &BuildConfig) -> Url {
    let served = if dev {
        build.dev_url.clone()
    } else {
        match &build.frontend_dist {
            Some(FrontendDist::Url(url)) => Some(url.clone()),
            _ => None,
        }
    };
    served.unwrap_or_else(|| {
        let protocol = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        Url::parse(protocol).expect("the app's own protocol is an address")
    })
}

/// Whether a window whose page starts at `home` may go to `url`: only
/// somewhere with the same scheme, host and port. A `blob:`, `data:`,
/// `file:` or `about:` address has another scheme, and another site or port
/// another place, so each is refused.
pub(crate) fn stays_home(home: &Url, url: &Url) -> bool {
    place(url) == place(home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    fn build(dev: Option<&str>, served: Option<&str>) -> BuildConfig {
        BuildConfig {
            dev_url: dev.map(url),
            frontend_dist: Some(served.map_or_else(
                || FrontendDist::Directory("../../ui/dist".into()),
                |served| FrontendDist::Url(url(served)),
            )),
            ..BuildConfig::default()
        }
    }

    #[test]
    fn the_window_stays_anywhere_on_its_own_page() {
        let home = page_home(false, &build(Some("http://localhost:5174"), None));
        let own = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        assert_eq!(home, url(own));
        for path in ["/", "/index.html", "/index.html#settings", "/?chat=1"] {
            assert!(stays_home(&home, &url(&format!("{own}{path}"))), "{path}");
        }
    }

    #[test]
    fn a_dev_server_is_home_only_in_a_dev_build() {
        let configured = build(Some("http://localhost:5174"), None);
        let dev = page_home(true, &configured);
        assert!(stays_home(&dev, &url("http://localhost:5174/")));
        assert!(stays_home(&dev, &url("http://localhost:5174/src/main.tsx")));
        assert!(!stays_home(&dev, &url("http://localhost:5175/")));
        assert!(!stays_home(&dev, &url("https://localhost:5174/")));
        assert!(!stays_home(&dev, &url("http://127.0.0.1:5174/")));
        assert!(!stays_home(&dev, &url("tauri://localhost/")));

        let release = page_home(false, &configured);
        assert!(!stays_home(&release, &url("http://localhost:5174/")));
        // A dev build with no dev server is on the app's own protocol.
        assert_eq!(page_home(true, &build(None, None)), release);
        // A release served from an address is at home there and only there.
        let served = page_home(false, &build(None, Some("https://desk.example/app/")));
        assert!(stays_home(
            &served,
            &url("https://desk.example/app/index.html")
        ));
        assert!(!stays_home(&served, &url("https://desk.example:8443/")));
    }

    #[test]
    fn a_blob_data_file_about_or_other_site_is_refused() {
        for home in [
            page_home(false, &build(None, None)),
            page_home(true, &build(Some("http://localhost:5174"), None)),
        ] {
            for away in [
                "blob:tauri://localhost/6c1f0a52-35a4-4d0b-9a3e-4f1d1f2b8c11",
                "blob:http://localhost:5174/6c1f0a52-35a4-4d0b-9a3e-4f1d1f2b8c11",
                "blob:http://tauri.localhost/6c1f0a52-35a4-4d0b-9a3e-4f1d1f2b8c11",
                "data:text/html,<script>alert(1)</script>",
                "file:///Users/someone/.ssh/id_ed25519",
                "about:blank",
                "about:srcdoc",
                "javascript:alert(1)",
                "https://example.com/",
                "http://localhost/",
                "tauri://elsewhere/",
                "ipc://localhost/",
            ] {
                assert!(!stays_home(&home, &url(away)), "{home} -> {away}");
            }
        }
    }
}
