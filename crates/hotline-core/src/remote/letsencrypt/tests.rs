use super::*;
use rcgen::{CertificateParams, IsCa, KeyPair};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{self, pki_types::ServerName},
};

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

#[test]
fn only_an_address_or_name_the_internet_reaches_can_ask_lets_encrypt() {
    for public in [
        "https://203.0.114.5",
        "https://8.8.8.8/room",
        "https://[2606:4700::1111]",
        "https://desk.example.com",
        "https://desk.example.com.",
    ] {
        assert_eq!(check_public(public), Ok(()), "{public}");
    }
    for private in [
        "https://10.0.0.5",
        "https://172.16.1.1",
        "https://192.168.1.10",
        "https://100.64.0.1",
        "https://127.0.0.1",
        "https://169.254.1.1",
        "https://192.0.2.10",
        "https://0.1.2.3",
        "https://[::1]",
        "https://[fd00::1]",
        "https://[fe80::1]",
        "https://[2001:db8::1]",
        "https://[::ffff:10.0.0.1]",
        "https://desk",
        "https://desk.local",
        "https://desk.lan",
        "https://desk.home.arpa",
        "https://desk.example",
    ] {
        let refused = check_public(private).unwrap_err();
        assert!(refused.contains("--tls self"), "{private}: {refused}");
    }
}

#[test]
fn an_address_gets_the_shortlived_profile_and_is_named_in_reverse_dns_for_sni() {
    let v4 = Name::of("https://203.0.113.5").unwrap();
    assert_eq!(v4.profile(), Some("shortlived"));
    assert_eq!(
        v4.identifier(),
        Identifier::Ip("203.0.113.5".parse().unwrap())
    );
    assert_eq!(v4.validator_sni(), "5.113.0.203.in-addr.arpa");
    // RFC 8738 §6's own example.
    let v6 = Name::of("https://[2001:db8::1]:443/room").unwrap();
    assert_eq!(
        v6.validator_sni(),
        "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
    );
    let name = Name::of("https://Desk.Example.COM/room").unwrap();
    assert_eq!(name.profile(), None);
    assert_eq!(
        name.identifier(),
        Identifier::Dns("desk.example.com".into())
    );
    assert_eq!(name.validator_sni(), "desk.example.com");
}

/// A client that takes any certificate and any signature, as a validator
/// checks what it is shown itself. rustls's own checks would refuse the
/// challenge certificate for its critical acmeIdentifier extension, which
/// RFC 8737 makes critical so that ordinary clients do just that.
#[derive(Debug)]
struct Shown;

impl rustls::client::danger::ServerCertVerifier for Shown {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// One handshake as a client offering `alpn` and naming `sni`: the leaf it
/// was shown and the protocol agreed, or the handshake's error. Beside it,
/// whether the listener kept the connection to serve.
async fn handshake(
    tls: &TlsAcceptor,
    challenge: Option<Arc<rustls::ServerConfig>>,
    sni: &str,
    alpn: &[&[u8]],
) -> (Result<(Vec<u8>, Option<Vec<u8>>), String>, bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let tls = tls.clone();
    let served = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        super::super::server::accept(socket, &tls, challenge)
            .await
            .is_some()
    });
    let mut config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Shown))
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
    let socket = TcpStream::connect(address).await.unwrap();
    let connected = TlsConnector::from(Arc::new(config))
        .connect(ServerName::try_from(sni.to_string()).unwrap(), socket)
        .await;
    let shown = connected
        .map(|stream| {
            let (_, connection) = stream.get_ref();
            (
                connection.peer_certificates().unwrap()[0].to_vec(),
                connection.alpn_protocol().map(<[u8]>::to_vec),
            )
        })
        .map_err(|error| error.to_string());
    (shown, served.await.unwrap())
}

#[tokio::test]
async fn a_validator_gets_the_challenge_certificate_and_every_other_client_the_desks_own() {
    let own = rcgen::generate_simple_self_signed(vec!["203.0.113.5".into()]).unwrap();
    let own_der = own.cert.der().to_vec();
    let tls = super::super::server::tls(&super::super::Identity {
        hosts: vec!["203.0.113.5".into()],
        certificate: own_der.clone(),
        key: own.signing_key.serialize_der(),
    })
    .unwrap();
    let challenges = Arc::new(Challenges::default());
    let challenge = challenge_config(challenges.clone(), provider()).unwrap();
    let name = Name::of("https://203.0.113.5").unwrap();
    let sni = name.validator_sni();
    let certificate = challenge_certificate(&name, &[7; 32], &provider()).unwrap();
    let challenge_der = certificate.end_entity_cert().unwrap().to_vec();
    let answering = challenges.answer(&sni, certificate);

    // The validator: acme-tls/1 alone, and the address's reverse name,
    // with or without the root's dot. It is shown the challenge certificate,
    // agrees on the protocol, and the listener keeps nothing to serve.
    for asked in [sni.clone(), format!("{sni}."), sni.to_uppercase()] {
        let (shown, served) = handshake(&tls, Some(challenge.clone()), &asked, &[ACME_TLS]).await;
        let (leaf, protocol) = shown.unwrap();
        assert_eq!(leaf, challenge_der, "{asked}");
        assert_eq!(protocol.as_deref(), Some(ACME_TLS));
        assert!(!served);
    }
    // A validator for a name with no challenge on offer is refused.
    let (shown, served) = handshake(
        &tls,
        Some(challenge.clone()),
        "6.113.0.203.in-addr.arpa",
        &[ACME_TLS],
    )
    .await;
    assert!(shown.is_err());
    assert!(!served);
    // Ordinary clients, with no protocol, the usual ones, or acme-tls/1 among
    // others, are shown the desk's own certificate, agree on no protocol,
    // and are served, as on a listener with no challenges at all.
    let ordinary: [&[&[u8]]; 3] = [&[], &[b"h2", b"http/1.1"], &[ACME_TLS, b"http/1.1"]];
    for alpn in ordinary {
        for challenge in [Some(challenge.clone()), None] {
            let (shown, served) = handshake(&tls, challenge, &sni, alpn).await;
            let (leaf, protocol) = shown.unwrap();
            assert_eq!(leaf, own_der);
            assert_eq!(protocol, None);
            assert!(served);
        }
    }
    // Once the try is over the challenge is withdrawn.
    drop(answering);
    let (shown, _) = handshake(&tls, Some(challenge), &sni, &[ACME_TLS]).await;
    assert!(shown.is_err());
}

#[test]
fn a_challenge_certificate_names_only_the_address_and_carries_the_critical_digest() {
    let name = Name::of("https://203.0.113.5").unwrap();
    let digest = [9; 32];
    let certificate = challenge_certificate(&name, &digest, &provider()).unwrap();
    let der = certificate.end_entity_cert().unwrap().to_vec();
    let (_, parsed) = x509_parser::parse_x509_certificate(&der).unwrap();
    let names = parsed.subject_alternative_name().unwrap().unwrap();
    assert_eq!(
        names.value.general_names,
        [x509_parser::extensions::GeneralName::IPAddress(
            &[203, 0, 113, 5][..]
        )]
    );
    let acme = parsed
        .iter_extensions()
        .find(|extension| extension.oid.to_id_string() == "1.3.6.1.5.5.7.1.31")
        .unwrap();
    assert!(acme.critical);
    // An OCTET STRING of the 32-byte digest.
    assert_eq!(acme.value[..2], [0x04, 32]);
    assert_eq!(acme.value[2..], digest);
}

fn held(from: SystemTime, hours: u64) -> Held {
    Held {
        not_before: from,
        not_after: from + Duration::from_hours(hours),
        id: None,
    }
}

#[test]
fn the_schedule_goes_from_none_to_issued_to_due_and_backs_off_failures_until_one_succeeds() {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let mut schedule = Schedule::new(0.5);
    // No certificate: at once.
    assert_eq!(schedule.due(start, None, None), start);
    // Issued for 160 hours: without ARI, at half its life.
    let issued = held(start, 160);
    assert_eq!(
        schedule.due(start, Some(&issued), None),
        start + Duration::from_hours(80)
    );
    // With ARI, at the schedule's own point in the window it suggests.
    let window = (
        start + Duration::from_hours(100),
        start + Duration::from_hours(110),
    );
    assert_eq!(
        schedule.due(start, Some(&issued), Some(window)),
        start + Duration::from_hours(105)
    );
    // A window already open, or past, is due now.
    let later = start + Duration::from_hours(106);
    assert!(schedule.due(later, Some(&issued), Some(window)) <= later);

    // Failures: five minutes, then twice as long each time, up to an hour,
    // and each wait at most half shortened by its jitter. The same failure
    // is said once; a different one is said again.
    let port = Failure::new("closed", CHECK_PORT, "connection refused");
    let reached = Failure::new("unreachable", CHECK_LOG, "dns");
    let mut now = later;
    let mut said = Vec::new();
    for (failure, jitter, wait) in [
        (&port, 0.0, 5),
        (&port, 1.0, 5),
        (&port, 0.0, 20),
        (&reached, 0.0, 40),
        (&reached, 0.0, 60),
        (&port, 0.5, 45),
        (&port, 0.0, 60),
    ] {
        said.push(schedule.failed(failure, now, jitter));
        let retry = schedule.retry.unwrap();
        assert_eq!(retry, now + Duration::from_mins(wait), "{wait}");
        // While failing, the retry time is what is due, certificate or not.
        assert_eq!(schedule.due(now, Some(&issued), Some(window)), retry);
        assert_eq!(schedule.due(now, None, None), retry);
        now = retry;
    }
    // jitter 1.0 halves the second wait, ten minutes, to five.
    assert_eq!(said, [true, false, false, true, false, true, false]);
    // Recovery: a new certificate starts the schedule over.
    schedule.succeeded(0.0);
    assert_eq!(schedule.failures, 0);
    assert_eq!(schedule.retry, None);
    let renewed = held(now, 160);
    assert_eq!(
        schedule.due(now, Some(&renewed), None),
        now + Duration::from_hours(80)
    );
    assert_eq!(schedule.due(now, Some(&renewed), Some(window)), window.0);
}

#[test]
fn failures_say_what_to_check_in_plain_words() {
    let problem = |kind: &str| Problem {
        r#type: Some(format!("urn:ietf:params:acme:error:{kind}")),
        detail: Some("details".into()),
        status: Some(400),
        subproblems: Vec::new(),
    };
    for kind in ["connection", "tls", "unauthorized", "incorrectResponse"] {
        let failure = Failure::from_problem(&problem(kind));
        assert_eq!(failure.check, CHECK_PORT, "{kind}");
        assert!(failure.what.contains("port 443"), "{kind}");
    }
    assert!(
        Failure::from_problem(&problem("rateLimited"))
            .what
            .contains("rate limit")
    );
    assert_eq!(
        Failure::from_problem(&problem("badNonceOrOther")).check,
        CHECK_LOG
    );
}

#[test]
fn a_held_certificate_gives_its_dates_and_its_ari_id() {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca.key_identifier_method = rcgen::KeyIdMethod::PreSpecified(vec![0xaa, 0xbb, 0xcc]);
    let issuer = rcgen::Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec!["203.0.113.5".into()]).unwrap();
    params.use_authority_key_identifier_extension = true;
    params.serial_number = Some(vec![0x01, 0x02, 0x03].into());
    let from = SystemTime::UNIX_EPOCH + Duration::from_secs(1_900_000_000);
    params.not_before = from.into();
    params.not_after = (from + Duration::from_hours(160)).into();
    let leaf = params.signed_by(&key, &issuer).unwrap();
    let held = Held::parse(leaf.der()).unwrap();
    assert_eq!(held.not_before, from);
    assert_eq!(held.not_after, from + Duration::from_hours(160));
    // RFC 9773 §4.1: base64url of the key identifier, a dot, base64url of the serial.
    assert_eq!(held.id.unwrap().to_string(), "qrvM.AQID");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(CERTIFICATE);
    fs::write(&path, format!("{}{}", leaf.pem(), key.serialize_pem())).unwrap();
    assert!(Held::read(&path, from).is_some());
    // One that has run out is as good as none: it is replaced, not renewed.
    assert!(Held::read(&path, from + Duration::from_hours(161)).is_none());
    assert!(Held::read(&dir.path().join("missing.pem"), from).is_none());
}

#[cfg(unix)]
#[test]
fn what_lets_encrypt_gives_is_kept_where_only_the_desks_user_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    // A directory left open by someone else is closed again.
    fs::create_dir(root.path().join(DIRECTORY)).unwrap();
    fs::set_permissions(
        root.path().join(DIRECTORY),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let renewer = Renewer::new(
        LetsEncrypt::production(),
        "https://203.0.113.5",
        root.path(),
        Arc::default(),
        provider(),
    )
    .unwrap();
    assert_eq!(mode(&renewer.dir), 0o700);
    // Each file is written whole by renaming a private temporary into place.
    atomic_write(&renewer.certificate(), b"pair").unwrap();
    assert_eq!(mode(&renewer.certificate()), 0o600);
    // A link where the directory should be is refused, not followed.
    let elsewhere = tempfile::tempdir().unwrap();
    let linked = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), linked.path().join(DIRECTORY)).unwrap();
    assert!(
        Renewer::new(
            LetsEncrypt::production(),
            "https://203.0.113.5",
            linked.path(),
            Arc::default(),
            provider(),
        )
        .is_err()
    );
}

#[test]
fn status_reads_the_last_failure_until_a_renewal_clears_it() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(renewal(root.path()), None);
    fs::create_dir(root.path().join(DIRECTORY)).unwrap();
    let failing = Renewal {
        problem: "Let's Encrypt could not check this server on port 443".into(),
        check: CHECK_PORT.into(),
        retry: "2026-12-17T15:00:00+00:00".into(),
    };
    fs::write(
        root.path().join(DIRECTORY).join(RENEWAL),
        serde_json::to_vec(&failing).unwrap(),
    )
    .unwrap();
    assert_eq!(renewal(root.path()), Some(failing));
}
