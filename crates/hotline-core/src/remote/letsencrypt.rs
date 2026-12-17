//! A served desk that gets and renews its own Let's Encrypt certificate
//! (`--tls letsencrypt`), so a server on a public address needs one open
//! port, 443, and no certbot.
//!
//! Startup never waits on Let's Encrypt. With no certificate yet the desk
//! serves its own self-signed one, asks for the real one in the background,
//! and writes it beside the room, where [`super::certificate`] picks it up
//! for the next connection, as it does a renewal.
//!
//! Let's Encrypt checks the address with tls-alpn-01 (RFC 8737), on the port
//! the desk already serves: its validator connects to port 443 offering the
//! one protocol `acme-tls/1`, and a handshake like that is given the
//! challenge certificate from [`Challenges`] and then closed, since that
//! protocol carries no data (RFC 8737 §4). Every other handshake is the
//! desk's, as before. The validator names an IP address by its reverse-DNS
//! name (RFC 8738 §6), because SNI cannot carry an address. An IP address
//! gets Let's Encrypt's `shortlived` profile, the only one it issues for
//! addresses (160 hours); a hostname gets the default.
//!
//! A certificate is renewed inside the window Let's Encrypt's renewal
//! information (ARI, RFC 9773) suggests, or at half its life where there is
//! none. A failure keeps the certificate being served, says so once in the
//! log and in `renewal.json` for `hotline status`, and is tried again after
//! a wait that doubles from five minutes to an hour, jittered.
//!
//! What is kept is in `letsencrypt/` in the data directory, a directory only
//! the desk's user may open: the account's key and the certificate with its
//! key, each written whole and renamed into place, readable by that user
//! alone. No email address or other contact is ever sent.
use super::{lock, message};
use crate::credentials::{atomic_write, check_private_path};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, CertificateIdentifier, ChallengeType,
    Identifier, NewAccount, NewOrder, Order, OrderStatus, Problem, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio_rustls::rustls::{
    ServerConfig,
    crypto::CryptoProvider,
    pki_types::{CertificateDer, Der, PrivatePkcs8KeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio_util::sync::CancellationToken;

/// Where the desk keeps what it holds from Let's Encrypt, in its data directory.
pub const DIRECTORY: &str = "letsencrypt";
/// The certificate chain and its private key, in one file so that a
/// renewal replaces both at once and a connection never reads half a pair.
pub const CERTIFICATE: &str = "certificate.pem";
/// The last try's failure, while there is one, for `hotline status`.
const RENEWAL: &str = "renewal.json";
/// The ACME account: its URL and its private key.
const ACCOUNT: &str = "account.json";
/// The subscriber agreement choosing `--tls letsencrypt` accepts.
pub const AGREEMENT: &str = "https://letsencrypt.org/repository/";
/// The one protocol a tls-alpn-01 validator offers (RFC 8737 §6.2).
const ACME_TLS: &[u8] = b"acme-tls/1";

/// The first wait after a failed try, doubled after each one up to [`SLOWEST`].
const FIRST_RETRY: Duration = Duration::from_mins(5);
/// The longest wait between failed tries. Let's Encrypt allows five failed
/// validations an hour for one address, so tries an hour apart never reach it.
const SLOWEST: Duration = Duration::from_hours(1);
/// How often renewal information is asked for again at most, and at least,
/// whatever the server's Retry-After says.
const RECHECK: (Duration, Duration) = (Duration::from_hours(1), Duration::from_hours(24));
/// How long an order may take to be validated, or issued, before the try fails.
const ORDER_WAIT: Duration = Duration::from_mins(3);

/// Which ACME server a desk asks. Always Let's Encrypt's own from the
/// command line; a test points it at a local Pebble and trusts Pebble's root.
#[derive(Clone, Debug)]
pub struct LetsEncrypt {
    pub directory: String,
    pub root: Option<PathBuf>,
}

impl LetsEncrypt {
    pub fn production() -> Self {
        Self {
            directory: instant_acme::LetsEncrypt::Production.url().into(),
            root: None,
        }
    }
}

/// Refuses a public URL Let's Encrypt cannot reach from the internet: a
/// private, loopback, link-local, shared or documentation address, or a name
/// only a local network resolves, as the installer judges them.
pub fn check_public(public_url: &str) -> Result<(), String> {
    let url = url::Url::parse(public_url).map_err(message)?;
    let public = match url.host() {
        Some(url::Host::Ipv4(ip)) => public_v4(ip),
        Some(url::Host::Ipv6(ip)) => public_v6(ip),
        Some(url::Host::Domain(name)) => public_name(name),
        None => false,
    };
    if public {
        return Ok(());
    }
    Err(format!(
        "Let's Encrypt cannot reach {} from the internet, so --tls letsencrypt needs a public IP address or hostname in --public-url; on a private network use --tls self",
        url.host_str().unwrap_or(public_url)
    ))
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    let shared = first == 100 && (64..=127).contains(&second);
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || shared
        || first == 0)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let first = ip.segments()[0];
    let unique_local = first & 0xfe00 == 0xfc00;
    let link_local = first & 0xffc0 == 0xfe80;
    let documentation = first == 0x2001 && ip.segments()[1] == 0x0db8;
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || unique_local
        || link_local
        || documentation)
}

fn public_name(name: &str) -> bool {
    const LOCAL: [&str; 8] = [
        ".localhost",
        ".local",
        ".lan",
        ".internal",
        ".home.arpa",
        ".example",
        ".test",
        ".invalid",
    ];
    let name = name.trim_end_matches('.');
    name.contains('.') && !LOCAL.iter().any(|suffix| name.ends_with(suffix))
}

/// What a certificate is for: the public URL's host.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Name {
    Ip(IpAddr),
    Dns(String),
}

impl Name {
    fn of(public_url: &str) -> Result<Self, String> {
        let url = url::Url::parse(public_url).map_err(message)?;
        match url.host() {
            Some(url::Host::Ipv4(ip)) => Ok(Self::Ip(ip.into())),
            Some(url::Host::Ipv6(ip)) => Ok(Self::Ip(ip.into())),
            Some(url::Host::Domain(name)) => {
                Ok(Self::Dns(name.trim_end_matches('.').to_ascii_lowercase()))
            }
            None => Err("The public URL needs a host.".into()),
        }
    }

    fn identifier(&self) -> Identifier {
        match self {
            Self::Ip(ip) => Identifier::Ip(*ip),
            Self::Dns(name) => Identifier::Dns(name.clone()),
        }
    }

    /// Let's Encrypt gives an IP address only its six-day profile.
    fn profile(&self) -> Option<&'static str> {
        match self {
            Self::Ip(_) => Some("shortlived"),
            Self::Dns(_) => None,
        }
    }

    /// The name the validator's handshake carries in SNI: a hostname as it
    /// is, an address as its reverse-DNS name (RFC 8738 §6).
    fn validator_sni(&self) -> String {
        match self {
            Self::Dns(name) => name.clone(),
            Self::Ip(IpAddr::V4(ip)) => {
                let [a, b, c, d] = ip.octets();
                format!("{d}.{c}.{b}.{a}.in-addr.arpa")
            }
            Self::Ip(IpAddr::V6(ip)) => {
                let mut name = String::with_capacity(72);
                for byte in ip.octets().iter().rev() {
                    let _ = write!(name, "{:x}.{:x}.", byte & 0x0f, byte >> 4);
                }
                name.push_str("ip6.arpa");
                name
            }
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Ip(ip) => ip.to_string(),
            Self::Dns(name) => name.clone(),
        }
    }
}

/// The challenge certificates the listener answers tls-alpn-01 with, by the
/// SNI the validator sends. One is here only while its authorization is
/// being checked; a handshake for any other name gets none and fails.
#[derive(Default)]
pub(super) struct Challenges(Mutex<HashMap<String, Arc<CertifiedKey>>>);

impl std::fmt::Debug for Challenges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Challenges").finish_non_exhaustive()
    }
}

impl ResolvesServerCert for Challenges {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let name = sni_key(hello.server_name()?);
        lock(&self.0).get(&name).cloned()
    }
}

/// A validator may end the name with the root's dot, and a name's case is no part of it.
fn sni_key(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// A challenge certificate on offer; withdrawn when this is dropped, however
/// the try ends.
struct Answering<'a> {
    challenges: &'a Challenges,
    name: String,
}

impl Challenges {
    fn answer(&self, name: &str, certificate: CertifiedKey) -> Answering<'_> {
        let name = sni_key(name);
        lock(&self.0).insert(name.clone(), Arc::new(certificate));
        Answering {
            challenges: self,
            name,
        }
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        lock(&self.challenges.0).remove(&self.name);
    }
}

/// Whether a handshake is a tls-alpn-01 validator's: it offers `acme-tls/1`
/// and nothing else (RFC 8737 §3). A client that offers other protocols
/// beside it is an ordinary client, and is served as one.
pub(super) fn is_challenge(hello: &ClientHello<'_>) -> bool {
    hello
        .alpn()
        .is_some_and(|mut offered| offered.next() == Some(ACME_TLS) && offered.next().is_none())
}

/// The configuration a validator's handshake is finished with: the only one
/// that negotiates `acme-tls/1`, and the only one whose certificates come
/// from [`Challenges`]. The desk's own configuration offers no protocol, so
/// rustls never refuses an ordinary client for offering others.
pub(super) fn challenge_config(
    challenges: Arc<Challenges>,
    provider: Arc<CryptoProvider>,
) -> Result<Arc<ServerConfig>, String> {
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(message)?
        .with_no_client_auth()
        .with_cert_resolver(challenges);
    config.alpn_protocols = vec![ACME_TLS.to_vec()];
    Ok(Arc::new(config))
}

/// The self-signed certificate RFC 8737 §3 asks for: the one name being
/// checked, and the critical acmeIdentifier extension holding the SHA-256
/// of the key authorization.
fn challenge_certificate(
    name: &Name,
    digest: &[u8],
    provider: &CryptoProvider,
) -> Result<CertifiedKey, String> {
    let key = rcgen::KeyPair::generate().map_err(message)?;
    let mut params = rcgen::CertificateParams::new(vec![name.text()]).map_err(message)?;
    params.custom_extensions = vec![rcgen::CustomExtension::new_acme_identifier(digest)];
    let certificate = params.self_signed(&key).map_err(message)?;
    // Not `CertifiedKey::from_der`: it checks the key against the certificate
    // by parsing it with webpki, which refuses the critical extension, as it
    // is meant to.
    let signing = provider
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(key.serialize_der()).into())
        .map_err(message)?;
    Ok(CertifiedKey::new(vec![certificate.der().clone()], signing))
}

/// Why a try failed: what `hotline status` says, a sentence on what to
/// check, and Let's Encrypt's own words for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure {
    what: String,
    check: &'static str,
    detail: String,
}

const CHECK_PORT: &str = "Check that TCP port 443 is open to the internet, in your provider's firewall and on this machine.";
const CHECK_LOG: &str = "Check the log: journalctl -u hotline.";
const BY_ITSELF: &str = "It tries again by itself.";

impl Failure {
    fn new(what: impl Into<String>, check: &'static str, detail: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            check,
            detail: detail.into(),
        }
    }

    fn from_problem(problem: &Problem) -> Self {
        let kind = problem
            .r#type
            .as_deref()
            .and_then(|kind| kind.rsplit(':').next())
            .unwrap_or_default();
        let detail = problem.to_string();
        match kind {
            "connection" | "tls" | "unauthorized" | "incorrectResponse" | "dns" => Self::new(
                "Let's Encrypt could not check this server on port 443",
                CHECK_PORT,
                detail,
            ),
            "rateLimited" => Self::new("Let's Encrypt's rate limit was reached", BY_ITSELF, detail),
            "rejectedIdentifier" | "unsupportedIdentifier" | "caa" => Self::new(
                "Let's Encrypt will not issue a certificate for this address",
                "Check that --public-url names this server's public IP address or hostname.",
                detail,
            ),
            _ => Self::new("Let's Encrypt refused the request", CHECK_LOG, detail),
        }
    }
}

impl From<instant_acme::Error> for Failure {
    fn from(error: instant_acme::Error) -> Self {
        match error {
            instant_acme::Error::Api(problem) => Self::from_problem(&problem),
            instant_acme::Error::Timeout(_) => Self::new(
                "Let's Encrypt did not finish in time",
                BY_ITSELF,
                error.to_string(),
            ),
            error @ (instant_acme::Error::Hyper(_) | instant_acme::Error::Other(_)) => Self::new(
                "Let's Encrypt could not be reached",
                "Check that this machine can make HTTPS connections to acme-v02.api.letsencrypt.org.",
                error.to_string(),
            ),
            error => Self::new(
                "Talking to Let's Encrypt failed",
                CHECK_LOG,
                error.to_string(),
            ),
        }
    }
}

fn kept(what: &str) -> impl Fn(io::Error) -> Failure + '_ {
    move |error| {
        Failure::new(
            format!("The {what} could not be kept"),
            "Check the data directory's permissions.",
            error.to_string(),
        )
    }
}

/// The last try's failure as `hotline status` reads it, from `renewal.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renewal {
    pub problem: String,
    /// A sentence on what to check.
    pub check: String,
    /// When it is tried again, RFC 3339.
    pub retry: String,
}

/// The failure the desk running in `root` last had, or none while its
/// certificate is in hand and renewing.
pub fn renewal(root: &Path) -> Option<Renewal> {
    let bytes = fs::read(root.join(DIRECTORY).join(RENEWAL)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The certificate the desk serves now, as far as renewing it goes.
#[derive(Clone, Debug)]
struct Held {
    not_before: SystemTime,
    not_after: SystemTime,
    /// Its ARI id, from its authority key identifier and serial number.
    id: Option<CertificateIdentifier<'static>>,
}

impl Held {
    /// The certificate in `path`, unless there is none or it has run out.
    fn read(path: &Path, now: SystemTime) -> Option<Self> {
        let pem = fs::read(path).ok()?;
        let leaf = CertificateDer::pem_slice_iter(&pem).next()?.ok()?;
        let held = Self::parse(&leaf)?;
        (held.not_after > now).then_some(held)
    }

    fn parse(leaf: &[u8]) -> Option<Self> {
        let (_, parsed) = x509_parser::parse_x509_certificate(leaf).ok()?;
        let validity = parsed.validity();
        let id =
            parsed
                .iter_extensions()
                .find_map(|extension| match extension.parsed_extension() {
                    x509_parser::extensions::ParsedExtension::AuthorityKeyIdentifier(aki) => {
                        aki.key_identifier.as_ref().map(|key| {
                            CertificateIdentifier::new(
                                Der::from_slice(key.0),
                                Der::from_slice(parsed.tbs_certificate.raw_serial()),
                            )
                            .into_owned()
                        })
                    }
                    _ => None,
                });
        Some(Self {
            not_before: super::certificate::at(validity.not_before.timestamp()),
            not_after: super::certificate::at(validity.not_after.timestamp()),
            id,
        })
    }
}

/// Where the renewal schedule stands between tries.
#[derive(Debug)]
struct Schedule {
    failures: u32,
    /// When a failed try is made again.
    retry: Option<SystemTime>,
    /// The failure last logged, so the same one is not logged on every try.
    said: Option<Failure>,
    /// Where in ARI's window this certificate is renewed, from 0 to 1: chosen
    /// once per certificate, so asking again does not move it earlier.
    pick: f64,
}

impl Schedule {
    fn new(pick: f64) -> Self {
        Self {
            failures: 0,
            retry: None,
            said: None,
            pick,
        }
    }

    /// When the next try is due: at once with no certificate in hand, at its
    /// retry time after a failure, else inside ARI's window, or at half the
    /// certificate's life without one.
    fn due(
        &self,
        now: SystemTime,
        held: Option<&Held>,
        window: Option<(SystemTime, SystemTime)>,
    ) -> SystemTime {
        if let Some(retry) = self.retry {
            return retry;
        }
        let Some(held) = held else {
            return now;
        };
        let (start, end) = window.unwrap_or_else(|| {
            let half = held
                .not_after
                .duration_since(held.not_before)
                .unwrap_or_default()
                / 2;
            (held.not_before + half, held.not_before + half)
        });
        start
            + end
                .duration_since(start)
                .unwrap_or_default()
                .mul_f64(self.pick)
    }

    /// A try failed at `now`: when it is tried again, and whether the failure
    /// is new enough to log. `jitter` (0 to 1) takes up to half off the wait.
    fn failed(&mut self, failure: &Failure, now: SystemTime, jitter: f64) -> bool {
        self.failures = self.failures.saturating_add(1);
        let doubled = FIRST_RETRY.saturating_mul(1 << self.failures.saturating_sub(1).min(16));
        let wait = doubled.min(SLOWEST).mul_f64(1.0 - jitter / 2.0);
        self.retry = Some(now + wait);
        let new = self.said.as_ref() != Some(failure);
        self.said = Some(failure.clone());
        new
    }

    fn succeeded(&mut self, pick: f64) {
        *self = Self::new(pick);
    }
}

/// A number from 0 to 1, for where in a window and how much jitter.
fn random_fraction() -> f64 {
    // Entropy that fails leaves the schedule unjittered, never unscheduled.
    let bits = getrandom::u64().unwrap_or(0) >> 11;
    bits as f64 / (1_u64 << 53) as f64
}

/// The desk's certificate keeper, run for as long as it serves.
pub(super) struct Renewer {
    acme: LetsEncrypt,
    name: Name,
    dir: PathBuf,
    challenges: Arc<Challenges>,
    provider: Arc<CryptoProvider>,
}

impl Renewer {
    pub(super) fn new(
        acme: LetsEncrypt,
        public_url: &str,
        root: &Path,
        challenges: Arc<Challenges>,
        provider: Arc<CryptoProvider>,
    ) -> Result<Self, String> {
        let dir = root.join(DIRECTORY);
        private_directory(&dir).map_err(|error| {
            format!(
                "The Let's Encrypt directory {} could not be made: {error}",
                dir.display()
            )
        })?;
        Ok(Self {
            acme,
            name: Name::of(public_url)?,
            dir,
            challenges,
            provider,
        })
    }

    pub(super) fn certificate(&self) -> PathBuf {
        self.dir.join(CERTIFICATE)
    }

    pub(super) async fn run(self, cancel: CancellationToken) {
        eprintln!(
            "[remote] Let's Encrypt: this server gets and renews its own certificate for {}, checked on port 443. Choosing --tls letsencrypt accepts Let's Encrypt's subscriber agreement ({AGREEMENT}); no email address is sent.",
            self.name.text()
        );
        let mut schedule = Schedule::new(random_fraction());
        let mut account = None;
        loop {
            let now = SystemTime::now();
            let held = Held::read(&self.certificate(), now);
            let mut recheck = None;
            let window = match (&held, schedule.retry) {
                (Some(held), None) => {
                    self.window(&mut account, held)
                        .await
                        .map(|(window, again)| {
                            recheck = Some(now + again.clamp(RECHECK.0, RECHECK.1));
                            window
                        })
                }
                _ => None,
            };
            let due = schedule.due(now, held.as_ref(), window);
            if due > now {
                let until = recheck.map_or(due, |recheck| recheck.min(due));
                let wait = until.duration_since(now).unwrap_or_default();
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(wait) => continue,
                }
            }
            let tried = tokio::select! {
                () = cancel.cancelled() => return,
                tried = self.obtain(&mut account, held.as_ref()) => tried,
            };
            match tried {
                Ok(until) => {
                    schedule.succeeded(random_fraction());
                    let _ = fs::remove_file(self.dir.join(RENEWAL));
                    eprintln!(
                        "[remote] Let's Encrypt: new certificate for {}, valid until {}; serving it to new connections",
                        self.name.text(),
                        chrono::DateTime::<chrono::Utc>::from(until).to_rfc3339()
                    );
                }
                Err(failure) => {
                    let now = SystemTime::now();
                    let new = schedule.failed(&failure, now, random_fraction());
                    let retry = schedule.retry.unwrap_or(now);
                    let retry = chrono::DateTime::<chrono::Utc>::from(retry).to_rfc3339();
                    if new {
                        eprintln!(
                            "[remote] Let's Encrypt: {} ({}). {} Trying again at {retry}; the server keeps the certificate it has.",
                            failure.what, failure.detail, failure.check
                        );
                    }
                    let renewal = Renewal {
                        problem: failure.what,
                        check: failure.check.into(),
                        retry,
                    };
                    if let Ok(bytes) = serde_json::to_vec(&renewal) {
                        let _ = atomic_write(&self.dir.join(RENEWAL), &bytes);
                    }
                }
            }
        }
    }

    /// The account, loaded from its file or registered with no contact.
    async fn account(&self, account: &mut Option<Account>) -> Result<Account, Failure> {
        if let Some(account) = account {
            return Ok(account.clone());
        }
        // instant-acme's client takes rustls's process default, which a
        // relay-only server, opening no desk, has not chosen yet.
        crate::desk::install_crypto_provider();
        let builder = match &self.acme.root {
            Some(root) => Account::builder_with_root(root)?,
            None => Account::builder()?,
        };
        let path = self.dir.join(ACCOUNT);
        let loaded = match fs::read(&path) {
            Ok(bytes) => {
                let credentials: AccountCredentials =
                    serde_json::from_slice(&bytes).map_err(|error| {
                        Failure::new(
                            "The Let's Encrypt account file could not be read",
                            CHECK_LOG,
                            format!("{}: {error}", path.display()),
                        )
                    })?;
                builder.from_credentials(credentials).await?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let contact: [&str; 0] = [];
                let (account, credentials) = builder
                    .create(
                        &NewAccount {
                            contact: &contact,
                            terms_of_service_agreed: true,
                            only_return_existing: false,
                        },
                        self.acme.directory.clone(),
                        None,
                    )
                    .await?;
                let bytes = serde_json::to_vec(&credentials).map_err(|error| {
                    Failure::new(
                        "The account could not be kept",
                        CHECK_LOG,
                        error.to_string(),
                    )
                })?;
                atomic_write(&path, &bytes).map_err(kept("account"))?;
                account
            }
            Err(error) => return Err(kept("account")(error)),
        };
        *account = Some(loaded.clone());
        Ok(loaded)
    }

    /// ARI's suggested window for `held` and when to ask again, or none
    /// where the server has no renewal information or could not say.
    async fn window(
        &self,
        account: &mut Option<Account>,
        held: &Held,
    ) -> Option<((SystemTime, SystemTime), Duration)> {
        let id = held.id.as_ref()?;
        let account = self.account(account).await.ok()?;
        let (info, again) = account.renewal_info(id).await.ok()?;
        let window = info.suggested_window;
        Some(((window.start.into(), window.end.into()), again))
    }

    /// One try: an order for the name, its challenge answered on the
    /// listener, and the certificate written in place of the one held.
    /// Returns when the new certificate stops being valid.
    async fn obtain(
        &self,
        account: &mut Option<Account>,
        held: Option<&Held>,
    ) -> Result<SystemTime, Failure> {
        let account = self.account(account).await?;
        let identifiers = [self.name.identifier()];
        let new = || {
            let order = NewOrder::new(&identifiers);
            match self.name.profile() {
                Some(profile) => order.profile(profile),
                None => order,
            }
        };
        // A renewal ARI knows about is exempt from Let's Encrypt's rate
        // limits. A server without ARI, or one that will not take this
        // certificate as replaced, is asked again without it.
        let replacing = held.and_then(|held| held.id.clone());
        let mut order = match replacing {
            Some(id) => match account.new_order(&new().replaces(id)).await {
                Ok(order) => order,
                Err(_) => account.new_order(&new()).await?,
            },
            None => account.new_order(&new()).await?,
        };
        let mut answering = Vec::new();
        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization?;
            match authorization.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                status => {
                    return Err(Failure::new(
                        "Let's Encrypt refused the request",
                        CHECK_LOG,
                        format!("the authorization is {status:?}"),
                    ));
                }
            }
            let mut challenge = authorization
                .challenge(ChallengeType::TlsAlpn01)
                .ok_or_else(|| {
                    Failure::new(
                        "Let's Encrypt offered no tls-alpn-01 challenge",
                        CHECK_LOG,
                        "no tls-alpn-01 among the authorization's challenges",
                    )
                })?;
            let certificate = challenge_certificate(
                &self.name,
                challenge.key_authorization().digest().as_ref(),
                &self.provider,
            )
            .map_err(|error| Failure::new("A challenge could not be made", CHECK_LOG, error))?;
            answering.push(
                self.challenges
                    .answer(&self.name.validator_sni(), certificate),
            );
            challenge.set_ready().await?;
        }
        let waiting = RetryPolicy::new()
            .initial_delay(Duration::from_secs(1))
            .backoff(1.5)
            .timeout(ORDER_WAIT);
        let status = order.poll_ready(&waiting).await?;
        drop(answering);
        if status != OrderStatus::Ready {
            return Err(why_invalid(&mut order).await);
        }
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&waiting).await?;
        let leaf = CertificateDer::pem_slice_iter(chain.as_bytes())
            .next()
            .and_then(Result::ok)
            .and_then(|leaf| Held::parse(&leaf))
            .ok_or_else(|| {
                Failure::new(
                    "Let's Encrypt sent a certificate that could not be read",
                    CHECK_LOG,
                    "the chain has no certificate this server can parse",
                )
            })?;
        let pair = format!("{}\n{key}", chain.trim_end());
        atomic_write(&self.certificate(), pair.as_bytes()).map_err(kept("certificate"))?;
        Ok(leaf.not_after)
    }
}

/// What the failed challenge says, from the order's authorizations read again.
async fn why_invalid(order: &mut Order) -> Failure {
    let mut authorizations = order.authorizations();
    while let Some(Ok(mut authorization)) = authorizations.next().await {
        let Ok(state) = authorization.refresh().await else {
            continue;
        };
        if let Some(problem) = state
            .challenges
            .iter()
            .find_map(|challenge| challenge.error.as_ref())
        {
            return Failure::from_problem(problem);
        }
    }
    Failure::new(
        "Let's Encrypt could not check this server on port 443",
        CHECK_PORT,
        "the order was not validated",
    )
}

/// Makes `dir` the desk's user's alone, as the room is.
fn private_directory(dir: &Path) -> io::Result<()> {
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    check_private_path(dir)?;
    if !dir.is_dir() {
        return Err(io::Error::other("it is not a directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
