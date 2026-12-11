//! A network for tests: one shared air that desks advertise on and look
//! at, counting what is alive on it, so the rules run with no socket.
use super::{Advertisement, Advertising, Heard, Looking, Network, Subnet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// What the desks of a test share.
pub(crate) struct Air {
    subnets: Mutex<Vec<Subnet>>,
    refuses: AtomicBool,
    next: AtomicUsize,
    /// The advertisements on the air now, by their handle's number.
    live: Mutex<Vec<(usize, Advertisement)>>,
    /// Every advertisement ever started.
    started: Mutex<Vec<Advertisement>>,
    /// What else is heard: anything on the network can answer.
    said: Mutex<Vec<Heard>>,
    looks: AtomicUsize,
    looks_started: AtomicUsize,
    asking: AtomicUsize,
}

fn held<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Air {
    /// The air of a test rig: its desks on loopback.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            subnets: Mutex::new(vec![Subnet {
                ip: IpAddr::from([127, 0, 0, 1]),
                prefix: 8,
            }]),
            refuses: AtomicBool::new(false),
            next: AtomicUsize::new(0),
            live: Mutex::default(),
            started: Mutex::default(),
            said: Mutex::default(),
            looks: AtomicUsize::new(0),
            looks_started: AtomicUsize::new(0),
            asking: AtomicUsize::new(0),
        })
    }

    /// The network a desk on this air uses.
    pub(crate) fn network(self: &Arc<Self>) -> Arc<dyn Network> {
        Arc::new(On(self.clone()))
    }

    pub(crate) fn set_subnets(&self, subnets: Vec<Subnet>) {
        *held(&self.subnets) = subnets;
    }

    /// Every advertisement and look is refused from now on, as with no
    /// Local Network permission or the port held.
    pub(crate) fn refuse(&self) {
        self.refuses.store(true, Ordering::SeqCst);
    }

    /// Something on the network says `heard`.
    pub(crate) fn say(&self, heard: Heard) {
        held(&self.said).push(heard);
    }

    /// The advertisements on the air now.
    pub(crate) fn advertised(&self) -> Vec<Advertisement> {
        held(&self.live).iter().map(|(_, ad)| ad.clone()).collect()
    }

    /// Every advertisement started on this air.
    pub(crate) fn started(&self) -> Vec<Advertisement> {
        held(&self.started).clone()
    }

    /// The looks alive now: each one a daemon thread and a socket in the
    /// real network.
    pub(crate) fn looks(&self) -> usize {
        self.looks.load(Ordering::SeqCst)
    }

    pub(crate) fn looks_started(&self) -> usize {
        self.looks_started.load(Ordering::SeqCst)
    }

    /// The looks still asking.
    pub(crate) fn asking(&self) -> usize {
        self.asking.load(Ordering::SeqCst)
    }

    /// An advertisement as a look hears it.
    pub(crate) fn heard_of(ad: &Advertisement) -> Heard {
        Heard {
            port: ad.port,
            addresses: ad.addresses.clone(),
            txt: ad
                .txt
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        }
    }
}

struct On(Arc<Air>);

impl Network for On {
    fn subnets(&self) -> Vec<Subnet> {
        held(&self.0.subnets).clone()
    }

    fn advertise(&self, ad: &Advertisement) -> Option<Box<dyn Advertising>> {
        if self.0.refuses.load(Ordering::SeqCst) {
            return None;
        }
        let number = self.0.next.fetch_add(1, Ordering::SeqCst);
        held(&self.0.live).push((number, ad.clone()));
        held(&self.0.started).push(ad.clone());
        Some(Box::new(Ad {
            air: self.0.clone(),
            number,
        }))
    }

    fn look(&self, on: &[IpAddr]) -> Option<Box<dyn Looking>> {
        if self.0.refuses.load(Ordering::SeqCst) || on.is_empty() {
            return None;
        }
        self.0.looks.fetch_add(1, Ordering::SeqCst);
        self.0.looks_started.fetch_add(1, Ordering::SeqCst);
        self.0.asking.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Look {
            air: self.0.clone(),
            asking: true,
        }))
    }
}

struct Ad {
    air: Arc<Air>,
    number: usize,
}
impl Advertising for Ad {}
impl Drop for Ad {
    fn drop(&mut self) {
        held(&self.air.live).retain(|(number, _)| *number != self.number);
    }
}

struct Look {
    air: Arc<Air>,
    asking: bool,
}
impl Looking for Look {
    fn heard(&mut self) -> Vec<Heard> {
        let mut heard: Vec<Heard> = self.air.advertised().iter().map(Air::heard_of).collect();
        heard.extend(held(&self.air.said).iter().cloned());
        heard
    }

    fn stop_asking(&mut self) {
        if std::mem::take(&mut self.asking) {
            self.air.asking.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        self.stop_asking();
        self.air.looks.fetch_sub(1, Ordering::SeqCst);
    }
}
