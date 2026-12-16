//! Same-network discovery for Add a desk (task-606, discovery).
//!
//! A desk invitation made at the desktop app's own window is advertised on
//! the local network for its two minutes (D.1), and Add a desk's Link desks
//! route looks for one (D.2). What a look hears is an address and a key and
//! proves nothing: anything on the network can answer with any name and any
//! key. So a claim started from a found row carries no invitation secret,
//! and the six digits are the only check (D.3, D.4). They are made so a
//! machine in the middle cannot steer them: from both desks' keys and a
//! nonce from each, where the inviting desk fixed its nonce (by publishing
//! its commitment) before the claiming desk chose its own, and reveals it
//! only in the answer that spends the window. Not from the handshake hash,
//! which a machine answering the claim itself could grind in seconds.
//!
//! The inviting desk's person types the code the claiming desk shows; the
//! claiming desk's person presses Done once that desk took it. Neither side
//! finishes by itself.
//!
//! The network is behind [`Network`], so the rules are tested without a
//! socket; [`mdns`] is the real one, on `mdns-sd`.
use super::*;
use crate::contract::{DeskDiscovery, FoundDesk, FoundLink, LinkInvited, LinkReach, PairKind};
use crate::linked::{self, Record};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::net::SocketAddr;
use std::time::Duration;

#[cfg(test)]
pub(crate) mod fake;
pub(super) mod mdns;

/// The DNS-SD service a desk invitation is advertised under.
pub(super) const SERVICE: &str = "_hotline._tcp.local.";
/// How long a look asks: with the crate's schedule, two queries.
pub(super) const ASKING: Duration = Duration::from_secs(2);
/// How long a look listens at most, asking nothing more (F4): as long as an
/// invitation lasts, so one made while the page is open is heard.
pub(super) const LISTENING: Duration = Duration::from_secs(120);
/// How often a look reads what its daemon heard.
const READ_EVERY: Duration = Duration::from_millis(100);
/// The most rows a look keeps: the first so many distinct keys. A look
/// that holds them ends.
pub(super) const ROWS_MAX: usize = 8;
/// The most records a look's library may keep (every record it caches:
/// PTR, SRV, TXT, address and NSEC records and subtypes, together). A look past it ends, so a network that
/// floods it with announcements cannot grow it for two minutes.
pub(super) const KEPT_MAX: usize = 256;
/// The most addresses a row keeps.
pub(super) const ADDRESSES_MAX: usize = 2;
/// The longest name a row shows, and an advertisement says.
const NAME_MAX: usize = 40;
/// How long invitations are paste only after two found claims in a row
/// ended unconfirmed.
pub(super) const PASTE_ONLY_FOR_MS: i64 = 10 * 60_000;
/// What a found desk is told when its answer does not hold.
pub(crate) const NOT_VERIFIED: &str = "Couldn't verify that desk";
/// What the inviting desk is told of a wrong code.
pub(crate) const CODE_MISMATCH: &str = "That code doesn't match";

/// The commitment an advertisement carries to the nonce `nb`.
pub(crate) fn commitment(nb: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"hotline/found-commit/1")
        .chain_update(nb)
        .finalize()
        .into()
}

/// The six digits both desks show for one found claim: from the claiming
/// desk's key `a`, the inviting desk's key `b`, and each one's nonce. Never
/// the handshake hash, and nothing either side picks after seeing the
/// other's nonce.
pub(crate) fn code(a: &[u8], b: &[u8], na: &[u8; 32], nb: &[u8; 32]) -> String {
    let digest = Sha256::new()
        .chain_update(b"hotline/found-code/1")
        .chain_update(a)
        .chain_update(b)
        .chain_update(na)
        .chain_update(nb)
        .finalize();
    sealed::six_digits(&digest)
}

/// One address of this computer's, with its network's prefix length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Subnet {
    pub ip: IpAddr,
    pub prefix: u8,
}
impl Subnet {
    /// Whether `ip` is on this network.
    pub(crate) fn holds(&self, ip: IpAddr) -> bool {
        match (self.ip, ip) {
            (IpAddr::V4(own), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix.min(32)))
                    .unwrap_or(0);
                u32::from(own) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(own), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix.min(128)))
                    .unwrap_or(0);
                u128::from(own) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

/// An IPv4 address written as IPv6 is read as IPv4.
pub(crate) fn plain_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        ip @ IpAddr::V4(_) => ip,
    }
}

/// Whether `ip` is on a private network: 10/8, 172.16/12, 192.168/16 or an
/// IPv6 unique local address (fc00::/7). Never loopback, link-local, a
/// carrier-grade or tailnet address, or one on the internet.
pub(crate) fn private(ip: IpAddr) -> bool {
    match plain_ip(ip) {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

/// One address of one of this computer's interfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Interface {
    pub name: String,
    pub subnet: Subnet,
}

/// The one network discovery runs on: the interface holding the address
/// this computer's default route leaves from (`route`, the address
/// `network::addresses` puts first), and its private addresses only. On a
/// test rig's loopback listener (`loopback`), its loopback ones too. Not a
/// bridge to a teammate's computer, a VPN or a tunnel the computer also
/// has: nothing is advertised on, looked on, or taken from any of them.
/// No default route, or none private on its interface: none.
pub(crate) fn home(interfaces: &[Interface], route: Option<IpAddr>, loopback: bool) -> Vec<Subnet> {
    let Some(route) = route.map(plain_ip) else {
        return Vec::new();
    };
    let Some(on) = interfaces
        .iter()
        .find(|interface| interface.subnet.ip == route)
    else {
        return Vec::new();
    };
    interfaces
        .iter()
        .filter(|interface| interface.name == on.name)
        .map(|interface| interface.subnet)
        .filter(|subnet| private(subnet.ip) || (loopback && subnet.ip.is_loopback()))
        .collect()
}

/// The name an advertisement says: plain, and at most [`NAME_MAX`]
/// characters, so even one of four-byte characters fits a TXT entry's 255
/// bytes and the advertisement still goes out.
pub(crate) fn advertised_name(name: &str) -> String {
    linked::plain(name, NAME_MAX)
}

/// Whether a claim from `peer` came from this desk's own network: a private
/// address on a subnet of one of `subnets` (see [`home`]). On a test rig's
/// own loopback listener (`loopback`), a loopback peer too, as nowhere else.
pub(crate) fn on_network(peer: IpAddr, subnets: &[Subnet], loopback: bool) -> bool {
    let peer = plain_ip(peer);
    if loopback && peer.is_loopback() {
        return true;
    }
    private(peer) && subnets.iter().any(|subnet| subnet.holds(peer))
}

/// What an invitation's advertisement says (D.1), and nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Advertisement {
    /// `Hotline-<8 random hex>`, new for each window.
    pub instance: String,
    pub port: u16,
    /// The listener's own private addresses; the daemon runs only on the
    /// interfaces holding them.
    pub addresses: Vec<IpAddr>,
    /// `v`, `kind`, `name`, `key`, `c`, `gen`.
    pub txt: Vec<(&'static str, String)>,
}

/// One instance a look heard, as the network said it: hostile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    pub port: u16,
    pub addresses: Vec<IpAddr>,
    pub txt: Vec<(String, String)>,
}

/// The local network as discovery uses it.
pub(crate) trait Network: Send + Sync {
    /// Every address of this computer's interfaces.
    fn interfaces(&self) -> Vec<Interface>;
    /// The address this computer's default route leaves from; none without
    /// a default route.
    fn route(&self) -> Option<IpAddr>;
    /// Starts advertising `ad`, on the interfaces holding its addresses
    /// only. None when it cannot: then there is no advertisement, and no
    /// error. Dropping what it answers ends it, with a goodbye.
    fn advertise(&self, ad: &Advertisement) -> Option<Box<dyn Advertising>>;
    /// Starts a look on the interfaces holding `on`: it asks for
    /// [`SERVICE`] until [`Looking::stop_asking`], and hears answers and
    /// announcements until it is dropped, which ends it. None when it cannot
    /// (no permission, the port held, no interface): an empty look.
    fn look(&self, on: &[IpAddr]) -> Option<Box<dyn Looking>>;
}
/// A running advertisement. Dropped, it ends with a goodbye.
pub(crate) trait Advertising: Send + Sync {}
/// A running look. Dropped, it ends, and nothing of it is left.
pub(crate) trait Looking: Send {
    /// What it heard since last asked, without waiting.
    fn heard(&mut self) -> Vec<Heard>;
    /// Asks no more; it still hears.
    fn stop_asking(&mut self);
    /// How many records its library keeps now, as the library last said;
    /// none when it cannot say.
    fn kept(&mut self) -> Option<usize>;
}

/// No network: what a test that does not name one runs on, so no unit test
/// opens a multicast socket by accident.
#[cfg(test)]
pub(crate) struct Offline;
#[cfg(test)]
impl Network for Offline {
    fn interfaces(&self) -> Vec<Interface> {
        Vec::new()
    }
    fn route(&self) -> Option<IpAddr> {
        None
    }
    fn advertise(&self, _: &Advertisement) -> Option<Box<dyn Advertising>> {
        None
    }
    fn look(&self, _: &[IpAddr]) -> Option<Box<dyn Looking>> {
        None
    }
}

/// What an advertisement says of where this desk is (D.1): its listener's
/// port, and only those of the listener's own addresses (`endpoints`) that
/// are on its one network (`home`, see [`home`]): private, on the default
/// route's interface. On a test rig's loopback listener (`loopback`), its
/// loopback address, as nowhere else, while it has a network at all. None
/// left: no advertisement.
pub(crate) fn advertised_addresses(
    endpoints: &[String],
    home: &[Subnet],
    loopback: bool,
) -> Option<(u16, Vec<IpAddr>)> {
    if home.is_empty() {
        return None;
    }
    let listener: Vec<SocketAddr> = endpoints
        .iter()
        .filter_map(|endpoint| endpoint.strip_prefix("https://")?.parse().ok())
        .collect();
    let port = listener.first()?.port();
    let mut addresses: Vec<IpAddr> = listener
        .iter()
        .filter(|address| address.port() == port)
        .map(|address| plain_ip(address.ip()))
        .filter(|ip| {
            (private(*ip) && home.iter().any(|subnet| subnet.ip == *ip))
                || (loopback && ip.is_loopback())
        })
        .collect();
    addresses.sort();
    addresses.dedup();
    (!addresses.is_empty()).then_some((port, addresses))
}

/// The address a found desk's listener is at, as a row says it:
/// `https://<bare IP>:<port>`, and nothing else.
fn address_of(at: &str) -> Option<SocketAddr> {
    let address: SocketAddr = at.strip_prefix("https://")?.parse().ok()?;
    (network::endpoint(&address.ip().to_string(), address.port()) == at).then_some(address)
}

/// The fields a row is made of, from the network or from a window.
struct Said<'a> {
    v: &'a str,
    kind: &'a str,
    name: &'a str,
    key: &'a str,
    commit: &'a str,
    generation: &'a str,
    addresses: Vec<SocketAddr>,
}

/// A row this desk may show and claim, or none (D.2): `v` 1, `kind` desk,
/// a key and a commitment of 32 bytes each, a key not this desk's own
/// (`own_key`), a generation at the floor, and at least one address kept
/// by [`kept_addresses`]. The one rule for what a look hears and for a row
/// a window hands back.
fn row(said: Said<'_>, own_key: &str, subnets: &[Subnet], loopback: bool) -> Option<FoundDesk> {
    let decoded = |text: &str| -> Option<String> {
        let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()?;
        Some(URL_SAFE_NO_PAD.encode(bytes))
    };
    if said.v != "1" || said.kind != "desk" {
        return None;
    }
    let key = decoded(said.key)?;
    let commit = decoded(said.commit)?;
    let generation: u32 = said.generation.parse().ok()?;
    if key == own_key || !floor::current(Some(u64::from(generation))) {
        return None;
    }
    let at = kept_addresses(&said.addresses, subnets, loopback);
    if at.is_empty() {
        return None;
    }
    let name = linked::plain(said.name, NAME_MAX);
    Some(FoundDesk {
        name: if name.is_empty() { "Desk".into() } else { name },
        key,
        commit,
        at,
        generation,
    })
}

/// The addresses of a found desk this desk may claim at and dial (your
/// point 4): each held to the strict rule a dial back is
/// (`client::dial_back_at`: a bare IP, never loopback or link-local), and,
/// since nobody pasted it, a private address inside a subnet of one of this
/// desk's own interfaces, at a port of 1024 or above. At most two, IPv4
/// first.
fn kept_addresses(addresses: &[SocketAddr], subnets: &[Subnet], loopback: bool) -> Vec<String> {
    let mut kept: Vec<SocketAddr> = addresses
        .iter()
        .map(|address| SocketAddr::new(plain_ip(address.ip()), address.port()))
        .filter(|address| address.port() >= 1024 && on_network(address.ip(), subnets, loopback))
        .collect();
    kept.sort_by_key(|address| (address.is_ipv6(), *address));
    kept.dedup();
    kept.into_iter()
        .map(|address| network::endpoint(&address.ip().to_string(), address.port()))
        .filter(|url| {
            let reach = LinkReach {
                url: Some(url.clone()),
                ..LinkReach::default()
            };
            client::dial_back_at(reach, "found", loopback).is_some_and(|kept| kept.url.is_some())
        })
        .take(ADDRESSES_MAX)
        .collect()
}

/// A row from what a look heard.
pub(crate) fn heard_row(
    heard: &Heard,
    own_key: &str,
    subnets: &[Subnet],
    loopback: bool,
) -> Option<FoundDesk> {
    let field = |key: &str| -> &str {
        heard
            .txt
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map_or("", |(_, value)| value.as_str())
    };
    let said = Said {
        v: field("v"),
        kind: field("kind"),
        name: field("name"),
        key: field("key"),
        commit: field("c"),
        generation: field("gen"),
        addresses: heard
            .addresses
            .iter()
            .map(|ip| SocketAddr::new(*ip, heard.port))
            .collect(),
    };
    row(said, own_key, subnets, loopback)
}

/// A row a window handed back, checked again by the same rule: it is as
/// untrusted as a pasted link. None unless it comes back whole.
pub(crate) fn handed_back(
    desk: &FoundDesk,
    own_key: &str,
    subnets: &[Subnet],
    loopback: bool,
) -> Option<FoundDesk> {
    if desk.at.is_empty() || desk.at.len() > ADDRESSES_MAX {
        return None;
    }
    let addresses = desk
        .at
        .iter()
        .map(|at| address_of(at))
        .collect::<Option<Vec<_>>>()?;
    let generation = desk.generation.to_string();
    let said = Said {
        v: "1",
        kind: "desk",
        name: &desk.name,
        key: &desk.key,
        commit: &desk.commit,
        generation: &generation,
        addresses,
    };
    row(said, own_key, subnets, loopback).filter(|row| row.at.len() == desk.at.len())
}

/// The state of discovery on one desk, beside its Remote's.
pub(super) struct Found {
    network: Mutex<Arc<dyn Network>>,
    look: Mutex<Option<Look>>,
    /// The found claims of this desk's invitations that ended unconfirmed
    /// in a row, and until when invitations are paste only.
    misses: Mutex<(u8, i64)>,
    /// The links this desk claimed from a found desk that the other desk
    /// took (its dial let in, or it dialled here): kept in memory only, so
    /// a restart asks for a new dial before Done.
    taken: Mutex<std::collections::HashSet<String>>,
}

struct Look {
    id: String,
    rows: Vec<FoundDesk>,
    listening: bool,
    stop: CancellationToken,
}

impl Found {
    pub(super) fn new() -> Self {
        #[cfg(test)]
        let network: Arc<dyn Network> = Arc::new(Offline);
        #[cfg(not(test))]
        let network: Arc<dyn Network> = Arc::new(mdns::Mdns);
        Self {
            network: Mutex::new(network),
            look: Mutex::new(None),
            misses: Mutex::new((0, 0)),
            taken: Mutex::default(),
        }
    }

    pub(super) fn network(&self) -> Arc<dyn Network> {
        lock(&self.network).clone()
    }

    /// Whether invitations are paste only at `now`.
    pub(super) fn paste_only(&self, now: i64) -> bool {
        now < lock(&self.misses).1
    }

    /// A found claim of one of this desk's invitations ended at `now`,
    /// confirmed or not. Two in a row unconfirmed make invitations paste
    /// only for ten minutes, so someone racing to claim every window
    /// cannot also block the paste, and one honest typo costs nothing.
    pub(super) fn claim_ended(&self, confirmed: bool, now: i64) {
        let mut misses = lock(&self.misses);
        if confirmed {
            misses.0 = 0;
            return;
        }
        misses.0 += 1;
        if misses.0 >= 2 {
            *misses = (0, now + PASTE_ONLY_FOR_MS);
        }
    }

    fn taken(&self, desk_id: &str) -> bool {
        lock(&self.taken).contains(desk_id)
    }

    fn stop_look(&self) {
        if let Some(look) = lock(&self.look).as_ref() {
            look.stop.cancel();
        }
    }
}

impl Remote {
    /// Puts the test's `network` under this desk's discovery.
    #[cfg(test)]
    pub(crate) fn use_network(&self, network: Arc<dyn Network>) {
        *lock(&self.found.network) = network;
    }

    /// The one network this desk's discovery runs on (see [`home`]): what
    /// it advertises on, looks on, and takes a found claim or a row from.
    pub(super) fn home_network(&self) -> Vec<Subnet> {
        let network = self.found.network();
        home(&network.interfaces(), network.route(), self.loopback_here())
    }

    /// Whether this desk looks for desks on its network: a desktop app's
    /// own Remote, never a served desk's or a relay-only server's.
    pub(crate) fn discovers(&self) -> bool {
        self.served.is_none() && self.agents.is_some()
    }

    /// A desk invitation made at the local desk's own window, advertised for
    /// its two minutes (D.1). `remote.pairing` with kind `desk` from the
    /// local desk's seat: the invitation is made as any other, and then
    /// advertised when it may be.
    pub fn desk_invitation_here(
        self: &Arc<Self>,
        role: Option<DeviceRole>,
    ) -> Result<Value, String> {
        let invitation = self.pairing(role, Some(PairKind::Desk), None, false)?;
        if let Some(id) = invitation["id"].as_str() {
            self.advertise(id);
        }
        Ok(invitation)
    }

    /// Advertises the window `id` when all hold: this Remote is a desktop
    /// app's own (a `hotline serve` desk and a relay-only server never
    /// advertise), the window is a desk invitation the local desk opened
    /// (the caller's), invitations are not paste only, and the listener has
    /// a private address on this desk's one network. Only those addresses,
    /// on only the interface holding them.
    pub(super) fn advertise(self: &Arc<Self>, id: &str) {
        if self.served.is_some() || self.agents.is_none() || self.found.paste_only(now()) {
            return;
        }
        let Ok((_, public)) = self.noise_keys() else {
            return;
        };
        let generation = self.generation();
        let home = self.home_network();
        let (ad, expires_at) = {
            let s = lock(&self.state);
            if s.saved.links_relay_only {
                return;
            }
            let Some(window) = s
                .sealed_pairing
                .as_ref()
                .filter(|w| w.id == id && w.kind == Some(PairKind::Desk))
            else {
                return;
            };
            let Some((port, addresses)) =
                advertised_addresses(&s.endpoints, &home, self.loopback_here())
            else {
                return;
            };
            let mut tag = [0u8; 4];
            if getrandom::fill(&mut tag).is_err() {
                return;
            }
            let ad = Advertisement {
                instance: format!("Hotline-{}", hex::encode(tag)),
                port,
                addresses,
                txt: vec![
                    ("v", "1".into()),
                    ("kind", "desk".into()),
                    ("name", advertised_name(&desktop_name())),
                    ("key", URL_SAFE_NO_PAD.encode(public)),
                    ("c", URL_SAFE_NO_PAD.encode(commitment(&window.nb))),
                    ("gen", generation.to_string()),
                ],
            };
            (ad, window.expires_at)
        };
        // The daemon starts outside the state lock.
        let Some(advertising) = self.found.network().advertise(&ad) else {
            return;
        };
        {
            let mut s = lock(&self.state);
            let open = s.sealed_pairing.as_mut().filter(|w| {
                w.id == id && w.claim.is_none() && w.result.is_none() && w.expires_at > now()
            });
            match open {
                Some(window) => window.advert = Some(advertising),
                None => return,
            }
        }
        // It ends when the window expires, if nothing ended it first.
        let remote = Arc::downgrade(self);
        let id = id.to_owned();
        tokio::spawn(async move {
            let wait = u64::try_from(expires_at - now()).unwrap_or(0);
            tokio::time::sleep(Duration::from_millis(wait)).await;
            if let Some(remote) = remote.upgrade() {
                let ended = lock(&remote.state)
                    .sealed_pairing
                    .as_mut()
                    .filter(|w| w.id == id)
                    .and_then(|w| w.advert.take());
                drop(ended);
            }
        });
    }

    /// Whether the window `id` is advertised now.
    #[cfg(test)]
    pub(crate) fn advertising(&self, id: &str) -> bool {
        lock(&self.state)
            .sealed_pairing
            .as_ref()
            .is_some_and(|w| w.id == id && w.advert.is_some())
    }

    /// `desks.discover` (D.2): with no `id`, starts a look, replacing any
    /// other, and answers it empty; with `id`, what it heard, and whether it
    /// still listens; with `stop`, ends it. A look asks for [`ASKING`] and
    /// listens for at most [`LISTENING`], until `closed` (the socket that
    /// started it), `stop`, a row pressed or another look ends it, or until
    /// it holds [`ROWS_MAX`] rows or its library keeps more than
    /// [`KEPT_MAX`] records (or cannot say how many). An ended look still
    /// answers the rows it found. Anything the network refuses is an empty
    /// look, never an error.
    pub fn discover(
        self: &Arc<Self>,
        id: Option<String>,
        stop: bool,
        closed: CancellationToken,
    ) -> Result<DeskDiscovery, String> {
        if self.served.is_some() {
            return Err("Only a desktop app looks for desks.".into());
        }
        self.link_registry()?;
        let Some(id) = id else {
            if stop {
                return Err("Name the look to stop.".into());
            }
            return Ok(self.start_look(closed));
        };
        let mut looks = lock(&self.found.look);
        let Some(look) = looks.as_mut().filter(|look| look.id == id) else {
            return Ok(DeskDiscovery {
                id,
                desks: Vec::new(),
                listening: false,
            });
        };
        if stop {
            look.stop.cancel();
            look.listening = false;
        }
        Ok(DeskDiscovery {
            id,
            desks: look.rows.clone(),
            listening: look.listening,
        })
    }

    fn start_look(self: &Arc<Self>, closed: CancellationToken) -> DeskDiscovery {
        let id = Uuid::new_v4().to_string();
        let stop = CancellationToken::new();
        let replaced = lock(&self.found.look).replace(Look {
            id: id.clone(),
            rows: Vec::new(),
            listening: true,
            stop: stop.clone(),
        });
        if let Some(replaced) = replaced {
            replaced.stop.cancel();
        }
        let remote = Arc::downgrade(self);
        let look = id.clone();
        tokio::spawn(async move {
            if let Some(remote) = remote.upgrade() {
                remote.keep_looking(&look, &stop, &closed).await;
                if let Some(look) = lock(&remote.found.look).as_mut().filter(|l| l.id == look) {
                    look.listening = false;
                }
            }
        });
        DeskDiscovery {
            id,
            desks: Vec::new(),
            listening: true,
        }
    }

    /// One look, start to end. Its daemon is made and ended off the
    /// runtime's threads; nothing of it outlives this.
    async fn keep_looking(&self, id: &str, stop: &CancellationToken, closed: &CancellationToken) {
        let network = self.found.network();
        let subnets = self.home_network();
        let on: Vec<IpAddr> = subnets.iter().map(|subnet| subnet.ip).collect();
        let Ok((_, own)) = self.noise_keys() else {
            return;
        };
        let own = URL_SAFE_NO_PAD.encode(own);
        let loopback = self.loopback_here();
        let started = tokio::time::Instant::now();
        let looking = {
            let (network, on) = (network.clone(), on.clone());
            tokio::task::spawn_blocking(move || {
                if on.is_empty() {
                    None
                } else {
                    network.look(&on)
                }
            })
        };
        let Ok(Some(mut looking)) = looking.await else {
            return;
        };
        let mut asking = true;
        let mut every = tokio::time::interval(READ_EVERY);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                () = closed.cancelled() => break,
                () = tokio::time::sleep_until(started + LISTENING) => break,
                () = tokio::time::sleep_until(started + ASKING), if asking => {
                    looking.stop_asking();
                    asking = false;
                }
                _ = every.tick() => {
                    let heard = looking.heard();
                    if !heard.is_empty() {
                        let mut looks = lock(&self.found.look);
                        let Some(look) = looks.as_mut().filter(|look| look.id == id) else {
                            break;
                        };
                        for heard in heard {
                            if look.rows.len() >= ROWS_MAX {
                                break;
                            }
                            let Some(row) = heard_row(&heard, &own, &subnets, loopback) else {
                                continue;
                            };
                            if look.rows.iter().any(|kept| kept.key == row.key) || self.linked_already(&row.key) {
                                continue;
                            }
                            look.rows.push(row);
                        }
                        // Full: nothing more would be shown, so nothing
                        // more is heard.
                        if look.rows.len() >= ROWS_MAX {
                            break;
                        }
                    }
                    // What the library keeps is bounded too, rows or not.
                    if looking.kept().is_none_or(|kept| kept > KEPT_MAX) {
                        break;
                    }
                }
            }
        }
        let _ = tokio::task::spawn_blocking(move || drop(looking)).await;
    }

    /// Whether a desk with `key` is linked with this one already, confirmed.
    fn linked_already(&self, key: &str) -> bool {
        self.agents().is_ok_and(|agents| {
            linked::records(&agents.log)
                .iter()
                .any(|record| record.unconfirmed.is_none() && record.key.as_deref() == Some(key))
        })
    }

    /// `desks.link_found` (D.3, the claiming desk): claims a link with the
    /// found desk `desk`, checked again here, at its own addresses only, once.
    /// Its answer must open the commitment it advertised; then the record is
    /// kept unconfirmed and marked found, and the code is answered, for the
    /// person to type on that desk. Nothing opens until `desks.link_settle`.
    pub async fn link_found(self: &Arc<Self>, desk: FoundDesk) -> Result<LinkInvited, String> {
        self.link_out(self.claim_found(desk)).await
    }

    async fn claim_found(self: &Arc<Self>, desk: FoundDesk) -> Result<LinkInvited, String> {
        let links = self.link_registry()?;
        let log = &self.agents()?.log;
        let binding = linked::SpaceBinding::invited(log)?;
        // A row pressed ends the look.
        self.found.stop_look();
        let (private_key, public) = self.noise_keys()?;
        let own = URL_SAFE_NO_PAD.encode(public);
        let subnets = self.home_network();
        let loopback = self.loopback_here();
        let row = handed_back(&desk, &own, &subnets, loopback).ok_or(NOT_VERIFIED)?;
        let records = linked::records(log);
        if records
            .iter()
            .any(|record| record.key.as_deref() == Some(row.key.as_str()))
        {
            return Err(v2::UNLINK_FIRST.into());
        }
        if records.len() >= v2::LINKS_MAX {
            return Err(TOO_MANY.into());
        }
        let commit: [u8; 32] = URL_SAFE_NO_PAD
            .decode(&row.commit)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(NOT_VERIFIED)?;
        let their_key: [u8; 32] = URL_SAFE_NO_PAD
            .decode(&row.key)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(NOT_VERIFIED)?;
        let mut na = [0u8; 32];
        getrandom::fill(&mut na).map_err(message)?;
        let me = self.status_desktop_id();
        let reach = self.link_reach(row.at.first().map(String::as_str));
        let claim = json!({
            "found": URL_SAFE_NO_PAD.encode(na),
            "name": desktop_name().trim(),
            "purpose": "link",
            "deskId": me,
            "endpoints": reach,
        });
        // A desk that will not take a found claim (off its network, through
        // its relay, a window it does not advertise) answers it as it does
        // a closed window: it ends the handshake unanswered. So does a
        // listener that is not the key the row said. Either is a desk not
        // verified; one unreachable or silent is said as it is.
        let (reply, answered) =
            client::claim_found(&row.at, &private_key, &their_key, &claim.to_string())
                .await
                .map_err(|error| {
                    if error == client::UNREACHABLE || error == client::SILENT {
                        error
                    } else {
                        NOT_VERIFIED.to_owned()
                    }
                })?;
        let reply: Value = serde_json::from_slice(&reply).map_err(|_| NOT_VERIFIED)?;
        match reply["refused"].as_str() {
            Some("linked") => return Err(v2::UNLINK_FIRST.into()),
            Some("full") => return Err("That desk has too many links.".into()),
            Some(_) => return Err(NOT_VERIFIED.into()),
            None => {}
        }
        let nb: [u8; 32] = reply["found"]["nonce"]
            .as_str()
            .and_then(|nonce| URL_SAFE_NO_PAD.decode(nonce).ok())
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(NOT_VERIFIED)?;
        if !crate::wire::same_secret(
            &URL_SAFE_NO_PAD.encode(commitment(&nb)),
            &URL_SAFE_NO_PAD.encode(commit),
        ) {
            return Err(NOT_VERIFIED.into());
        }
        let desk_id = reply["deskId"]
            .as_str()
            .filter(|id| linked::valid_desk_id(id) && *id != me)
            .ok_or(NOT_VERIFIED)?
            .to_string();
        let records = linked::records(log);
        if records.iter().any(|record| {
            record.desk_id == desk_id || record.key.as_deref() == Some(row.key.as_str())
        }) || relay::paired_under_another_key(&self.root, &desk_id, &row.key)
        {
            return Err(v2::UNLINK_FIRST.into());
        }
        let said = |field: &str| reply["found"][field].as_str().map(str::to_owned);
        let endpoints = client::dial_back_at(
            LinkReach {
                url: Some(answered),
                public: said("public"),
                relay: said("relay"),
            },
            &desk_id,
            loopback,
        )
        .ok_or(NOT_VERIFIED)?;
        let name = linked::plain(reply["name"].as_str().unwrap_or(""), 80);
        let name = if name.is_empty() {
            row.name.clone()
        } else {
            name
        };
        linked::save(
            log,
            &Record {
                desk_id: desk_id.clone(),
                name: name.clone(),
                dials: true,
                key: Some(row.key.clone()),
                endpoints: Some(endpoints),
                teammates: Vec::new(),
                paused: false,
                called: None,
                whole: false,
                asked_at: None,
                declined_at: None,
                asking: false,
                space: Some(binding),
                unconfirmed: Some(now()),
                ask_open: false,
                admission: None,
                found: true,
            },
        )?;
        links.forget(&desk_id);
        lock(&self.found.taken).remove(&desk_id);
        // Dialled to learn whether that desk took the code; nothing is said.
        self.dial(desk_id.clone());
        Ok(LinkInvited {
            desk_id,
            name,
            code: code(&public, &their_key, &na, &nb),
        })
    }

    /// `desks.link_settle` (D.4, the claiming desk): with no `yes`, whether
    /// the found desk `desk_id` took the code; yes, once it has, opens the
    /// link; no deletes it.
    pub async fn link_settle(
        self: &Arc<Self>,
        desk_id: &str,
        yes: Option<bool>,
    ) -> Result<Value, String> {
        let log = &self.agents()?.log;
        let waiting = linked::record(log, desk_id)
            .filter(|record| record.found && record.unconfirmed.is_some());
        let Some(record) = waiting else {
            return Err("That link ended.".into());
        };
        let taken = self.found.taken(desk_id);
        match yes {
            None => Ok(json!(FoundLink { taken })),
            Some(true) if !taken => Err("That desk hasn't taken the code.".into()),
            Some(true) => {
                linked::update(log, desk_id, |record| {
                    let waiting = record.found && record.unconfirmed.is_some();
                    record.found = false;
                    record.unconfirmed = None;
                    waiting
                })?;
                lock(&self.found.taken).remove(desk_id);
                self.dial_link(desk_id.to_owned());
                Ok(Value::Null)
            }
            Some(false) => {
                lock(&self.found.taken).remove(desk_id);
                if taken {
                    // That desk linked: it is told, as an unlink tells it.
                    let _ = tokio::time::timeout(
                        Duration::from_secs(20),
                        self.say_goodbye(&record.desk_id),
                    )
                    .await;
                }
                self.drop_unconfirmed_link(desk_id);
                Ok(Value::Null)
            }
        }
    }

    /// Whether the other desk of the found link `desk_id` took the code.
    pub(super) fn found_was_taken(&self, desk_id: &str) -> bool {
        self.found.taken(desk_id)
    }

    /// The other desk of the found link `desk_id` took the code: its dial
    /// was let in there, or it dialled here.
    pub(super) fn found_taken(&self, desk_id: &str) {
        lock(&self.found.taken).insert(desk_id.to_owned());
    }

    /// Whether `desk_id`'s record is a found link the person here has not
    /// settled.
    pub(super) fn found_unsettled(record: &Record) -> bool {
        record.found && record.unconfirmed.is_some()
    }
}

/// What a link past [`v2::LINKS_MAX`] is told.
const TOO_MANY: &str = "Too many linked desks.";

#[cfg(test)]
mod tests {
    use super::*;

    fn subnet(ip: &str, prefix: u8) -> Subnet {
        Subnet {
            ip: ip.parse().unwrap(),
            prefix,
        }
    }

    #[test]
    fn a_subnet_holds_its_own_network_only() {
        let home = subnet("192.168.1.5", 24);
        assert!(home.holds("192.168.1.200".parse().unwrap()));
        assert!(!home.holds("192.168.2.1".parse().unwrap()));
        assert!(!home.holds("fd00::1".parse().unwrap()));
        let ula = subnet("fd12:3456::5", 64);
        assert!(ula.holds("fd12:3456::9".parse().unwrap()));
        assert!(!ula.holds("fd12:3457::9".parse().unwrap()));
        assert!(subnet("10.0.0.1", 0).holds("10.200.0.1".parse().unwrap()));
    }

    #[test]
    fn private_means_the_three_ranges_and_unique_local() {
        for ip in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.0.9",
            "fd00::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(private(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "8.8.8.8",
            "172.32.0.1",
            "fe80::1",
            "2001:db8::1",
            "::1",
        ] {
            assert!(!private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_found_code_is_six_digits_from_both_keys_and_both_nonces() {
        let (a, b, na, nb) = ([1u8; 32], [2u8; 32], [3u8; 32], [4u8; 32]);
        let one = code(&a, &b, &na, &nb);
        assert_eq!(one.len(), 6);
        assert!(one.bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(one, code(&a, &b, &na, &nb));
        assert_ne!(one, code(&b, &a, &na, &nb));
        assert_ne!(one, code(&a, &b, &nb, &na));
        assert_eq!(commitment(&nb), commitment(&nb));
        assert_ne!(commitment(&nb), commitment(&na));
    }

    #[test]
    fn a_row_address_is_only_https_a_bare_ip_and_a_port() {
        assert!(address_of("https://192.168.1.5:8788").is_some());
        assert!(address_of("https://[fd00::5]:8788").is_some());
        for at in [
            "http://192.168.1.5:8788",
            "https://192.168.1.5:8788/",
            "https://192.168.1.5:8788/v2",
            "https://desk.local:8788",
            "https://192.168.1.5",
            "https://user@192.168.1.5:8788",
            "https://192.168.1.5:8788?x",
        ] {
            assert!(address_of(at).is_none(), "{at}");
        }
    }
}
