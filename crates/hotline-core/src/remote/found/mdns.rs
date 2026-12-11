//! Discovery on the real network, through `mdns-sd` (pinned, default
//! features off). One daemon per advertisement and per look, each with its
//! own thread and its own two sockets on UDP 5353, and none otherwise.
//!
//! The daemon starts joined on every interface, loopback included; the
//! first commands it runs, queued before anything else, turn every
//! interface off and only the addresses asked for back on, so it neither
//! sends on nor reads from any other (it drops a packet from an interface
//! it has not enabled). One pass comes before those commands: the
//! daemon's loop reads its sockets before its command queue, so for that
//! first pass (a millisecond or so) packets from any interface are parsed,
//! and may be cached, before the narrowing commands run. Nothing is sent in
//! it: there is nothing registered to answer for and no browse yet. Anything
//! that pass caches reaches a look only as a row, held to the same rules as
//! any other. A look's daemon asks with the crate's own schedule
//! (a query at once, another a second later); at [`Looking::stop_asking`]
//! its browse is replaced by a cache-only one, which clears the query
//! schedule and keeps listening for announcements, so it asks nothing more.
//! Each time a look is read it asks its daemon for its metrics, and says how
//! many records its cache holds (PTR, SRV, TXT, address, NSEC and
//! subtype), so the look can end before that grows (see
//! [`super::KEPT_MAX`]). Whatever fails (no permission, the port held, no
//! interface) is no advertisement or an empty look.
use super::{Advertisement, Advertising, Heard, Interface, Looking, Network, SERVICE, Subnet};
use mdns_sd::{IfKind, IfPredicate, Metrics, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// The records' time to live, in seconds: longer than an invitation and a
/// look, so nobody's cache asks again while either lasts. The goodbye ends
/// them sooner.
const TTL: u32 = 300;
/// The counters of every record a daemon's cache holds, which a look
/// bounds together: NSEC records and the subtype map grow it as much as
/// the others do.
const CACHED: [&str; 6] = [
    "cached-ptr",
    "cached-srv",
    "cached-txt",
    "cached-addr",
    "cached-nsec",
    "cached-subtype",
];
/// How long a look's daemon may take to say its metrics before the look
/// counts them unreadable.
const METRICS_WITHIN: Duration = Duration::from_secs(1);

pub(crate) struct Mdns;

impl Network for Mdns {
    fn interfaces(&self) -> Vec<Interface> {
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .map(|interface| Interface {
                subnet: match interface.addr {
                    if_addrs::IfAddr::V4(address) => Subnet {
                        ip: IpAddr::V4(address.ip),
                        prefix: address.prefixlen,
                    },
                    if_addrs::IfAddr::V6(address) => Subnet {
                        ip: IpAddr::V6(address.ip),
                        prefix: address.prefixlen,
                    },
                },
                name: interface.name,
            })
            .collect()
    }

    fn route(&self) -> Option<IpAddr> {
        super::super::network::primary()
    }

    fn advertise(&self, ad: &Advertisement) -> Option<Box<dyn Advertising>> {
        // Made before the daemon, which a record that cannot be made never
        // starts.
        let info = service_info(ad)?;
        let daemon = only_on(&ad.addresses)?;
        let fullname = info.get_fullname().to_owned();
        if daemon.register(info).is_err() {
            let _ = daemon.shutdown();
            return None;
        }
        Some(Box::new(Advertised { daemon, fullname }))
    }

    fn look(&self, on: &[IpAddr]) -> Option<Box<dyn Looking>> {
        let daemon = only_on(on)?;
        let Ok(events) = daemon.browse(SERVICE) else {
            let _ = daemon.shutdown();
            return None;
        };
        Some(Box::new(Look {
            daemon,
            events,
            kept: 0,
            asked: None,
        }))
    }
}

/// The record `ad` is advertised as, on its addresses' interfaces only.
/// None when the crate will not make it (a TXT entry past 255 bytes).
fn service_info(ad: &Advertisement) -> Option<ServiceInfo> {
    let host = format!("{}.local.", ad.instance.to_ascii_lowercase());
    let mut info = ServiceInfo::new(
        SERVICE,
        &ad.instance,
        &host,
        ad.addresses.as_slice(),
        ad.port,
        ad.txt.as_slice(),
    )
    .ok()?;
    info.set_interfaces(ad.addresses.iter().map(|ip| IfKind::Addr(*ip)).collect());
    if info.set_host_ttl(TTL).is_err() || info.set_other_ttl(TTL).is_err() {
        return None;
    }
    Some(info)
}

/// The records `metrics` says a cache holds, of those a look bounds; none
/// when a counter is missing.
fn cached(metrics: &Metrics) -> Option<usize> {
    CACHED.iter().try_fold(0usize, |sum, counter| {
        let count = usize::try_from(*metrics.get(*counter)?).ok()?;
        sum.checked_add(count)
    })
}

/// A daemon running on the interfaces holding `addresses` and no other.
fn only_on(addresses: &[IpAddr]) -> Option<ServiceDaemon> {
    if addresses.is_empty() {
        return None;
    }
    let daemon = ServiceDaemon::new().ok()?;
    let allowed = addresses.to_vec();
    let chosen = daemon.disable_interface(IfKind::All).and_then(|()| {
        daemon.enable_interface(IfKind::Predicate(IfPredicate::new(move |interface| {
            allowed.contains(&interface.ip())
        })))
    });
    if chosen.is_err() {
        let _ = daemon.shutdown();
        return None;
    }
    Some(daemon)
}

/// Ends `daemon`: its thread exits and its sockets close. A daemon whose
/// thread is already gone has nothing left to end.
fn end(daemon: &ServiceDaemon) {
    if let Ok(status) = daemon.shutdown() {
        let _ = status.recv_timeout(Duration::from_secs(1));
    }
}

struct Advertised {
    daemon: ServiceDaemon,
    fullname: String,
}
impl Advertising for Advertised {}
impl Drop for Advertised {
    /// The goodbye goes before the daemon ends: commands run in order. The
    /// drop waits for neither, as it may run under the Remote's lock.
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

struct Look {
    daemon: ServiceDaemon,
    events: mdns_sd::Receiver<ServiceEvent>,
    /// What the daemon last said its cache holds.
    kept: usize,
    /// The metrics asked for and not yet answered, and since when.
    asked: Option<(mdns_sd::Receiver<Metrics>, Instant)>,
}
impl Looking for Look {
    fn heard(&mut self) -> Vec<Heard> {
        let mut heard = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if let ServiceEvent::ServiceResolved(service) = event {
                heard.push(Heard {
                    port: service.get_port(),
                    addresses: service
                        .get_addresses()
                        .iter()
                        .map(mdns_sd::ScopedIp::to_ip_addr)
                        .collect(),
                    txt: service
                        .get_properties()
                        .iter()
                        .map(|property| (property.key().to_owned(), property.val_str().to_owned()))
                        .collect(),
                });
            }
        }
        heard
    }

    fn stop_asking(&mut self) {
        // A cache-only browse of the same type takes the place of the
        // asking one: its schedule of queries is cleared, and announcements
        // still reach the new receiver.
        if let Ok(events) = self.daemon.browse_cache(SERVICE) {
            self.events = events;
        }
    }

    /// Never waits: the metrics asked for at one read are taken at a later
    /// one, and asked for again. Unanswered for [`METRICS_WITHIN`], a daemon
    /// gone, or a counter missing: none.
    fn kept(&mut self) -> Option<usize> {
        if let Some((answer, since)) = &self.asked {
            match answer.try_recv() {
                Ok(metrics) => self.kept = cached(&metrics)?,
                Err(mdns_sd::TryRecvError::Empty) if since.elapsed() < METRICS_WITHIN => {
                    return Some(self.kept);
                }
                Err(_) => return None,
            }
        }
        self.asked = Some((self.daemon.get_metrics().ok()?, Instant::now()));
        Some(self.kept)
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        end(&self.daemon);
    }
}

/// One real-socket check, by hand (`--ignored`): this test binary run again
/// as a second process advertises, and this one's look hears it, on this
/// computer's own private addresses. On macOS the Local Network prompt may
/// block it; denied, the look is empty and the test says so.
#[cfg(test)]
mod tests {
    use super::*;

    const AS_ADVERTISER: &str = "HOTLINE_MDNS_SMOKE_KEY";
    /// Set, both processes run on loopback alone: what a computer whose
    /// Local Network permission is not given can still check.
    const ON_LOOPBACK: &str = "HOTLINE_MDNS_SMOKE_LOOPBACK";

    fn private_addresses() -> Vec<IpAddr> {
        if std::env::var(ON_LOOPBACK).is_ok() {
            return vec![IpAddr::from([127, 0, 0, 1])];
        }
        super::super::home(&Mdns.interfaces(), Mdns.route(), false)
            .into_iter()
            .map(|subnet| subnet.ip)
            .collect()
    }

    /// A name of four-byte characters, as long as a host name may be, is
    /// cut to forty and still makes a record; at eighty it would not, and
    /// the invitation would go out unadvertised.
    #[test]
    fn a_long_emoji_name_still_makes_a_record() {
        let ad = |name: String| Advertisement {
            instance: "Hotline-0123abcd".into(),
            port: 8788,
            addresses: vec![IpAddr::from([192, 168, 1, 5])],
            txt: vec![
                ("v", "1".into()),
                ("kind", "desk".into()),
                ("name", name),
                ("key", "k".repeat(43)),
                ("c", "c".repeat(43)),
                ("gen", "53".into()),
            ],
        };
        let long = "\u{1F980}".repeat(100);
        let name = super::super::advertised_name(&long);
        assert_eq!(name.chars().count(), 40);
        let info = service_info(&ad(name.clone())).expect("a record");
        assert_eq!(info.get_property_val_str("name"), Some(name.as_str()));
        assert!(service_info(&ad(crate::linked::plain(&long, 80))).is_none());
    }

    /// Every record the library caches counts: NSEC records and the
    /// subtype map too, which a flood could grow while the other counts
    /// stay at nothing.
    #[test]
    fn nsec_records_count_towards_what_a_look_keeps() {
        let metrics = |large: &str| -> Metrics {
            [
                "cached-ptr",
                "cached-srv",
                "cached-txt",
                "cached-addr",
                "cached-nsec",
                "cached-subtype",
            ]
            .iter()
            .map(|counter| {
                let count = if *counter == large { 10_000 } else { 0 };
                ((*counter).to_owned(), count)
            })
            .collect()
        };
        for large in ["cached-nsec", "cached-subtype", "cached-ptr"] {
            let kept = cached(&metrics(large)).expect("every counter said");
            assert!(kept > super::super::KEPT_MAX, "{large}");
        }
        // A counter missing: it cannot say.
        let mut missing = metrics("cached-ptr");
        missing.remove("cached-nsec");
        assert_eq!(cached(&missing), None);
    }

    /// What this computer's one network is, by hand (`--ignored
    /// --nocapture`).
    #[test]
    #[ignore = "reads this computer's interfaces"]
    fn this_computers_one_network() {
        let interfaces = Mdns.interfaces();
        let route = Mdns.route();
        eprintln!("route {route:?}");
        for interface in &interfaces {
            eprintln!("{} {:?}", interface.name, interface.subnet);
        }
        eprintln!("home {:?}", super::super::home(&interfaces, route, false));
    }

    /// The second process: advertises for eight seconds, under the key it
    /// is given, then ends with a goodbye. Run alone, it does nothing.
    #[test]
    #[ignore = "a helper of the real-socket check"]
    fn advertiser() {
        let Ok(key) = std::env::var(AS_ADVERTISER) else {
            return;
        };
        let ad = Advertisement {
            instance: "Hotline-5m0ke7e5".into(),
            port: 48788,
            addresses: private_addresses(),
            txt: vec![
                ("v", "1".into()),
                ("kind", "desk".into()),
                ("name", "Smoke".into()),
                ("key", key),
                ("c", "c".repeat(43)),
                ("gen", "53".into()),
            ],
        };
        let advertising = Mdns.advertise(&ad).expect("advertised");
        std::thread::sleep(Duration::from_secs(8));
        drop(advertising);
    }

    #[test]
    #[ignore = "opens UDP 5353 on this computer's network"]
    fn a_real_look_hears_a_real_advertisement_from_another_process() {
        let on = private_addresses();
        assert!(!on.is_empty(), "no private address on this computer");
        let key = format!("{:0>43}", std::process::id());
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "remote::found::mdns::tests::advertiser",
            ])
            .env(AS_ADVERTISER, &key)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let mut look = Mdns.look(&on).expect("a look");
        let started = std::time::Instant::now();
        let mut heard = None;
        let mut asking = true;
        while heard.is_none() && started.elapsed() < Duration::from_secs(5) {
            if asking && started.elapsed() >= super::super::ASKING {
                look.stop_asking();
                asking = false;
            }
            heard = look.heard().into_iter().find(|heard| {
                heard
                    .txt
                    .iter()
                    .any(|(name, value)| name == "key" && *value == key)
            });
            std::thread::sleep(Duration::from_millis(100));
        }
        let took = started.elapsed();
        // The cache's count comes back from the real daemon.
        let mut kept = look.kept();
        let asked = std::time::Instant::now();
        while asked.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(100));
            kept = look.kept();
        }
        eprintln!("kept {kept:?}");
        assert!(kept.is_some_and(|kept| kept > 0 && kept <= super::super::KEPT_MAX));
        drop(look);
        let _ = child.wait();
        let heard = heard.expect("heard the other process within five seconds");
        eprintln!("heard in {took:?}: {heard:?}");
        assert_eq!(heard.port, 48788);
        assert!(heard.addresses.iter().all(|ip| on.contains(ip)));
    }
}
