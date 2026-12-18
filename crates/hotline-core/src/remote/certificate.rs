//! A served desk's certificate from PEM files, read again when they change.
//!
//! A Let's Encrypt certificate for a bare IP address lasts 160 hours, so it
//! is renewed every few days. Restarting the desk to load each one would
//! interrupt teammates' running work, so each new connection looks at the
//! two files' modified time and size, and a changed pair is loaded for that
//! connection and the ones after it. Connections already open keep the
//! certificate they began with. A replacement that cannot be read, whose key
//! does not match, or that is not valid now is refused: the desk keeps
//! serving what it has and says so once for each change of the files.
//!
//! A desk that gets its own certificate (`letsencrypt.rs`) is served the
//! same way, from the one file its renewer writes, read once into one buffer
//! so the chain and the key always come from the same write, and refused
//! too when it is not for the public URL's host. Its self-signed certificate
//! stands in until there is one, and what is being served is written to
//! `served.json` beside it for `hotline status`.
use super::{letsencrypt, message};
use std::{
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio_rustls::rustls::{
    crypto::CryptoProvider,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};

/// How long refused files wait to be tried again while they stay the same:
/// a certificate that is not valid yet becomes valid without changing.
const RETRY_REFUSED: Duration = Duration::from_secs(60);

/// The most a certificate or key file is read: a chain of a few
/// certificates and a key is a few kilobytes.
pub(super) const PEM_LIMIT: u64 = 1 << 16;

/// Each file's modified time and size, or none when it cannot be read.
type Stamp = [Option<(SystemTime, u64)>; 2];

pub(super) struct FileCertificate {
    cert: PathBuf,
    key: PathBuf,
    /// Set for the one file a desk's own renewer keeps: the host the
    /// certificate must be for, and where to say what is served.
    kept: Option<Kept>,
    provider: Arc<CryptoProvider>,
    state: Mutex<State>,
}

struct Kept {
    name: letsencrypt::Name,
    report: PathBuf,
}

struct State {
    serving: Arc<CertifiedKey>,
    /// The files' stamp when what is served came from them; none while the
    /// fallback is served.
    stamp: Option<Stamp>,
    refused: Option<(Stamp, Instant)>,
}

impl FileCertificate {
    /// The pair as it is now. A pair that cannot be loaded stops the desk
    /// from starting, as it always has; validity is not checked here, since
    /// an expired certificate was served before this file existed.
    pub(super) fn load(
        cert: &Path,
        key: &Path,
        provider: Arc<CryptoProvider>,
    ) -> Result<Self, String> {
        let stamp = stamp(cert, key);
        let serving = Arc::new(read_pair(cert, key, &provider)?);
        Ok(Self {
            cert: cert.to_path_buf(),
            key: key.to_path_buf(),
            kept: None,
            provider,
            state: Mutex::new(State {
                serving,
                stamp: Some(stamp),
                refused: None,
            }),
        })
    }

    /// The certificate a desk's own renewer keeps in `path` when it can be
    /// served now for `name`, and `fallback` until one that can appears:
    /// a desk that gets its own certificate from Let's Encrypt serves its
    /// self-signed one meanwhile, and from then on each renewal is picked
    /// up as any changed file is. A file refused at startup is tried again
    /// as a changed one is, so one that was not valid yet is served once it is.
    pub(super) fn kept_or(
        path: &Path,
        name: letsencrypt::Name,
        report: PathBuf,
        provider: Arc<CryptoProvider>,
        fallback: CertifiedKey,
    ) -> Self {
        let stamp = stamp(path, path);
        let files = Self {
            cert: path.to_path_buf(),
            key: path.to_path_buf(),
            kept: Some(Kept { name, report }),
            provider,
            state: Mutex::new(State {
                serving: Arc::new(fallback),
                stamp: None,
                refused: None,
            }),
        };
        let mut state = super::lock(&files.state);
        let refused = match files.read(SystemTime::now()) {
            Ok(pair) => {
                state.serving = Arc::new(pair);
                state.stamp = Some(stamp);
                None
            }
            // No file yet is no refusal: the first certificate is on its way.
            Err(why) => stamp.iter().any(Option::is_some).then(|| {
                eprintln!(
                    "[remote] serving the server's own certificate for now, because the one in {} {why}",
                    path.display()
                );
                state.refused = Some((stamp, Instant::now()));
                why
            }),
        };
        files.report(&state, refused.as_deref());
        drop(state);
        files
    }

    /// The pair in the files, if it can be served at `now`.
    fn read(&self, now: SystemTime) -> Result<CertifiedKey, String> {
        match &self.kept {
            Some(kept) => {
                let pem = letsencrypt::read_kept(&self.cert, PEM_LIMIT, true)
                    .map_err(|error| format!("could not be read: {error}"))?;
                usable(&pem, &self.provider, now, &kept.name)
            }
            None => read_pair(&self.cert, &self.key, &self.provider)
                .and_then(|pair| valid_at(&pair, now).map(|()| pair)),
        }
    }

    /// Says in `served.json` what a desk's own renewer's file gave.
    fn report(&self, state: &State, refused: Option<&str>) {
        let Some(kept) = &self.kept else {
            return;
        };
        let Ok(leaf) = state.serving.end_entity_cert() else {
            return;
        };
        let Ok(summary) = summarise(leaf) else {
            return;
        };
        let served = letsencrypt::Served {
            pid: std::process::id(),
            own: state.stamp.is_none(),
            issuer: summary.issuer,
            expires: chrono::DateTime::<chrono::Utc>::from(summary.expires).to_rfc3339(),
            refused: refused.map(str::to_owned),
        };
        if let Ok(bytes) = serde_json::to_vec(&served) {
            let _ = crate::credentials::atomic_write(&kept.report, &bytes);
        }
    }

    /// The certificate for a connection starting `now`, reloaded first when
    /// the files have changed.
    fn current(&self, now: SystemTime, at: Instant) -> Arc<CertifiedKey> {
        let stamp = stamp(&self.cert, &self.key);
        let mut state = super::lock(&self.state);
        if state.stamp == Some(stamp) {
            return state.serving.clone();
        }
        if let Some((refused, when)) = state.refused
            && refused == stamp
            && at.duration_since(when) < RETRY_REFUSED
        {
            return state.serving.clone();
        }
        // A file that is not there now leaves what is served as it is.
        if state.stamp.is_none() && stamp.iter().all(Option::is_none) {
            return state.serving.clone();
        }
        match self.read(now) {
            Ok(pair) => {
                eprintln!(
                    "[remote] serving the new certificate in {} to new connections",
                    self.cert.display()
                );
                state.serving = Arc::new(pair);
                state.stamp = Some(stamp);
                state.refused = None;
                self.report(&state, None);
            }
            Err(why) => {
                if state.refused.is_none_or(|(refused, _)| refused != stamp) {
                    let serving = if state.stamp.is_some() {
                        "still serving the previous certificate"
                    } else {
                        "still serving the server's own certificate"
                    };
                    eprintln!(
                        "[remote] {serving}, because the new one in {} {why}",
                        self.cert.display()
                    );
                    self.report(&state, Some(&why));
                }
                state.refused = Some((stamp, at));
            }
        }
        state.serving.clone()
    }
}

impl std::fmt::Debug for FileCertificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileCertificate")
            .field("cert", &self.cert)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl ResolvesServerCert for FileCertificate {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current(SystemTime::now(), Instant::now()))
    }
}

fn stamp(cert: &Path, key: &Path) -> Stamp {
    [cert, key].map(|path| {
        fs::metadata(path)
            .ok()
            .map(|meta| (meta.modified().unwrap_or(UNIX_EPOCH), meta.len()))
    })
}

/// A file given with --tls-cert or --tls-key, read through links as
/// certbot's are, but never more than [`PEM_LIMIT`].
fn read_given(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(PEM_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > PEM_LIMIT {
        return Err(std::io::Error::other(format!(
            "it is larger than {PEM_LIMIT} bytes"
        )));
    }
    Ok(bytes)
}

fn read_pair(cert: &Path, key: &Path, provider: &CryptoProvider) -> Result<CertifiedKey, String> {
    let cert = read_given(cert).map_err(|error| format!("could not be read: {error}"))?;
    let key =
        read_given(key).map_err(|error| format!("has a key that could not be read: {error}"))?;
    pair(&cert, &key, provider)
}

fn pair(cert: &[u8], key: &[u8], provider: &CryptoProvider) -> Result<CertifiedKey, String> {
    let chain = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("is not a PEM certificate: {error}"))?;
    if chain.is_empty() {
        return Err("has no certificate in it".into());
    }
    let key = PrivateKeyDer::from_pem_slice(key)
        .map_err(|error| format!("has a key that is not a PEM private key: {error}"))?;
    CertifiedKey::from_der(chain, key, provider)
        .map_err(|error| format!("does not go with its key: {}", message(error)))
}

/// Whether one buffer holding a chain and its key can be served at `now`
/// for `name`: the key goes with the first certificate, every certificate
/// in the chain parses, the first is valid now, and it names `name` and
/// nothing else. What a desk's own renewer checks before it keeps what
/// Let's Encrypt sent, and again whenever it reads what it kept.
pub(super) fn usable(
    pem: &[u8],
    provider: &CryptoProvider,
    now: SystemTime,
    name: &letsencrypt::Name,
) -> Result<CertifiedKey, String> {
    let pair = pair(pem, pem, provider)?;
    for certificate in &pair.cert {
        x509_parser::parse_x509_certificate(certificate).map_err(|error| {
            format!("has a certificate in its chain that does not parse: {error}")
        })?;
    }
    valid_at(&pair, now)?;
    let leaf = pair.end_entity_cert().map_err(message)?;
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf).map_err(message)?;
    name.only_one_named(&parsed)?;
    Ok(pair)
}

fn valid_at(pair: &CertifiedKey, now: SystemTime) -> Result<(), String> {
    let leaf = pair.end_entity_cert().map_err(message)?;
    let dates = dates(leaf).map_err(|error| format!("could not be parsed: {error}"))?;
    if now < dates.not_before {
        return Err(format!(
            "is not valid until {}",
            chrono::DateTime::<chrono::Utc>::from(dates.not_before).to_rfc3339()
        ));
    }
    if now > dates.not_after {
        return Err(format!(
            "expired at {}",
            chrono::DateTime::<chrono::Utc>::from(dates.not_after).to_rfc3339()
        ));
    }
    Ok(())
}

struct Dates {
    not_before: SystemTime,
    not_after: SystemTime,
}

fn dates(der: &[u8]) -> Result<Dates, String> {
    let (_, parsed) = x509_parser::parse_x509_certificate(der).map_err(message)?;
    let validity = parsed.validity();
    Ok(Dates {
        not_before: at(validity.not_before.timestamp()),
        not_after: at(validity.not_after.timestamp()),
    })
}

pub(super) fn at(seconds: i64) -> SystemTime {
    match u64::try_from(seconds) {
        Ok(after) => UNIX_EPOCH + Duration::from_secs(after),
        Err(_) => UNIX_EPOCH - Duration::from_secs(seconds.unsigned_abs()),
    }
}

/// Who issued the certificate in a PEM file, and when it stops being valid,
/// for `hotline status`.
pub struct CertificateSummary {
    /// "Let's Encrypt", "self-signed", or the issuer's organisation or name.
    pub issuer: String,
    pub expires: SystemTime,
}

pub fn describe(path: &Path) -> Result<CertificateSummary, String> {
    let pem = read_given(path).map_err(message)?;
    let leaf = CertificateDer::pem_slice_iter(&pem)
        .next()
        .ok_or("no certificate in the file")?
        .map_err(message)?;
    summarise(&leaf)
}

fn summarise(leaf: &[u8]) -> Result<CertificateSummary, String> {
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf).map_err(message)?;
    let name_of = |name: &x509_parser::x509::X509Name<'_>| {
        name.iter_organization()
            .chain(name.iter_common_name())
            .find_map(|value| value.as_str().ok())
            .map(str::to_owned)
    };
    let issuer = if parsed.issuer().as_raw() == parsed.subject().as_raw() {
        "self-signed".to_string()
    } else {
        name_of(parsed.issuer()).unwrap_or_else(|| "an unnamed issuer".into())
    };
    Ok(CertificateSummary {
        issuer,
        expires: at(parsed.validity().not_after.timestamp()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{CertificateParams, DnType, IsCa, KeyPair};

    struct Files {
        _dir: tempfile::TempDir,
        cert: PathBuf,
        key: PathBuf,
        /// Each write is a second later, so a test never leans on how
        /// finely the filesystem keeps modified times.
        written: std::cell::Cell<u64>,
    }

    impl Files {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            Self {
                cert: dir.path().join("fullchain.pem"),
                key: dir.path().join("privkey.pem"),
                _dir: dir,
                written: std::cell::Cell::new(1_000),
            }
        }
        fn write(&self, path: &Path, contents: &str) {
            fs::write(path, contents).unwrap();
            self.written.set(self.written.get() + 1);
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(self.written.get()))
                .unwrap();
        }
        fn put(&self, pair: &(String, String)) {
            self.write(&self.cert, &pair.0);
            self.write(&self.key, &pair.1);
        }
    }

    /// A certificate for 127.0.0.1 and its key, valid from `from` for a week.
    fn pair_from(from: SystemTime) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["127.0.0.1".into()]).unwrap();
        params.not_before = from.into();
        params.not_after = (from + Duration::from_hours(7 * 24)).into();
        (params.self_signed(&key).unwrap().pem(), key.serialize_pem())
    }

    fn pair() -> (String, String) {
        pair_from(SystemTime::now() - Duration::from_hours(1))
    }

    fn provider() -> Arc<CryptoProvider> {
        Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider())
    }

    fn leaf(key: &CertifiedKey) -> Vec<u8> {
        key.end_entity_cert().unwrap().to_vec()
    }

    fn der(pem: &str) -> Vec<u8> {
        CertificateDer::from_pem_slice(pem.as_bytes())
            .unwrap()
            .to_vec()
    }

    #[test]
    fn a_renewed_pair_is_served_to_the_next_connection_without_a_restart() {
        let files = Files::new();
        let first = pair();
        files.put(&first);
        let served = FileCertificate::load(&files.cert, &files.key, provider()).unwrap();
        let now = SystemTime::now();
        let start = Instant::now();
        assert_eq!(leaf(&served.current(now, start)), der(&first.0));
        let renewed = pair();
        files.put(&renewed);
        assert_eq!(leaf(&served.current(now, start)), der(&renewed.0));
        assert_eq!(leaf(&served.current(now, start)), der(&renewed.0));
    }

    #[test]
    fn a_replacement_that_cannot_be_served_leaves_the_old_certificate_in_place() {
        let files = Files::new();
        let first = pair();
        files.put(&first);
        let served = FileCertificate::load(&files.cert, &files.key, provider()).unwrap();
        let now = SystemTime::now();
        let start = Instant::now();
        let other = pair();
        let not_yet = pair_from(now + Duration::from_hours(24));
        let expired = pair_from(now - Duration::from_hours(30 * 24));
        // A key from another pair, half a PEM, a certificate valid from
        // tomorrow, one that has run out, and a file that is not there.
        let cases: [(&str, &dyn Fn()); 5] = [
            ("mismatched", &|| {
                files.put(&(other.0.clone(), first.1.clone()));
            }),
            ("truncated", &|| {
                files.put(&(first.0[..40].to_string(), first.1.clone()));
            }),
            ("not yet valid", &|| files.put(&not_yet)),
            ("expired", &|| files.put(&expired)),
            ("missing", &|| fs::remove_file(&files.cert).unwrap()),
        ];
        for (case, replace) in cases {
            replace();
            assert_eq!(leaf(&served.current(now, start)), der(&first.0), "{case}");
        }
        // A good pair afterwards is picked up as usual.
        let renewed = pair();
        files.put(&renewed);
        assert_eq!(leaf(&served.current(now, start)), der(&renewed.0));
    }

    #[test]
    fn a_certificate_refused_as_not_yet_valid_is_served_once_it_is() {
        let files = Files::new();
        files.put(&pair());
        let served = FileCertificate::load(&files.cert, &files.key, provider()).unwrap();
        let now = SystemTime::now();
        let start = Instant::now();
        let soon = pair_from(now + Duration::from_secs(30));
        files.put(&soon);
        assert_ne!(leaf(&served.current(now, start)), der(&soon.0));
        let later = now + Duration::from_secs(40);
        // Unchanged refused files wait their turn before they are read again.
        assert_ne!(
            leaf(&served.current(later, start + Duration::from_secs(1))),
            der(&soon.0)
        );
        assert_eq!(
            leaf(&served.current(later, start + RETRY_REFUSED)),
            der(&soon.0)
        );
    }

    #[test]
    fn a_pair_that_does_not_load_at_startup_is_an_error() {
        let files = Files::new();
        files.put(&(pair().0, pair().1));
        let refused = FileCertificate::load(&files.cert, &files.key, provider()).unwrap_err();
        assert!(refused.contains("does not go with its key"), "{refused}");
    }

    #[test]
    fn status_names_lets_encrypt_a_self_signed_certificate_and_the_expiry() {
        let files = Files::new();
        let ca_key = KeyPair::generate().unwrap();
        let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca.distinguished_name
            .push(DnType::OrganizationName, "Let's Encrypt");
        ca.distinguished_name.push(DnType::CommonName, "E7");
        let ca_cert = ca.self_signed(&ca_key).unwrap();
        let issuer = rcgen::Issuer::new(ca, ca_key);
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["127.0.0.1".into()]).unwrap();
        let expires = UNIX_EPOCH + Duration::from_secs(1_900_000_000);
        params.not_after = expires.into();
        let leaf = params.signed_by(&key, &issuer).unwrap();
        files.write(&files.cert, &format!("{}{}", leaf.pem(), ca_cert.pem()));
        let summary = describe(&files.cert).unwrap();
        assert_eq!(summary.issuer, "Let's Encrypt");
        assert_eq!(summary.expires, expires);
        files.write(&files.cert, &pair().0);
        assert_eq!(describe(&files.cert).unwrap().issuer, "self-signed");
        fs::remove_file(&files.cert).unwrap();
        assert!(describe(&files.cert).is_err());
    }

    /// A pair in one PEM, as a desk's own renewer keeps it, for `names`.
    #[cfg(unix)]
    fn kept_pair(names: &[&str], from: SystemTime) -> String {
        let key = KeyPair::generate().unwrap();
        let mut params =
            CertificateParams::new(names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>())
                .unwrap();
        params.not_before = from.into();
        params.not_after = (from + Duration::from_hours(160)).into();
        format!(
            "{}{}",
            params.self_signed(&key).unwrap().pem(),
            key.serialize_pem()
        )
    }

    #[cfg(unix)]
    fn own() -> CertifiedKey {
        let own = rcgen::generate_simple_self_signed(vec!["203.0.113.5".into()]).unwrap();
        CertifiedKey::from_der(
            vec![own.cert.der().clone()],
            PrivateKeyDer::try_from(own.signing_key.serialize_der()).unwrap(),
            &provider(),
        )
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_certificate_is_served_only_for_the_public_host_and_status_is_told_what_is_served() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("certificate.pem");
        let report = dir.path().join("served.json");
        let name = letsencrypt::Name::of("https://203.0.113.5").unwrap();
        let fallback = own();
        let own_der = leaf(&fallback);
        let write = |pem: &str, second: u64| {
            fs::write(&path, pem).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(second))
                .unwrap();
        };
        let served = || -> letsencrypt::Served {
            serde_json::from_slice(&fs::read(&report).unwrap()).unwrap()
        };
        // At startup a certificate for another host is refused: the
        // server's own is served, and served.json says so and why.
        let now = SystemTime::now();
        write(
            &kept_pair(&["198.51.100.7"], now - Duration::from_hours(1)),
            1_000,
        );
        let files = FileCertificate::kept_or(&path, name, report.clone(), provider(), fallback);
        let start = Instant::now();
        assert_eq!(leaf(&files.current(now, start)), own_der);
        let said = served();
        assert!(said.own);
        assert_eq!(said.pid, std::process::id());
        assert!(said.refused.unwrap().contains("198.51.100.7"));
        // One for the host beside another name is refused too.
        write(
            &kept_pair(
                &["203.0.113.5", "desk.example.com"],
                now - Duration::from_hours(1),
            ),
            1_001,
        );
        assert_eq!(leaf(&files.current(now, start)), own_der);
        // One for the host alone is served, and said to be.
        let good = kept_pair(&["203.0.113.5"], now - Duration::from_hours(1));
        write(&good, 1_002);
        assert_eq!(leaf(&files.current(now, start)), der(&good));
        let said = served();
        assert!(!said.own);
        assert_eq!(said.issuer, "self-signed");
        assert_eq!(said.refused, None);
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_certificate_refused_at_startup_is_tried_again_once_it_can_be_served() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("certificate.pem");
        let now = SystemTime::now();
        let soon = kept_pair(&["203.0.113.5"], now + Duration::from_secs(30));
        fs::write(&path, &soon).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let fallback = own();
        let own_der = leaf(&fallback);
        let files = FileCertificate::kept_or(
            &path,
            letsencrypt::Name::of("https://203.0.113.5").unwrap(),
            dir.path().join("served.json"),
            provider(),
            fallback,
        );
        let start = Instant::now();
        assert_eq!(leaf(&files.current(now, start)), own_der);
        // The same unchanged file, once valid and its wait over, is served.
        let later = now + Duration::from_secs(40);
        assert_eq!(
            leaf(&files.current(later, start + RETRY_REFUSED + Duration::from_secs(1))),
            der(&soon)
        );
    }
}
