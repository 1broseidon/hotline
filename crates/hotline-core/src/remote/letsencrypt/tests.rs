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
    // Judged as the installer judges them: a name's case and final dot are
    // no part of it, and an IPv4 address written as IPv6 is that address.
    for private in [
        "https://DESK.LOCAL.",
        "https://Desk.Home.Arpa",
        "https://[::FFFF:10.0.0.1]",
        "https://[FD00::1]",
    ] {
        assert!(check_public(private).is_err(), "{private}");
    }
    let mapped = check_public("https://[::ffff:5.6.7.8]").unwrap_err();
    assert!(mapped.contains("https://5.6.7.8"), "{mapped}");
    assert!(Name::of("https://[::ffff:5.6.7.8]").is_err());
    assert_eq!(
        Name::of("https://DESK.Example.com.").unwrap(),
        Name::Dns("desk.example.com".into())
    );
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
        received: None,
        serial: String::new(),
    }
}

#[test]
fn the_schedule_goes_from_none_to_issued_to_due_and_backs_off_failures_until_one_succeeds() {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let mut schedule = Schedule::new(0.5, Duration::ZERO);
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
    // and each wait lengthened by up to half again by its jitter, never
    // shortened. The same failure is said once; a different one is said again.
    let port = Failure::new("closed", CHECK_PORT, "connection refused");
    let reached = Failure::new("unreachable", CHECK_LOG, "dns");
    let mut now = later;
    let mut said = Vec::new();
    for (failure, jitter, wait) in [
        (&port, 0.0, 5),
        (&port, 1.0, 15),
        (&port, 0.0, 20),
        (&reached, 0.0, 40),
        (&reached, 0.0, 60),
        (&port, 0.5, 75),
        (&port, 0.0, 60),
        (&port, 1.0, 90),
    ] {
        said.push(schedule.failed(failure, now, jitter, None));
        let retry = schedule.retry.unwrap();
        assert_eq!(retry, now + Duration::from_mins(wait), "{wait}");
        // While failing, the retry time is what is due, certificate or not.
        assert_eq!(schedule.due(now, Some(&issued), Some(window)), retry);
        assert_eq!(schedule.due(now, None, None), retry);
        now = retry;
    }
    assert_eq!(said, [true, false, false, true, false, true, false, false]);
    // Recovery: a new certificate starts the schedule over.
    schedule.succeeded(0.0);
    assert_eq!(schedule.failures, 0);
    assert_eq!(schedule.retry, None);
    let renewed = held(now, 160);
    assert_eq!(
        schedule.due(now, Some(&renewed), None),
        now + Duration::from_hours(80)
    );
    let ahead = (
        now + Duration::from_hours(90),
        now + Duration::from_hours(100),
    );
    assert_eq!(schedule.due(now, Some(&renewed), Some(ahead)), ahead.0);
}

/// Never fewer than five minutes between tries, so never five failed
/// validations in an hour, Let's Encrypt's limit for one address, whatever
/// the jitter: the first five tries span at least 75 minutes.
#[test]
fn jitter_only_ever_lengthens_a_wait() {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let failure = Failure::new("closed", CHECK_PORT, "refused");
    for jitter in [0.0, 0.25, 0.999, 1.0, -3.0, 7.0] {
        let mut schedule = Schedule::new(0.5, Duration::ZERO);
        let mut now = start;
        for _ in 0..4 {
            schedule.failed(&failure, now, jitter, None);
            now = schedule.retry.unwrap();
        }
        assert!(now - Duration::from_mins(75) >= start, "{jitter}");
        let mut schedule = Schedule::new(0.5, Duration::ZERO);
        schedule.failed(&failure, start, jitter, None);
        let wait = schedule.retry.unwrap().duration_since(start).unwrap();
        assert!(
            wait >= FIRST_RETRY && wait <= FIRST_RETRY * 3 / 2,
            "{jitter}"
        );
    }
}

#[test]
fn an_unsafe_window_is_set_aside_and_a_certificate_just_issued_is_never_ordered_again_at_once() {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let hours = Duration::from_hours;
    let issued = held(start, 160);
    let half = start + hours(80);
    let latest = start + hours(128);
    let schedule = Schedule::new(0.5, Duration::ZERO);
    let now = start + hours(1);
    // Ends before it opens; closed before the certificate began; opens in
    // the last fifth of its life, or after it: half its life, as with none.
    for unsafe_window in [
        (start + hours(100), start + hours(90)),
        (start - hours(10), start - hours(1)),
        (start - hours(10), start),
        (latest, latest + hours(10)),
        (start + hours(200), start + hours(300)),
    ] {
        assert_eq!(schedule.due(now, Some(&issued), Some(unsafe_window)), half);
    }
    // One that runs into the last fifth is cut short at its start.
    let late = (start + hours(120), start + hours(160));
    assert_eq!(
        schedule.due(now, Some(&issued), Some(late)),
        start + hours(124)
    );
    // One that has closed within the certificate's life is the server
    // asking for a renewal now.
    let closed = (start + hours(2), start + hours(3));
    let later = start + hours(10);
    assert!(schedule.due(later, Some(&issued), Some(closed)) <= later);
    // A certificate just issued is kept for `fresh` first, so one that
    // arrives already inside its window is not ordered again straight away.
    let fresh = Schedule::new(0.5, hours(2));
    let arrived = held(now, 160);
    let open = (now - hours(1), now + hours(1));
    assert_eq!(fresh.due(now, Some(&arrived), Some(open)), now + hours(2));
    let closed = (now + Duration::from_secs(1), now + Duration::from_secs(2));
    assert_eq!(fresh.due(now, Some(&arrived), Some(closed)), now + hours(2));
    // One dated far back, already past half its life when it arrives, is
    // kept for `fresh` from when it arrived, not from its notBefore.
    let mut backdated = held(now - hours(100), 160);
    backdated.received = Some(now);
    assert_eq!(fresh.due(now, Some(&backdated), None), now + hours(2));
    assert_eq!(fresh.due(now, Some(&backdated), Some(open)), now + hours(2));
    // A retry is held to it too.
    let mut retrying = Schedule::new(0.5, hours(2));
    retrying.retry = Some(now + Duration::from_mins(5));
    assert_eq!(retrying.due(now, Some(&arrived), None), now + hours(2));
    // A retry of setting up the account is no order: the certificate is
    // due when it would be without it.
    let failure = Failure::new("Let's Encrypt could not be reached", BY_ITSELF, "down");
    let mut setting_up = Schedule::new(0.5, hours(2));
    setting_up.failed_at(&failure, now, 0.0, None, true);
    assert_eq!(setting_up.setup_retry, Some(now + FIRST_RETRY));
    assert_eq!(setting_up.retry, None);
    assert_eq!(setting_up.due(now, Some(&arrived), None), now + hours(80));
    // And it never moves an order's retry: not sooner, not later, and not
    // away once the account is set up.
    let order = retrying.retry;
    retrying.failed_at(&failure, now, 0.0, Some(now + hours(30)), true);
    assert_eq!(retrying.retry, order);
    assert_eq!(retrying.setup_retry, Some(now + hours(30)));
    retrying.set_up();
    assert_eq!(retrying.setup_retry, None);
    assert_eq!(retrying.retry, order);
}

#[test]
fn a_retry_time_and_the_failures_before_it_outlast_a_restart() {
    let now = SystemTime::now();
    let at = |time: SystemTime| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339();
    let renewal = |retry: String, failures| Renewal {
        problem: "Let's Encrypt's rate limit was reached".into(),
        check: BY_ITSELF.into(),
        retry,
        failures,
        setup: false,
        order_retry: None,
        setup_retry: None,
    };
    let later = now + Duration::from_hours(3);
    let restored = Schedule::restore(Some(&renewal(at(later), 4)), now, 0.5, Duration::ZERO);
    // Kept to whole seconds, as RFC 3339 keeps it.
    let kept = restored.retry.unwrap();
    assert!(kept.duration_since(later).unwrap_or_else(|e| e.duration()) < Duration::from_secs(1));
    assert_eq!(restored.failures, 4);
    // Due then, certificate or not.
    assert_eq!(restored.due(now, None, None), kept);
    // A time already past is not kept to; one absurdly far is cut to a week.
    let past = Schedule::restore(
        Some(&renewal(at(now - Duration::from_hours(1)), 2)),
        now,
        0.5,
        Duration::ZERO,
    );
    assert_eq!(past.retry, None);
    assert_eq!(past.failures, 2);
    let far = Schedule::restore(
        Some(&renewal(at(now + Duration::from_hours(24 * 365)), 1)),
        now,
        0.5,
        Duration::ZERO,
    );
    assert_eq!(far.retry, Some(now + LONGEST_HINT));
    // An older renewal.json, without failures, still reads.
    let old: Renewal =
        serde_json::from_str(r#"{"problem":"p","check":"c","retry":"2026-12-17T15:00:00+00:00"}"#)
            .unwrap();
    assert_eq!(old.failures, 0);
}

#[test]
fn a_retry_after_later_than_the_backoff_is_kept_to() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let limited = Failure::new("Let's Encrypt's rate limit was reached", BY_ITSELF, "429");
    let mut schedule = Schedule::new(0.5, Duration::ZERO);
    schedule.failed(&limited, now, 0.0, Some(now + Duration::from_hours(3)));
    assert_eq!(schedule.retry, Some(now + Duration::from_hours(3)));
    // A sooner one never shortens the backoff; a far one is cut to a week.
    schedule.failed(&limited, now, 0.0, Some(now + Duration::from_secs(1)));
    assert_eq!(schedule.retry, Some(now + Duration::from_mins(10)));
    schedule.failed(
        &limited,
        now,
        0.0,
        Some(now + Duration::from_hours(24 * 30)),
    );
    assert_eq!(schedule.retry, Some(now + LONGEST_HINT));
    // Retry-After in seconds or as an HTTP date; anything else is none.
    let header = |value: &str| {
        let mut headers = http::HeaderMap::new();
        headers.insert(http::header::RETRY_AFTER, value.parse().unwrap());
        retry_after(&headers, now)
    };
    assert_eq!(header("3600"), Some(now + Duration::from_hours(1)));
    assert_eq!(
        header("Wed, 21 Oct 2015 07:28:00 GMT"),
        Some(SystemTime::from(
            chrono::DateTime::parse_from_rfc3339("2015-10-21T07:28:00Z").unwrap()
        ))
    );
    assert_eq!(header("soon"), None);
}

#[test]
fn only_a_refusal_of_the_replacement_itself_is_ordered_again_without_it() {
    let problem = |kind: &str, status: u16, detail: &str| {
        instant_acme::Error::Api(Problem {
            r#type: Some(format!("urn:ietf:params:acme:error:{kind}")),
            detail: Some(detail.into()),
            status: Some(status),
            subproblems: Vec::new(),
        })
    };
    assert!(replacement_refused(&instant_acme::Error::Unsupported(
        "ARI"
    )));
    assert!(replacement_refused(&problem(
        "alreadyReplaced",
        409,
        "already replaced"
    )));
    assert!(replacement_refused(&problem(
        "malformed",
        400,
        "unable to find the replaced certificate"
    )));
    for kept in [
        problem("rateLimited", 429, "too many new orders"),
        problem("serverInternal", 500, "boom"),
        problem("malformed", 400, "bad identifier"),
        problem("badNonce", 400, "nonce"),
        instant_acme::Error::Other("connection reset".into()),
        instant_acme::Error::Other("replaces field mismatch".into()),
    ] {
        assert!(!replacement_refused(&kept), "{kept}");
    }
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
    // A new one is made 0700 as it is made, not opened up and closed after.
    let fresh = tempfile::tempdir().unwrap();
    let made = fresh.path().join(DIRECTORY);
    private_directory(&made).unwrap();
    assert_eq!(mode(&made), 0o700);
    // A file where the directory should be is refused.
    let filed = tempfile::tempdir().unwrap();
    fs::write(filed.path().join(DIRECTORY), b"").unwrap();
    assert!(private_directory(&filed.path().join(DIRECTORY)).is_err());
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
        failures: 1,
        setup: false,
        order_retry: None,
        setup_retry: None,
    };
    fs::write(
        root.path().join(DIRECTORY).join(RENEWAL),
        serde_json::to_vec(&failing).unwrap(),
    )
    .unwrap();
    assert_eq!(renewal(root.path()), Some(failing));
}

// -- A faked ACME server, in process ------------------------------------------
//
// Enough of RFC 8555 for one order of one IP address, answered without a
// network, so a test can make Let's Encrypt refuse, stall, lose an answer or
// send back a certificate the desk must not keep.

mod fake {
    use super::*;
    use base64::Engine as _;
    use http_body_util::Full;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(super) const BASE: &str = "https://acme.test";
    pub(super) const HOST: &str = "203.0.113.5";

    /// How the faked server answers an order.
    pub(super) enum Refusal {
        /// A problem document: status, ACME error type, detail, Retry-After seconds.
        Problem(u16, &'static str, &'static str, Option<u64>),
        /// The connection drops with no answer, as a lost one would.
        Lost,
    }

    /// The public key a CSR names, for a test CA to certify.
    pub(super) struct CsrKey(Vec<u8>);

    impl rcgen::PublicKeyData for CsrKey {
        fn der_bytes(&self) -> &[u8] {
            &self.0
        }
        fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
            &rcgen::PKCS_ECDSA_P384_SHA384
        }
    }

    type Issue = Box<dyn Fn(&CsrKey) -> String + Send + Sync>;
    type Refuse = Box<dyn Fn(usize, bool) -> Option<Refusal> + Send + Sync>;

    pub(super) struct Fake {
        /// ARI's window; none for a server without renewal information.
        pub ari: Option<(SystemTime, SystemTime)>,
        pub stall_ari: bool,
        pub stall_challenge: bool,
        pub huge_directory: bool,
        /// The directory's headers come, and its body never ends.
        pub endless_directory: bool,
        /// Registering an account is rate limited, with this Retry-After.
        pub account_limited: Option<u64>,
        /// ARI answers this many times, then fails with a server error.
        pub ari_answers: Option<usize>,
        /// ARI is rate limited, with a Retry-After of six hours.
        pub ari_limited: bool,
        /// Every answer's Retry-After, whatever it would have been.
        pub retry_after: Option<&'static str>,
        /// The directory fails with a server error.
        pub directory_down: bool,
        /// The nth order (from 0), and whether it names what it replaces.
        pub refuse: Refuse,
        pub issue: Issue,
        pub challenges: Arc<Challenges>,
        /// What was asked, in order.
        pub log: Mutex<Vec<String>>,
        finalized: AtomicBool,
        csr: Mutex<Option<Vec<u8>>>,
    }

    pub(super) enum Step {
        Reply(Answer),
        Stall,
        Lost,
    }

    fn reply(status: u16, body: impl Into<Bytes>, headers: &[(&str, String)]) -> Step {
        let mut builder = http::Response::builder()
            .status(status)
            .header("Replay-Nonce", "nonce");
        for (name, value) in headers {
            builder = builder.header(*name, value);
        }
        Step::Reply(
            builder
                .body(
                    Full::new(body.into())
                        .map_err(|never| match never {})
                        .boxed_unsync(),
                )
                .unwrap(),
        )
    }

    fn json(status: u16, value: &serde_json::Value, headers: &[(&str, String)]) -> Step {
        reply(status, serde_json::to_vec(value).unwrap(), headers)
    }

    fn rfc3339(time: SystemTime) -> String {
        chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339()
    }

    impl Fake {
        pub(super) fn new(issue: Issue) -> Self {
            Self {
                ari: None,
                stall_ari: false,
                stall_challenge: false,
                huge_directory: false,
                endless_directory: false,
                account_limited: None,
                ari_answers: None,
                ari_limited: false,
                retry_after: None,
                directory_down: false,
                refuse: Box::new(|_, _| None),
                issue,
                challenges: Arc::default(),
                log: Mutex::default(),
                finalized: AtomicBool::new(false),
                csr: Mutex::default(),
            }
        }

        pub(super) fn asked(&self, what: &str) -> usize {
            lock(&self.log)
                .iter()
                .filter(|line| line.starts_with(what))
                .count()
        }

        fn order(&self, replaces: Option<&serde_json::Value>) -> serde_json::Value {
            let finalized = self.finalized.load(Ordering::SeqCst);
            let mut order = serde_json::json!({
                "status": if finalized { "valid" } else { "ready" },
                "identifiers": [{"type": "ip", "value": HOST}],
                "authorizations": [format!("{BASE}/authz/1")],
                "finalize": format!("{BASE}/finalize/1"),
            });
            if finalized {
                order["certificate"] = format!("{BASE}/cert/1").into();
            }
            if let Some(replaces) = replaces {
                order["replaces"] = replaces.clone();
            }
            order
        }

        fn answer(&self, method: &http::Method, path: &str, body: &[u8]) -> Step {
            let payload = serde_json::from_slice::<serde_json::Value>(body)
                .ok()
                .and_then(|jws| jws["payload"].as_str().map(str::to_owned))
                .and_then(|payload| {
                    base64::engine::general_purpose::URL_SAFE_NO_PAD
                        .decode(payload)
                        .ok()
                })
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .unwrap_or_default();
            match (method.as_str(), path) {
                ("GET", "/dir") => {
                    lock(&self.log).push("directory".into());
                    if self.directory_down {
                        return json(
                            503,
                            &serde_json::json!({
                                "type": "urn:ietf:params:acme:error:serverInternal",
                                "detail": "down",
                            }),
                            &[],
                        );
                    }
                    if self.huge_directory {
                        return reply(200, vec![b' '; ANSWER_LIMIT + 1], &[]);
                    }
                    if self.endless_directory {
                        let endless =
                            http_body_util::StreamBody::new(futures_util::stream::pending::<
                                Result<hyper::body::Frame<Bytes>, BoxError>,
                            >());
                        return Step::Reply(
                            http::Response::builder()
                                .status(200)
                                .header("Content-Type", "application/json")
                                .body(endless.boxed_unsync())
                                .unwrap(),
                        );
                    }
                    let mut directory = serde_json::json!({
                        "newNonce": format!("{BASE}/nonce"),
                        "newAccount": format!("{BASE}/account"),
                        "newOrder": format!("{BASE}/order"),
                    });
                    if self.ari.is_some() || self.stall_ari || self.ari_limited {
                        directory["renewalInfo"] = format!("{BASE}/ari").into();
                    }
                    json(200, &directory, &[])
                }
                ("HEAD", "/nonce") => reply(200, Bytes::new(), &[]),
                ("POST", "/account") => {
                    lock(&self.log).push("newAccount".into());
                    if let Some(after) = self.account_limited {
                        return json(
                            429,
                            &serde_json::json!({
                                "type": "urn:ietf:params:acme:error:rateLimited",
                                "detail": "too many new accounts",
                                "status": 429,
                            }),
                            &[("Retry-After", after.to_string())],
                        );
                    }
                    json(
                        201,
                        &serde_json::json!({"status": "valid"}),
                        &[("Location", format!("{BASE}/acct/1"))],
                    )
                }
                ("POST", "/order") => {
                    let replaces = payload.get("replaces");
                    let n = self.asked("newOrder");
                    lock(&self.log).push(
                        if replaces.is_some() {
                            "newOrder replaces"
                        } else {
                            "newOrder"
                        }
                        .into(),
                    );
                    match (self.refuse)(n, replaces.is_some()) {
                        Some(Refusal::Lost) => Step::Lost,
                        Some(Refusal::Problem(status, kind, detail, after)) => {
                            let headers: Vec<_> = after
                                .map(|seconds| ("Retry-After", seconds.to_string()))
                                .into_iter()
                                .collect();
                            json(
                                status,
                                &serde_json::json!({
                                    "type": format!("urn:ietf:params:acme:error:{kind}"),
                                    "detail": detail,
                                    "status": status,
                                }),
                                &headers,
                            )
                        }
                        None => {
                            let mut order = self.order(replaces);
                            order["status"] = "pending".into();
                            json(201, &order, &[("Location", format!("{BASE}/order/1"))])
                        }
                    }
                }
                ("POST", "/order/1") => json(200, &self.order(None), &[]),
                ("POST", "/authz/1") => json(
                    200,
                    &serde_json::json!({
                        "status": "pending",
                        "identifier": {"type": "ip", "value": HOST},
                        "challenges": [{
                            "type": "tls-alpn-01",
                            "url": format!("{BASE}/chall/1"),
                            "token": "token",
                            "status": "pending",
                        }],
                    }),
                    &[],
                ),
                ("POST", "/chall/1") => {
                    lock(&self.log)
                        .push(format!("challenge offered={}", self.challenges.offered()));
                    if self.stall_challenge {
                        return Step::Stall;
                    }
                    json(
                        200,
                        &serde_json::json!({
                            "type": "tls-alpn-01",
                            "url": format!("{BASE}/chall/1"),
                            "token": "token",
                            "status": "processing",
                        }),
                        &[],
                    )
                }
                ("POST", "/finalize/1") => {
                    let csr = payload["csr"]
                        .as_str()
                        .and_then(|csr| {
                            base64::engine::general_purpose::URL_SAFE_NO_PAD
                                .decode(csr)
                                .ok()
                        })
                        .unwrap();
                    *lock(&self.csr) = Some(csr);
                    self.finalized.store(true, Ordering::SeqCst);
                    json(200, &self.order(None), &[])
                }
                ("POST", "/cert/1") => {
                    let der = lock(&self.csr).clone().unwrap();
                    let (_, csr) =
                        <x509_parser::certification_request::X509CertificationRequest as x509_parser::prelude::FromDer<_>>::from_der(
                            &der,
                        )
                        .unwrap();
                    let key = CsrKey(
                        csr.certification_request_info
                            .subject_pki
                            .subject_public_key
                            .data
                            .to_vec(),
                    );
                    reply(200, (self.issue)(&key), &[])
                }
                ("GET", ari) if ari.starts_with("/ari/") => {
                    let asked = self.asked("ari");
                    lock(&self.log).push("ari".into());
                    if self.stall_ari {
                        return Step::Stall;
                    }
                    if self.ari_limited {
                        return json(
                            429,
                            &serde_json::json!({
                                "type": "urn:ietf:params:acme:error:rateLimited",
                                "detail": "too many renewal information requests",
                                "status": 429,
                            }),
                            &[("Retry-After", "21600".into())],
                        );
                    }
                    if self.ari_answers.is_some_and(|answers| asked >= answers) {
                        return json(
                            500,
                            &serde_json::json!({
                                "type": "urn:ietf:params:acme:error:serverInternal",
                                "detail": "renewal information is unavailable",
                                "status": 500,
                            }),
                            &[],
                        );
                    }
                    let (start, end) = self.ari.unwrap();
                    json(
                        200,
                        &serde_json::json!({"suggestedWindow": {
                            "start": rfc3339(start),
                            "end": rfc3339(end),
                        }}),
                        &[("Retry-After", "21600".into())],
                    )
                }
                _ => json(
                    404,
                    &serde_json::json!({"type": "urn:ietf:params:acme:error:malformed", "detail": path}),
                    &[],
                ),
            }
        }
    }

    pub(super) struct Client(pub Arc<Fake>);

    impl Transport for Client {
        fn send(&self, request: http::Request<BodyWrapper<Bytes>>) -> Sending {
            let fake = self.0.clone();
            Box::pin(async move {
                let (parts, body) = request.into_parts();
                let body = body
                    .collect()
                    .await
                    .map(http_body_util::Collected::to_bytes)
                    .unwrap_or_default();
                match fake.answer(&parts.method, parts.uri.path(), &body) {
                    Step::Reply(mut answer) => {
                        if let Some(after) = fake.retry_after {
                            answer.headers_mut().insert(
                                http::header::RETRY_AFTER,
                                http::HeaderValue::from_static(after),
                            );
                        }
                        Ok(answer)
                    }
                    Step::Stall => std::future::pending().await,
                    Step::Lost => Err("connection reset by peer".into()),
                }
            })
        }
    }

    /// A test CA whose certificates carry an authority key identifier, so
    /// they have an ARI id.
    pub(super) struct Ca(rcgen::Issuer<'static, KeyPair>, String);

    impl Ca {
        pub(super) fn new() -> Self {
            let key = KeyPair::generate().unwrap();
            let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
            params.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            params.key_identifier_method = rcgen::KeyIdMethod::PreSpecified(vec![0xaa, 0xbb, 0xcc]);
            params
                .distinguished_name
                .push(rcgen::DnType::CommonName, "Test CA");
            let root = params.self_signed(&key).unwrap().pem();
            Self(rcgen::Issuer::new(params, key), root)
        }

        /// This CA's root, which `renewer` then trusts for what it issues.
        pub(super) fn trusted_by(&self, renewer: &mut Renewer) {
            let path = renewer.dir.join("issuers.pem");
            fs::write(&path, &self.1).unwrap();
            renewer.acme.issuers = Some(path);
        }

        /// A certificate for `names` and `key`, valid from `from` for `hours`.
        pub(super) fn certify(
            &self,
            key: &impl rcgen::PublicKeyData,
            names: &[&str],
            from: SystemTime,
            hours: u64,
        ) -> String {
            let mut params = CertificateParams::new(
                names
                    .iter()
                    .map(|name| (*name).to_string())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            params.use_authority_key_identifier_extension = true;
            params.serial_number = Some(random_fraction().to_bits().to_be_bytes().to_vec().into());
            params.not_before = from.into();
            params.not_after = (from + Duration::from_hours(hours)).into();
            params.signed_by(key, &self.0).unwrap().pem()
        }

        /// A chain and its key in one PEM, as the desk keeps them.
        pub(super) fn pair(&self, names: &[&str], from: SystemTime, hours: u64) -> String {
            let key = KeyPair::generate().unwrap();
            format!(
                "{}{}",
                self.certify(&key, names, from, hours),
                key.serialize_pem()
            )
        }
    }

    pub(super) fn renewer(root: &Path, fake: &Arc<Fake>) -> Renewer {
        let mut renewer = Renewer::new(
            LetsEncrypt {
                directory: format!("{BASE}/dir"),
                root: None,
                issuers: None,
                fresh: Duration::ZERO,
            },
            &format!("https://{HOST}"),
            root,
            fake.challenges.clone(),
            provider(),
        )
        .unwrap();
        renewer.transport = Some(Arc::new(Client(fake.clone())));
        renewer
    }
}

use fake::{BASE, Ca, Fake, HOST, Refusal};

fn hour_ago() -> SystemTime {
    SystemTime::now() - Duration::from_hours(1)
}

/// The desk's good certificate, kept, and what the renewer makes of it.
fn keep_good(renewer: &mut Renewer, ca: &Ca, from: SystemTime) -> (Vec<u8>, Held) {
    ca.trusted_by(renewer);
    let good = ca.pair(&[HOST], from, 160);
    atomic_write(&renewer.certificate(), good.as_bytes()).unwrap();
    let held = renewer
        .held(SystemTime::now())
        .expect("the good pair is usable");
    assert!(held.id.is_some());
    // Received when its file was written, which is held against renewing.
    assert!(held.received.is_some());
    (good.into_bytes(), held)
}

#[tokio::test(start_paused = true)]
async fn what_lets_encrypt_sends_is_kept_only_once_it_can_be_served() {
    type Make = fn(&Ca, &fake::CsrKey) -> String;
    let cases: [(&str, Make, &str); 8] = [
        (
            "another address",
            |ca, key| ca.certify(key, &["198.51.100.7"], hour_ago(), 160),
            "is for 198.51.100.7, not",
        ),
        (
            "an address beside it",
            |ca, key| ca.certify(key, &[HOST, "desk.example.com"], hour_ago(), 160),
            "desk.example.com",
        ),
        (
            "another key",
            |ca, _| ca.certify(&KeyPair::generate().unwrap(), &[HOST], hour_ago(), 160),
            "does not go with its key",
        ),
        // A certificate for the host and the key that goes with it, in the
        // answer itself: never taken in place of the key this desk made.
        (
            "its own key beside it",
            |ca, _| ca.pair(&[HOST], hour_ago(), 160),
            "beside its certificates",
        ),
        (
            "from a CA nobody trusts",
            |_, key| Ca::new().certify(key, &[HOST], hour_ago(), 160),
            "does not lead to a trusted root",
        ),
        // Larger than the desk reads back, though well under what one
        // answer may hold: never written, so never refused on the next read.
        (
            "too large to read back",
            |ca, key| {
                let filler = ca.certify(
                    &KeyPair::generate().unwrap(),
                    &["filler.example"],
                    hour_ago(),
                    160,
                );
                let mut chain = ca.certify(key, &[HOST], hour_ago(), 160);
                // Counted as the desk keeps it, one line feed a line: rcgen ends
                // its lines with CRLF on Windows, which the desk does not keep.
                while chain.replace("\r\n", "\n").len() <= 1 << 16 {
                    chain.push_str(&filler);
                }
                assert!(chain.len() < ANSWER_LIMIT);
                chain
            },
            "more than the 65536 this server reads",
        ),
        (
            "expired",
            |ca, key| {
                ca.certify(
                    key,
                    &[HOST],
                    SystemTime::now() - Duration::from_hours(200),
                    160,
                )
            },
            "expired at",
        ),
        (
            "not valid yet",
            |ca, key| {
                ca.certify(
                    key,
                    &[HOST],
                    SystemTime::now() + Duration::from_hours(24),
                    160,
                )
            },
            "is not valid until",
        ),
    ];
    for (case, make, said) in cases {
        let root = tempfile::tempdir().unwrap();
        let ca = Arc::new(Ca::new());
        let issuing = ca.clone();
        let fake = Arc::new(Fake::new(Box::new(move |key| make(&issuing, key))));
        let mut renewer = fake::renewer(root.path(), &fake);
        let (good, held) = keep_good(&mut renewer, &ca, hour_ago());
        let failure = renewer.attempt(&mut None, Some(&held)).await.unwrap_err();
        assert_eq!(
            failure.what, "Let's Encrypt sent a certificate this server cannot use",
            "{case}: {failure:?}"
        );
        assert!(failure.detail.contains(said), "{case}: {failure:?}");
        // The good pair stays, and is what the desk, restarted, still holds.
        assert_eq!(fs::read(renewer.certificate()).unwrap(), good, "{case}");
        assert!(renewer.held(SystemTime::now()).is_some(), "{case}");
        let mut restarted = fake::renewer(root.path(), &fake);
        assert!(restarted.held(SystemTime::now()).is_some(), "{case}");
    }
    // What can be served replaces the good one, as a renewal does.
    let root = tempfile::tempdir().unwrap();
    let ca = Arc::new(Ca::new());
    let issuing = ca.clone();
    let mut fake = Fake::new(Box::new(move |key| {
        issuing.certify(key, &[HOST], hour_ago(), 160)
    }));
    fake.ari = Some((hour_ago(), SystemTime::now()));
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    let (good, held) = keep_good(&mut renewer, &ca, hour_ago());
    renewer.attempt(&mut None, Some(&held)).await.unwrap();
    assert_ne!(fs::read(renewer.certificate()).unwrap(), good);
    assert!(renewer.held(SystemTime::now()).is_some());
    assert_eq!(fake.asked("newOrder replaces"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_kept_certificate_that_cannot_be_served_is_as_good_as_none() {
    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let fake = Arc::new(Fake::new(Box::new(|_| String::new())));
    let mut renewer = fake::renewer(root.path(), &fake);
    let now = SystemTime::now();
    let other_key = KeyPair::generate().unwrap();
    let key = KeyPair::generate().unwrap();
    for (case, pem) in [
        // The public URL's host changed from what the certificate names.
        (
            "another address",
            ca.pair(&["198.51.100.7"], hour_ago(), 160),
        ),
        (
            "expired",
            ca.pair(&[HOST], now - Duration::from_hours(200), 160),
        ),
        (
            "another key",
            format!(
                "{}{}",
                ca.certify(&key, &[HOST], hour_ago(), 160),
                other_key.serialize_pem()
            ),
        ),
        (
            "damaged",
            ca.pair(&[HOST], hour_ago(), 160)[..300].to_string(),
        ),
    ] {
        atomic_write(&renewer.certificate(), pem.as_bytes()).unwrap();
        assert!(renewer.held(now).is_none(), "{case}");
    }
    #[cfg(unix)]
    {
        // Through a link, or open to others: refused, never read.
        use std::os::unix::fs::PermissionsExt;
        let good = ca.pair(&[HOST], hour_ago(), 160);
        let elsewhere = root.path().join("elsewhere.pem");
        fs::write(&elsewhere, &good).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_file(renewer.certificate()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, renewer.certificate()).unwrap();
        assert!(renewer.held(now).is_none(), "linked");
        fs::remove_file(renewer.certificate()).unwrap();
        fs::write(renewer.certificate(), &good).unwrap();
        fs::set_permissions(renewer.certificate(), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(renewer.held(now).is_none(), "open to others");
        fs::set_permissions(renewer.certificate(), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(renewer.held(now).is_some(), "the same file, private");
    }
}

#[tokio::test(start_paused = true)]
async fn a_rate_limit_or_a_lost_answer_on_a_replacement_orders_nothing_more() {
    type Case = (&'static str, fn() -> Refusal, &'static str);
    let refusals: [Case; 3] = [
        (
            "rate limited",
            || Refusal::Problem(429, "rateLimited", "too many new orders", Some(3600)),
            "Let's Encrypt's rate limit was reached",
        ),
        (
            "server error",
            || {
                Refusal::Problem(
                    500,
                    "serverInternal",
                    "the order may or may not stand",
                    None,
                )
            },
            "Let's Encrypt refused the request",
        ),
        (
            "lost",
            || Refusal::Lost,
            "Let's Encrypt could not be reached",
        ),
    ];
    for (case, refusal, what) in refusals {
        let root = tempfile::tempdir().unwrap();
        let ca = Ca::new();
        let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
        fake.ari = Some((hour_ago(), SystemTime::now()));
        fake.refuse = Box::new(move |_, _| Some(refusal()));
        let fake = Arc::new(fake);
        let mut renewer = fake::renewer(root.path(), &fake);
        let (good, held) = keep_good(&mut renewer, &ca, hour_ago());
        let before = SystemTime::now();
        let failure = renewer.attempt(&mut None, Some(&held)).await.unwrap_err();
        assert_eq!(failure.what, what, "{case}");
        assert_eq!(fake.asked("newOrder"), 1, "{case}: {:?}", lock(&fake.log));
        assert_eq!(fake.asked("newOrder replaces"), 1, "{case}");
        assert_eq!(fs::read(renewer.certificate()).unwrap(), good, "{case}");
        // The rate limit's Retry-After is what the schedule keeps to.
        let hint = lock(&renewer.hint).take();
        if case == "rate limited" {
            let hint = hint.unwrap();
            assert!(hint >= before + Duration::from_secs(3599), "{case}");
            let mut schedule = Schedule::new(0.5, Duration::ZERO);
            schedule.failed(&failure, before, 0.0, Some(hint));
            assert_eq!(schedule.retry, Some(hint));
        } else {
            assert_eq!(hint, None, "{case}");
        }
    }
    // Only Let's Encrypt saying it will not take the replacement is asked
    // again without it.
    let root = tempfile::tempdir().unwrap();
    let ca = Arc::new(Ca::new());
    let issuing = ca.clone();
    let mut fake = Fake::new(Box::new(move |key| {
        issuing.certify(key, &[HOST], hour_ago(), 160)
    }));
    fake.ari = Some((hour_ago(), SystemTime::now()));
    fake.refuse = Box::new(|n, replaces| {
        (n == 0 && replaces).then_some(Refusal::Problem(
            409,
            "alreadyReplaced",
            "the certificate is already replaced",
            None,
        ))
    });
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    let (_, held) = keep_good(&mut renewer, &ca, hour_ago());
    renewer.attempt(&mut None, Some(&held)).await.unwrap();
    assert_eq!(
        *lock(&fake.log)
            .iter()
            .filter(|line| line.starts_with("newOrder"))
            .collect::<Vec<_>>(),
        ["newOrder replaces", "newOrder"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_stalled_try_or_renewal_information_has_a_deadline_and_withdraws_its_challenge() {
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.stall_challenge = true;
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    // One request that never answers is ended at REQUEST_WAIT, and the
    // challenge withdrawn with the try.
    let failure = renewer.attempt(&mut None, None).await.unwrap_err();
    assert!(
        failure.detail.contains("no whole answer within 60 seconds"),
        "{failure:?}"
    );
    assert_eq!(fake.challenges.offered(), 0);
    // A try whose requests each answer in time but which runs on is ended
    // by its own deadline (here shorter than one request's, to stall it).
    renewer.try_wait = Duration::from_secs(20);
    let started = tokio::time::Instant::now();
    let failure = renewer.attempt(&mut None, None).await.unwrap_err();
    assert_eq!(failure.what, "Let's Encrypt did not finish in time");
    assert!(
        failure
            .detail
            .contains("the try took longer than 20 seconds"),
        "{failure:?}"
    );
    assert!(started.elapsed() >= renewer.try_wait);
    // The challenge was on offer while Let's Encrypt was being asked, and
    // is withdrawn with the try.
    assert_eq!(
        fake.asked("challenge offered=1"),
        2,
        "{:?}",
        lock(&fake.log)
    );
    assert_eq!(fake.challenges.offered(), 0);
    assert!(!renewer.certificate().exists());

    // An answer whose headers come but whose body never ends has the same
    // deadline: the whole answer, not its start.
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.endless_directory = true;
    let fake = Arc::new(fake);
    let renewer = fake::renewer(root.path(), &fake);
    let started = tokio::time::Instant::now();
    let failure = renewer.attempt(&mut None, None).await.unwrap_err();
    assert!(
        failure.detail.contains("no whole answer within 60 seconds"),
        "{failure:?}"
    );
    assert!(started.elapsed() >= REQUEST_WAIT);

    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.stall_ari = true;
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    let (_, held) = keep_good(&mut renewer, &ca, hour_ago());
    let started = tokio::time::Instant::now();
    let failure = renewer.renewal_window(&mut None, &held).await.unwrap_err();
    assert!(
        failure.detail.contains("renewal information"),
        "{failure:?}"
    );
    assert!(started.elapsed() >= ARI_WAIT && started.elapsed() < TRY_WAIT);
    assert_eq!(fake.asked("ari"), 1);
}

#[tokio::test(start_paused = true)]
async fn an_answer_larger_than_any_lets_encrypt_sends_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.huge_directory = true;
    let fake = Arc::new(fake);
    let renewer = fake::renewer(root.path(), &fake);
    let failure = renewer.account(&mut None).await.err().unwrap();
    assert!(failure.detail.contains("length limit"), "{failure:?}");
    assert_eq!(fake.asked("newAccount"), 0);
}

#[tokio::test(start_paused = true)]
async fn a_saved_account_for_another_acme_server_is_never_used() {
    let root = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::new(Box::new(|_| panic!("nothing is issued"))));
    let renewer = fake::renewer(root.path(), &fake);
    let path = renewer.dir.join(ACCOUNT);
    atomic_write(
        &path,
        br#"{"id":"https://staging.test/acct/9","key_pkcs8":"AAAA","directory":"https://staging.test/dir"}"#,
    )
    .unwrap();
    renewer.account(&mut None).await.unwrap();
    assert_eq!(fake.asked("newAccount"), 1);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["directory"], format!("{BASE}/dir"));
    assert_eq!(saved["id"], format!("{BASE}/acct/1"));
    // The account now saved for this server is used as it is.
    renewer.account(&mut None).await.unwrap();
    assert_eq!(fake.asked("newAccount"), 1);
    #[cfg(unix)]
    {
        // One others could have changed is refused, not used.
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let failure = renewer.account(&mut None).await.err().unwrap();
        assert!(
            failure.detail.contains("not this user's alone"),
            "{failure:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_kept_file_is_read_only_as_a_small_private_regular_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept");
    fs::write(&path, b"{}").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(read_kept(&path, 16, true).unwrap(), b"{}");
    // Larger than the limit.
    assert!(read_kept(&path, 1, true).is_err());
    // Open to others: refused for the server, read for `hotline status`.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(read_kept(&path, 16, true).is_err());
    assert!(read_kept(&path, 16, false).is_ok());
    // A link, or a directory.
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(read_kept(&link, 16, false).is_err());
    assert!(read_kept(dir.path(), 16, false).is_err());
}

/// Waits, in real time, for `done`.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what} never happened");
}

#[tokio::test]
async fn a_rate_limited_renewal_waits_its_retry_after_across_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let rate_limited = || {
        let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
        fake.ari = Some((SystemTime::now() - Duration::from_hours(2), hour_ago()));
        fake.refuse = Box::new(|_, _| {
            Some(Refusal::Problem(
                429,
                "rateLimited",
                "too many new orders",
                Some(3600),
            ))
        });
        Arc::new(fake)
    };
    // A certificate past the window its renewal information gives: due now.
    let fake = rate_limited();
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(
        &mut renewer,
        &ca,
        SystemTime::now() - Duration::from_hours(100),
    );
    let renewal_path = renewer.dir.join(RENEWAL);
    let cancel = CancellationToken::new();
    let started = SystemTime::now();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("the rate limit is recorded", || renewal_path.exists()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(fake.asked("newOrder"), 1, "{:?}", lock(&fake.log));
    let renewal: Renewal = serde_json::from_slice(&fs::read(&renewal_path).unwrap()).unwrap();
    assert_eq!(renewal.failures, 1);
    let retry = SystemTime::from(chrono::DateTime::parse_from_rfc3339(&renewal.retry).unwrap());
    assert!(retry >= started + Duration::from_secs(3599), "{renewal:?}");

    // A restart keeps to it: nothing is asked of Let's Encrypt before then.
    let fake = rate_limited();
    let renewer = fake::renewer(root.path(), &fake);
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    cancel.cancel();
    running.await.unwrap();
    assert!(lock(&fake.log).is_empty(), "{:?}", lock(&fake.log));

    // Without that record the same start asks at once.
    fs::remove_file(&renewal_path).unwrap();
    let fake = rate_limited();
    let renewer = fake::renewer(root.path(), &fake);
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("a new order", || fake.asked("newOrder") == 1).await;
    cancel.cancel();
    running.await.unwrap();
}

#[tokio::test]
async fn an_orders_retry_outlasts_a_directory_that_fails_and_recovers_across_restarts() {
    // A certificate due now, no account set up yet, and an order's retry
    // still to come: hours away, then two seconds.
    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let fake_with = |down: bool| {
        let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
        fake.ari = Some((SystemTime::now() - Duration::from_hours(2), hour_ago()));
        fake.directory_down = down;
        fake.refuse = Box::new(|_, _| {
            Some(Refusal::Problem(
                429,
                "rateLimited",
                "too many new orders",
                Some(3600),
            ))
        });
        Arc::new(fake)
    };
    let at = |time: SystemTime| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339();
    let record = |order: SystemTime| Renewal {
        problem: "Let's Encrypt's rate limit was reached".into(),
        check: BY_ITSELF.into(),
        retry: at(order),
        failures: 1,
        setup: false,
        order_retry: Some(at(order)),
        setup_retry: None,
    };
    let fake = fake_with(true);
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(
        &mut renewer,
        &ca,
        SystemTime::now() - Duration::from_hours(100),
    );
    let renewal_path = renewer.dir.join(RENEWAL);
    let hours = record(SystemTime::now() + Duration::from_hours(3));
    let kept = serde_json::to_vec(&hours).unwrap();
    atomic_write(&renewal_path, &kept).unwrap();
    // Hours left: with the directory down, then back, nothing is asked of
    // Let's Encrypt, not even its directory, and the retry stays as it was.
    for down in [true, false] {
        let fake = fake_with(down);
        let renewer = fake::renewer(root.path(), &fake);
        let cancel = CancellationToken::new();
        let running = tokio::spawn(renewer.run(cancel.clone()));
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel();
        running.await.unwrap();
        assert!(lock(&fake.log).is_empty(), "{:?}", lock(&fake.log));
        assert_eq!(fs::read(&renewal_path).unwrap(), kept, "{down}");
    }
    // Two seconds left, the directory down: nothing until then; after it,
    // setting up the account fails, and its retry leaves the order's be.
    let order = SystemTime::now() + Duration::from_secs(2);
    atomic_write(&renewal_path, &serde_json::to_vec(&record(order)).unwrap()).unwrap();
    let fake = fake_with(true);
    let renewer = fake::renewer(root.path(), &fake);
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(lock(&fake.log).is_empty(), "{:?}", lock(&fake.log));
    until("the directory asked", || fake.asked("directory") == 1).await;
    until("the setup failure kept", || {
        fs::read(&renewal_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Renewal>(&bytes).ok())
            .is_some_and(|renewal| renewal.setup_retry.is_some())
    })
    .await;
    cancel.cancel();
    running.await.unwrap();
    assert!(SystemTime::now() >= order);
    assert_eq!(fake.asked("newOrder"), 0, "{:?}", lock(&fake.log));
    let renewal: Renewal = serde_json::from_slice(&fs::read(&renewal_path).unwrap()).unwrap();
    assert_eq!(renewal.order_retry, Some(at(order)), "{renewal:?}");
    assert!(renewal.setup, "{renewal:?}");
    assert_eq!(renewal.failures, 2);
    // Back up, its setup retry a second away: the account is set up, and
    // the order, long due, is made then.
    let mut renewal = renewal;
    renewal.setup_retry = Some(at(SystemTime::now() + Duration::from_secs(1)));
    atomic_write(&renewal_path, &serde_json::to_vec(&renewal).unwrap()).unwrap();
    let fake = fake_with(false);
    let renewer = fake::renewer(root.path(), &fake);
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("an order", || fake.asked("newOrder") == 1).await;
    cancel.cancel();
    running.await.unwrap();
    let log = lock(&fake.log).clone();
    assert_eq!(
        log.first().map(String::as_str),
        Some("directory"),
        "{log:?}"
    );
    assert_eq!(fake.asked("newAccount"), 1, "{log:?}");
}

#[tokio::test(start_paused = true)]
async fn a_retry_after_longer_than_time_can_hold_is_kept_to_a_week() {
    // On a rate limit: kept as the retry hint, a week at most.
    let root = tempfile::tempdir().unwrap();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.retry_after = Some("18446744073709551615");
    fake.refuse = Box::new(|_, _| {
        Some(Refusal::Problem(
            429,
            "rateLimited",
            "too many new orders",
            None,
        ))
    });
    let fake = Arc::new(fake);
    let renewer = fake::renewer(root.path(), &fake);
    let failure = renewer.attempt(&mut None, None).await.unwrap_err();
    assert_eq!(failure.what, "Let's Encrypt's rate limit was reached");
    let hint = lock(&renewer.hint).unwrap();
    let week = SystemTime::now() + LONGEST_HINT;
    assert!(
        hint <= week && hint + Duration::from_secs(60) >= week,
        "{hint:?}"
    );

    // On renewal information and every answer of a try that succeeds:
    // instant-acme reads them too, and is never handed one to overflow on.
    let root = tempfile::tempdir().unwrap();
    let ca = Arc::new(Ca::new());
    let issuing = ca.clone();
    let mut fake = Fake::new(Box::new(move |key| {
        issuing.certify(key, &[HOST], hour_ago(), 160)
    }));
    fake.ari = Some((hour_ago(), SystemTime::now()));
    fake.retry_after = Some("99999999999999999999");
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    let (_, held) = keep_good(&mut renewer, &ca, hour_ago());
    let (_, again) = renewer
        .renewal_window(&mut None, &held)
        .await
        .unwrap()
        .unwrap();
    assert!(again <= LONGEST_HINT, "{again:?}");
    renewer.attempt(&mut None, Some(&held)).await.unwrap();

    let mut headers = http::HeaderMap::new();
    let now = SystemTime::now();
    for (said, kept) in [
        ("18446744073709551615", Some(LONGEST_HINT.as_secs())),
        ("99999999999999999999", Some(LONGEST_HINT.as_secs())),
        ("120", Some(120)),
        (
            "Fri, 31 Dec 9999 23:59:59 GMT",
            Some(LONGEST_HINT.as_secs()),
        ),
        ("soon", None),
    ] {
        headers.insert(http::header::RETRY_AFTER, said.parse().unwrap());
        normalise_retry_after(&mut headers, now);
        let left = headers
            .get(http::header::RETRY_AFTER)
            .map(|value| value.to_str().unwrap().parse::<u64>().unwrap());
        assert_eq!(left, kept, "{said}");
    }
}

#[tokio::test]
async fn an_account_that_cannot_be_set_up_is_a_failed_try_and_waits_like_one() {
    // A certificate past half its life, so due at once, and an account that
    // is rate limited while renewal information is asked for.
    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is issued")));
    fake.ari = Some((hour_ago(), SystemTime::now()));
    fake.account_limited = Some(3600);
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(
        &mut renewer,
        &ca,
        SystemTime::now() - Duration::from_hours(100),
    );
    let renewal_path = renewer.dir.join(RENEWAL);
    let started = SystemTime::now();
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("the failure is recorded", || renewal_path.exists()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.cancel();
    running.await.unwrap();
    // Asked once, and not again by the order that would have followed.
    assert_eq!(fake.asked("newAccount"), 1, "{:?}", lock(&fake.log));
    assert_eq!(fake.asked("newOrder"), 0, "{:?}", lock(&fake.log));
    let renewal: Renewal = serde_json::from_slice(&fs::read(&renewal_path).unwrap()).unwrap();
    assert_eq!(renewal.failures, 1);
    assert!(renewal.setup, "{renewal:?}");
    let retry = SystemTime::from(chrono::DateTime::parse_from_rfc3339(&renewal.retry).unwrap());
    assert!(retry >= started + Duration::from_secs(3599), "{renewal:?}");
}

#[tokio::test]
async fn when_to_ask_renewal_information_again_holds_across_a_wake_and_a_restart() {
    // Rate limited with six hours to wait, and the certificate due by half
    // its life in two seconds: ordered then, without asking again first.
    let root = tempfile::tempdir().unwrap();
    let ca = Arc::new(Ca::new());
    let issuing = ca.clone();
    let mut fake = Fake::new(Box::new(move |key| {
        issuing.certify(key, &[HOST], hour_ago(), 160)
    }));
    fake.ari_limited = true;
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(
        &mut renewer,
        &ca,
        SystemTime::now() - Duration::from_hours(80) + Duration::from_secs(2),
    );
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("a renewal at half its life", || fake.asked("newOrder") == 1).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(fake.asked("ari"), 1, "{:?}", lock(&fake.log));

    // An early window it gave is kept to across a restart, and it is not
    // asked again before its Retry-After (six hours) to do so.
    let root = tempfile::tempdir().unwrap();
    let ca = Arc::new(Ca::new());
    let issuing = ca.clone();
    let mut fake = Fake::new(Box::new(move |key| {
        issuing.certify(key, &[HOST], hour_ago(), 160)
    }));
    let soon = SystemTime::now() + Duration::from_secs(2);
    fake.ari = Some((soon, soon + Duration::from_millis(500)));
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(&mut renewer, &ca, hour_ago());
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("renewal information asked", || fake.asked("ari") == 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(fake.asked("newOrder"), 0);
    let mut restarted = fake::renewer(root.path(), &fake);
    ca.trusted_by(&mut restarted);
    let cancel = CancellationToken::new();
    let running = tokio::spawn(restarted.run(cancel.clone()));
    until("a renewal in the window ARI gave", || {
        fake.asked("newOrder") == 1
    })
    .await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(fake.asked("ari"), 1, "{:?}", lock(&fake.log));
}

#[tokio::test]
async fn an_account_set_up_again_goes_back_to_the_schedule_and_orders_nothing_early() {
    // A restart after setting up the account failed, its retry a second
    // away, with a certificate months from due.
    let root = tempfile::tempdir().unwrap();
    let ca = Ca::new();
    let mut fake = Fake::new(Box::new(|_| panic!("nothing is due")));
    let far = SystemTime::now() + Duration::from_hours(100);
    fake.ari = Some((far, far + Duration::from_hours(1)));
    let fake = Arc::new(fake);
    let mut renewer = fake::renewer(root.path(), &fake);
    keep_good(&mut renewer, &ca, hour_ago());
    let renewal_path = renewer.dir.join(RENEWAL);
    let at = |time: SystemTime| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339();
    let record = Renewal {
        problem: "Let's Encrypt's rate limit was reached".into(),
        check: BY_ITSELF.into(),
        retry: at(SystemTime::now() + Duration::from_secs(1)),
        failures: 1,
        setup: true,
        order_retry: None,
        setup_retry: None,
    };
    atomic_write(&renewal_path, &serde_json::to_vec(&record).unwrap()).unwrap();
    let cancel = CancellationToken::new();
    let running = tokio::spawn(renewer.run(cancel.clone()));
    until("the account set up again", || !renewal_path.exists()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    cancel.cancel();
    running.await.unwrap();
    assert_eq!(fake.asked("newAccount"), 1, "{:?}", lock(&fake.log));
    assert_eq!(fake.asked("ari"), 1, "{:?}", lock(&fake.log));
    assert_eq!(fake.asked("newOrder"), 0, "{:?}", lock(&fake.log));
}
