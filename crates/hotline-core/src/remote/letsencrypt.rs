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
//! What Let's Encrypt sends is kept only once it can be served: the key
//! goes with the certificate, the chain parses, the certificate is valid now
//! and names the public URL's host and nothing else, all checked in the one
//! buffer that is then written whole. A certificate kept earlier is checked
//! the same way whenever it is read, and one that fails is treated as none.
//!
//! A certificate is renewed inside the window Let's Encrypt's renewal
//! information (ARI, RFC 9773) suggests, or at half its life where there is
//! none or the window is unsafe (closing before the certificate began, or
//! opening in the last fifth of its life, which is always kept for retries).
//! A certificate just issued is never ordered again before [`LetsEncrypt::fresh`]
//! has passed, whatever the window says. One try, from the account to the
//! certificate written, has ten minutes; asking for renewal information has
//! thirty seconds, and a failure there is asked again within the hour. A
//! failed try keeps the certificate being served, says so once in the log
//! and in `renewal.json` for `hotline status`, and is tried again after a
//! wait that doubles from five minutes to an hour, plus up to half again at
//! random, or later when Let's Encrypt's Retry-After says so. That time is
//! kept in `renewal.json` and kept to after a restart. A renewal names the
//! certificate it replaces; it is asked for again without that only when
//! Let's Encrypt says it will not take the replacement, never after a rate
//! limit or an answer that was lost.
//!
//! What is kept is in `letsencrypt/` in the data directory, a directory only
//! the desk's user may open, made so when it is made: the account's key and
//! the certificate with its key, each written whole and renamed into place,
//! readable by that user alone, and read back only as a regular file of that
//! user's, never through a link and never more than a few kilobytes. No email
//! address or other contact is ever sent. Choosing it accepts Let's Encrypt's
//! subscriber agreement, and the certificate, with the address it names, is
//! published in public certificate logs, as every certificate Let's Encrypt
//! issues is.
use super::{certificate, lock, message};
use crate::credentials::{atomic_write, private_read};
use bytes::Bytes;
use http_body_util::{BodyExt as _, combinators::UnsyncBoxBody};
use instant_acme::{
    Account, AccountBuilder, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse,
    CertificateIdentifier, ChallengeType, HttpClient, Identifier, NewAccount, NewOrder, Order,
    OrderStatus, Problem, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs,
    future::Future,
    io::{self, Read as _},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio_rustls::rustls::{
    ServerConfig,
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    crypto::CryptoProvider,
    pki_types::{
        CertificateDer, Der, PrivatePkcs8KeyDer, ServerName, UnixTime,
        pem::{self, PemObject, SectionKind},
    },
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio_util::sync::CancellationToken;

/// Where the desk keeps what it holds from Let's Encrypt, in its data directory.
pub const DIRECTORY: &str = "letsencrypt";
/// The certificate chain and its private key, in one file so that a
/// renewal replaces both at once and a connection never reads half a pair.
pub const CERTIFICATE: &str = "certificate.pem";
/// The last try's failure, while there is one, for `hotline status`, and
/// when to try again, for the next start.
const RENEWAL: &str = "renewal.json";
/// What renewal information last said for the certificate held, and when it
/// may be asked again: kept across restarts so a Retry-After it gave holds.
const ARI: &str = "ari.json";
/// What the running server serves, for `hotline status`.
pub(super) const SERVED: &str = "served.json";
/// The ACME account: its URL and its private key.
const ACCOUNT: &str = "account.json";
/// The subscriber agreement choosing `--tls letsencrypt` accepts.
pub const AGREEMENT: &str = "https://letsencrypt.org/repository/";
/// The one protocol a tls-alpn-01 validator offers (RFC 8737 §6.2).
const ACME_TLS: &[u8] = b"acme-tls/1";

/// The first wait after a failed try, doubled after each one up to [`SLOWEST`].
const FIRST_RETRY: Duration = Duration::from_mins(5);
/// The longest wait between failed tries, before its jitter. Let's Encrypt
/// allows five failed validations an hour for one address; waits that only
/// grow from five minutes never make five tries in one.
const SLOWEST: Duration = Duration::from_hours(1);
/// How often renewal information is asked for again at most, and at least,
/// whatever the server's Retry-After says. A failure to get it is asked
/// again after the first.
const RECHECK: (Duration, Duration) = (Duration::from_hours(1), Duration::from_hours(24));
/// How long an order may take to be validated, or issued, while polled.
const ORDER_WAIT: Duration = Duration::from_mins(3);
/// How long one whole try may take, from the account to the certificate
/// written. A try that takes longer is stopped, its challenge withdrawn,
/// and counted as failed.
const TRY_WAIT: Duration = Duration::from_mins(10);
/// How long asking for renewal information may take.
const ARI_WAIT: Duration = Duration::from_secs(30);
/// How long one request may wait for Let's Encrypt's answer to begin.
const REQUEST_WAIT: Duration = Duration::from_secs(60);
/// The most one answer from Let's Encrypt may hold. A chain is a few
/// kilobytes; the largest answer, a directory or an order, is smaller.
const ANSWER_LIMIT: usize = 1 << 20;
/// The most a file kept here is read: an account or a failure is a few
/// hundred bytes.
const KEPT_LIMIT: u64 = 1 << 14;
/// The longest Retry-After kept to; a longer one is kept to this long.
const LONGEST_HINT: Duration = Duration::from_hours(7 * 24);
/// The share of a certificate's life kept at its end for retries: a renewal
/// is due before it, whatever the renewal information suggests.
const KEPT_SHARE: u32 = 5;

/// Which ACME server a desk asks. Always Let's Encrypt's own from the
/// command line; a test points it at a local Pebble and trusts Pebble's root.
#[derive(Clone, Debug)]
pub struct LetsEncrypt {
    pub directory: String,
    /// The root the ACME server's own HTTPS is checked against: the
    /// platform's when none.
    pub root: Option<PathBuf>,
    /// The roots a certificate it issues must chain to, for the public URL's
    /// host, before it is kept: the platform's when none, as a phone's would
    /// be. A test names its CA's.
    pub issuers: Option<PathBuf>,
    /// How long after its notBefore a certificate just issued is kept
    /// before it may be renewed, whatever its renewal information says, so
    /// one that arrives already inside its window never sends the desk
    /// straight back to order another. Let's Encrypt dates its certificates
    /// an hour back, so two hours from it is an hour from issue.
    pub fresh: Duration,
}

impl LetsEncrypt {
    pub fn production() -> Self {
        Self {
            directory: instant_acme::LetsEncrypt::Production.url().into(),
            root: None,
            issuers: None,
            fresh: Duration::from_hours(2),
        }
    }
}

/// Refuses a public URL Let's Encrypt cannot reach from the internet: a
/// private, loopback, link-local, shared or documentation address, or a name
/// only a local network resolves, as the installer judges them (a name's
/// case and a final dot aside, and an IPv4 address written as IPv6 judged as
/// the IPv4 address it is). Passing is not proof the address is reachable:
/// that is what Let's Encrypt's own check finds out.
pub fn check_public(public_url: &str) -> Result<(), String> {
    let url = url::Url::parse(public_url).map_err(message)?;
    let public = match url.host() {
        Some(url::Host::Ipv4(ip)) => public_v4(ip),
        Some(url::Host::Ipv6(ip)) => {
            if let Some(v4) = ip.to_ipv4_mapped()
                && public_v4(v4)
            {
                return Err(format!(
                    "--tls letsencrypt needs the IPv4 address itself in --public-url (https://{v4}), not written as the IPv6 address {ip}"
                ));
            }
            public_v6(ip)
        }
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
    let name = sni_key(name);
    name.contains('.') && !LOCAL.iter().any(|suffix| name.ends_with(suffix))
}

/// What a certificate is for: the public URL's host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Name {
    Ip(IpAddr),
    Dns(String),
}

impl Name {
    pub(super) fn of(public_url: &str) -> Result<Self, String> {
        let url = url::Url::parse(public_url).map_err(message)?;
        match url.host() {
            Some(url::Host::Ipv6(ip)) if ip.to_ipv4_mapped().is_some() => Err(format!(
                "Let's Encrypt is asked for an IPv4 address as itself, not as the IPv6 address {ip}."
            )),
            Some(url::Host::Ipv4(ip)) => Ok(Self::Ip(ip.into())),
            Some(url::Host::Ipv6(ip)) => Ok(Self::Ip(ip.into())),
            Some(url::Host::Domain(name)) => Ok(Self::Dns(sni_key(name))),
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

    /// The name a client checks the certificate against, as a phone would.
    fn server_name(&self) -> Result<ServerName<'static>, String> {
        match self {
            Self::Ip(ip) => Ok(ServerName::IpAddress((*ip).into())),
            Self::Dns(name) => ServerName::try_from(name.clone()).map_err(message),
        }
    }

    /// Whether `leaf`'s subject alternative names are this name and no other.
    pub(super) fn only_one_named(
        &self,
        leaf: &x509_parser::certificate::X509Certificate<'_>,
    ) -> Result<(), String> {
        use x509_parser::extensions::GeneralName;
        let names = leaf
            .subject_alternative_name()
            .map_err(|error| format!("has names that do not parse: {error}"))?
            .map(|extension| extension.value.general_names.clone())
            .unwrap_or_default();
        let only = match (names.as_slice(), self) {
            ([GeneralName::DNSName(dns)], Self::Dns(name)) => sni_key(dns) == *name,
            ([GeneralName::IPAddress(bytes)], Self::Ip(IpAddr::V4(ip))) => {
                *bytes == ip.octets().as_slice()
            }
            ([GeneralName::IPAddress(bytes)], Self::Ip(IpAddr::V6(ip))) => {
                *bytes == ip.octets().as_slice()
            }
            _ => false,
        };
        if only {
            return Ok(());
        }
        let named: Vec<String> = names
            .iter()
            .map(|name| match name {
                GeneralName::DNSName(dns) => (*dns).to_string(),
                GeneralName::IPAddress(bytes) => match <[u8; 4]>::try_from(*bytes) {
                    Ok(v4) => Ipv4Addr::from(v4).to_string(),
                    Err(_) => <[u8; 16]>::try_from(*bytes)
                        .map_or_else(|_| "an address".into(), |v6| Ipv6Addr::from(v6).to_string()),
                },
                other => other.to_string(),
            })
            .collect();
        Err(format!(
            "is for {}, not {} alone",
            if named.is_empty() {
                "no name".into()
            } else {
                named.join(", ")
            },
            self.text()
        ))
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
/// the try ends, its deadline included.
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

    #[cfg(test)]
    pub(super) fn offered(&self) -> usize {
        lock(&self.0).len()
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
        let detail = problem.to_string();
        match problem_kind(problem) {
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

    fn timed_out(what: &str, wait: Duration) -> Self {
        Self::new(
            "Let's Encrypt did not finish in time",
            BY_ITSELF,
            format!("{what} took longer than {} seconds", wait.as_secs()),
        )
    }
}

/// The last part of an ACME error type: `rateLimited` for
/// `urn:ietf:params:acme:error:rateLimited`.
fn problem_kind(problem: &Problem) -> &str {
    problem
        .r#type
        .as_deref()
        .and_then(|kind| kind.rsplit(':').next())
        .unwrap_or_default()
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

/// Whether Let's Encrypt refused an order naming the certificate it
/// replaces because of that naming alone, so the same order without it is
/// the next thing to ask: a server with no renewal information, or one that
/// says the certificate is already replaced or is not one it can replace.
/// A rate limit, a server error, or an answer that never arrived is not:
/// the order may stand, and asking again would spend the limit twice.
fn replacement_refused(error: &instant_acme::Error) -> bool {
    match error {
        instant_acme::Error::Unsupported(_) => true,
        instant_acme::Error::Api(problem) => match problem_kind(problem) {
            "alreadyReplaced" => true,
            "malformed" => problem
                .detail
                .as_deref()
                .is_some_and(|detail| detail.to_ascii_lowercase().contains("replace")),
            _ => false,
        },
        _ => false,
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

/// Reads a file this desk keeps: a regular file, never through a link, of
/// at most `limit` bytes, and with `own`, the desk's user's and open to no
/// one else. `hotline status`, which may run as root, reads without `own`.
pub(super) fn read_kept(path: &Path, limit: u64, own: bool) -> io::Result<Vec<u8>> {
    let file = private_read(path)?;
    #[cfg(unix)]
    if own {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        // SAFETY: geteuid takes no arguments and cannot fail.
        if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "it is not this user's alone",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = own;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(format!("it is larger than {limit} bytes")));
    }
    Ok(bytes)
}

/// The last try's failure as `hotline status` reads it, from `renewal.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renewal {
    pub problem: String,
    /// A sentence on what to check.
    pub check: String,
    /// When it is tried again, RFC 3339: not before then, after a restart too.
    pub retry: String,
    /// How many tries in a row have failed, so the wait goes on growing
    /// after a restart.
    #[serde(default)]
    pub failures: u32,
    /// Whether what failed last was setting up the account, before any
    /// order: its retry sets the account up again and orders nothing.
    #[serde(default)]
    pub setup: bool,
    /// When an order is tried again, RFC 3339, kept apart from setting up
    /// the account so neither ever moves the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_retry: Option<String>,
    /// When setting up the account is tried again, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_retry: Option<String>,
}

/// What renewal information last said for one certificate, as kept in
/// `ari.json`: its window, if it gave one, and when it may be asked again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Asked {
    /// [`Held::serial`] of the certificate it was asked about.
    certificate: String,
    /// The window's start and end, RFC 3339.
    window: Option<(String, String)>,
    /// Not asked again before this, RFC 3339.
    next: String,
}

impl Asked {
    fn new(certificate: &str, window: Option<(SystemTime, SystemTime)>, next: SystemTime) -> Self {
        let text = |at: SystemTime| chrono::DateTime::<chrono::Utc>::from(at).to_rfc3339();
        Self {
            certificate: certificate.into(),
            window: window.map(|(start, end)| (text(start), text(end))),
            next: text(next),
        }
    }

    fn window(&self) -> Option<(SystemTime, SystemTime)> {
        let (start, end) = self.window.as_ref()?;
        Some((parse_time(start)?, parse_time(end)?))
    }

    /// When it may be asked again; at once when that cannot be read, and
    /// never further off than [`RECHECK`]'s longest, whatever the file says.
    fn next(&self) -> SystemTime {
        let now = SystemTime::now();
        parse_time(&self.next).map_or(now, |next| next.min(now + RECHECK.1.max(LONGEST_HINT)))
    }
}

fn rfc3339(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(at).to_rfc3339()
}

fn parse_time(text: &str) -> Option<SystemTime> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(SystemTime::from)
}

/// The failure the desk running in `root` last had, or none while its
/// certificate is in hand and renewing.
pub fn renewal(root: &Path) -> Option<Renewal> {
    let bytes = read_kept(&root.join(DIRECTORY).join(RENEWAL), KEPT_LIMIT, false).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The certificate the running server serves, as it says in `served.json`:
/// Let's Encrypt's, or its own while it has none it can serve, and why a
/// file it was given was refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Served {
    /// The server process that said so, so a stale file is never believed.
    pub pid: u32,
    /// Whether this is the server's own self-signed certificate.
    pub own: bool,
    pub issuer: String,
    /// RFC 3339.
    pub expires: String,
    /// Why the certificate in `certificate.pem` is not the one served.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// What the server running in `root` says it serves.
pub fn served(root: &Path) -> Option<Served> {
    let bytes = read_kept(&root.join(DIRECTORY).join(SERVED), KEPT_LIMIT, false).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The certificate the desk serves now, as far as renewing it goes.
#[derive(Clone, Debug)]
struct Held {
    not_before: SystemTime,
    not_after: SystemTime,
    /// Its ARI id, from its authority key identifier and serial number.
    id: Option<CertificateIdentifier<'static>>,
    /// When this desk received it: when it wrote the file it keeps it in.
    received: Option<SystemTime>,
    /// Which certificate it is: its serial number and end, in hex and
    /// seconds, to keep what renewal information said for it alone.
    serial: String,
}

impl Held {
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
            not_before: certificate::at(validity.not_before.timestamp()),
            not_after: certificate::at(validity.not_after.timestamp()),
            id,
            received: None,
            serial: format!(
                "{}/{}",
                hex::encode(parsed.tbs_certificate.raw_serial()),
                validity.not_after.timestamp()
            ),
        })
    }

    /// The last moment a renewal is due by: a fifth of the certificate's
    /// life before it ends, so failed tries still have time.
    fn latest(&self) -> SystemTime {
        let life = self
            .not_after
            .duration_since(self.not_before)
            .unwrap_or_default();
        self.not_after - life / KEPT_SHARE
    }

    /// The part of ARI's window that is safe to renew in: none when it ends
    /// before the certificate began, ends before it opens, or opens in the
    /// last fifth of the certificate's life or after it; else no earlier
    /// than the certificate's start and no later than [`Self::latest`]. A
    /// window that has already closed is the server asking for a renewal
    /// now (RFC 9773 §4.2), as for a certificate it is about to revoke.
    fn safe_window(
        &self,
        (start, end): (SystemTime, SystemTime),
    ) -> Option<(SystemTime, SystemTime)> {
        let latest = self.latest();
        if end < start || end <= self.not_before || start >= latest {
            return None;
        }
        Some((start.max(self.not_before), end.min(latest)))
    }
}

/// Where the renewal schedule stands between tries.
#[derive(Debug)]
struct Schedule {
    failures: u32,
    /// When a failed order is made again.
    retry: Option<SystemTime>,
    /// When setting up the account, which failed, is tried again. It orders
    /// nothing, and neither moves nor clears [`Self::retry`]: once it works,
    /// the certificate held is scheduled as before.
    setup_retry: Option<SystemTime>,
    /// The failure last logged, so the same one is not logged on every try.
    said: Option<Failure>,
    /// Where in ARI's window this certificate is renewed, from 0 to 1: chosen
    /// once per certificate, so asking again does not move it earlier.
    pick: f64,
    /// [`LetsEncrypt::fresh`].
    fresh: Duration,
}

impl Schedule {
    fn new(pick: f64, fresh: Duration) -> Self {
        Self {
            failures: 0,
            retry: None,
            setup_retry: None,
            said: None,
            pick,
            fresh,
        }
    }

    /// The schedule a start picks up from `renewal.json`: the failures so
    /// far, and a retry time not yet reached, kept to, unless it is further
    /// off than any Retry-After this would keep to.
    fn restore(renewal: Option<&Renewal>, now: SystemTime, pick: f64, fresh: Duration) -> Self {
        let mut schedule = Self::new(pick, fresh);
        let Some(renewal) = renewal else {
            return schedule;
        };
        schedule.failures = renewal.failures;
        let pending = |text: Option<&String>| {
            text.and_then(|text| parse_time(text))
                .filter(|retry| *retry > now)
                .map(|retry| retry.min(now + LONGEST_HINT))
        };
        // A record from before the two were kept apart has one, `retry`.
        let (order, setup) = match (&renewal.order_retry, &renewal.setup_retry) {
            (None, None) if renewal.setup => (None, Some(&renewal.retry)),
            (None, None) => (Some(&renewal.retry), None),
            (order, setup) => (order.as_ref(), setup.as_ref()),
        };
        schedule.retry = pending(order);
        schedule.setup_retry = pending(setup);
        schedule
    }

    /// When the next order is due: at once with no certificate in hand, at
    /// its retry time after a failed one, else inside ARI's window where it
    /// is safe, or at half the certificate's life without one; with a
    /// certificate in hand, retries included, never before [`Self::fresh`]
    /// has passed from its notBefore or from when this desk received it, so
    /// one dated back into its window, or past half its life, is not ordered
    /// again at once. A retry of setting up the account is not an order, and
    /// is waited for by the caller.
    fn due(
        &self,
        now: SystemTime,
        held: Option<&Held>,
        window: Option<(SystemTime, SystemTime)>,
    ) -> SystemTime {
        let Some(held) = held else {
            return self.retry.unwrap_or(now);
        };
        let held_since = held
            .received
            .map_or(held.not_before, |received| received.max(held.not_before));
        if let Some(retry) = self.retry {
            return retry.max(held_since + self.fresh);
        }
        let (start, end) = window
            .and_then(|window| held.safe_window(window))
            .unwrap_or_else(|| {
                let half = held
                    .not_after
                    .duration_since(held.not_before)
                    .unwrap_or_default()
                    / 2;
                (held.not_before + half, held.not_before + half)
            });
        let due = start
            + end
                .duration_since(start)
                .unwrap_or_default()
                .mul_f64(self.pick);
        due.max(held_since + self.fresh)
    }

    /// An order failed: as [`Self::failed_at`].
    #[cfg(test)]
    fn failed(
        &mut self,
        failure: &Failure,
        now: SystemTime,
        jitter: f64,
        hint: Option<SystemTime>,
    ) -> bool {
        self.failed_at(failure, now, jitter, hint, false)
    }

    /// An order, or setting up the account (`setup`), failed at `now`: when
    /// it is tried again, and whether the failure is new enough to log. The
    /// wait doubles from [`FIRST_RETRY`] to [`SLOWEST`], and `jitter`, from
    /// 0 to 1, adds up to half again; a Retry-After `hint` from Let's Encrypt
    /// that is later is kept to instead, up to [`LONGEST_HINT`]. The two
    /// retries are kept apart, so neither moves the other.
    fn failed_at(
        &mut self,
        failure: &Failure,
        now: SystemTime,
        jitter: f64,
        hint: Option<SystemTime>,
        setup: bool,
    ) -> bool {
        self.failures = self.failures.saturating_add(1);
        let doubled = FIRST_RETRY.saturating_mul(1 << self.failures.saturating_sub(1).min(16));
        let wait = doubled
            .min(SLOWEST)
            .mul_f64(1.0 + jitter.clamp(0.0, 1.0) / 2.0);
        let mut retry = now + wait;
        if let Some(hint) = hint {
            retry = retry.max(hint.min(now + LONGEST_HINT));
        }
        if setup {
            self.setup_retry = Some(retry);
        } else {
            self.retry = Some(retry);
        }
        let new = self.said.as_ref() != Some(failure);
        self.said = Some(failure.clone());
        new
    }

    fn succeeded(&mut self, pick: f64) {
        *self = Self::new(pick, self.fresh);
    }

    /// Setting up the account worked again: its retry is done, and the
    /// certificate held is scheduled as before, an order's retry included;
    /// the failures so far still count towards the next wait.
    fn set_up(&mut self) {
        self.setup_retry = None;
    }
}

/// A number from 0 to 1, for where in a window and how much jitter.
fn random_fraction() -> f64 {
    // Entropy that fails leaves the schedule unjittered, never unscheduled.
    let bits = getrandom::u64().unwrap_or(0) >> 11;
    bits as f64 / (1_u64 << 53) as f64
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Answer = http::Response<UnsyncBoxBody<Bytes, BoxError>>;
type Sending = Pin<Box<dyn Future<Output = Result<Answer, BoxError>> + Send>>;

/// How requests reach the ACME server: HTTPS from this machine, or a test's
/// server in the same process.
pub(super) trait Transport: Send + Sync + 'static {
    fn send(&self, request: http::Request<BodyWrapper<Bytes>>) -> Sending;
}

type Https = hyper_util::client::legacy::Client<
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>,
    BodyWrapper<Bytes>,
>;

impl Transport for Https {
    fn send(&self, request: http::Request<BodyWrapper<Bytes>>) -> Sending {
        let sent = self.request(request);
        Box::pin(async move {
            let answer = sent.await?;
            Ok(answer.map(|body| body.map_err(BoxError::from).boxed_unsync()))
        })
    }
}

/// instant-acme's client, as its own default is, HTTPS only and verified
/// by the platform, or by `root` alone for a test's server.
fn https(root: Option<&Path>) -> Result<Https, Failure> {
    let unusable = |error: String| {
        Failure::new(
            "Let's Encrypt could not be reached",
            CHECK_LOG,
            format!("the HTTPS client could not be made: {error}"),
        )
    };
    let builder = hyper_rustls::HttpsConnectorBuilder::new();
    let builder = match root {
        Some(root) => {
            let der =
                CertificateDer::from_pem_file(root).map_err(|error| unusable(error.to_string()))?;
            let mut roots = tokio_rustls::rustls::RootCertStore::empty();
            roots
                .add(der)
                .map_err(|error| unusable(error.to_string()))?;
            builder.with_tls_config(
                tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
                    tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .map_err(|error| unusable(error.to_string()))?
                .with_root_certificates(roots)
                .with_no_client_auth(),
            )
        }
        None => builder
            .try_with_platform_verifier()
            .map_err(|error| unusable(error.to_string()))?,
    };
    Ok(
        hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
            .build(builder.https_only().enable_http1().enable_http2().build()),
    )
}

/// The client instant-acme is given: each answer must arrive whole within
/// [`REQUEST_WAIT`], its body included, and hold at most [`ANSWER_LIMIT`]
/// bytes; its Retry-After is put in a form no later than [`LONGEST_HINT`]
/// before instant-acme reads it (instant-acme adds the seconds unchecked);
/// and a Retry-After on a rate limit or an unavailable server is kept in
/// `hint` for the schedule.
struct Bounded {
    transport: Arc<dyn Transport>,
    hint: Arc<Mutex<Option<SystemTime>>>,
}

impl HttpClient for Bounded {
    fn request(
        &self,
        request: http::Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, instant_acme::Error>> + Send>> {
        let sent = self.transport.send(request);
        let hint = self.hint.clone();
        Box::pin(async move {
            fn late() -> instant_acme::Error {
                let said: BoxError =
                    format!("no whole answer within {} seconds", REQUEST_WAIT.as_secs()).into();
                instant_acme::Error::Other(said)
            }
            let deadline = tokio::time::Instant::now() + REQUEST_WAIT;
            let answer = tokio::time::timeout_at(deadline, sent)
                .await
                .map_err(|_| late())?
                .map_err(instant_acme::Error::Other)?;
            let (mut parts, body) = answer.into_parts();
            let now = SystemTime::now();
            normalise_retry_after(&mut parts.headers, now);
            if matches!(parts.status.as_u16(), 429 | 503)
                && let Some(at) = retry_after(&parts.headers, now)
            {
                *lock(&hint) = Some(at);
            }
            let mut body = body;
            let mut bytes = Vec::new();
            let read = async {
                while let Some(frame) = body.frame().await {
                    let frame = frame.map_err(|error| error.to_string())?;
                    if let Ok(data) = frame.into_data() {
                        if bytes.len() + data.len() > ANSWER_LIMIT {
                            return Err(format!(
                                "the answer is over the length limit of {ANSWER_LIMIT} bytes"
                            ));
                        }
                        bytes.extend_from_slice(&data);
                    }
                }
                Ok(())
            };
            tokio::time::timeout_at(deadline, read)
                .await
                .map_err(|_| late())?
                .map_err(|said| instant_acme::Error::Other(said.into()))?;
            Ok(BytesResponse::from(http::Response::from_parts(
                parts,
                http_body_util::Full::new(Bytes::from(bytes)),
            )))
        })
    }
}

/// A Retry-After header: seconds, or an HTTP date; never later than
/// [`LONGEST_HINT`] from `now`, however many seconds it says.
fn retry_after(headers: &http::HeaderMap, now: SystemTime) -> Option<SystemTime> {
    let value = headers
        .get(http::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    // delay-seconds is any run of digits, so one too long for a number is
    // a very long time, not none.
    let at = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        let seconds = value.parse::<u64>().unwrap_or(u64::MAX);
        now.checked_add(Duration::from_secs(seconds.min(LONGEST_HINT.as_secs())))?
    } else {
        chrono::DateTime::parse_from_rfc2822(value)
            .ok()
            .map(SystemTime::from)?
    };
    Some(at.min(now + LONGEST_HINT))
}

/// Puts a Retry-After in a form whatever reads it next can add to the time
/// safely: as seconds, at most [`LONGEST_HINT`]'s; one that cannot be read
/// is removed.
fn normalise_retry_after(headers: &mut http::HeaderMap, now: SystemTime) {
    if !headers.contains_key(http::header::RETRY_AFTER) {
        return;
    }
    let seconds =
        retry_after(headers, now).map(|at| at.duration_since(now).unwrap_or_default().as_secs());
    headers.remove(http::header::RETRY_AFTER);
    if let Some(seconds) = seconds {
        headers.insert(http::header::RETRY_AFTER, http::HeaderValue::from(seconds));
    }
}

/// The desk's certificate keeper, run for as long as it serves.
pub(super) struct Renewer {
    acme: LetsEncrypt,
    name: Name,
    dir: PathBuf,
    challenges: Arc<Challenges>,
    provider: Arc<CryptoProvider>,
    /// A test's ACME server; none for HTTPS.
    transport: Option<Arc<dyn Transport>>,
    /// The last Retry-After a rate limit or an unavailable server gave.
    hint: Arc<Mutex<Option<SystemTime>>>,
    /// Why the certificate kept here was last refused, said once.
    refused: Option<String>,
    /// [`TRY_WAIT`]; a test's own is shorter than one request's
    /// [`REQUEST_WAIT`], so a stall is ended by the whole try's deadline.
    try_wait: Duration,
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
            transport: None,
            hint: Arc::default(),
            refused: None,
            try_wait: TRY_WAIT,
        })
    }

    pub(super) fn certificate(&self) -> PathBuf {
        self.dir.join(CERTIFICATE)
    }

    pub(super) fn served(&self) -> PathBuf {
        self.dir.join(SERVED)
    }

    pub(super) fn name(&self) -> &Name {
        &self.name
    }

    /// The certificate kept here, if it can be served now for this name; a
    /// kept file that cannot is as good as none, and is replaced.
    fn held(&mut self, now: SystemTime) -> Option<Held> {
        let path = self.certificate();
        let read = read_kept(&path, certificate::PEM_LIMIT, true)
            .map_err(|error| format!("could not be read: {error}"))
            .and_then(|pem| certificate::usable(&pem, &self.provider, now, &self.name));
        match read {
            Ok(pair) => {
                self.refused = None;
                let mut held = Held::parse(pair.end_entity_cert().ok()?)?;
                // The file is written only when a certificate arrives; a
                // time after now is a clock that moved, and is not used.
                held.received = fs::symlink_metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .filter(|written| *written <= now);
                Some(held)
            }
            Err(why) => {
                if path.exists() && self.refused.as_ref() != Some(&why) {
                    eprintln!(
                        "[remote] Let's Encrypt: the certificate kept in {} {why}, so a new one is asked for",
                        path.display()
                    );
                }
                self.refused = Some(why);
                None
            }
        }
    }

    pub(super) async fn run(mut self, cancel: CancellationToken) {
        eprintln!(
            "[remote] Let's Encrypt: this server gets and renews its own certificate for {}, checked on port 443. Choosing --tls letsencrypt accepts Let's Encrypt's subscriber agreement ({AGREEMENT}); no email address is sent; the certificate, and so this address, is published in public certificate logs.",
            self.name.text()
        );
        let renewal = read_kept(&self.dir.join(RENEWAL), KEPT_LIMIT, true)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Renewal>(&bytes).ok());
        let mut schedule = Schedule::restore(
            renewal.as_ref(),
            SystemTime::now(),
            random_fraction(),
            self.acme.fresh,
        );
        let mut account = None;
        let mut ari_said = false;
        // What renewal information last said, for which certificate, and when
        // it may be asked again: kept to until then, across restarts too, so
        // its Retry-After holds and an early window it gave is not forgotten.
        let mut asked = read_kept(&self.dir.join(ARI), KEPT_LIMIT, true)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Asked>(&bytes).ok());
        loop {
            let now = SystemTime::now();
            let held = self.held(now);
            // An order's retry still to come is waited out before anything
            // else is asked of Let's Encrypt; the order sets the account up
            // itself.
            let ordering_later = schedule.retry.is_some_and(|retry| retry > now);
            // A retry of setting up the account is waited for and made
            // again; it orders nothing by itself.
            if let Some(retry) = schedule.setup_retry.filter(|retry| *retry > now)
                && !ordering_later
            {
                let wait = retry.duration_since(now).unwrap_or_default();
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(wait) => continue,
                }
            }
            if held.as_ref().is_some_and(|held| held.id.is_some())
                && !ordering_later
                && (account.is_none() || schedule.setup_retry.is_some())
            {
                let ready = tokio::select! {
                    () = cancel.cancelled() => return,
                    ready = self.set_up(&mut account) => ready,
                };
                if let Err(failure) = ready {
                    self.failed(&mut schedule, failure, true);
                    continue;
                }
                if schedule.setup_retry.is_some() {
                    schedule.set_up();
                    self.keep(&schedule);
                }
            }
            let mut recheck = None;
            let window = match (&held, schedule.retry) {
                (Some(held), None) if held.id.is_some() => {
                    let known = asked
                        .as_ref()
                        .filter(|asked| asked.certificate == held.serial);
                    match known.map(|known| (known.next(), known.window())) {
                        // Not to be asked again yet: what it said last holds.
                        Some((next, window)) if next > now => {
                            recheck = Some(next);
                            window
                        }
                        _ => {
                            let remembered = known.and_then(Asked::window);
                            let answer = tokio::select! {
                                () = cancel.cancelled() => return,
                                answer = self.renewal_window(&mut account, held) => answer,
                            };
                            let (window, next) = match answer {
                                Ok(Some((window, again))) => {
                                    ari_said = false;
                                    (Some(window), now + again.clamp(RECHECK.0, RECHECK.1))
                                }
                                Ok(None) => (None, now + RECHECK.1),
                                Err(failure) => {
                                    // ARI's own Retry-After, if it gave one,
                                    // is when to ask it again, and is no
                                    // order's business.
                                    let hint = lock(&self.hint).take();
                                    if !ari_said {
                                        eprintln!(
                                            "[remote] Let's Encrypt: its renewal information could not be read ({}); keeping to the window it gave last, or half the certificate's life, and asking again within the hour or when it said",
                                            failure.detail
                                        );
                                        ari_said = true;
                                    }
                                    let again = now + RECHECK.0;
                                    (remembered, hint.map_or(again, |hint| hint.max(again)))
                                }
                            };
                            let now_asked = Asked::new(&held.serial, window, next);
                            self.keep_asked(&now_asked);
                            asked = Some(now_asked);
                            recheck = Some(next);
                            window
                        }
                    }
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
                tried = self.attempt(&mut account, held.as_ref()) => tried,
            };
            match tried {
                Ok(until) => {
                    schedule.succeeded(random_fraction());
                    self.keep(&schedule);
                    eprintln!(
                        "[remote] Let's Encrypt: new certificate for {}, valid until {}; serving it to new connections",
                        self.name.text(),
                        chrono::DateTime::<chrono::Utc>::from(until).to_rfc3339()
                    );
                }
                Err(failure) => self.failed(&mut schedule, failure, false),
            }
        }
    }

    /// Keeps what renewal information said in ari.json, saying so in the
    /// log when it cannot.
    fn keep_asked(&self, asked: &Asked) {
        let path = self.dir.join(ARI);
        let written = serde_json::to_vec(asked)
            .map_err(io::Error::other)
            .and_then(|bytes| atomic_write(&path, &bytes));
        if let Err(error) = written {
            eprintln!(
                "[remote] Let's Encrypt: what its renewal information said could not be kept in {} ({error}); a restart may ask it again sooner",
                path.display()
            );
        }
    }

    /// The account set up for renewal information, given [`ARI_WAIT`].
    async fn set_up(&self, account: &mut Option<Account>) -> Result<(), Failure> {
        *lock(&self.hint) = None;
        tokio::time::timeout(ARI_WAIT, self.account(account))
            .await
            .unwrap_or_else(|_| Err(Failure::timed_out("setting up the account", ARI_WAIT)))
            .map(|_| ())
    }

    /// A try, or the account it needs, failed: when to try again, with
    /// Let's Encrypt's Retry-After if it gave one, logged when the failure
    /// is new and kept in renewal.json so a restart waits as long.
    fn failed(&self, schedule: &mut Schedule, failure: Failure, setup: bool) {
        let now = SystemTime::now();
        let hint = lock(&self.hint).take();
        let new = schedule.failed_at(&failure, now, random_fraction(), hint, setup);
        if new {
            let retry = if setup {
                schedule.setup_retry
            } else {
                schedule.retry
            };
            eprintln!(
                "[remote] Let's Encrypt: {} ({}). {} Trying again at {}; the server keeps the certificate it has.",
                failure.what,
                failure.detail,
                failure.check,
                rfc3339(retry.unwrap_or(now))
            );
        }
        self.keep(schedule);
    }

    /// Keeps the schedule's retries in renewal.json, with the failure last
    /// had, for a restart and `hotline status`; removes it when none is to
    /// come. Says so in the log when it cannot.
    fn keep(&self, schedule: &Schedule) {
        let path = self.dir.join(RENEWAL);
        let next = match (schedule.setup_retry, schedule.retry) {
            (Some(setup), Some(order)) => Some((setup.max(order), setup >= order)),
            (Some(setup), None) => Some((setup, true)),
            (None, Some(order)) => Some((order, false)),
            (None, None) => None,
        };
        let Some((next, setup)) = next else {
            if let Err(error) = fs::remove_file(&path)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!(
                    "[remote] Let's Encrypt: the old failure in {} could not be removed ({error}); hotline status may still show it",
                    path.display()
                );
            }
            return;
        };
        // After a restart the failure is the one renewal.json last kept.
        let (problem, check) = match schedule.said.as_ref() {
            Some(failure) => (failure.what.clone(), failure.check.to_owned()),
            None => fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Renewal>(&bytes).ok())
                .map_or_else(
                    || {
                        (
                            "Let's Encrypt could not be reached".into(),
                            BY_ITSELF.into(),
                        )
                    },
                    |kept| (kept.problem, kept.check),
                ),
        };
        let renewal = Renewal {
            problem,
            check,
            retry: rfc3339(next),
            failures: schedule.failures,
            setup,
            order_retry: schedule.retry.map(rfc3339),
            setup_retry: schedule.setup_retry.map(rfc3339),
        };
        let written = serde_json::to_vec(&renewal)
            .map_err(io::Error::other)
            .and_then(|bytes| atomic_write(&path, &bytes));
        if let Err(error) = written {
            eprintln!(
                "[remote] Let's Encrypt: when to try again could not be kept in {} ({error}); a restart may try sooner, and hotline status will not show this failure",
                path.display()
            );
        }
    }

    /// ARI's window for `held`, given [`ARI_WAIT`]: a server that has not
    /// answered by then has failed to.
    async fn renewal_window(
        &self,
        account: &mut Option<Account>,
        held: &Held,
    ) -> Result<Option<((SystemTime, SystemTime), Duration)>, Failure> {
        tokio::time::timeout(ARI_WAIT, self.window(account, held))
            .await
            .unwrap_or_else(|_| {
                Err(Failure::timed_out(
                    "asking for renewal information",
                    ARI_WAIT,
                ))
            })
    }

    /// One try, given [`TRY_WAIT`]: one that has not finished by then is
    /// stopped, which withdraws its challenge, and has failed. The
    /// Retry-After it is given, if any, is left in `hint`.
    async fn attempt(
        &self,
        account: &mut Option<Account>,
        held: Option<&Held>,
    ) -> Result<SystemTime, Failure> {
        *lock(&self.hint) = None;
        tokio::time::timeout(self.try_wait, self.obtain(account, held))
            .await
            .unwrap_or_else(|_| Err(Failure::timed_out("the try", self.try_wait)))
    }

    /// The client for one account: HTTPS, or a test's server.
    fn builder(&self) -> Result<AccountBuilder, Failure> {
        let transport: Arc<dyn Transport> = match &self.transport {
            Some(transport) => transport.clone(),
            None => Arc::new(https(self.acme.root.as_deref())?),
        };
        Ok(Account::builder_with_http(Box::new(Bounded {
            transport,
            hint: self.hint.clone(),
        })))
    }

    /// The account, loaded from its file or registered with no contact. A
    /// saved account for another ACME server is never used: one is
    /// registered with this one in its place.
    async fn account(&self, account: &mut Option<Account>) -> Result<Account, Failure> {
        if let Some(account) = account {
            return Ok(account.clone());
        }
        // The HTTPS client takes rustls's process default for the platform's
        // verifier, which a relay-only server, opening no desk, has not
        // chosen yet.
        crate::desk::install_crypto_provider();
        let path = self.dir.join(ACCOUNT);
        let saved = match read_kept(&path, KEPT_LIMIT, true) {
            Ok(bytes) => {
                let unreadable = |error: serde_json::Error| {
                    Failure::new(
                        "The Let's Encrypt account file could not be read",
                        CHECK_LOG,
                        format!("{}: {error}", path.display()),
                    )
                };
                let value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(unreadable)?;
                let directory = value
                    .get("directory")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                if directory.as_deref() == Some(self.acme.directory.as_str()) {
                    Some(serde_json::from_value::<AccountCredentials>(value).map_err(unreadable)?)
                } else {
                    eprintln!(
                        "[remote] Let's Encrypt: the saved account is for {}, not {}; registering a new one there",
                        directory
                            .as_deref()
                            .unwrap_or("an ACME server it does not name"),
                        self.acme.directory
                    );
                    None
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(Failure::new(
                    "The Let's Encrypt account file could not be read",
                    CHECK_LOG,
                    format!("{}: {error}", path.display()),
                ));
            }
        };
        let loaded = if let Some(credentials) = saved {
            self.builder()?.from_credentials(credentials).await?
        } else {
            let contact: [&str; 0] = [];
            let (account, credentials) = self
                .builder()?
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
        };
        *account = Some(loaded.clone());
        Ok(loaded)
    }

    /// ARI's suggested window for `held` and when to ask again, none where
    /// the certificate has no ARI id or the server has no renewal
    /// information, or why it could not say.
    async fn window(
        &self,
        account: &mut Option<Account>,
        held: &Held,
    ) -> Result<Option<((SystemTime, SystemTime), Duration)>, Failure> {
        let Some(id) = held.id.as_ref() else {
            return Ok(None);
        };
        let account = self.account(account).await?;
        match account.renewal_info(id).await {
            Ok((info, again)) => {
                let window = info.suggested_window;
                Ok(Some(((window.start.into(), window.end.into()), again)))
            }
            Err(instant_acme::Error::Unsupported(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// One try: an order for the name, its challenge answered on the
    /// listener, and the certificate written in place of the one held once
    /// it is checked. Returns when the new certificate stops being valid.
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
        // limits. Only a refusal of the replacement itself is asked again
        // without it (see `replacement_refused`).
        let replacing = held.and_then(|held| held.id.clone());
        let mut order = match replacing {
            Some(id) => match account.new_order(&new().replaces(id)).await {
                Ok(order) => order,
                Err(error) if replacement_refused(&error) => {
                    eprintln!(
                        "[remote] Let's Encrypt: it would not take this order as the certificate's replacement ({error}); ordering a new certificate instead"
                    );
                    account.new_order(&new()).await?
                }
                Err(error) => return Err(error.into()),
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
        // Checked whole, in the bytes that are then written, before they
        // replace the certificate being served.
        let (pem, leaf) = self
            .issued(&chain, &key, SystemTime::now())
            .map_err(|why| {
                Failure::new(
                    "Let's Encrypt sent a certificate this server cannot use",
                    CHECK_LOG,
                    format!("the certificate it sent {why}"),
                )
            })?;
        atomic_write(&self.certificate(), &pem).map_err(kept("certificate"))?;
        Ok(leaf.not_after)
    }

    /// What this desk keeps from an issued `chain` and the `key` it made
    /// for the order: only the chain's certificates, then that key, as one
    /// PEM no larger than the desk ever reads back ([`certificate::PEM_LIMIT`]),
    /// once the key goes with the first certificate, it is valid `now`, it
    /// names the public URL's host and nothing else, and the chain leads to
    /// a trusted root for that host. Only certificates are kept: an answer
    /// with a key in it, or another block the PEM reader knows, is refused;
    /// a block with a label it does not know is skipped, and never kept.
    fn issued(&self, chain: &str, key: &str, now: SystemTime) -> Result<(Vec<u8>, Held), String> {
        let mut certificates = Vec::new();
        let mut rest = chain.as_bytes();
        loop {
            match pem::from_buf(&mut rest) {
                Ok(Some((SectionKind::Certificate, der))) => {
                    certificates.push(CertificateDer::from(der));
                }
                Ok(Some((kind, _))) => {
                    return Err(format!("came with a {kind:?} beside its certificates"));
                }
                Ok(None) => break,
                Err(error) => return Err(format!("is not PEM: {error:?}")),
            }
        }
        if certificates.is_empty() {
            return Err("has no certificate in it".into());
        }
        let key = PrivatePkcs8KeyDer::from_pem_slice(key.as_bytes())
            .map_err(|error| format!("could not be put with this server's own key: {error:?}"))?;
        let mut kept = String::new();
        for certificate in &certificates {
            pem_block(&mut kept, "CERTIFICATE", certificate);
        }
        pem_block(&mut kept, "PRIVATE KEY", key.secret_pkcs8_der());
        if kept.len() as u64 > certificate::PEM_LIMIT {
            return Err(format!(
                "is {} bytes with its key, more than the {} this server reads",
                kept.len(),
                certificate::PEM_LIMIT
            ));
        }
        let served = certificate::usable(kept.as_bytes(), &self.provider, now, &self.name)?;
        self.trusted(&served, now)?;
        let leaf = served
            .end_entity_cert()
            .ok()
            .and_then(|leaf| Held::parse(leaf))
            .ok_or("has no certificate this server can parse")?;
        Ok((kept.into_bytes(), leaf))
    }

    /// Whether `pair`'s chain leads to a trusted root for the public URL's
    /// host at `now`: the platform's roots, as a phone's, or a test's own.
    fn trusted(&self, pair: &CertifiedKey, now: SystemTime) -> Result<(), String> {
        let verifier: Arc<dyn ServerCertVerifier> = match &self.acme.issuers {
            Some(path) => {
                let mut roots = tokio_rustls::rustls::RootCertStore::empty();
                for root in CertificateDer::pem_file_iter(path).map_err(message)? {
                    roots.add(root.map_err(message)?).map_err(message)?;
                }
                WebPkiServerVerifier::builder_with_provider(Arc::new(roots), self.provider.clone())
                    .build()
                    .map_err(message)?
            }
            None => Arc::new(
                rustls_platform_verifier::Verifier::new(self.provider.clone()).map_err(message)?,
            ),
        };
        let (leaf, intermediates) = pair.cert.split_first().ok_or("has no certificate in it")?;
        let since = now.duration_since(std::time::UNIX_EPOCH).map_err(message)?;
        verifier
            .verify_server_cert(
                leaf,
                intermediates,
                &self.name.server_name()?,
                &[],
                UnixTime::since_unix_epoch(since),
            )
            .map(|_| ())
            .map_err(|error| {
                format!(
                    "does not lead to a trusted root for {}: {}",
                    self.name.text(),
                    message(error)
                )
            })
    }
}

/// Appends `der` to `pem` as one block labelled `label`, in lines of 64.
fn pem_block(pem: &mut String, label: &str, der: &[u8]) {
    use base64::Engine as _;
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let _ = writeln!(pem, "-----BEGIN {label}-----");
    for line in text.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap_or_default());
        pem.push('\n');
    }
    let _ = writeln!(pem, "-----END {label}-----");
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

/// Makes `dir` the desk's user's alone, as the room is: made with mode 0700
/// when it is new, so it is never open to anyone else even for a moment;
/// and when it is already there, a directory of this user's, not a link,
/// closed to anyone else through a handle that does not follow links.
fn private_directory(dir: &Path) -> io::Result<()> {
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "only Unix sets a mode on the builder")
    )]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let handle = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir)
            .map_err(|error| {
                io::Error::new(error.kind(), format!("it is not a directory ({error})"))
            })?;
        let metadata = handle.metadata()?;
        // SAFETY: geteuid takes no arguments and cannot fail.
        if !metadata.is_dir() || metadata.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "it is not a directory of this user's",
            ));
        }
        if metadata.mode() & 0o077 != 0 {
            handle.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    {
        crate::credentials::check_private_path(dir)?;
        if !dir.is_dir() {
            return Err(io::Error::other("it is not a directory"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
