//! Node attestations (NAP): the node's report on what coin holders have
//! signed, weighted by the coins behind each statement.
//!
//! The source is `getnapreport`, on a satd aggregator (`-napaggregator=1`).
//! The node computes it once per tip and attestation set and serves it
//! again until either changes, so the gateway asks on each new tip, and
//! once a minute in between for a set that collection changed. The answer
//! is projected field by field, as the crawl's is: what a later satd adds is
//! not served until this module names it.
//!
//! An attestation is public by design: its key, value and outpoint are what
//! its signer published. The report carries no outpoint at all, only weights
//! and counts per key and value, and no peer address. The node's
//! `listnapaggregate`, which lists every attestation with the address of the
//! peer it came from, is not called.
//!
//! The pages' words and markup are here too. The frontend writes the same
//! (`web/src/lib/nap.js`); both are tested against
//! `web/src/lib/nap-vectors.json`, so a page reads the same before and after
//! its script runs. Keys and values are text from outside: every one is
//! escaped.

use std::cmp::Ordering as CmpOrdering;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::node::{Method, NodeClient, NodeError};
use crate::page::{bar, count, datetime, escape_html, percent};
use crate::status::StatusCache;

/// JSON-RPC's "method not found": a node without NAP's report.
const METHOD_NOT_FOUND: i64 = -32601;

/// The report is asked again this often on the same tip: collection can
/// change the set between blocks, and the node answers from its cache.
pub const NAP_REASK_SECS: u64 = 60;

/// A report larger than this is refused unread. Each key and value, with
/// its breakdowns, is about a kilobyte.
pub const MAX_REPORT_BYTES: usize = 32 * 1024 * 1024;

/// The most keys kept from a report, heaviest first, and the most values
/// of each. What is left out is counted (`keys_left_out`,
/// `values_left_out`), so a report swollen with keys of a few small coins
/// each cannot swell every page that shows it.
pub const MAX_KEYS: usize = 1000;
pub const MAX_VALUES: usize = 200;

/// What the overview shows: the heaviest keys, each with its heaviest
/// values. The rest are counted; each key's page has all its values.
pub const TOP_KEYS: usize = 100;
pub const TOP_VALUES: usize = 5;

/// The values a key's page breaks down, heaviest first; the JSON has the
/// breakdowns of the rest.
pub const BREAKDOWN_VALUES: usize = 20;

/// The `NODE_NAP` service flag: a node that publishes attestations.
pub const NODE_NAP: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NapState {
    /// The node has no `getnapreport`: not a satd, or one too old.
    Unsupported,
    /// The node does not aggregate (`-napaggregator`), so it has no report.
    Off,
    Ready,
}

/// A weight in satoshis and the coins (outpoints) behind it.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sum {
    pub weight_sat: u64,
    pub outpoints: u64,
}

/// One bucket of a breakdown: its label as the node names it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bucket {
    pub label: String,
    pub weight_sat: u64,
    pub outpoints: u64,
}

/// The share of a value's weight in its 10 and 100 largest coins.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Concentration {
    pub top10_ppm: u64,
    pub top100_ppm: u64,
}

/// A value's breakdowns, each listing every bucket, empty ones included.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Breakdowns {
    /// By coin value: `<0.01`, `0.01-1`, `1-100`, `>=100` BTC.
    pub value_tiers: Vec<Bucket>,
    /// By the anchor's depth below the tip, in blocks.
    pub anchor_age: Vec<Bucket>,
    /// By blocks since the coin confirmed.
    pub coin_age: Vec<Bucket>,
    /// By the coin's script.
    pub script_types: Vec<Bucket>,
    pub concentration: Concentration,
}

/// One value of one key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stated {
    pub value: String,
    pub weight_sat: u64,
    pub outpoints: u64,
    /// Of the key's weight, in parts per million, rounded down.
    pub share_ppm: u64,
    /// Of the UTXO set's value, in parts per million, rounded down.
    pub coverage_ppm: u64,
    /// Left out of the summary the overview is served from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakdowns: Option<Breakdowns>,
}

/// One key: the coins stating a value for it, and those that withdrew.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Key {
    pub key: String,
    pub weight_sat: u64,
    pub outpoints: u64,
    pub coverage_ppm: u64,
    /// Coins that signed an empty value: in no share.
    pub withdrawn: Sum,
    /// Heaviest first.
    pub values: Vec<Stated>,
    /// Values with less weight than the last one listed, not listed.
    pub values_left_out: u64,
}

impl Key {
    /// Every value the report has for the key, listed or not.
    pub fn values_total(&self) -> u64 {
        (self.values.len() as u64).saturating_add(self.values_left_out)
    }
}

/// `getnapreport`, as served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub height: u64,
    pub hash: String,
    /// The value of every unspent coin at the tip, lost ones included.
    pub utxo_total_sat: u64,
    /// The attestation set the report covers (`exportnapsnapshot`).
    pub digest: String,
    /// Attestations held, superseded ones kept for reorgs included.
    pub attestations: u64,
    /// Held attestations whose signature fails: always 0 on an aggregator,
    /// which keeps only verified ones.
    pub invalid: u64,
    /// One per coin and key: the attestations that count at the tip.
    pub counting: u64,
    /// Heaviest first.
    pub keys: Vec<Key>,
    /// Keys with less weight than the last one listed, not listed.
    pub keys_left_out: u64,
}

impl Report {
    /// Every key the report has, listed or not.
    pub fn keys_total(&self) -> u64 {
        (self.keys.len() as u64).saturating_add(self.keys_left_out)
    }

    /// The report without its breakdowns, at most `keys` keys and `values`
    /// values each, the rest counted as left out.
    pub fn summary(&self, keys: usize, values: usize) -> Report {
        let mut out = Report {
            keys: Vec::with_capacity(self.keys.len().min(keys)),
            keys_left_out: self
                .keys_left_out
                .saturating_add(self.keys.len().saturating_sub(keys) as u64),
            ..self.clone_head()
        };
        for k in self.keys.iter().take(keys) {
            out.keys.push(Key {
                values: k
                    .values
                    .iter()
                    .take(values)
                    .map(|v| Stated {
                        breakdowns: None,
                        ..v.clone()
                    })
                    .collect(),
                values_left_out: k
                    .values_left_out
                    .saturating_add(k.values.len().saturating_sub(values) as u64),
                ..k.clone_head()
            });
        }
        out
    }

    fn clone_head(&self) -> Report {
        Report {
            height: self.height,
            hash: self.hash.clone(),
            utxo_total_sat: self.utxo_total_sat,
            digest: self.digest.clone(),
            attestations: self.attestations,
            invalid: self.invalid,
            counting: self.counting,
            keys: Vec::new(),
            keys_left_out: self.keys_left_out,
        }
    }

    pub fn key(&self, name: &str) -> Option<&Key> {
        self.keys.iter().find(|k| k.key == name)
    }
}

impl Key {
    fn clone_head(&self) -> Key {
        Key {
            key: self.key.clone(),
            weight_sat: self.weight_sat,
            outpoints: self.outpoints,
            coverage_ppm: self.coverage_ppm,
            withdrawn: self.withdrawn,
            values: Vec::new(),
            values_left_out: self.values_left_out,
        }
    }
}

/// The report as served: its state, when the node last answered, and the
/// report itself when the node has one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Nap {
    /// When the node last answered `getnapreport`, Unix seconds.
    pub fetched_at: u64,
    /// The node did not answer the last ask: this is from `fetched_at`.
    pub stale: bool,
    pub state: NapState,
    pub report: Option<Report>,
}

impl Nap {
    /// The same, with the report summarized ([`Report::summary`]).
    pub fn summary(&self, keys: usize, values: usize) -> Nap {
        Nap {
            report: self.report.as_ref().map(|r| r.summary(keys, values)),
            ..self.clone_head()
        }
    }

    fn clone_head(&self) -> Nap {
        Nap {
            fetched_at: self.fetched_at,
            stale: self.stale,
            state: self.state,
            report: None,
        }
    }
}

/// The reachable nodes that advertise `NODE_NAP`, from the crawl's latest
/// kept export: the peers an aggregator can collect from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct NapPeers {
    /// The export, Unix seconds.
    pub t: u64,
    /// Reachable nodes in it.
    pub total: u64,
    /// Those that advertise `NODE_NAP`.
    pub serving: u64,
}

impl NapPeers {
    /// The serving count in the crawl's latest kept export, or `None` when
    /// there is none: before the first, and after the newest kept export
    /// has been dropped and before the next, when the index holds no rows
    /// though it still has an older export's time.
    pub fn of(index: &crate::nodes::NodeIndex) -> Option<Self> {
        if index.rows.is_empty() {
            return None;
        }
        Some(Self {
            t: index.latest()?,
            total: index.rows.len() as u64,
            serving: index.with_services(NODE_NAP) as u64,
        })
    }
}

/// Every key the gateway keeps of a report, without its values: what the
/// overview's summary leaves out, listed for the API
/// (`/api/v1/{network}/nap/keys`). At most [`MAX_KEYS`] entries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyList {
    pub fetched_at: u64,
    pub stale: bool,
    pub state: NapState,
    pub height: Option<u64>,
    /// Heaviest first.
    pub keys: Vec<KeyEntry>,
    pub keys_left_out: u64,
}

/// One key in [`KeyList`]: its weights and how many values it has.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyEntry {
    pub key: String,
    pub weight_sat: u64,
    pub outpoints: u64,
    pub coverage_ppm: u64,
    pub withdrawn: Sum,
    /// Every value the report has for the key, listed on its page or not.
    pub values: u64,
}

impl KeyList {
    pub fn of(nap: &Nap) -> Self {
        let r = nap.report.as_ref();
        Self {
            fetched_at: nap.fetched_at,
            stale: nap.stale,
            state: nap.state,
            height: r.map(|r| r.height),
            keys: r.map_or_else(Vec::new, |r| {
                r.keys
                    .iter()
                    .map(|k| KeyEntry {
                        key: k.key.clone(),
                        weight_sat: k.weight_sat,
                        outpoints: k.outpoints,
                        coverage_ppm: k.coverage_ppm,
                        withdrawn: k.withdrawn,
                        values: k.values_total(),
                    })
                    .collect()
            }),
            keys_left_out: r.map_or(0, |r| r.keys_left_out),
        }
    }
}

/// A report as served, built once each time it is stored: the report kept
/// (key pages are read from it), the summary the overview draws, and that
/// summary and the key list serialized, so an API request copies bytes.
#[derive(Debug)]
pub struct Served {
    pub nap: Nap,
    /// [`TOP_KEYS`] keys with [`TOP_VALUES`] values each, no breakdowns.
    pub overview: Nap,
    /// `overview` as JSON.
    pub overview_json: String,
    /// [`KeyList::of`] `nap`, as JSON.
    pub keys_json: String,
}

impl Served {
    pub fn new(nap: Nap) -> Self {
        let overview = nap.summary(TOP_KEYS, TOP_VALUES);
        let overview_json = serde_json::to_string(&overview).unwrap_or_else(|_| "null".into());
        let keys_json = serde_json::to_string(&KeyList::of(&nap)).unwrap_or_else(|_| "null".into());
        Self {
            nap,
            overview,
            overview_json,
            keys_json,
        }
    }
}

/// One key's page: the key asked for, the report's state, and the key when
/// the report has it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyView {
    pub name: String,
    /// Null until the node has answered once.
    pub nap: Option<KeyHead>,
    /// Null when the report has no such key.
    pub key: Option<Key>,
}

/// The parts of the report a key's page shows besides the key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyHead {
    pub fetched_at: u64,
    pub stale: bool,
    pub state: NapState,
    pub height: Option<u64>,
    pub utxo_total_sat: Option<u64>,
}

impl KeyView {
    pub fn of(name: &str, nap: Option<&Nap>) -> Self {
        Self {
            name: name.to_owned(),
            nap: nap.map(|n| KeyHead {
                fetched_at: n.fetched_at,
                stale: n.stale,
                state: n.state,
                height: n.report.as_ref().map(|r| r.height),
                utxo_total_sat: n.report.as_ref().map(|r| r.utxo_total_sat),
            }),
            key: nap
                .and_then(|n| n.report.as_ref())
                .and_then(|r| r.key(name))
                .cloned(),
        }
    }
}

/// Whether `name` could be a key: printable ASCII, 1 to 128 bytes, as the
/// protocol has them. Anything else is no key's page.
pub fn valid_key(name: &str) -> bool {
    (1..=128).contains(&name.len()) && name.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

// --- Projection -------------------------------------------------------------

fn malformed(what: impl std::fmt::Display) -> NodeError {
    NodeError::Malformed(format!("getnapreport: {what}"))
}

fn get<'a>(v: &'a Value, name: &str, path: &str) -> Result<&'a Value, NodeError> {
    v.get(name)
        .ok_or_else(|| malformed(format_args!("no {path}{name}")))
}

fn num(v: &Value, name: &str, path: &str) -> Result<u64, NodeError> {
    get(v, name, path)?
        .as_u64()
        .ok_or_else(|| malformed(format_args!("{path}{name} is not a count")))
}

fn text(v: &Value, name: &str, path: &str) -> Result<String, NodeError> {
    get(v, name, path)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| malformed(format_args!("{path}{name} is not a string")))
}

fn list<'a>(v: &'a Value, name: &str, path: &str) -> Result<&'a Vec<Value>, NodeError> {
    get(v, name, path)?
        .as_array()
        .ok_or_else(|| malformed(format_args!("{path}{name} is not a list")))
}

fn sum(v: &Value, path: &str) -> Result<Sum, NodeError> {
    Ok(Sum {
        weight_sat: num(v, "weight_sat", path)?,
        outpoints: num(v, "outpoints", path)?,
    })
}

/// A breakdown's buckets: each with its label under `label`.
fn buckets(v: &Value, name: &str, label: &str, path: &str) -> Result<Vec<Bucket>, NodeError> {
    let path = format!("{path}{name}[].");
    list(v, name, "")?
        .iter()
        .map(|b| {
            Ok(Bucket {
                label: text(b, label, &path)?,
                weight_sat: num(b, "weight_sat", &path)?,
                outpoints: num(b, "outpoints", &path)?,
            })
        })
        .collect()
}

fn heaviest<T>(
    weight: impl Fn(&T) -> u64,
    name: impl Fn(&T) -> &str,
) -> impl Fn(&T, &T) -> CmpOrdering {
    move |a, b| {
        weight(b)
            .cmp(&weight(a))
            .then_with(|| name(a).as_bytes().cmp(name(b).as_bytes()))
    }
}

impl Stated {
    fn project(v: &Value) -> Result<Self, NodeError> {
        let p = "keys[].values[].";
        let c = get(v, "concentration", p)?;
        let cp = "keys[].values[].concentration.";
        Ok(Self {
            value: text(v, "value", p)?,
            weight_sat: num(v, "weight_sat", p)?,
            outpoints: num(v, "outpoints", p)?,
            share_ppm: num(v, "share_ppm", p)?,
            coverage_ppm: num(v, "coverage_ppm", p)?,
            breakdowns: Some(Breakdowns {
                value_tiers: buckets(v, "value_tiers", "tier", p)?,
                anchor_age: buckets(v, "anchor_age", "blocks", p)?,
                coin_age: buckets(v, "coin_age", "blocks", p)?,
                script_types: buckets(v, "script_types", "type", p)?,
                concentration: Concentration {
                    top10_ppm: num(c, "top10_ppm", cp)?,
                    top100_ppm: num(c, "top100_ppm", cp)?,
                },
            }),
        })
    }
}

impl Key {
    fn project(v: &Value) -> Result<Self, NodeError> {
        let p = "keys[].";
        let mut values = list(v, "values", p)?
            .iter()
            .map(Stated::project)
            .collect::<Result<Vec<_>, _>>()?;
        values.sort_by(heaviest(|s: &Stated| s.weight_sat, |s| &s.value));
        let left_out = values.len().saturating_sub(MAX_VALUES) as u64;
        values.truncate(MAX_VALUES);
        Ok(Self {
            key: text(v, "key", p)?,
            weight_sat: num(v, "weight_sat", p)?,
            outpoints: num(v, "outpoints", p)?,
            coverage_ppm: num(v, "coverage_ppm", p)?,
            withdrawn: sum(get(v, "withdrawn", p)?, "keys[].withdrawn.")?,
            values,
            values_left_out: left_out,
        })
    }
}

impl Report {
    pub fn project(v: &Value) -> Result<Self, NodeError> {
        if !v.is_object() {
            return Err(malformed("not an object"));
        }
        let mut keys = list(v, "keys", "")?
            .iter()
            .map(Key::project)
            .collect::<Result<Vec<_>, _>>()?;
        keys.sort_by(heaviest(|k: &Key| k.weight_sat, |k| &k.key));
        let left_out = keys.len().saturating_sub(MAX_KEYS) as u64;
        keys.truncate(MAX_KEYS);
        Ok(Self {
            height: num(v, "height", "")?,
            hash: text(v, "hash", "")?,
            utxo_total_sat: num(v, "utxo_total_sat", "")?,
            digest: text(v, "digest", "")?,
            attestations: num(v, "attestations", "")?,
            invalid: num(v, "invalid", "")?,
            counting: num(v, "counting", "")?,
            keys,
            keys_left_out: left_out,
        })
    }
}

// --- The cache --------------------------------------------------------------

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One network's report. `None` until the node has answered once.
#[derive(Debug)]
pub struct NapCache {
    network: String,
    inner: RwLock<Option<Arc<Served>>>,
    /// The last ask failed: logged once per outage.
    failing: AtomicBool,
}

impl NapCache {
    pub fn new(network: impl Into<String>) -> Self {
        Self {
            network: network.into(),
            inner: RwLock::new(None),
            failing: AtomicBool::new(false),
        }
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    pub fn get(&self) -> Option<Arc<Served>> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn store(&self, state: NapState, report: Option<Report>) {
        let nap = Nap {
            fetched_at: unix_now(),
            stale: false,
            state,
            report,
        };
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Served::new(nap)));
    }

    /// The node did not answer: keep what is stored and mark it stale.
    fn mark_stale(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = guard.as_ref()
            && !current.nap.stale
        {
            let mut nap = current.nap.clone();
            nap.stale = true;
            *guard = Some(Arc::new(Served::new(nap)));
        }
    }

    /// One ask: store the report, or the node's lack of one, or mark what
    /// is stored stale. Returns the error, if any, for the caller to log.
    pub async fn refresh(&self, client: &NodeClient) -> Result<(), NodeError> {
        match client.call(Method::GetNapReport).await {
            Ok(answer) => match Report::project(&answer) {
                Ok(report) => self.store(NapState::Ready, Some(report)),
                Err(e) => {
                    self.mark_stale();
                    return Err(e);
                }
            },
            Err(NodeError::Rpc { code, .. }) if code == METHOD_NOT_FOUND => {
                self.store(NapState::Unsupported, None);
            }
            // `-1` is also "the tip kept changing": only "disabled" is off.
            Err(NodeError::Rpc {
                code: -1, message, ..
            }) if message.contains("disabled") => {
                self.store(NapState::Off, None);
            }
            Err(e) => {
                self.mark_stale();
                return Err(e);
            }
        }
        Ok(())
    }

    /// Ask for ever: at once, then on every new tip the status poll sees,
    /// and every [`NAP_REASK_SECS`] in between. `interval` is how often
    /// the tip is looked at.
    pub async fn run(
        self: Arc<Self>,
        client: NodeClient,
        interval: Duration,
        status: Arc<StatusCache>,
    ) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The tip the status poll last saw, and when the report was asked.
        // The first tip the poll sees is not a new one: the report asked at
        // start, before the poll answered, is about it.
        let mut seen: Option<String> = None;
        let mut asked: Option<Instant> = None;
        loop {
            ticker.tick().await;
            let tip = status.get().map(|s| s.node.best_block_hash.clone());
            let new_tip = matches!((&seen, &tip), (Some(a), Some(b)) if a != b);
            if tip.is_some() {
                seen = tip;
            }
            let due = new_tip
                || asked.is_none_or(|at| at.elapsed() >= Duration::from_secs(NAP_REASK_SECS));
            if !due {
                continue;
            }
            asked = Some(Instant::now());
            match self.refresh(&client).await {
                Ok(()) => {
                    if self.failing.swap(false, Ordering::Relaxed) {
                        tracing::info!(network = %self.network, "getnapreport answering again");
                    }
                }
                Err(e) => {
                    if !self.failing.swap(true, Ordering::Relaxed) {
                        tracing::warn!(
                            network = %self.network, error = %e,
                            "getnapreport failed; the last report is kept, marked stale"
                        );
                    }
                }
            }
        }
    }
}

// --- Words and markup -------------------------------------------------------

/// The overview's markup marker: each key with its heaviest values.
pub const NAP_KEY_ROWS: &str = "nap_key_rows";
/// A key's page: its values' rows, and each value's breakdowns.
pub const NAP_VALUE_ROWS: &str = "nap_value_rows";
pub const NAP_BREAKDOWNS: &str = "nap_breakdowns";
pub const MARKUP: [&str; 3] = [NAP_KEY_ROWS, NAP_VALUE_ROWS, NAP_BREAKDOWNS];

/// The overview's text markers.
pub const SLOTS: [&str; 15] = [
    // `none` before the node answers; `unsupported`, `off`; `empty` for a
    // report with no key; `ready`.
    "nap_state",
    "nap_fresh",
    "nap_fetched",
    "nap_height",
    "nap_held",
    "nap_counting",
    "nap_invalid",
    "nap_keys",
    "nap_utxo",
    // The peers serving NAP: `none` without the crawl's kept export.
    "nap_peers_state",
    "nap_peers",
    "nap_peers_total",
    "nap_peers_pct",
    "nap_peers_when",
    "nap_shown",
];

/// A key's page's text markers.
pub const KEY_SLOTS: [&str; 13] = [
    // `none`, `unsupported`, `off`; `unknown` when the report has no such
    // key; `ready`.
    "nk_state",
    "nk_key",
    "nk_json",
    "nk_fresh",
    "nk_fetched",
    "nk_height",
    "nk_weight",
    "nk_outpoints",
    "nk_coverage",
    "nk_wd_weight",
    "nk_wd_outpoints",
    "nk_values",
    "nk_shown",
];

/// Satoshis as bitcoin: whole coins grouped by thousands, then the
/// fraction to the satoshi without trailing zeros. `0.5`, `21,000,000`.
pub fn btc(sat: u64) -> String {
    let whole = count(sat / 100_000_000);
    let frac = sat % 100_000_000;
    if frac == 0 {
        return whole;
    }
    let digits = format!("{frac:08}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// Parts per million as an exact percentage, to four places without
/// trailing zeros: `0.0001%`, `25%`.
pub fn ppm(n: u64) -> String {
    let whole = count(n / 10_000);
    let frac = n % 10_000;
    if frac == 0 {
        return format!("{whole}%");
    }
    let digits = format!("{frac:04}");
    format!("{whole}.{}%", digits.trim_end_matches('0'))
}

/// Parts per million to a tenth of a percent, as the site's other shares.
pub fn share(n: u64) -> String {
    percent(n, 1_000_000)
}

/// A key as one path segment: `encodeURIComponent`'s escaping, and every
/// byte escaped for `attest` (the guide's own path) and a key of dots
/// only, which a browser would read as a path step.
pub fn key_segment(key: &str) -> String {
    let all = key == "attest" || key.bytes().all(|b| b == b'.');
    let mut out = String::with_capacity(key.len() * 3);
    for b in key.bytes() {
        let keep = !all
            && (b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
                ));
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn prefix(network: &str) -> String {
    crate::explorer::prefix(network)
}

/// A key's page.
pub fn key_path(network: &str, key: &str) -> String {
    format!("{}/nap/{}", prefix(network), key_segment(key))
}

/// A key's JSON.
pub fn key_json(network: &str, key: &str) -> String {
    format!("/api/v1/{network}/nap/keys/{}", key_segment(key))
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_html(s, &mut out);
    out
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

fn bar_svg(width: &str) -> String {
    format!(
        "<td class=\"bar\" aria-hidden=\"true\"><svg width=\"100%\" height=\"6\" focusable=\"false\">\
         <rect class=\"track\" x=\"0\" y=\"2.5\" width=\"100%\" height=\"1\"></rect>\
         <rect class=\"fill\" x=\"0\" y=\"0\" width=\"{}\" height=\"6\" rx=\"3\"></rect></svg></td>",
        esc(width)
    )
}

/// The overview's keys: each with its weight, coins and coverage, and its
/// heaviest values with their shares. A link to the key's page for more.
pub fn key_rows(network: &str, report: &Report) -> String {
    let mut out = String::new();
    for k in report.keys.iter().take(TOP_KEYS) {
        let path = esc(&key_path(network, &k.key));
        // The guide's own path, escaped: the app's router would read it as
        // the guide, so the browser loads it.
        let reload = if k.key == "attest" {
            " data-sveltekit-reload"
        } else {
            ""
        };
        out.push_str(&format!(
            "<section class=\"key\"><h3><a href=\"{path}\"{reload}><code>{}</code></a></h3>\
             <p class=\"sum\"><span class=\"num\">{}</span> BTC in {}, \
             <span class=\"num\">{}</span> of the UTXO set.</p>",
            esc(&k.key),
            esc(&btc(k.weight_sat)),
            esc(&plural(k.outpoints, "coin", "coins")),
            esc(&ppm(k.coverage_ppm)),
        ));
        if k.values.is_empty() {
            out.push_str(
                "<p class=\"more\">Every coin here withdrew: each signed an empty value.</p>",
            );
        } else {
            out.push_str(&format!(
                "<table class=\"values\" aria-label=\"Values of {}\"><thead><tr>\
                 <th scope=\"col\">Value</th><th scope=\"col\" class=\"num\">BTC</th>\
                 <th scope=\"col\" class=\"num\">Coins</th><th scope=\"col\" class=\"share\">Share</th>\
                 <td class=\"bar\" aria-hidden=\"true\"></td></tr></thead><tbody>",
                esc(&k.key)
            ));
            for v in k.values.iter().take(TOP_VALUES) {
                out.push_str(&format!(
                    "<tr><th scope=\"row\"><code>{}</code></th><td class=\"num\">{}</td>\
                     <td class=\"num\">{}</td><td class=\"share\">{}</td>{}</tr>",
                    esc(&v.value),
                    esc(&btc(v.weight_sat)),
                    esc(&count(v.outpoints)),
                    esc(&share(v.share_ppm)),
                    bar_svg(&bar(v.share_ppm, 1_000_000)),
                ));
            }
            out.push_str("</tbody></table>");
            let shown = k.values.len().min(TOP_VALUES) as u64;
            let more = k.values_total().saturating_sub(shown);
            if more > 0 {
                out.push_str(&format!(
                    "<p class=\"more\"><a href=\"{path}\"{reload}>{}</a></p>",
                    esc(&plural(more, "more value", "more values"))
                ));
            }
        }
        out.push_str("</section>");
    }
    let shown = report.keys.len().min(TOP_KEYS) as u64;
    let more = report.keys_total().saturating_sub(shown);
    if more > 0 {
        out.push_str(&format!(
            "<p class=\"more\">{} with less weight are not shown here; \
             <a href=\"/api/v1/{}/nap/keys\" rel=\"external\">every key</a> is listed in the JSON.</p>",
            esc(&plural(more, "more key", "more keys")),
            esc(network),
        ));
    }
    out
}

/// The overview's words, under [`SLOTS`]' names, and its keys' markup.
pub fn values(
    network: &str,
    nap: Option<&Nap>,
    peers: Option<&NapPeers>,
    set: &mut impl FnMut(&'static str, String),
) -> String {
    match peers {
        None => set("nap_peers_state", "none".into()),
        Some(p) => {
            set("nap_peers_state", "ready".into());
            set("nap_peers", count(p.serving));
            set("nap_peers_total", count(p.total));
            set("nap_peers_pct", percent(p.serving, p.total));
            set("nap_peers_when", datetime(p.t));
        }
    }
    let Some(n) = nap else {
        set("nap_state", "none".into());
        return String::new();
    };
    set("nap_fresh", if n.stale { "stale" } else { "live" }.into());
    set("nap_fetched", datetime(n.fetched_at));
    let r = match (n.state, &n.report) {
        (NapState::Ready, Some(r)) => r,
        (NapState::Unsupported, _) => {
            set("nap_state", "unsupported".into());
            return String::new();
        }
        _ => {
            set("nap_state", "off".into());
            return String::new();
        }
    };
    set(
        "nap_state",
        if r.keys_total() == 0 {
            "empty"
        } else {
            "ready"
        }
        .into(),
    );
    set("nap_height", count(r.height));
    set("nap_held", count(r.attestations));
    set("nap_counting", count(r.counting));
    set("nap_invalid", count(r.invalid));
    set("nap_keys", count(r.keys_total()));
    set("nap_shown", count(r.keys.len().min(TOP_KEYS) as u64));
    set("nap_utxo", btc(r.utxo_total_sat));
    key_rows(network, r)
}

/// A breakdown's label in words: `<0.01` BTC is `Under 0.01 BTC`, `<2016`
/// blocks `Under 2,016 blocks`, `p2wpkh` `P2WPKH`. A label this site does
/// not know is shown as the node gives it.
pub fn bucket_words(kind: &str, label: &str) -> String {
    let number = |s: &str| -> Option<String> {
        if kind == "blocks" {
            // Digits only, and few enough that the frontend reads them exactly.
            (!s.is_empty() && s.len() <= 15 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| count(s.parse::<u64>().unwrap_or(0)))
        } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            Some(s.to_owned())
        } else {
            None
        }
    };
    let unit = if kind == "blocks" { "blocks" } else { "BTC" };
    match kind {
        "type" => match label {
            "p2pkh" | "p2sh" | "p2wpkh" | "p2wsh" | "p2tr" => label.to_ascii_uppercase(),
            "other" => "Other".into(),
            _ => label.to_owned(),
        },
        "tier" | "blocks" => {
            if let Some(n) = label.strip_prefix(">=").and_then(number) {
                format!("{n} {unit} or more")
            } else if let Some(n) = label.strip_prefix('<').and_then(number) {
                format!("Under {n} {unit}")
            } else if let Some((a, b)) = label.split_once('-')
                && let (Some(a), Some(b)) = (number(a), number(b))
            {
                format!("{a} to {b} {unit}")
            } else {
                label.to_owned()
            }
        }
        _ => label.to_owned(),
    }
}

fn breakdown_table(head: &str, kind: &str, buckets: &[Bucket], total: u64) -> String {
    let mut out = format!(
        "<table class=\"bd\"><thead><tr><th scope=\"col\">{}</th>\
         <th scope=\"col\" class=\"num\">BTC</th><th scope=\"col\" class=\"num\">Coins</th>\
         <th scope=\"col\" class=\"share\">Share</th></tr></thead><tbody>",
        esc(head)
    );
    for b in buckets {
        let empty = if b.outpoints == 0 {
            " class=\"empty\""
        } else {
            ""
        };
        out.push_str(&format!(
            "<tr{empty}><th scope=\"row\">{}</th><td class=\"num\">{}</td>\
             <td class=\"num\">{}</td><td class=\"share\">{}</td></tr>",
            esc(&bucket_words(kind, &b.label)),
            esc(&btc(b.weight_sat)),
            esc(&count(b.outpoints)),
            esc(&percent(b.weight_sat, total)),
        ));
    }
    out.push_str("</tbody></table>");
    out
}

/// A key's values: weight, coins, share, coverage and concentration, each
/// linking its breakdowns when the page has them.
pub fn value_rows(key: &Key) -> String {
    let mut out = String::new();
    for (i, v) in key.values.iter().enumerate() {
        let name = format!("<code>{}</code>", esc(&v.value));
        let name = if i < BREAKDOWN_VALUES && v.breakdowns.is_some() {
            format!("<a href=\"#value-{}\">{name}</a>", i + 1)
        } else {
            name
        };
        let (top10, top100) = match &v.breakdowns {
            Some(b) => (
                share(b.concentration.top10_ppm),
                share(b.concentration.top100_ppm),
            ),
            None => ("—".into(), "—".into()),
        };
        out.push_str(&format!(
            "<tr><th scope=\"row\">{name}</th><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td class=\"share\">{}</td><td class=\"share\">{}</td><td class=\"share\">{}</td>\
             <td class=\"share\">{}</td></tr>",
            esc(&btc(v.weight_sat)),
            esc(&count(v.outpoints)),
            esc(&share(v.share_ppm)),
            esc(&ppm(v.coverage_ppm)),
            esc(&top10),
            esc(&top100),
        ));
    }
    out
}

/// Each of a key's heaviest values broken down: by coin value, anchor age,
/// coin age and script type.
pub fn breakdowns(network: &str, key: &Key) -> String {
    let mut out = String::new();
    let mut shown = 0;
    for (i, v) in key.values.iter().enumerate().take(BREAKDOWN_VALUES) {
        let Some(b) = &v.breakdowns else { continue };
        shown += 1;
        out.push_str(&format!(
            "<section class=\"value\" id=\"value-{n}\" aria-labelledby=\"value-{n}-h\">\
             <h3 id=\"value-{n}-h\"><code>{}</code></h3><p class=\"sum\">\
             <span class=\"num\">{}</span> BTC in {}.</p><div class=\"tables\">",
            esc(&v.value),
            esc(&btc(v.weight_sat)),
            esc(&plural(v.outpoints, "coin", "coins")),
            n = i + 1,
        ));
        out.push_str(&breakdown_table(
            "Coin value",
            "tier",
            &b.value_tiers,
            v.weight_sat,
        ));
        out.push_str(&breakdown_table(
            "Anchor age",
            "blocks",
            &b.anchor_age,
            v.weight_sat,
        ));
        out.push_str(&breakdown_table(
            "Coin age",
            "blocks",
            &b.coin_age,
            v.weight_sat,
        ));
        out.push_str(&breakdown_table(
            "Script type",
            "type",
            &b.script_types,
            v.weight_sat,
        ));
        out.push_str("</div></section>");
    }
    let rest = (key.values.len() as u64).saturating_sub(shown);
    if rest > 0 {
        let what = if rest == 1 {
            "The other value is".to_owned()
        } else {
            format!("The other {} values are", count(rest))
        };
        out.push_str(&format!(
            "<p class=\"more\">{} broken down the same way in \
             <a href=\"{}\" rel=\"external\">the JSON</a>.</p>",
            esc(&what),
            esc(&key_json(network, &key.key)),
        ));
    }
    out
}

/// A key's page's words, under [`KEY_SLOTS`]' names, and its markup: the
/// values' rows and their breakdowns.
pub fn key_values(
    network: &str,
    view: &KeyView,
    set: &mut impl FnMut(&'static str, String),
) -> (String, String) {
    set("nk_key", view.name.clone());
    set("nk_json", key_json(network, &view.name));
    let Some(head) = &view.nap else {
        set("nk_state", "none".into());
        return (String::new(), String::new());
    };
    set("nk_fresh", if head.stale { "stale" } else { "live" }.into());
    set("nk_fetched", datetime(head.fetched_at));
    if let Some(h) = head.height {
        set("nk_height", count(h));
    }
    match head.state {
        NapState::Unsupported => {
            set("nk_state", "unsupported".into());
            return (String::new(), String::new());
        }
        NapState::Off => {
            set("nk_state", "off".into());
            return (String::new(), String::new());
        }
        NapState::Ready => {}
    }
    let Some(k) = &view.key else {
        set("nk_state", "unknown".into());
        return (String::new(), String::new());
    };
    set("nk_state", "ready".into());
    set("nk_weight", btc(k.weight_sat));
    set("nk_outpoints", count(k.outpoints));
    set("nk_coverage", ppm(k.coverage_ppm));
    set("nk_wd_weight", btc(k.withdrawn.weight_sat));
    set("nk_wd_outpoints", count(k.withdrawn.outpoints));
    set("nk_values", count(k.values_total()));
    set("nk_shown", count(k.values.len() as u64));
    (value_rows(k), breakdowns(network, k))
}

#[cfg(test)]
#[path = "nap_tests.rs"]
mod tests;
