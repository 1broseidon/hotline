//! A served desk gets its own certificate (`--tls letsencrypt`) from Pebble,
//! Let's Encrypt's test CA, run in a podman container: the order for an IP
//! address with the shortlived profile, the tls-alpn-01 challenge answered on
//! the desk's own listener, and the certificate it then serves to new
//! connections, checked against Pebble's root for that address.
//!
//! Opt-in, since it needs podman and Pebble's image:
//!
//!     podman pull ghcr.io/letsencrypt/pebble:2.10.3
//!     cargo nextest run -p hotline-core --run-ignored only -E 'test(own_certificate)'
//!
//! Pebble's validator dials the address in the order, so that address must
//! reach this machine's loopback from inside the container. On a Mac that is
//! the podman machine's host address, 192.168.127.254; elsewhere name it in
//! `HOTLINE_PEBBLE_HOST`.
use crate::common::until;
use hotline_core::credentials::MemoryStore;
use hotline_core::remote::{Remote, ServeOptions, letsencrypt::LetsEncrypt};
use std::net::IpAddr;
use std::process::Command;
use std::sync::Arc;
use tokio_rustls::rustls::{
    self,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};

const IMAGE: &str = "ghcr.io/letsencrypt/pebble:2.10.3";

/// The container, removed when the test ends however it ends.
struct Pebble(String);

impl Drop for Pebble {
    fn drop(&mut self) {
        let _ = Command::new("podman").args(["rm", "-f", &self.0]).output();
    }
}

fn podman(args: &[&str]) -> String {
    let out = Command::new("podman")
        .args(args)
        .output()
        .expect("podman is needed for this test");
    assert!(
        out.status.success(),
        "podman {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Where the container's `port` is published on this machine's loopback.
fn published(id: &str, port: u16) -> String {
    let line = podman(&["port", id, &format!("{port}/tcp")]);
    line.lines().next().unwrap().to_string()
}

#[tokio::test]
#[ignore = "needs podman and ghcr.io/letsencrypt/pebble:2.10.3"]
async fn a_served_desk_gets_its_own_certificate_for_its_address_over_tls_alpn() {
    let host: IpAddr = std::env::var("HOTLINE_PEBBLE_HOST")
        .ok()
        .or_else(|| cfg!(target_os = "macos").then(|| "192.168.127.254".into()))
        .expect("HOTLINE_PEBBLE_HOST names the address the container reaches this machine at")
        .parse()
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = listener.local_addr().unwrap();

    // Pebble's own configuration, with its validator's tls-alpn-01 port
    // where this desk listens, since only the test can know it.
    let config = tempfile::tempdir().unwrap();
    let settings = serde_json::json!({ "pebble": {
        "listenAddress": "0.0.0.0:14000",
        "managementListenAddress": "0.0.0.0:15000",
        "certificate": "test/certs/localhost/cert.pem",
        "privateKey": "test/certs/localhost/key.pem",
        "httpPort": 5002,
        "tlsPort": listen.port(),
        "ocspResponderURL": "",
        "externalAccountBindingRequired": false,
        "retryAfter": { "authz": 1, "order": 1 },
        "keyAlgorithm": "ecdsa",
        "profiles": {
            "default": { "description": "default", "validityPeriod": 7_776_000 },
            "shortlived": { "description": "six days", "validityPeriod": 518_400 },
        },
    }});
    std::fs::write(
        config.path().join("pebble.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let mount = format!("{}:/config:ro", config.path().display());
    let pebble = Pebble(podman(&[
        "run",
        "-d",
        "-p",
        "127.0.0.1::14000",
        "-p",
        "127.0.0.1::15000",
        "-v",
        &mount,
        "-e",
        "PEBBLE_VA_NOSLEEP=1",
        "-e",
        "PEBBLE_WFE_NONCEREJECT=0",
        IMAGE,
        "-config",
        "/config/pebble.json",
    ]));
    let api = published(&pebble.0, 14000);
    let management = published(&pebble.0, 15000);
    let minica = config.path().join("minica.pem");
    podman(&[
        "cp",
        &format!("{}:/test/certs/pebble.minica.pem", pebble.0),
        minica.to_str().unwrap(),
    ]);
    let http = reqwest::Client::builder()
        .no_proxy()
        .user_agent("hotline-test")
        .add_root_certificate(
            reqwest::Certificate::from_pem(&std::fs::read(&minica).unwrap()).unwrap(),
        )
        .build()
        .unwrap();
    let directory = format!("https://{api}/dir");
    let mut answered = false;
    // A real container starting: a real wait, polled.
    for _ in 0..600 {
        if http.get(&directory).send().await.is_ok() {
            answered = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(answered, "Pebble never answered at {directory}");

    // The root Pebble issues under, which the desk must find its chain
    // leads to before it keeps it, as it would the platform's roots.
    let issuing = http
        .get(format!("https://{management}/roots/0"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let issuers = config.path().join("issuers.pem");
    std::fs::write(&issuers, &issuing).unwrap();

    let root = tempfile::tempdir().unwrap();
    let remote = Remote::open_served_on(
        listener,
        root.path(),
        None,
        Arc::new(MemoryStore::default()),
        ServeOptions {
            listen,
            public_url: format!("https://{host}"),
            tls_cert: None,
            tls_key: None,
            letsencrypt: Some(LetsEncrypt {
                directory,
                root: Some(minica),
                issuers: Some(issuers),
                // Pebble's renewal information below calls the certificate
                // due at once; Let's Encrypt's two hours would hold the test
                // that long. That hold has its own unit test.
                fresh: std::time::Duration::ZERO,
            }),
            relay: true,
        },
    )
    .unwrap();
    remote.restore().await;
    let kept = root.path().join("letsencrypt").join("certificate.pem");
    until("Pebble issues the desk its certificate", || kept.exists()).await;

    // The chain the desk now serves to a new connection verifies against
    // Pebble's root for the address, as a phone's would against Let's Encrypt's.
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(issuing.as_bytes()).unwrap())
        .unwrap();
    let client = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let socket = tokio::net::TcpStream::connect(listen).await.unwrap();
    let stream = tokio_rustls::TlsConnector::from(Arc::new(client))
        .connect(ServerName::IpAddress(host.into()), socket)
        .await
        .expect("the desk serves Pebble's certificate for its address");
    let served = stream.get_ref().1.peer_certificates().unwrap()[0].to_vec();
    let pem = std::fs::read(&kept).unwrap();
    let leaf = CertificateDer::pem_slice_iter(&pem)
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(served, leaf.to_vec());

    // The shortlived profile: Pebble's six days, not its default ninety.
    let (_, parsed) = x509_parser::parse_x509_certificate(&leaf).unwrap();
    let validity = parsed.validity();
    let lasts = validity.not_after.timestamp() - validity.not_before.timestamp();
    assert!((518_000..=518_400).contains(&lasts), "{lasts} seconds");
    assert!(hotline_core::remote::letsencrypt::renewal(root.path()).is_none());

    // Renewal: Pebble's renewal information says the window has closed, as
    // Let's Encrypt's would for a certificate it is about to revoke. It
    // closes now, after the certificate began: a window that closed before
    // it began is for no certificate of this one's, and is set aside. The
    // desk asks again when it starts serving, renews by itself, and serves
    // the new certificate to the next connection.
    let now = chrono::Utc::now();
    let window = serde_json::json!({ "suggestedWindow": {
        "start": (now - chrono::Duration::minutes(2)).to_rfc3339(),
        "end": now.to_rfc3339(),
    }});
    let first = String::from_utf8(pem.clone()).unwrap();
    let set = http
        .post(format!("https://{management}/set-renewal-info/"))
        .json(&serde_json::json!({
            "Certificate": first,
            "ARIResponse": window.to_string(),
        }))
        .send()
        .await
        .unwrap();
    let status = set.status();
    assert!(
        status.is_success(),
        "{status}: {}",
        set.text().await.unwrap()
    );
    // The desk keeps to when renewal information said to ask again (an hour
    // at least), across restarts too; its record goes, as if that hour had
    // passed, so the restarted desk asks now.
    let asked = root.path().join("letsencrypt").join("ari.json");
    until("renewal information asked and kept", || asked.exists()).await;
    remote.configure(false, &listen.to_string()).await.unwrap();
    std::fs::remove_file(&asked).unwrap();
    remote.configure(true, &listen.to_string()).await.unwrap();
    until(
        "the desk renews inside the window its renewal information gave",
        || std::fs::read(&kept).is_ok_and(|now| now != pem),
    )
    .await;
    let renewed = std::fs::read(&kept).unwrap();
    let renewed = CertificateDer::pem_slice_iter(&renewed)
        .next()
        .unwrap()
        .unwrap();
    assert_ne!(renewed.to_vec(), leaf.to_vec());

    // Kept where only the desk's user can read it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root.path().join("letsencrypt")), 0o700);
        assert_eq!(mode(&kept), 0o600);
        assert_eq!(
            mode(&root.path().join("letsencrypt").join("account.json")),
            0o600
        );
    }
}
