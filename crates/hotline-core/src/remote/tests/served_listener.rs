use super::*;

#[tokio::test]
async fn served_listener_waits_for_exact_socket_and_has_no_legacy_routes() {
    let root = tempfile::tempdir().unwrap();
    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let listen = occupied.local_addr().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let options = ServeOptions {
        listen,
        public_url: format!("https://{listen}/room"),
        tls_cert: None,
        tls_key: None,
        letsencrypt: None,
        relay: true,
    };
    let remote =
        Remote::open_served_with_store(root.path(), Some(agents(&desk)), store, options.clone())
            .unwrap();
    assert!(!remote.status().enabled);
    tokio::time::timeout(ANSWER, remote.restore())
        .await
        .unwrap();
    assert!(!remote.status().enabled);
    assert!(remote.status().error.unwrap().contains("Waiting"));
    assert!(remote.configure(true, "0.0.0.0").await.is_err());
    assert!(remote.pairing_v2(DeviceRole::Owner).is_err());
    drop(occupied);
    tokio::time::timeout(ANSWER, async {
        while !remote.status().enabled {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(remote.status().host, listen.to_string());
    assert_eq!(
        remote.status().endpoint.as_deref(),
        Some(options.public_url.as_str())
    );
    let identity: Identity =
        serde_json::from_slice(&remote.identity.read().unwrap().unwrap()).unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_der(&identity.certificate).unwrap())
        .build()
        .unwrap();
    for path in ["/pair", "/pair/manual/start", "/pair/manual/finish"] {
        assert_eq!(
            http.post(format!("{}{path}", options.public_url))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    for path in ["/ws", "/computer/ada/ws", "/v2/pair"] {
        assert_eq!(
            http.get(format!("{}{path}", options.public_url))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    remote.configure(false, &listen.to_string()).await.unwrap();
    assert!(TcpStream::connect(listen).await.is_err());
}

#[test]
fn served_listen_validation_never_permits_wildcard_or_implicit_tls() {
    let mut options = ServeOptions {
        listen: "127.0.0.1:8788".parse().unwrap(),
        public_url: "https://desk.example/room".into(),
        tls_cert: None,
        tls_key: None,
        letsencrypt: None,
        relay: true,
    };
    assert!(options.validate().is_ok());
    for address in [
        "0.0.0.0:8788",
        "[::]:8788",
        "127.0.0.1:0",
        "[::ffff:127.0.0.1]:8788",
    ] {
        options.listen = address.parse().unwrap();
        assert!(options.validate().is_err(), "{address}");
    }
    options.listen = "127.0.0.1:8788".parse().unwrap();
    for url in [
        "http://desk.example",
        "https://user:password@desk.example",
        "https://desk.example/?token=x",
        "https://desk.example/#secret",
    ] {
        options.public_url = url.into();
        assert!(options.validate().is_err(), "{url}");
    }
    options.public_url = "https://desk.example".into();
    options.tls_cert = Some("cert.pem".into());
    assert!(options.validate().is_err());
}

#[test]
fn lets_encrypt_is_refused_at_startup_where_its_validator_could_never_reach_the_desk() {
    let mut options = ServeOptions {
        listen: "10.0.0.5:9443".parse().unwrap(),
        public_url: "https://203.0.113.5".into(),
        tls_cert: None,
        tls_key: None,
        letsencrypt: Some(super::super::letsencrypt::LetsEncrypt::production()),
        relay: true,
    };
    // Port 443 outside, whatever the desk listens on behind a mapping.
    for url in [
        "https://203.0.113.5",
        "https://203.0.113.5:443/room",
        "https://desk.example.com",
    ] {
        options.public_url = url.into();
        assert_eq!(options.validate(), Ok(()), "{url}");
    }
    for url in [
        "https://203.0.113.5:9443",
        "https://desk.example.com:8443/room",
    ] {
        options.public_url = url.into();
        let refused = options.validate().unwrap_err();
        assert!(refused.contains("only checks port 443"), "{url}: {refused}");
    }
    options.public_url = "https://203.0.113.5".into();
    options.tls_cert = Some("cert.pem".into());
    options.tls_key = Some("key.pem".into());
    assert!(
        options
            .validate()
            .unwrap_err()
            .contains("no certificate files")
    );
}

#[tokio::test]
async fn served_listener_uses_supplied_pem_certificate_and_key() {
    let root = tempfile::tempdir().unwrap();
    let listener = loopback();
    let listen = listener.local_addr().unwrap();
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let cert_path = root.path().join("cert.pem");
    let key_path = root.path().join("key.pem");
    fs::write(&cert_path, cert.cert.pem()).unwrap();
    fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let options = ServeOptions {
        listen,
        public_url: format!("https://{listen}"),
        tls_cert: Some(cert_path),
        tls_key: Some(key_path),
        letsencrypt: None,
        relay: true,
    };
    let remote = Remote::open_served_on(
        listener,
        root.path(),
        Some(agents(&desk)),
        store,
        options.clone(),
    )
    .unwrap();
    remote.restore().await;
    tokio::time::timeout(ANSWER, async {
        while !remote.status().enabled {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(reqwest::Certificate::from_der(cert.cert.der()).unwrap())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{}/v2/pair", options.public_url))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(
        remote.identity.read().unwrap().is_none(),
        "supplied TLS must not create an unrelated self-signed identity"
    );
    assert!(remote.noise_identity.read().unwrap().is_some());
    remote.configure(false, &listen.to_string()).await.unwrap();
}

/// Let's Encrypt renews an IP address's certificate every few days; the
/// desk hands the new one to the next connection without a restart.
#[tokio::test]
async fn served_listener_serves_a_renewed_pem_pair_without_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let listener = loopback();
    let listen = listener.local_addr().unwrap();
    let cert_path = root.path().join("fullchain.pem");
    let key_path = root.path().join("privkey.pem");
    let put = |pair: &rcgen::CertifiedKey<rcgen::KeyPair>, seconds: u64| {
        for (path, pem) in [
            (&cert_path, pair.cert.pem()),
            (&key_path, pair.signing_key.serialize_pem()),
        ] {
            fs::write(path, pem).unwrap();
            // Set, so the change does not depend on the filesystem's clock.
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
                .unwrap();
        }
    };
    let first = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    put(&first, 1_000);
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let options = ServeOptions {
        listen,
        public_url: format!("https://{listen}"),
        tls_cert: Some(cert_path.clone()),
        tls_key: Some(key_path.clone()),
        letsencrypt: None,
        relay: true,
    };
    let remote = Remote::open_served_on(
        listener,
        root.path(),
        Some(agents(&desk)),
        store,
        options.clone(),
    )
    .unwrap();
    remote.restore().await;
    tokio::time::timeout(ANSWER, async {
        while !remote.status().enabled {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // A fresh client each time, so no pooled connection hides a handshake.
    let reaches = |trusted: &rcgen::CertifiedKey<rcgen::KeyPair>| {
        let client = reqwest::Client::builder()
            .no_proxy()
            .add_root_certificate(reqwest::Certificate::from_der(trusted.cert.der()).unwrap())
            .build()
            .unwrap();
        let url = format!("{}/v2/pair", options.public_url);
        async move { client.get(url).send().await.is_ok() }
    };
    assert!(reaches(&first).await);
    let renewed = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    put(&renewed, 2_000);
    assert!(reaches(&renewed).await, "the renewed pair is served");
    assert!(!reaches(&first).await, "the old pair is not");
    // A broken replacement leaves the renewed pair in place.
    fs::write(&key_path, "not a key").unwrap();
    assert!(reaches(&renewed).await);
    remote.configure(false, &listen.to_string()).await.unwrap();
}

#[tokio::test]
async fn a_failed_start_at_boot_keeps_the_saved_intent_and_the_next_boot_tries_again() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(Desk::open_with_store(root.path(), store.clone()).unwrap());
    let listener = loopback();
    fs::write(
        root.path().join("remote.json"),
        json!({"desktopId": Uuid::new_v4(), "host": network::ALL, "port": listener.local_addr().unwrap().port(), "enabled": true, "grants": []}).to_string(),
    )
    .unwrap();
    let remote = Remote::open_on(listener, root.path(), agents(&desk), store.clone()).unwrap();
    // The socket is taken, as when the last process still holds it.
    let held = remote.bound.as_ref().unwrap().listen().await.unwrap();
    remote.restore().await;
    assert!(!remote.status().enabled);
    assert!(remote.status().error.is_some());
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(root.path().join("remote.json")).unwrap()).unwrap();
    assert_eq!(
        saved["enabled"], true,
        "a failed start is not a choice to turn off"
    );
    // A deliberate disable still saves off.
    drop(held);
    remote.restore().await;
    assert!(remote.status().enabled, "{:?}", remote.status().error);
    remote.configure(false, network::ALL).await.unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(root.path().join("remote.json")).unwrap()).unwrap();
    assert_eq!(saved["enabled"], false);
}
