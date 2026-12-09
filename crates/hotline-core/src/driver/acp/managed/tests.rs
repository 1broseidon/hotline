use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The address Google's manifest named for macOS on Apple silicon on
/// 2026-12-08, and its platform.
const REAL: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-arm/cli_mac_arm64.tar.gz";

fn mac_arm() -> &'static Platform {
    platform_for(&AGY, "macos", "aarch64").unwrap()
}

#[test]
fn the_archive_address_is_the_one_shape_google_publishes_and_nothing_near_it() {
    assert!(archive_url_fits(&AGY, mac_arm(), "1.5.27", REAL));
    let linux = platform_for(&AGY, "linux", "x86_64").unwrap();
    assert!(archive_url_fits(
        &AGY,
        linux,
        "1.5.27",
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-x64/cli_linux_x64.tar.gz"
    ));
    let refused = [
        // Another scheme, host, bucket or path start.
        REAL.replacen("https://", "http://", 1),
        REAL.replacen(
            "storage.googleapis.com",
            "storage.googleapis.com.evil.example",
            1,
        ),
        REAL.replacen("storage.googleapis.com", "evil.storage.googleapis.com", 1),
        REAL.replacen("storage.googleapis.com", "STORAGE.googleapis.com", 1),
        REAL.replacen("/antigravity-public/", "/other-bucket/", 1),
        REAL.replacen("/antigravity-public/", "/antigravity-public-evil/", 1),
        REAL.replacen("/antigravity-public/", "//antigravity-public/", 1),
        REAL.replacen("/antigravity-cli/", "/antigravity-cli/x/../", 1),
        REAL.replacen("/antigravity-cli/", "/antigravity-cl%69/", 1),
        // A port, a user, a query, a fragment, a trailing anything.
        REAL.replacen("storage.googleapis.com", "storage.googleapis.com:443", 1),
        REAL.replacen("storage.googleapis.com", "storage.googleapis.com:8443", 1),
        REAL.replacen("https://", "https://user@", 1),
        REAL.replacen("https://", "https://storage.googleapis.com@", 1),
        format!("{REAL}?x=1"),
        format!("{REAL}?"),
        format!("{REAL}#x"),
        format!("{REAL}/"),
        format!("{REAL}.sig"),
        // Another version, build, platform or file.
        REAL.replacen("1.5.27-", "1.5.28-", 1),
        REAL.replacen("1.5.27-", "1.5.27--", 1),
        REAL.replacen("6126849739325440", "61268x9739325440", 1),
        REAL.replacen("-6126849739325440", "-", 1),
        REAL.replacen("darwin-arm/", "darwin-x64/", 1),
        REAL.replacen("darwin-arm/", "darwin-arm/../darwin-arm/", 1),
        REAL.replacen("cli_mac_arm64.tar.gz", "cli_mac_x64.tar.gz", 1),
        REAL.replacen("cli_mac_arm64.tar.gz", "install.sh", 1),
    ];
    for url in refused {
        assert!(!archive_url_fits(&AGY, mac_arm(), "1.5.27", &url), "{url}");
    }
    // A version that is not digits and dots never matches, even itself.
    let odd = REAL.replacen("1.5.27-", "1.5.27a-", 1);
    assert!(!archive_url_fits(&AGY, mac_arm(), "1.5.27a", &odd));
}

fn manifest_json(version: &str, url: &str, sha512: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"version": version, "url": url, "sha512": sha512}))
        .unwrap()
}

#[test]
fn a_manifest_is_read_strictly() {
    let hash = "a".repeat(128);
    let read = read_manifest(&manifest_json("1.5.27", REAL, &hash)).unwrap();
    assert_eq!(read.version, "1.5.27");
    assert_eq!(read.url, REAL);
    assert!(read_manifest(&manifest_json("1.5.27", REAL, &hash.to_uppercase())).is_ok());

    let mut extra: serde_json::Value =
        serde_json::from_slice(&manifest_json("1.5.27", REAL, &hash)).unwrap();
    extra["installer"] = "https://example.com/install.sh".into();
    let refused = vec![
        serde_json::to_vec(&extra).unwrap(),
        br#"{"version":"1.5.27","url":"x"}"#.to_vec(),
        b"not json".to_vec(),
        b"[]".to_vec(),
        manifest_json("1.5.27-beta", REAL, &hash),
        manifest_json("../1.5", REAL, &hash),
        manifest_json("1", REAL, &hash),
        manifest_json("1.5.27.1.2", REAL, &hash),
        manifest_json("1.5.1234567", REAL, &hash),
        manifest_json("1.5.27", REAL, &"a".repeat(127)),
        manifest_json("1.5.27", REAL, &"a".repeat(129)),
        manifest_json("1.5.27", REAL, &format!("{}g", "a".repeat(127))),
    ];
    for body in refused {
        assert_eq!(
            read_manifest(&body),
            Err(said::BAD_MANIFEST),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
    // Past the cap is refused before it is read, however well it reads.
    let mut big = manifest_json("1.5.27", REAL, &hash);
    big.pop();
    big.extend(std::iter::repeat_n(b' ', MANIFEST_MOST as usize));
    big.push(b'}');
    assert_eq!(read_manifest(&big), Err(said::BAD_MANIFEST));
}

/// The signature `codesign` is asked to verify is Google's Developer ID
/// for Antigravity's team, written exactly as the review set it.
#[test]
fn the_signature_requirement_is_built_exactly() {
    assert_eq!(
        codesign_args(&AGY, "/data/managed-agents/agy/.fetch-1/ready/agy"),
        [
            "--verify",
            "--strict",
            "-R",
            "=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"EQHXZ8M8AV\"",
            "/data/managed-agents/agy/.fetch-1/ready/agy",
        ]
    );
}

/// A machine whose network serves set bodies by exact address, and whose
/// signature and `--version` answers are set: what each was asked, in order.
pub(crate) struct Scripted {
    bodies: Mutex<HashMap<String, Vec<u8>>>,
    signed: Result<(), &'static str>,
    says: Option<String>,
    asked: Mutex<Vec<String>>,
}

impl Scripted {
    pub(crate) fn new(says: &str) -> Self {
        Self {
            bodies: Mutex::default(),
            signed: Ok(()),
            says: Some(says.to_string()),
            asked: Mutex::default(),
        }
    }
    pub(crate) fn serves(self, url: &str, body: Vec<u8>) -> Self {
        lock(&self.bodies).insert(url.to_string(), body);
        self
    }
    fn unsigned(mut self) -> Self {
        self.signed = Err(said::SIGNATURE);
        self
    }
    pub(crate) fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

#[async_trait]
impl Reach for Scripted {
    async fn get(
        &self,
        url: &str,
        most: u64,
        into: Option<&Path>,
        received: &AtomicU64,
    ) -> Result<Vec<u8>, &'static str> {
        lock(&self.asked).push(format!("get {url}"));
        let body = lock(&self.bodies).get(url).cloned().ok_or(said::DOWNLOAD)?;
        if body.len() as u64 > most {
            return Err(said::TOO_LARGE);
        }
        received.store(body.len() as u64, Ordering::Relaxed);
        match into {
            Some(path) => {
                std::fs::write(path, &body).map_err(|_| said::DISK)?;
                Ok(Vec::new())
            }
            None => Ok(body),
        }
    }

    async fn signed(&self, _vendor: &Vendor, program: &Path) -> Result<(), &'static str> {
        let name = program.file_name().unwrap().to_string_lossy();
        lock(&self.asked).push(format!("signed {name}"));
        self.signed
    }

    async fn version(&self, _vendor: &Vendor, program: &Path) -> Option<String> {
        let name = program.file_name().unwrap().to_string_lossy();
        lock(&self.asked).push(format!("version {name}"));
        self.says.clone()
    }
}

/// A `.tar.gz` holding `antigravity` and nothing else, as Google's does.
pub(crate) fn archive_of(contents: &[u8]) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let mut header = tar::Header::new_gnu();
    header.set_size(contents.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    builder
        .append_data(&mut header, "antigravity", contents)
        .unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

/// Where `version`'s archive is for `platform`.
pub(crate) fn archive_url(platform: &Platform, version: &str) -> String {
    format!(
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-6126849739325440/{}/{}",
        platform.folder, platform.file
    )
}

/// A machine publishing `version` for `platform`, its manifest hashing
/// `hashed` while the archive served is `served`.
pub(crate) fn publishing(
    platform: &Platform,
    version: &str,
    served: &[u8],
    hashed: &[u8],
    says: &str,
) -> Scripted {
    let archive = archive_of(served);
    let digest = hex::encode(Sha512::digest(archive_of(hashed)));
    let url = archive_url(platform, version);
    Scripted::new(says)
        .serves(
            &manifest_url(&AGY, platform),
            manifest_json(version, &url, &digest),
        )
        .serves(&url, archive)
}

/// The folders under the vendor's, by name.
fn left(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(vendor_dir(root, &AGY))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The whole of an install, in its order: the manifest, the archive, the
/// signature, then the program's own word; then it is in place under its
/// version, runnable, as `agy`, and nothing of its scratch, or an older
/// install's, is left.
#[tokio::test]
async fn an_install_checks_in_order_and_lands_under_its_version() {
    let root = tempfile::tempdir().unwrap();
    // What a desk stopped mid-install left goes with the next install.
    let stale = vendor_dir(root.path(), &AGY).join(".fetch-stale");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join("download"), b"half").unwrap();
    let reach = publishing(mac_arm(), "1.5.27", b"program", b"program", "1.5.27");
    let received = AtomicU64::new(0);
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &received).await;
    assert_eq!(installed, Ok("1.5.27".to_string()));
    assert_eq!(
        reach.asked(),
        [
            format!("get {}", manifest_url(&AGY, mac_arm())),
            format!("get {}", archive_url(mac_arm(), "1.5.27")),
            "signed agy".to_string(),
            "version agy".to_string(),
        ]
    );
    let program = vendor_dir(root.path(), &AGY).join("1.5.27").join("agy");
    assert_eq!(std::fs::read(&program).unwrap(), b"program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&program).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
    assert_eq!(left(root.path()), ["1.5.27", "latest.json"]);
    assert_eq!(
        received.load(Ordering::Relaxed),
        archive_of(b"program").len() as u64
    );
    assert_eq!(
        newest(root.path(), &AGY).map(|(version, _)| version),
        Some("1.5.27".into())
    );

    // Asked again with nothing newer published: nothing is fetched.
    let again = publishing(mac_arm(), "1.5.27", b"program", b"program", "1.5.27");
    assert_eq!(
        install(root.path(), &AGY, mac_arm(), &again, &received).await,
        Ok("1.5.27".to_string())
    );
    assert_eq!(again.asked().len(), 1, "{:?}", again.asked());
}

/// An archive that is not the one the manifest hashed is never unpacked,
/// signed or run, and leaves nothing behind.
#[tokio::test]
async fn a_download_that_does_not_match_its_hash_installs_nothing() {
    let root = tempfile::tempdir().unwrap();
    let reach = publishing(mac_arm(), "1.5.27", b"swapped", b"program", "1.5.27");
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::HASH));
    assert!(reach.asked().iter().all(|asked| asked.starts_with("get ")));
    assert!(left(root.path()).is_empty(), "{:?}", left(root.path()));
}

/// A program whose signature is not Google's is never run, and one that
/// says another version than its manifest is not put in place.
#[tokio::test]
async fn an_unsigned_program_is_never_run_and_one_of_another_version_is_not_kept() {
    let root = tempfile::tempdir().unwrap();
    let reach = publishing(mac_arm(), "1.5.27", b"program", b"program", "1.5.27").unsigned();
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::SIGNATURE));
    assert!(
        !reach
            .asked()
            .iter()
            .any(|asked| asked.starts_with("version"))
    );
    assert_eq!(left(root.path()), Vec::<String>::new());

    let reach = publishing(mac_arm(), "1.5.27", b"program", b"program", "1.5.26");
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::VERSION));
    assert_eq!(left(root.path()), Vec::<String>::new());
}

/// Never below the floor, and never below the copy installed: neither is
/// downloaded at all.
#[tokio::test]
async fn an_older_version_than_the_floor_or_the_installed_copy_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let reach = publishing(mac_arm(), "1.5.25", b"program", b"program", "1.5.25");
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::BELOW_FLOOR));
    assert_eq!(reach.asked().len(), 1);

    let newer = vendor_dir(root.path(), &AGY).join("1.5.30");
    std::fs::create_dir_all(&newer).unwrap();
    std::fs::write(newer.join("agy"), b"newer").unwrap();
    let reach = publishing(mac_arm(), "1.5.27", b"program", b"program", "1.5.27");
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::DOWNGRADE));
    assert_eq!(reach.asked().len(), 1);
    assert_eq!(left(root.path()), ["1.5.30"]);
}

/// A manifest naming an archive anywhere but Google's one address for it is
/// refused before anything is downloaded.
#[tokio::test]
async fn a_manifest_naming_another_address_downloads_nothing() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = "https://storage.googleapis.com/other-bucket/antigravity-cli/1.5.27-1/darwin-arm/cli_mac_arm64.tar.gz";
    let reach = Scripted::new("1.5.27")
        .serves(
            &manifest_url(&AGY, mac_arm()),
            manifest_json("1.5.27", elsewhere, &"a".repeat(128)),
        )
        .serves(elsewhere, archive_of(b"program"));
    let installed = install(root.path(), &AGY, mac_arm(), &reach, &AtomicU64::new(0)).await;
    assert_eq!(installed, Err(said::BAD_ADDRESS));
    assert_eq!(reach.asked().len(), 1);
}

/// A copy a session runs on is kept when a newer one lands, and goes once
/// nothing runs on it. The newest is always kept.
#[test]
fn an_older_copy_goes_only_when_nothing_runs_on_it() {
    let root = tempfile::tempdir().unwrap();
    for version in ["1.5.26", "1.5.27"] {
        let folder = vendor_dir(root.path(), &AGY).join(version);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("agy"), b"x").unwrap();
    }
    let old = vendor_dir(root.path(), &AGY).join("1.5.26").join("agy");
    let held = hold(root.path(), &old).unwrap();
    let again = hold(root.path(), &old).unwrap();
    prune(root.path(), &AGY);
    assert_eq!(left(root.path()), ["1.5.26", "1.5.27"]);
    drop(held);
    prune(root.path(), &AGY);
    assert_eq!(left(root.path()), ["1.5.26", "1.5.27"]);
    drop(again);
    prune(root.path(), &AGY);
    assert_eq!(left(root.path()), ["1.5.27"]);

    // A program that is not one of Hotline's copies holds nothing.
    assert!(hold(root.path(), Path::new("/usr/local/bin/agy")).is_none());
}

/// Serves one answer to every request, counting the requests that ask for
/// anything but `/start`.
async fn serve_once(
    reply: impl Fn(u16) -> String + Send + Sync + 'static,
) -> (String, Arc<AtomicU64>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let followed = Arc::new(AtomicU64::new(0));
    let counted = followed.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0u8; 4096];
            let read = socket.read(&mut request).await.unwrap_or(0);
            let answer = if request[..read].starts_with(b"GET /start ") {
                reply(port)
            } else {
                counted.fetch_add(1, Ordering::SeqCst);
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
            };
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    (format!("http://127.0.0.1:{port}/start"), followed)
}

/// A redirect is never followed, to anywhere, and anything but 200 is no
/// answer. (Plain http here only because a test has no certificate: the
/// addresses written into Hotline are https.)
#[tokio::test]
async fn no_redirect_is_followed_and_only_200_is_an_answer() {
    for status in [
        "301 Moved Permanently",
        "302 Found",
        "307 Temporary Redirect",
        "308 Permanent Redirect",
    ] {
        let (url, followed) = serve_once(move |port| {
            format!("HTTP/1.1 {status}\r\nLocation: http://127.0.0.1:{port}/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        })
        .await;
        let got = http_get(&url, MANIFEST_MOST, None, &AtomicU64::new(0)).await;
        assert_eq!(got, Err(said::DOWNLOAD), "{status}");
        assert_eq!(followed.load(Ordering::SeqCst), 0, "{status}");
    }
    let (url, _) = serve_once(|_| {
        "HTTP/1.1 203 Non-Authoritative Information\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
    })
    .await;
    assert_eq!(
        http_get(&url, MANIFEST_MOST, None, &AtomicU64::new(0)).await,
        Err(said::DOWNLOAD)
    );
    let (url, _) = serve_once(|_| {
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
    })
    .await;
    assert_eq!(
        http_get(&url, MANIFEST_MOST, None, &AtomicU64::new(0)).await,
        Ok(b"ok".to_vec())
    );
    assert_eq!(
        http_get(&url, 1, None, &AtomicU64::new(0)).await,
        Err(said::TOO_LARGE)
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    let received = AtomicU64::new(0);
    http_get(&url, 2, Some(file.path()), &received)
        .await
        .unwrap();
    assert_eq!(std::fs::read(file.path()).unwrap(), b"ok");
    assert_eq!(received.load(Ordering::Relaxed), 2);
}

/// A session started on a copy of Hotline's older than the version the last
/// daily check found is told, in a few words; one on the newest, or on the
/// person's own, is told nothing.
#[test]
fn a_session_on_a_copy_that_is_behind_is_told() {
    let root = tempfile::tempdir().unwrap();
    let copy = vendor_dir(root.path(), &AGY).join("1.5.27").join("agy");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&copy, b"x").unwrap();
    assert_eq!(behind_notice(root.path(), AGY.backend_id, &copy), None);
    std::fs::write(vendor_dir(root.path(), &AGY).join(LATEST), "\"1.5.28\"").unwrap();
    assert_eq!(
        behind_notice(root.path(), AGY.backend_id, &copy).as_deref(),
        Some("agy 1.5.28 is available")
    );
    assert_eq!(
        behind_notice(
            root.path(),
            AGY.backend_id,
            Path::new("/home/ada/.local/bin/agy")
        ),
        None
    );
    assert_eq!(behind_notice(root.path(), "claude-acp", &copy), None);
    std::fs::write(vendor_dir(root.path(), &AGY).join(LATEST), "\"1.5.27\"").unwrap();
    assert_eq!(behind_notice(root.path(), AGY.backend_id, &copy), None);
}

/// A network that never answers: a download that hangs.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "used only by tests that run on unix")
)]
struct Stalled;

#[async_trait]
impl Reach for Stalled {
    async fn get(
        &self,
        _url: &str,
        _most: u64,
        _into: Option<&Path>,
        _received: &AtomicU64,
    ) -> Result<Vec<u8>, &'static str> {
        std::future::pending().await
    }

    async fn signed(&self, _vendor: &Vendor, _program: &Path) -> Result<(), &'static str> {
        Ok(())
    }

    async fn version(&self, _vendor: &Vendor, _program: &Path) -> Option<String> {
        None
    }
}

/// A set-up whose request is dropped mid-download does not stay "Already
/// setting up": its running mark goes with it.
#[cfg(not(windows))]
#[tokio::test]
async fn a_setup_dropped_mid_download_is_not_left_running() {
    let root = tempfile::tempdir().unwrap();
    let setups = Setups::new(Arc::new(Stalled));
    let received = Arc::new(AtomicU64::new(0));
    lock(&setups.jobs).insert(AGY.id, Job::Running(received.clone()));
    let claimed = Claimed {
        vendor: &AGY,
        platform: platform(&AGY).unwrap(),
        received,
    };
    let finishing = setups.finish(root.path(), claimed);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), finishing)
            .await
            .is_err(),
        "the download hangs"
    );
    assert!(lock(&setups.jobs).get(AGY.id).is_none());
    assert_ne!(
        setups.status(root.path(), AGY.backend_id).unwrap().state,
        HarnessSetupState::Installing
    );
}
