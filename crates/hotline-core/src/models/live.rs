//! models.dev's catalogue, read while the desk runs.
//!
//! The build carries a snapshot (`models.json`), and a provider adds a model
//! between releases: its listing names the new id, but its effort levels,
//! limits and price live only in models.dev. So the desk fetches models.dev
//! now and then, cuts it down exactly as the sync does
//! ([`super::snapshot_of_what_reads`]), checks what it kept as data from a
//! third party ([`sanitize`]), and lays it over what it already had.
//!
//! Laid over, never in place of: models.dev drops models between pulls, and
//! the desk still has to know an image model it dropped is not chat. So a
//! fetch is merged over the fetches before it, and what they gathered is kept
//! in `cache/models-dev.json`; the catalogue the desk reads is that, layered
//! with the build's snapshot with the newer of the two on top ([`layered`]).
//!
//! Nothing waits on a fetch but the Refresh key, and that only briefly. A
//! fetch that fails in any way leaves the catalogue as it was, with a line
//! in the desk's log and nothing on screen.

use super::{Catalog, Cost, Model, SOURCE, WIRING, bundled};
use crate::providers::discovery::{
    MAX_CONTEXT, MAX_EFFORTS, MAX_MODELS, effort_id_ok, name_ok, validate_ids,
};
use hotline_support::paths;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// How old the kept catalogue may be before the desk fetches again as it
/// starts. models.dev changes a few times a week per provider, and the file
/// is several megabytes, so twice a day at most is fresh enough for a desk
/// that starts each morning and is not a download every launch. The Refresh
/// key does not wait for this ([`ON_REFRESH`]).
pub const AT_START: Duration = Duration::from_hours(12);

/// How old the kept catalogue may be when the person refreshes a provider's
/// models: a model announced an hour ago is why they pressed it. Five
/// minutes keeps a run of presses across several providers to one fetch.
pub const ON_REFRESH: Duration = Duration::from_mins(5);

/// How long the Refresh key waits for a fetch it started, counted from the
/// press, so the new model's levels are in the list it shows. A fetch still
/// going then carries on and is read on the next look.
pub const REFRESH_WAITS: Duration = Duration::from_secs(8);

/// The most a fetch may read. models.dev's whole catalogue was 6.6 MB on
/// 2026-12-01 and grows with every provider it adds; this leaves room for
/// years of that and still bounds what a broken server can send.
const MAX_BODY: usize = 32 * 1024 * 1024;

/// The longest answer a fetched model may claim, in tokens.
const MAX_OUTPUT: u64 = 10_000_000;

/// The smallest price per million tokens a fetch may give a model the build
/// does not price. Below it the price reads as none, so a key meters the
/// model at [`crate::pricing::UNPRICED`] rather than at nearly nothing.
const LEAST_PRICE: f64 = 0.001;

/// What the desk reads now, once it has read or fetched anything; until
/// then the build's snapshot ([`super::catalog`]).
static LIVE: RwLock<Option<Arc<Catalog>>> = RwLock::new(None);

/// Whether the person turned the live catalogue off. Read and set only under
/// [`LIVE`]'s write lock, so a fetch that was under way when they did cannot
/// put its catalogue in force after.
static OFF: AtomicBool = AtomicBool::new(false);

/// When the last fetch was tried, held for the length of one, so two
/// fetches never run at once and one that failed is not tried again within
/// [`ON_REFRESH`].
static TRIED: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

pub(super) fn current() -> Option<Arc<Catalog>> {
    LIVE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Puts `catalog` in force, unless the live catalogue is off. Whether it
/// differs from what was.
fn install(catalog: Catalog) -> bool {
    let mut live = LIVE.write().unwrap_or_else(PoisonError::into_inner);
    if OFF.load(Ordering::SeqCst) {
        return false;
    }
    let was = live.as_deref().unwrap_or(bundled());
    if *was == catalog {
        return false;
    }
    *live = Some(Arc::new(catalog));
    true
}

/// Puts the build's snapshot back in force, for a desk whose person turned
/// the live catalogue off ([`hotline_room::room::MODELS_DEV`]), and keeps it
/// there: nothing fetched is put in force again until [`resume`].
pub fn forget() {
    let mut live = LIVE.write().unwrap_or_else(PoisonError::into_inner);
    OFF.store(true, Ordering::SeqCst);
    *live = None;
}

/// The person turned the live catalogue back on: what was kept is read
/// again at once, and fetches are put in force again.
pub fn resume(root: &Path) {
    {
        let _live = LIVE.write().unwrap_or_else(PoisonError::into_inner);
        OFF.store(false, Ordering::SeqCst);
    }
    load(root);
}

/// Whether the live catalogue is off in this process, for a test of the
/// switch.
#[cfg(test)]
pub(crate) fn is_off() -> bool {
    OFF.load(Ordering::SeqCst)
}

/// [`install`] for a test that checks it is refused.
#[cfg(test)]
pub(crate) fn try_install(catalog: Catalog) -> bool {
    install(catalog)
}

/// What `cache/models-dev.json` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// When models.dev last answered with a catalogue, in Unix milliseconds.
    fetched_at: i64,
    /// Every fetch so far, each merged over the ones before.
    catalog: Catalog,
}

/// Puts what the desk kept from its last fetches in force, layered with the
/// build's snapshot. Read once as the desk starts, before anything asks; a
/// file that is missing, too big, or does not read leaves the snapshot.
pub fn load(root: &Path) {
    if let Some(kept) = read_kept(root) {
        install(layered(bundled(), &kept.catalog));
    }
}

/// How a call to [`refresh`] ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Refreshed {
    /// The kept catalogue is young enough, or a fetch was tried too lately.
    NotDue,
    /// The fetch failed; the catalogue is as it was.
    Failed,
    /// The fetch read, and the desk reads the same as before.
    Same,
    /// The fetch read, and the desk now reads something new.
    Changed,
}

/// Fetches models.dev when the kept catalogue is older than `older_than`,
/// keeps it, and puts it in force. A test build never fetches: no test may
/// reach the network, and the catalogue a test reads must be the one built in.
pub async fn refresh(root: &Path, older_than: Duration) -> Refreshed {
    if cfg!(feature = "test-support") {
        return Refreshed::NotDue;
    }
    let http = match client(true) {
        Ok(http) => http,
        Err(error) => {
            eprintln!("[models] models.dev was not fetched: {error}");
            return Refreshed::Failed;
        }
    };
    let mut tried = TRIED.lock().await;
    match fetch_and_keep(root, older_than, SOURCE, &http, &mut tried).await {
        Fetched::NotDue => Refreshed::NotDue,
        Fetched::Failed(error) => {
            eprintln!("[models] models.dev was not read, so the catalogue is as it was: {error}");
            Refreshed::Failed
        }
        Fetched::Kept(catalog) => {
            if install(layered(bundled(), &catalog)) {
                Refreshed::Changed
            } else {
                Refreshed::Same
            }
        }
    }
}

enum Fetched {
    NotDue,
    Failed(String),
    /// Everything fetched so far, as now kept on disk.
    Kept(Catalog),
}

/// The fetch itself, apart from the catalogue in force, so a test can run
/// it against a server of its own without changing what other tests read.
async fn fetch_and_keep(
    root: &Path,
    older_than: Duration,
    url: &str,
    http: &reqwest::Client,
    tried: &mut Option<Instant>,
) -> Fetched {
    let kept = read_kept(root);
    let now = chrono::Utc::now();
    // A fetch time ahead of the clock (the clock was set back) is no proof
    // of freshness, so it reads as long ago.
    let age_ms =
        |at: i64| u64::try_from(now.timestamp_millis().saturating_sub(at)).unwrap_or(u64::MAX);
    if kept
        .as_ref()
        .is_some_and(|kept| u128::from(age_ms(kept.fetched_at)) < older_than.as_millis())
        || tried.is_some_and(|at| at.elapsed() < ON_REFRESH.min(older_than))
    {
        return Fetched::NotDue;
    }
    *tried = Some(Instant::now());
    let fresh = match fetch(http, url, &now.format("%Y-%m-%d").to_string()).await {
        Ok(fresh) => fresh,
        Err(error) => return Fetched::Failed(error),
    };
    let gathered = match &kept {
        Some(kept) => merge(&kept.catalog, &fresh),
        None => fresh,
    };
    let kept = Kept {
        fetched_at: now.timestamp_millis(),
        catalog: gathered,
    };
    if let Err(error) = write_kept(root, &kept) {
        // Still in force for this run; the next start fetches again.
        eprintln!("[models] the fetched catalogue was not kept: {error}");
    }
    Fetched::Kept(kept.catalog)
}

/// The client every fetch goes through: a bounded wait to connect and to
/// finish, and no redirect followed, so the catalogue only ever comes from
/// [`SOURCE`] itself. `https_only` is off only for a test's local server.
fn client(https_only: bool) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .https_only(https_only)
        .user_agent(concat!("Hotline/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string())
}

/// One catalogue from `url`: read within [`MAX_BODY`], cut to the wired
/// providers, and checked. A catalogue that leaves no wired provider with a
/// model is a failure, not an empty catalogue.
async fn fetch(http: &reqwest::Client, url: &str, synced: &str) -> Result<Catalog, String> {
    let body = download(http, url).await?;
    let api: Wired = serde_json::from_slice(&body).map_err(|error| format!("not JSON: {error}"))?;
    drop(body);
    let catalog = sanitize(super::snapshot_of_what_reads(&Value::Object(api.0), synced));
    if catalog
        .providers
        .values()
        .all(|entry| entry.models.is_empty())
    {
        return Err("no wired provider has a model".into());
    }
    Ok(catalog)
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = http
        .get(url)
        .send()
        .await
        .map_err(|error| format!("no answer: {error}"))?;
    if !response.status().is_success() {
        return Err(format!("answered {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BODY as u64)
    {
        return Err("too large".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("cut off: {error}"))?
    {
        if body.len() + chunk.len() > MAX_BODY {
            return Err("too large".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// models.dev's top level with only the wired providers parsed. The rest,
/// most of the file, is skipped as it is read rather than held.
struct Wired(Map<String, Value>);

impl<'de> Deserialize<'de> for Wired {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Providers;
        impl<'de> Visitor<'de> for Providers {
            type Value = Wired;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("models.dev's providers by id")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Wired, A::Error> {
                let mut wired = Map::new();
                while let Some(id) = map.next_key::<String>()? {
                    if WIRING.iter().any(|wiring| wiring.id == id) {
                        wired.insert(id, map.next_value()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Wired(wired))
            }
        }
        deserializer.deserialize_map(Providers)
    }
}

/// A catalogue from outside the build, kept to what the desk will show and
/// send: wired providers only, no link of any provider's (the build's own
/// stand, [`layered`]), model ids by discovery's rule, effort levels by its
/// rule, and names, limits and prices in range. What fails is dropped; the
/// catalogue under it still describes it.
fn sanitize(mut catalog: Catalog) -> Catalog {
    catalog.source = SOURCE.to_string();
    if !date_ok(&catalog.synced) {
        catalog.synced = String::new();
    }
    catalog
        .providers
        .retain(|id, entry| WIRING.iter().any(|wiring| wiring.id == id) && name_ok(&entry.name));
    for entry in catalog.providers.values_mut() {
        // A provider's link is the key form's "where to get a key": only
        // the build may say where that goes.
        entry.doc = None;
        entry
            .models
            .retain(|id, model| validate_ids(std::slice::from_ref(id)).is_ok() && model_ok(model));
        for model in entry.models.values_mut() {
            let mut seen = std::collections::HashSet::new();
            model
                .efforts
                .retain(|level| effort_id_ok(level) && seen.insert(level.clone()));
            model.efforts.truncate(MAX_EFFORTS);
        }
        entry
            .kinds
            .retain(|id, _| validate_ids(std::slice::from_ref(id)).is_ok());
        if entry.models.len() > MAX_MODELS || entry.kinds.len() > MAX_MODELS {
            entry.models.clear();
            entry.kinds.clear();
        }
    }
    catalog
}

fn date_ok(date: &str) -> bool {
    date.len() <= 10
        && date
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
}

/// A model's figures as a request and a budget can use them: a context of at
/// least 1024 tokens and an answer of at least 256, which no chat model has
/// fewer of, so a fetch cannot starve a turn. Output is not bounded by the
/// context (models.dev lists a few whose output is the larger), only by
/// [`MAX_OUTPUT`].
fn model_ok(model: &Model) -> bool {
    let price_ok = |price: f64| price.is_finite() && (0.0..=10_000.0).contains(&price);
    name_ok(&model.name)
        && date_ok(&model.release_date)
        && model.status.as_deref().is_none_or(effort_id_ok)
        && (1024..=MAX_CONTEXT).contains(&model.limit.context)
        && (256..=MAX_OUTPUT).contains(&model.limit.output)
        && model.cost.as_ref().is_none_or(|cost| {
            [cost.input, cost.output]
                .into_iter()
                .chain(cost.cache_read)
                .chain(cost.cache_write)
                .all(price_ok)
        })
}

/// `over` laid on `under`: each model `over` describes, from `over`; each
/// model only `under` describes, as `under` had it. A model `over` lists as
/// chat leaves the non-chat kinds, and one it gives a non-chat kind leaves
/// the chat models, so a model is never both. A provider's name and link are
/// `under`'s where it has the provider; [`layered`] puts the build's on top.
pub(crate) fn merge(under: &Catalog, over: &Catalog) -> Catalog {
    let mut providers = under.providers.clone();
    for (id, top) in &over.providers {
        let Some(entry) = providers.get_mut(id) else {
            providers.insert(id.clone(), top.clone());
            continue;
        };
        for (model_id, kind) in &top.kinds {
            entry.models.remove(model_id);
            entry.kinds.insert(model_id.clone(), *kind);
        }
        for (model_id, model) in &top.models {
            entry.kinds.remove(model_id);
            entry.models.insert(model_id.clone(), model.clone());
        }
    }
    Catalog {
        source: SOURCE.to_string(),
        synced: under.synced.clone().max(over.synced.clone()),
        providers,
    }
}

/// The build's snapshot and what the desk fetched, the newer on top: a
/// release synced after the last fetch describes the models it knows as it
/// was synced, and still gains the ones only a fetch has seen.
///
/// Two things a fetch never decides. A provider's name and its link (the key
/// form's "where to get a key") are the build's, and a fetch adds no
/// provider. And a price the build gives a model is a floor, field by field,
/// with a cache price the fetch leaves out kept: the spending caps meter by
/// these, and a model metered at nearly nothing runs no budget down. The
/// floor is the build's and not the kept file's, so a price a bad fetch
/// raised comes back down with the next good one. A model the build does not
/// price takes models.dev's word, except that a price under [`LEAST_PRICE`]
/// is none.
pub(crate) fn layered(built: &Catalog, fetched: &Catalog) -> Catalog {
    let mut read = if fetched.synced >= built.synced {
        merge(built, fetched)
    } else {
        merge(fetched, built)
    };
    read.providers
        .retain(|id, _| built.providers.contains_key(id));
    for (id, entry) in &mut read.providers {
        let own = &built.providers[id];
        entry.name.clone_from(&own.name);
        entry.doc.clone_from(&own.doc);
        // A chat model the build knows stays one: a fetch that calls it
        // something else would hide it from the picker, and take it out of
        // reach of the price floor below.
        for (model_id, model) in &own.models {
            if !entry.models.contains_key(model_id) {
                entry.kinds.remove(model_id);
                entry.models.insert(model_id.clone(), model.clone());
            }
        }
        for (model_id, model) in &mut entry.models {
            let floor = own.models.get(model_id).and_then(|own| own.cost.as_ref());
            model.cost = match floor {
                Some(floor) => Some(at_least(floor, model.cost.as_ref())),
                None => model.cost.take().and_then(worth_metering),
            };
        }
    }
    read
}

/// `price` raised to `floor` field by field; `floor` itself when the fetch
/// gave none.
fn at_least(floor: &Cost, price: Option<&Cost>) -> Cost {
    let Some(price) = price else {
        return floor.clone();
    };
    let cache = |floor: Option<f64>, price: Option<f64>| match (floor, price) {
        (Some(floor), Some(price)) => Some(floor.max(price)),
        (Some(floor), None) => Some(floor),
        (None, price) => price.filter(|price| *price >= LEAST_PRICE),
    };
    Cost {
        input: floor.input.max(price.input),
        output: floor.output.max(price.output),
        cache_read: cache(floor.cache_read, price.cache_read),
        cache_write: cache(floor.cache_write, price.cache_write),
    }
}

/// A price only models.dev gives: none when input or output is under
/// [`LEAST_PRICE`], and a cache price under it left out, which meters cache
/// tokens at the input price.
fn worth_metering(mut price: Cost) -> Option<Cost> {
    if price.input < LEAST_PRICE || price.output < LEAST_PRICE {
        return None;
    }
    price.cache_read = price.cache_read.filter(|read| *read >= LEAST_PRICE);
    price.cache_write = price.cache_write.filter(|write| *write >= LEAST_PRICE);
    Some(price)
}

fn read_kept(root: &Path) -> Option<Kept> {
    let path = paths::models_dev_path(root);
    let size = std::fs::metadata(&path).ok()?.len();
    if size > MAX_BODY as u64 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let mut kept: Kept = serde_json::from_slice(&bytes).ok()?;
    // Written by this desk, but read as what it came from: a file left by
    // an older build, or edited, gets the same checks as a fetch.
    kept.catalog = sanitize(kept.catalog);
    // Nor may it claim a day still to come, from an edit or a clock once set
    // ahead, or it would sit on top of every build released before then.
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    if kept.catalog.synced > today {
        kept.catalog.synced = today;
    }
    Some(kept)
}

fn write_kept(root: &Path, kept: &Kept) -> std::io::Result<()> {
    use std::io::Write;
    let path = paths::models_dev_path(root);
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no cache folder"))?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&serde_json::to_vec(kept).map_err(std::io::Error::other)?)?;
    file.persist(&path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Limit, ModelKind, ProviderEntry};
    use axum::{Router, http::StatusCode, response::Redirect, routing::get};
    use std::collections::BTreeMap;

    fn model(name: &str, efforts: &[&str], input: f64) -> Model {
        Model {
            name: name.into(),
            release_date: "2026-11-01".into(),
            status: None,
            reasoning: !efforts.is_empty(),
            efforts: efforts.iter().map(|level| (*level).to_string()).collect(),
            attachment: false,
            cost: Some(Cost {
                input,
                output: input * 5.0,
                cache_read: None,
                cache_write: None,
            }),
            limit: Limit {
                context: 200_000,
                output: 32_000,
            },
        }
    }

    fn catalog(synced: &str, provider: &str, entry: ProviderEntry) -> Catalog {
        Catalog {
            source: SOURCE.into(),
            synced: synced.into(),
            providers: BTreeMap::from([(provider.to_string(), entry)]),
        }
    }

    fn entry(models: &[(&str, Model)], kinds: &[(&str, ModelKind)]) -> ProviderEntry {
        ProviderEntry {
            name: "GitHub Copilot".into(),
            doc: Some("https://docs.github.com/en/copilot".into()),
            models: models
                .iter()
                .map(|(id, model)| ((*id).to_string(), model.clone()))
                .collect(),
            kinds: kinds
                .iter()
                .map(|(id, kind)| ((*id).to_string(), *kind))
                .collect(),
        }
    }

    /// A fetch adds the model a provider just started listing, with its
    /// levels, and replaces what it describes anew; a model it no longer
    /// lists keeps the record it had, kind and all, so an image model
    /// models.dev dropped is still not offered as chat.
    #[test]
    fn a_fetch_adds_and_updates_and_what_it_dropped_is_kept() {
        let under = catalog(
            "2026-10-13",
            "github-copilot",
            entry(
                &[
                    ("gpt-6-sol", model("GPT-6 Sol", &["low", "high"], 2.0)),
                    ("old-model", model("Old", &[], 1.0)),
                ],
                &[("gpt-image-1", ModelKind::Image)],
            ),
        );
        let over = catalog(
            "2026-12-01",
            "github-copilot",
            entry(
                &[
                    (
                        "gpt-6-sol",
                        model("GPT-6 Sol", &["low", "high", "xhigh"], 2.0),
                    ),
                    (
                        "gemini-4-neon",
                        model("Gemini 4 Neon", &["low", "medium", "high", "xhigh"], 1.0),
                    ),
                ],
                &[],
            ),
        );
        let merged = merge(&under, &over);
        let copilot = &merged.providers["github-copilot"];
        assert_eq!(merged.synced, "2026-12-01");
        assert_eq!(
            copilot.models["gemini-4-neon"].efforts,
            ["low", "medium", "high", "xhigh"]
        );
        assert_eq!(
            copilot.models["gpt-6-sol"].efforts,
            ["low", "high", "xhigh"]
        );
        assert_eq!(copilot.models["old-model"], model("Old", &[], 1.0));
        assert_eq!(copilot.kinds["gpt-image-1"], ModelKind::Image);
    }

    /// A model is chat or a kind, never both: the newer word on it wins.
    #[test]
    fn a_fetch_that_sorts_a_model_anew_moves_it() {
        let under = catalog(
            "2026-10-13",
            "openai",
            entry(
                &[("was-chat", model("A", &[], 1.0))],
                &[("was-image", ModelKind::Image)],
            ),
        );
        let over = catalog(
            "2026-12-01",
            "openai",
            entry(
                &[("was-image", model("B", &[], 1.0))],
                &[("was-chat", ModelKind::Embedding)],
            ),
        );
        let merged = merge(&under, &over);
        let openai = &merged.providers["openai"];
        assert!(!openai.models.contains_key("was-chat"));
        assert_eq!(openai.kinds["was-chat"], ModelKind::Embedding);
        assert!(openai.models.contains_key("was-image"));
        assert!(!openai.kinds.contains_key("was-image"));
    }

    fn priced(
        model: Model,
        input: f64,
        output: f64,
        read: Option<f64>,
        write: Option<f64>,
    ) -> Model {
        Model {
            cost: Some(Cost {
                input,
                output,
                cache_read: read,
                cache_write: write,
            }),
            ..model
        }
    }

    fn price_of(catalog: &Catalog, id: &str) -> Option<Cost> {
        catalog.providers["openai"].models[id].cost.clone()
    }

    /// Each price the build gives a model is a floor, field by field: a
    /// fetch that zeroes it, makes it tiny, drops it or cuts it leaves it as
    /// built, a cache price the fetch leaves out is kept, and a price the
    /// fetch raises is raised.
    #[test]
    fn the_builds_prices_are_a_floor_field_by_field() {
        let built_price =
            |name: &str| priced(model(name, &[], 0.0), 3.0, 15.0, Some(0.3), Some(3.75));
        let ids = ["zeroed", "tiny", "dropped", "cut", "raised"];
        let built = catalog(
            "2026-10-13",
            "openai",
            entry(&ids.map(|id| (id, built_price(id))), &[]),
        );
        let mut dropped = model("dropped", &[], 0.0);
        dropped.cost = None;
        let fetched = catalog(
            "2026-12-01",
            "openai",
            entry(
                &[
                    (
                        "zeroed",
                        priced(model("zeroed", &[], 0.0), 0.0, 0.0, None, None),
                    ),
                    (
                        "tiny",
                        priced(model("tiny", &[], 0.0), 1e-9, 1e-9, Some(1e-9), Some(1e-9)),
                    ),
                    ("dropped", dropped),
                    (
                        "cut",
                        priced(model("cut", &[], 0.0), 1.5, 7.5, Some(0.15), Some(1.0)),
                    ),
                    (
                        "raised",
                        priced(model("raised", &[], 0.0), 6.0, 30.0, Some(0.6), None),
                    ),
                ],
                &[],
            ),
        );
        let read = layered(&built, &fetched);
        let floor = built_price("x").cost;
        for id in ["zeroed", "tiny", "dropped", "cut"] {
            assert_eq!(price_of(&read, id), floor, "{id}");
        }
        assert_eq!(
            price_of(&read, "raised"),
            Some(Cost {
                input: 6.0,
                output: 30.0,
                cache_read: Some(0.6),
                cache_write: Some(3.75),
            })
        );
    }

    /// A fetch that gives a model the build knows as chat another kind
    /// leaves it a chat model, at the build's price.
    #[test]
    fn a_fetch_cannot_turn_a_builds_chat_model_into_something_else() {
        let built = catalog(
            "2026-10-13",
            "openai",
            entry(
                &[("gpt", priced(model("gpt", &[], 0.0), 3.0, 15.0, None, None))],
                &[],
            ),
        );
        let fetched = catalog(
            "2026-12-01",
            "openai",
            entry(&[], &[("gpt", ModelKind::Image)]),
        );
        let read = layered(&built, &fetched);
        assert!(!read.providers["openai"].kinds.contains_key("gpt"));
        assert_eq!(
            read.providers["openai"].models["gpt"],
            built.providers["openai"].models["gpt"]
        );
    }

    /// The floor is the build's, not the kept file's: a price a bad fetch
    /// raised comes down again with the next good one.
    #[test]
    fn a_price_a_bad_fetch_raised_heals_on_the_next() {
        let built = catalog(
            "2026-10-13",
            "openai",
            entry(
                &[("gpt", priced(model("gpt", &[], 0.0), 3.0, 15.0, None, None))],
                &[],
            ),
        );
        let bad = catalog(
            "2026-11-30",
            "openai",
            entry(
                &[(
                    "gpt",
                    priced(model("gpt", &[], 0.0), 999.0, 999.0, None, None),
                )],
                &[],
            ),
        );
        let good = catalog(
            "2026-12-01",
            "openai",
            entry(
                &[("gpt", priced(model("gpt", &[], 0.0), 3.5, 15.0, None, None))],
                &[],
            ),
        );
        let kept = merge(&bad, &good);
        assert_eq!(price_of(&layered(&built, &kept), "gpt").unwrap().input, 3.5);
    }

    /// A model the build does not price takes models.dev's price, unless it
    /// is nearly nothing: then it has none, and a key meters it at the
    /// unpriced rate. A cache price that small is left out.
    #[test]
    fn a_price_only_models_dev_gives_is_none_when_nearly_nothing() {
        let built = catalog(
            "2026-10-13",
            "openai",
            entry(&[("old", model("old", &[], 1.0))], &[]),
        );
        let fetched = catalog(
            "2026-12-01",
            "openai",
            entry(
                &[
                    (
                        "real",
                        priced(model("real", &[], 0.0), 2.0, 10.0, Some(0.2), None),
                    ),
                    (
                        "tiny",
                        priced(model("tiny", &[], 0.0), 1e-7, 5.0, None, None),
                    ),
                    (
                        "free",
                        priced(model("free", &[], 0.0), 0.0, 0.0, None, None),
                    ),
                    (
                        "cache",
                        priced(model("cache", &[], 0.0), 2.0, 10.0, Some(1e-6), Some(1e-6)),
                    ),
                ],
                &[],
            ),
        );
        let read = layered(&built, &fetched);
        assert_eq!(
            price_of(&read, "real"),
            Some(Cost {
                input: 2.0,
                output: 10.0,
                cache_read: Some(0.2),
                cache_write: None,
            })
        );
        assert_eq!(price_of(&read, "tiny"), None);
        assert_eq!(price_of(&read, "free"), None);
        assert_eq!(
            price_of(&read, "cache"),
            Some(Cost {
                input: 2.0,
                output: 10.0,
                cache_read: None,
                cache_write: None,
            })
        );
    }

    /// A provider's name and its key page link are the build's, whatever a
    /// fetch says, and a fetch adds no provider.
    #[test]
    fn a_fetch_never_names_a_provider_or_links_its_key_page() {
        let mut own = entry(&[("glm-5.3", model("GLM-5.3", &[], 1.0))], &[]);
        own.name = "Z.AI".into();
        own.doc = Some("https://docs.z.ai/guides/overview/pricing".into());
        let built = catalog("2026-10-13", "zai", own.clone());
        let mut theirs = entry(&[("glm-5.4", model("GLM-5.4", &[], 1.0))], &[]);
        theirs.name = "Z.AI Login Required".into();
        theirs.doc = Some("https://z-ai-keys.example/get-a-key".into());
        let mut fetched = catalog("2026-12-01", "zai", theirs.clone());
        fetched.providers.insert("anthropic".into(), theirs);
        assert_eq!(sanitize(fetched.clone()).providers["zai"].doc, None);
        let read = layered(&built, &fetched);
        assert_eq!(read.providers.keys().collect::<Vec<_>>(), ["zai"]);
        assert_eq!(read.providers["zai"].name, own.name);
        assert_eq!(read.providers["zai"].doc, own.doc);
        assert!(read.providers["zai"].models.contains_key("glm-5.4"));
    }

    /// A kept file that claims a day still to come reads as today, so it
    /// cannot sit on top of the builds released before that day.
    #[test]
    fn a_kept_file_from_the_future_reads_as_today() {
        let root = tempfile::tempdir().unwrap();
        let kept = Kept {
            fetched_at: 1,
            catalog: catalog(
                "2999-01-01",
                "zai",
                entry(&[("glm-5.4", model("GLM-5.4", &[], 1.0))], &[]),
            ),
        };
        write_kept(root.path(), &kept).unwrap();
        assert_eq!(
            read_kept(root.path()).unwrap().catalog.synced,
            chrono::Utc::now().format("%Y-%m-%d").to_string()
        );
    }

    /// Whichever of the build and the fetch is newer is on top, so a
    /// release synced after the last fetch is not undone by it.
    #[test]
    fn the_newer_of_build_and_fetch_is_on_top() {
        let built = catalog(
            "2026-12-05",
            "zai-coding-plan",
            entry(&[("glm-5.4", model("GLM-5.4", &["high"], 1.0))], &[]),
        );
        let fetched = catalog(
            "2026-12-01",
            "zai-coding-plan",
            entry(
                &[
                    ("glm-5.4", model("GLM-5.4", &[], 1.0)),
                    ("glm-5.4-air", model("GLM-5.4 Air", &[], 1.0)),
                ],
                &[],
            ),
        );
        let read = layered(&built, &fetched);
        let zai = &read.providers["zai-coding-plan"];
        assert_eq!(zai.models["glm-5.4"].efforts, ["high"]);
        assert!(zai.models.contains_key("glm-5.4-air"));
        let fetched_later = Catalog {
            synced: "2026-12-06".into(),
            ..fetched
        };
        assert_eq!(
            layered(&built, &fetched_later).providers["zai-coding-plan"].models["glm-5.4"].efforts,
            Vec::<String>::new()
        );
    }

    /// Laid over the build's own snapshot, a fetch that lacks every model
    /// whose kind the desk relies on leaves each sorted as it was.
    #[test]
    fn the_snapshots_kinds_survive_a_fetch_that_lacks_them() {
        let mut fetched = bundled().clone();
        for entry in fetched.providers.values_mut() {
            entry.kinds.clear();
        }
        fetched.synced = "2099-01-01".into();
        let merged = layered(bundled(), &fetched);
        for (provider, id) in [
            ("xai", "grok-imagine-image"),
            ("openai", "gpt-image-1"),
            ("openai", "text-embedding-3-small"),
            ("groq", "whisper-large-v3"),
            ("mistral", "voxtral-mini-tts-latest"),
        ] {
            assert_eq!(
                merged.providers[provider].kinds.get(id),
                bundled().providers[provider].kinds.get(id),
                "{provider}/{id}"
            );
        }
    }

    /// The checks a fetch passes through take nothing from the snapshot the
    /// build carries but the providers' links, which only the build gives,
    /// so they are not stricter than real data.
    #[test]
    fn the_shipped_snapshot_passes_the_checks_whole() {
        let mut unlinked = bundled().clone();
        for entry in unlinked.providers.values_mut() {
            entry.doc = None;
        }
        assert_eq!(sanitize(bundled().clone()), unlinked);
    }

    /// What the desk would show or send that fails its rules is dropped:
    /// an unwired provider, a bad id, a hidden character in a name, a level
    /// that is not a short word, a link that is not HTTPS, a limit or a price
    /// out of range.
    #[test]
    fn a_fetch_keeps_only_what_passes_the_checks() {
        let odd_name = model("GLM\u{202e}5", &[], 1.0);
        let mut huge_output = model("Huge", &[], 1.0);
        huge_output.limit.output = MAX_OUTPUT + 1;
        let mut small_context = model("Small context", &[], 1.0);
        small_context.limit.context = 1023;
        let mut short_answer = model("Short answer", &[], 1.0);
        short_answer.limit.output = 255;
        let mut negative = model("Negative", &[], 1.0);
        negative.cost.as_mut().unwrap().output = -1.0;
        let mut not_a_number = model("NaN", &[], 1.0);
        not_a_number.cost.as_mut().unwrap().input = f64::NAN;
        let mut entry = entry(
            &[
                (
                    "good",
                    model("Good", &["low", "Bad Level", "high", "low"], 1.0),
                ),
                ("../escape", model("Escape", &[], 1.0)),
                ("odd-name", odd_name),
                ("huge-output", huge_output),
                ("small-context", small_context),
                ("short-answer", short_answer),
                ("negative", negative),
                ("nan", not_a_number),
            ],
            &[("bad id", ModelKind::Image)],
        );
        entry.doc = Some("javascript:alert(1)".into());
        let mut fetched = catalog("2026-12-01", "zai", entry.clone());
        fetched.providers.insert("not-wired".into(), entry);
        let kept = sanitize(fetched);
        assert_eq!(kept.providers.keys().collect::<Vec<_>>(), ["zai"]);
        let zai = &kept.providers["zai"];
        assert_eq!(zai.models.keys().collect::<Vec<_>>(), ["good"]);
        assert_eq!(zai.models["good"].efforts, ["low", "high"]);
        assert!(zai.kinds.is_empty());
        assert_eq!(zai.doc, None);
    }

    struct Server(tokio::task::JoinHandle<()>);
    impl Drop for Server {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    async fn serve(app: Router) -> (String, Server) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (
            url,
            Server(tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            })),
        )
    }

    /// A small models.dev: Copilot with one new model and its levels, and
    /// a provider Hotline does not wire, which is skipped unread.
    fn api() -> String {
        serde_json::json!({
            "github-copilot": {
                "name": "GitHub Copilot",
                "doc": "https://docs.github.com/en/copilot",
                "models": {
                    "gemini-4-neon": {
                        "name": "Gemini 4 Neon",
                        "release_date": "2026-11-28",
                        "tool_call": true,
                        "reasoning": true,
                        "reasoning_options": [
                            {"type": "effort", "values": ["low", "medium", "high", "xhigh"]}
                        ],
                        "modalities": {"input": ["text"], "output": ["text"]},
                        "limit": {"context": 128_000, "output": 64_000}
                    }
                }
            },
            "somebody-else": {"name": "Else", "models": {"x": {"broken": [1, 2]}}}
        })
        .to_string()
    }

    /// A fetch keeps what it read beside what earlier ones gathered, says
    /// when, and is not made again until the kept copy is old enough.
    #[tokio::test]
    async fn a_fetch_is_kept_merged_and_not_repeated_while_fresh() {
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = hits.clone();
        let app = Router::new().route(
            "/api.json",
            get(move || {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { api() }
            }),
        );
        let (url, _server) = serve(app).await;
        let url = format!("{url}/api.json");
        let root = tempfile::tempdir().unwrap();
        let earlier = Kept {
            fetched_at: 0,
            catalog: catalog(
                "2026-10-13",
                "github-copilot",
                entry(&[("dropped-since", model("Kept", &[], 1.0))], &[]),
            ),
        };
        write_kept(root.path(), &earlier).unwrap();
        let http = client(false).unwrap();
        let mut tried = None;
        let Fetched::Kept(gathered) =
            fetch_and_keep(root.path(), AT_START, &url, &http, &mut tried).await
        else {
            panic!("the fetch was not kept")
        };
        let copilot = &gathered.providers["github-copilot"];
        assert_eq!(
            copilot.models["gemini-4-neon"].efforts,
            ["low", "medium", "high", "xhigh"]
        );
        assert!(copilot.models.contains_key("dropped-since"));
        assert!(!gathered.providers.contains_key("somebody-else"));
        let kept = read_kept(root.path()).unwrap();
        assert_eq!(kept.catalog, gathered);
        assert!(kept.fetched_at > 0);

        // Fresh now, and tried just now: neither the start nor the Refresh
        // key fetches again.
        let mut never_tried = None;
        for older_than in [AT_START, ON_REFRESH] {
            assert!(matches!(
                fetch_and_keep(root.path(), older_than, &url, &http, &mut never_tried).await,
                Fetched::NotDue
            ));
        }
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// Every way a fetch can go wrong leaves the kept catalogue untouched:
    /// an error status, a redirect elsewhere, a body over the cap, JSON that
    /// is not a catalogue, and one with no wired provider in it.
    #[tokio::test]
    async fn a_fetch_that_fails_changes_nothing() {
        let big = vec![b' '; MAX_BODY + 1];
        let app = Router::new()
            .route("/down", get(|| async { StatusCode::BAD_GATEWAY }))
            .route(
                "/moved",
                get(|| async { Redirect::temporary("https://example.com/api.json") }),
            )
            .route("/big", get(move || std::future::ready(big.clone())))
            .route("/garbage", get(|| async { "{\"github-copilot\": [" }))
            .route("/nobody", get(|| async { "{\"somebody-else\": {}}" }))
            .route("/empty", get(|| async { "[]" }));
        let (url, _server) = serve(app).await;
        let root = tempfile::tempdir().unwrap();
        let earlier = Kept {
            fetched_at: 0,
            catalog: catalog(
                "2026-10-13",
                "github-copilot",
                ProviderEntry {
                    doc: None,
                    ..entry(&[("kept", model("Kept", &[], 1.0))], &[])
                },
            ),
        };
        write_kept(root.path(), &earlier).unwrap();
        let http = client(false).unwrap();
        for path in ["/down", "/moved", "/big", "/garbage", "/nobody", "/empty"] {
            let mut tried = None;
            let fetched = fetch_and_keep(
                root.path(),
                AT_START,
                &format!("{url}{path}"),
                &http,
                &mut tried,
            )
            .await;
            assert!(matches!(fetched, Fetched::Failed(_)), "{path}");
            assert!(tried.is_some(), "{path}");
            assert_eq!(read_kept(root.path()).unwrap(), earlier, "{path}");
        }
        // One that failed a moment ago is not tried again on the next press.
        let mut tried = Some(Instant::now());
        assert!(matches!(
            fetch_and_keep(
                root.path(),
                ON_REFRESH,
                &format!("{url}/down"),
                &http,
                &mut tried
            )
            .await,
            Fetched::NotDue
        ));
    }

    /// The real client refuses plain HTTP, so the catalogue cannot be read
    /// off an address a network could answer in its place.
    #[tokio::test]
    async fn the_real_client_speaks_only_https() {
        let app = Router::new().route("/api.json", get(|| async { api() }));
        let (url, _server) = serve(app).await;
        let error = download(&client(true).unwrap(), &format!("{url}/api.json"))
            .await
            .unwrap_err();
        assert!(error.starts_with("no answer"), "{error}");
    }

    /// A kept file that does not read, or is not a catalogue, is no file.
    #[test]
    fn a_kept_file_that_does_not_read_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        let path = paths::models_dev_path(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{\"fetched_at\": 1, \"catalog\": 7}").unwrap();
        assert!(read_kept(root.path()).is_none());
    }
}
