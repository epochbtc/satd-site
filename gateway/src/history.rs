//! The crawl's history: the node's keyed export, taken every hour, checked,
//! kept, and the time series of its counts.
//!
//! The export comes from `dumpcrawlsnapshot` with no parameters, the keyed
//! form ([`crate::node::ExportClient`]). Before anything is kept it is
//! checked: an export that is not marked keyed, or that has a node listed
//! by anything but a node ID or an onion address, or a node with a
//! location field filled in, is refused whole, so a raw export can never be
//! stored or served whatever the node was asked or answered. What is kept
//! is a projection: each field copied by name, so whatever a later satd
//! adds is not kept until this module names it.
//!
//! Retention is the node's own (D18): every export of the last 7 days, then
//! the first of each UTC day, and nothing older than 90 days. The series
//! has one point per kept export, so it thins out the same way.
//!
//! The kept exports are also the survey's archive: [`History::archive`]
//! lists them and [`History::snapshot`] reads one back, checked again on
//! the way out, so what is served is only ever what the check passes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::breakdown::{Breakdown, user_agent_name};
use crate::crawl::{FAMILIES, Families, Reachable, Transport};
use crate::node::{ExportClient, NodeError};
use crate::nodes::NodeIndex;

/// Why one export was not kept: the node's answer, or the export itself.
#[derive(Debug, thiserror::Error)]
enum Fetch {
    #[error(transparent)]
    Node(NodeError),
    #[error(transparent)]
    History(HistoryError),
}

/// Every export of this many seconds back is kept...
pub const KEEP_ALL_SECS: u64 = 7 * 86_400;
/// ...then one a UTC day, back to this.
pub const KEEP_DAILY_SECS: u64 = 90 * 86_400;
/// An export stamped further ahead of the gateway's clock than this is
/// refused: kept, it would never age out and no later export could follow
/// it.
pub const FUTURE_GRACE_SECS: u64 = 3600;

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    /// The reason, never the offending text: it may be an address.
    #[error("export refused: {0}")]
    Export(&'static str),
}

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
}

/// One kept export's counts: the same classes as `getcrawlinfo`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Point {
    /// The export's timestamp, Unix seconds.
    pub t: u64,
    pub reachable: Reachable,
    pub transport: Transport,
    pub families: Families,
    pub mismatches: u64,
    /// The export's `latest_height`. Missing from points kept before it
    /// was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_height: Option<u64>,
}

/// One kept export, as the archive lists it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// The export's timestamp, Unix seconds: its name in the archive.
    pub timestamp: u64,
    pub total_nodes: u64,
    pub latest_height: Option<u64>,
    /// The kept file's size, gzip-compressed, in bytes.
    pub size_bytes: u64,
}

/// What an operator should do about a node's refusal of the export, when
/// the refusal says: the token's permission, or a node without the method.
pub fn export_hint(e: &NodeError) -> Option<&'static str> {
    match e {
        // satd's capability refusal.
        NodeError::Rpc { code: -32004, .. } | NodeError::Http(403) => Some(
            "the export token lacks the permission: give it crawl:export \
             (satd 0.8.0 and later), or rpc:write on an older satd",
        ),
        NodeError::Rpc { code: -32601, .. } => {
            Some("the node has no dumpcrawlsnapshot: it needs satd 0.8.0 or later with -crawl=1")
        }
        NodeError::Http(401) => Some("the node does not accept the export token"),
        _ => None,
    }
}

fn refuse(why: &'static str) -> Refused {
    Refused::Export(why)
}

/// A keyed export lists a clearnet node by its ID: the first 16 bytes of an
/// HMAC, in lower-case hex.
pub fn is_node_id(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An onion is listed by its v3 host, with `:port` when not the network's.
pub fn is_onion(key: &str) -> bool {
    let (host, port) = match key.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (key, None),
    };
    let Some(name) = host.strip_suffix(".onion") else {
        return false;
    };
    let name_ok = name.len() == 56 && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'));
    let port_ok =
        port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()));
    name_ok && port_ok
}

fn opt_u64(v: &Value) -> Result<Value, Refused> {
    match v {
        Value::Null => Ok(Value::Null),
        v if v.is_u64() => Ok(v.clone()),
        _ => Err(refuse("a node's number is not a count")),
    }
}

fn opt_str(v: &Value) -> Result<Value, Refused> {
    match v {
        Value::Null | Value::String(_) => Ok(v.clone()),
        _ => Err(refuse("a node's text is not text")),
    }
}

fn opt_bool(v: &Value) -> Result<Value, Refused> {
    match v {
        Value::Null | Value::Bool(_) => Ok(v.clone()),
        _ => Err(refuse("a node's flag is not a flag")),
    }
}

/// A node's ASN as a keyed export gives it: `AS<n>`, `other`, or none.
fn asn(v: &Value) -> Result<Value, Refused> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::String(s)
            if s == "other"
                || s.strip_prefix("AS").is_some_and(|n| {
                    !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit())
                }) =>
        {
            Ok(v.clone())
        }
        _ => Err(refuse("a node's ASN is not AS<n> or other")),
    }
}

/// One node of a keyed export, field by field.
fn project_node(node: &Value) -> Result<Value, Refused> {
    let fields = node
        .as_array()
        .filter(|f| f.len() == 14)
        .ok_or_else(|| refuse("a node is not fourteen fields"))?;
    // Connected since, hostname, city, country, latitude, longitude,
    // timezone and organization: a keyed export leaves them all null. A
    // node with any of them filled in could be located, so the export is
    // refused rather than the field dropped.
    for i in [2, 5, 6, 7, 8, 9, 10, 12] {
        if !fields[i].is_null() {
            return Err(refuse("a node has a hostname or location field"));
        }
    }
    let ours = fields[13]
        .as_object()
        .ok_or_else(|| refuse("a node has no satd fields"))?;
    let get = |name: &str| ours.get(name).unwrap_or(&Value::Null);
    let network = match get("network").as_str() {
        Some(n @ ("ipv4" | "ipv6" | "onion")) => n,
        _ => return Err(refuse("a node's network is not ipv4, ipv6 or onion")),
    };
    let port = match get("port").as_str() {
        Some(p @ ("default" | "other")) => p,
        _ => return Err(refuse("a node's port is not default or other")),
    };
    // A user agent is kept as its name and version: the comment, which an
    // operator fills with text of their own, is dropped, as the pages drop
    // it (`crate::breakdown::user_agent_name`).
    let user_agent = match opt_str(&fields[1])? {
        Value::String(ua) => Value::String(user_agent_name(&ua)),
        other => other,
    };
    Ok(json!([
        opt_u64(&fields[0])?,
        user_agent,
        null,
        opt_u64(&fields[3])?,
        opt_u64(&fields[4])?,
        null,
        null,
        null,
        null,
        null,
        null,
        asn(&fields[11])?,
        null,
        {
            "network": network,
            "port": port,
            "transport": opt_str(get("transport"))?,
            "v2_advertised": opt_bool(get("v2_advertised"))?,
            "family": opt_str(get("family"))?,
            "fingerprint": opt_str(get("fingerprint"))?,
            "confidence": opt_str(get("confidence"))?,
            "claimed": opt_str(get("claimed"))?,
            "mismatch": opt_bool(get("mismatch"))?,
            "chain_check": opt_str(get("chain_check"))?,
            "last_seen": opt_u64(get("last_seen"))?,
        }
    ]))
}

/// The export's own summary, field by field.
fn project_summary(satd: &Map<String, Value>) -> Result<Value, Refused> {
    let get = |name: &str| satd.get(name).unwrap_or(&Value::Null);
    let learned = match get("learned_not_dialled") {
        v @ (Value::Null | Value::Object(_)) => v,
        _ => return Err(refuse("learned_not_dialled is not a map")),
    };
    let countries = match get("countries") {
        Value::Null => Value::Null,
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                // ISO codes, and the export's own folds.
                let code_ok = (k.len() == 2 && k.bytes().all(|b| b.is_ascii_uppercase()))
                    || matches!(k.as_str(), "other" | "unknown" | "onion");
                if !code_ok || !v.is_u64() {
                    return Err(refuse("a country total is not a code and a count"));
                }
                out.insert(k.clone(), v.clone());
            }
            Value::Object(out)
        }
        _ => return Err(refuse("countries is not a map")),
    };
    Ok(json!({
        "export": "keyed",
        "chain": opt_str(get("chain"))?,
        "liveness": opt_u64(get("liveness"))?,
        "learned_not_dialled": {
            "i2p": opt_u64(learned.get("i2p").unwrap_or(&Value::Null))?,
            "cjdns": opt_u64(learned.get("cjdns").unwrap_or(&Value::Null))?,
        },
        "node_id": opt_str(get("node_id"))?,
        "asn_min_count": opt_u64(get("asn_min_count"))?,
        "countries": countries,
        "country_min_count": opt_u64(get("country_min_count"))?,
    }))
}

/// Check a `dumpcrawlsnapshot` answer and project it. Anything that is not
/// a keyed export is refused whole.
pub fn check(export: &Value) -> Result<(Value, Point), Refused> {
    let satd = export
        .get("satd")
        .and_then(Value::as_object)
        .ok_or_else(|| refuse("no satd summary"))?;
    if satd.get("export").and_then(Value::as_str) != Some("keyed") {
        return Err(refuse("not a keyed export"));
    }
    let t = export
        .get("timestamp")
        .and_then(Value::as_u64)
        .ok_or_else(|| refuse("no timestamp"))?;
    let nodes = export
        .get("nodes")
        .and_then(Value::as_object)
        .ok_or_else(|| refuse("no nodes"))?;
    let mut kept = Map::new();
    for (key, node) in nodes {
        // An address in place of an ID: the export is raw, whatever its
        // summary says.
        if !is_node_id(key) && !is_onion(key) {
            return Err(refuse("a node is listed by neither a node ID nor an onion"));
        }
        kept.insert(key.clone(), project_node(node)?);
    }
    let projected = json!({
        "timestamp": t,
        "total_nodes": kept.len(),
        "latest_height": opt_u64(export.get("latest_height").unwrap_or(&Value::Null))?,
        "nodes": kept,
        "satd": project_summary(satd)?,
    });
    let point = aggregate(&projected, t);
    Ok((projected, point))
}

/// The counts of a projected export, in `getcrawlinfo`'s classes.
pub fn aggregate(projected: &Value, t: u64) -> Point {
    let mut p = Point {
        t,
        latest_height: projected["latest_height"].as_u64(),
        ..Point::default()
    };
    let nodes = projected["nodes"].as_object().into_iter().flatten();
    for (_, node) in nodes {
        let s = &node[13];
        let add = |n: &mut u64| *n = n.saturating_add(1);
        add(&mut p.reachable.total);
        match s["network"].as_str() {
            Some("ipv4") => add(&mut p.reachable.ipv4),
            Some("ipv6") => add(&mut p.reachable.ipv6),
            _ => add(&mut p.reachable.onion),
        }
        let tr = &mut p.transport;
        match s["transport"].as_str() {
            Some("v2_and_v1") => add(&mut tr.v2_and_v1),
            Some("v2_only") => add(&mut tr.v2_only),
            Some("v2_unconfirmed") => add(&mut tr.v2_unconfirmed),
            Some("v1_v2_untried") => add(&mut tr.v1_v2_untried),
            Some("v1_only") => add(&mut tr.v1_only),
            _ => {}
        }
        if s["v2_advertised"] == true {
            add(&mut tr.v2_advertised);
        }
        if s["mismatch"] == true {
            add(&mut p.mismatches);
        }
        let f = &mut p.families;
        add(match family_class(s) {
            "closed_early" => &mut f.closed_early,
            "fake" => &mut f.fake,
            "core" => &mut f.core,
            "satd" => &mut f.satd,
            "rbitcoin" => &mut f.rbitcoin,
            "btcd" => &mut f.btcd,
            "bcoin" => &mut f.bcoin,
            "libbitcoin" => &mut f.libbitcoin,
            "other" => &mut f.other,
            "claimed" => &mut f.claimed,
            _ => &mut f.unknown,
        });
    }
    debug_assert_eq!(FAMILIES.len(), 6);
    p
}

/// How the survey classes one node of a projected export, from its satd
/// fields: closed early, fake, a named implementation, `other`, claimed
/// only, or unknown. The counts and the node explorer use the same.
pub fn family_class(s: &Value) -> &'static str {
    let fingerprint = s["fingerprint"].as_str().unwrap_or("");
    if fingerprint == "closed-early" {
        "closed_early"
    } else if fingerprint.starts_with("fake/") {
        "fake"
    } else if let Some(family) = s["family"].as_str() {
        match family {
            "core" => "core",
            "satd" => "satd",
            "rbitcoin" => "rbitcoin",
            "btcd" => "btcd",
            "bcoin" => "bcoin",
            "libbitcoin" => "libbitcoin",
            _ => "other",
        }
    } else if s["confidence"] == "claimed" {
        "claimed"
    } else {
        "unknown"
    }
}

/// Which of `times` (ascending, Unix seconds) are kept at `now`: all of the
/// last 7 days, then the first of each UTC day, none older than 90 days.
pub fn kept(times: &[u64], now: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut last_day = None;
    for &t in times {
        let age = now.saturating_sub(t);
        let day = t / 86_400;
        let first_of_day = last_day != Some(day);
        last_day = Some(day);
        if age <= KEEP_ALL_SECS || (age <= KEEP_DAILY_SECS && first_of_day) {
            out.push(t);
        }
    }
    out
}

/// What became of one export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingested {
    Kept,
    /// No newer than the last kept: the node had not moved on, or its
    /// clock went back.
    NotNewer,
}

fn remove_if_there(path: &Path) -> Result<(), HistoryError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(path)(e)),
    }
}

/// One network's kept exports and series, on disk under `dir`:
/// `exports/<timestamp>.json.gz` and `series.json`.
#[derive(Debug)]
pub struct History {
    network: String,
    dir: PathBuf,
    points: RwLock<Vec<Point>>,
    /// What is kept has been read: until then, or while it cannot be, the
    /// network is served as keeping no history.
    ready: std::sync::atomic::AtomicBool,
    /// The latest kept export's breakdown, also `breakdown.json`.
    breakdown: RwLock<Option<Breakdown>>,
    /// Each kept export file's size, by its timestamp.
    sizes: RwLock<std::collections::BTreeMap<u64, u64>>,
    /// The node explorer's index of the kept exports, also `nodes.json.gz`.
    nodes: RwLock<Arc<NodeIndex>>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> HistoryError + '_ {
    move |source| HistoryError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Write `bytes` to `path` whole or not at all.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), HistoryError> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(io(&tmp))?;
    std::fs::rename(&tmp, path).map_err(io(path))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl History {
    /// The history under `data_dir/<network>`, created if need be, with no
    /// points yet: [`History::reconcile`] reads them, off the async workers
    /// ([`History::run`] does so first).
    pub fn new(data_dir: &Path, network: &str) -> Result<Self, HistoryError> {
        let dir = data_dir.join(network);
        let exports = dir.join("exports");
        std::fs::create_dir_all(&exports).map_err(io(&exports))?;
        Ok(Self {
            network: network.to_owned(),
            dir,
            points: RwLock::new(Vec::new()),
            ready: std::sync::atomic::AtomicBool::new(false),
            breakdown: RwLock::new(None),
            sizes: RwLock::new(std::collections::BTreeMap::new()),
            nodes: RwLock::new(Arc::new(NodeIndex::default())),
        })
    }

    /// [`History::new`], then [`History::reconcile`].
    pub fn open(data_dir: &Path, network: &str) -> Result<Self, HistoryError> {
        let history = Self::new(data_dir, network)?;
        history.reconcile()?;
        Ok(history)
    }

    /// Read the series and make it agree with the export files: a file no
    /// point names is counted in, a point whose file is gone is dropped,
    /// and a series file that cannot be read is set aside and built again
    /// from the files. An export file that no longer passes the check is
    /// set aside too. Blocking, and after a lost series it reads every
    /// kept export: run it off the async workers.
    pub fn reconcile(&self) -> Result<(), HistoryError> {
        let dir = &self.dir;
        let network = self.network.as_str();
        let exports = dir.join("exports");
        let series = dir.join("series.json");
        let now = unix_now();
        let read: Vec<Point> = match std::fs::read(&series) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(points) => points,
                Err(e) => {
                    let aside = dir.join(format!("series.json.unreadable-{now}"));
                    tracing::warn!(
                        network, error = %e,
                        "series.json unreadable; set aside and built again from the exports"
                    );
                    std::fs::rename(&series, &aside).map_err(io(&series))?;
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(io(&series)(e)),
        };

        // The export files' times; a leftover from an interrupted write
        // is removed.
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&exports).map_err(io(&exports))? {
            let path = entry.map_err(io(&exports))?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".tmp") {
                // Best effort: a leftover is never read, so one that cannot
                // be removed is only logged.
                if let Err(e) = remove_if_there(&path) {
                    tracing::warn!(network, file = %name, error = %e, "leftover not removed");
                }
            } else if let Some(t) = name.strip_suffix(".json.gz").and_then(|t| t.parse().ok()) {
                files.push(t);
            }
        }
        files.sort_unstable();

        let mut points: Vec<Point> = read
            .iter()
            .filter(|p| files.binary_search(&p.t).is_ok())
            .cloned()
            .collect();
        let mut changed = points.len() != read.len();
        for &t in &files {
            if points.iter().any(|p| p.t == t) {
                continue;
            }
            changed = true;
            let name = format!("{t}.json.gz");
            let path = exports.join(&name);
            // One file that cannot be opened or read, or whose contents are
            // not a kept export, is skipped: the rest are still read. It is
            // set aside if it can be; logged by its name only either way.
            let point = std::fs::File::open(&path)
                .ok()
                .and_then(|file| {
                    serde_json::from_reader::<_, Value>(flate2::read::GzDecoder::new(file)).ok()
                })
                .and_then(|export| check(&export).ok())
                .map(|(_, point)| point)
                .filter(|point| point.t == t);
            match point {
                Some(point) => points.push(point),
                None => {
                    let aside = std::fs::rename(&path, path.with_extension("gz.unreadable"));
                    tracing::warn!(
                        network, file = %name, set_aside = aside.is_ok(),
                        "export file skipped: it does not read as a kept export"
                    );
                }
            }
        }
        // A point stamped ahead of the clock would wedge the series, and
        // one past the retention is no longer kept: their files go too.
        points.sort_by_key(|p| p.t);
        let times: Vec<u64> = points.iter().map(|p| p.t).collect();
        let keep = kept(&times, now);
        let before = points.len();
        points.retain(|p| p.t <= now.saturating_add(FUTURE_GRACE_SECS) && keep.contains(&p.t));
        changed |= points.len() != before;
        for t in times.iter().filter(|t| !points.iter().any(|p| p.t == **t)) {
            remove_if_there(&exports.join(format!("{t}.json.gz")))?;
        }
        let sizes = points
            .iter()
            .map(|p| {
                let size = std::fs::metadata(exports.join(format!("{}.json.gz", p.t)))
                    .map_or(0, |m| m.len());
                (p.t, size)
            })
            .collect();
        *self
            .sizes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = sizes;
        *self
            .points
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = points;
        if changed {
            self.write_series(&self.points())?;
        }
        self.read_breakdown();
        self.read_nodes();
        self.ready.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    /// The node explorer's index: `nodes.json.gz` if it covers exactly the
    /// kept exports, else built again from the kept files, oldest first.
    /// Best effort: a file that cannot be read leaves its export out of the
    /// histories, and is logged.
    fn read_nodes(&self) {
        let times: Vec<u64> = self.points().iter().map(|p| p.t).collect();
        let path = self.dir.join("nodes.json.gz");
        let stored = std::fs::File::open(&path)
            .ok()
            .and_then(|f| {
                serde_json::from_reader::<_, NodeIndex>(flate2::read::GzDecoder::new(f)).ok()
            })
            .filter(|index| index.times == times);
        let index = match stored {
            Some(index) => index,
            None => {
                let mut index = NodeIndex::default();
                for &t in &times {
                    let projected = std::fs::File::open(self.export_path(t))
                        .ok()
                        .and_then(|f| {
                            serde_json::from_reader::<_, Value>(flate2::read::GzDecoder::new(f))
                                .ok()
                        })
                        .and_then(|export| check(&export).ok())
                        .map(|(projected, _)| projected);
                    match projected {
                        Some(projected) => index.add(&projected, t),
                        None => tracing::warn!(
                            network = %self.network, file = %format!("{t}.json.gz"),
                            "export left out of the node histories: it does not read"
                        ),
                    }
                }
                // An export left out is not covered, so the index is built
                // again at the next start; until then it is what could be read.
                if let Err(e) = self.write_nodes(&index) {
                    tracing::warn!(network = %self.network, error = %e, "nodes.json.gz not written");
                }
                index
            }
        };
        *self
            .nodes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(index);
    }

    fn write_nodes(&self, index: &NodeIndex) -> Result<(), HistoryError> {
        let path = self.dir.join("nodes.json.gz");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        serde_json::to_writer(&mut gz, index).map_err(|source| HistoryError::Json {
            path: path.clone(),
            source,
        })?;
        let bytes = gz.finish().map_err(io(&path))?;
        write_atomic(&path, &bytes)
    }

    /// The node explorer's index, once the history is kept.
    pub fn nodes(&self) -> Option<Arc<NodeIndex>> {
        if !self.is_kept() {
            return None;
        }
        Some(
            self.nodes
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        )
    }

    /// The latest export's breakdown: `breakdown.json` if it is that
    /// export's, else built again from the export's file. Best effort: a
    /// breakdown that cannot be had is logged, and the pages that need it
    /// say so.
    fn read_breakdown(&self) {
        let Some(t) = self.latest() else {
            *self
                .breakdown
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            return;
        };
        let path = self.dir.join("breakdown.json");
        let stored = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Breakdown>(&b).ok())
            .filter(|b| b.t == t);
        let breakdown = stored.or_else(|| {
            let file = std::fs::File::open(self.export_path(t)).ok()?;
            let export: Value = serde_json::from_reader(flate2::read::GzDecoder::new(file)).ok()?;
            let (projected, _) = check(&export).ok()?;
            let b = Breakdown::of(&projected);
            if let Err(e) = self.write_breakdown(&b) {
                tracing::warn!(network = %self.network, error = %e, "breakdown.json not written");
            }
            Some(b)
        });
        if breakdown.is_none() {
            tracing::warn!(network = %self.network, "the latest export's breakdown cannot be read");
        }
        *self
            .breakdown
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = breakdown;
    }

    fn write_breakdown(&self, b: &Breakdown) -> Result<(), HistoryError> {
        let path = self.dir.join("breakdown.json");
        let bytes = serde_json::to_vec(b).map_err(|source| HistoryError::Json {
            path: path.clone(),
            source,
        })?;
        write_atomic(&path, &bytes)
    }

    /// The latest kept export's breakdown, once the history is kept.
    pub fn breakdown(&self) -> Option<Breakdown> {
        if !self.is_kept() {
            return None;
        }
        self.breakdown
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether this network's history has been read and is being kept.
    pub fn is_kept(&self) -> bool {
        self.ready.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    pub fn points(&self) -> Vec<Point> {
        self.points
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn latest(&self) -> Option<u64> {
        self.points
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .map(|p| p.t)
    }

    fn export_path(&self, t: u64) -> PathBuf {
        self.dir.join("exports").join(format!("{t}.json.gz"))
    }

    /// Check, keep and count one export, then prune to the retention at
    /// `now`. Blocking: run it off the async workers.
    pub fn ingest(&self, export: &Value, now: u64) -> Result<Ingested, HistoryError> {
        let (projected, point) = check(export)?;
        if point.t > now.saturating_add(FUTURE_GRACE_SECS) {
            return Err(refuse("its timestamp is ahead of this gateway's clock").into());
        }
        if self.latest().is_some_and(|t| point.t <= t) {
            return Ok(Ingested::NotNewer);
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let path = self.export_path(point.t);
        serde_json::to_writer(&mut gz, &projected).map_err(|source| HistoryError::Json {
            path: path.clone(),
            source,
        })?;
        let bytes = gz.finish().map_err(io(&path))?;
        write_atomic(&path, &bytes)?;
        // The new file's size is recorded before its point is, so an
        // archive listed in between never shows the point without its
        // size. Taken and released before the points' lock: no lock is
        // taken while another is held (see `archive`).
        self.sizes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(point.t, bytes.len() as u64);

        let mut points = self
            .points
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut next = points.clone();
        let point_t = point.t;
        next.push(point);
        let times: Vec<u64> = next.iter().map(|p| p.t).collect();
        let keep = kept(&times, now);
        next.retain(|p| keep.contains(&p.t));
        // The series is written first: a crash after it leaves a file no
        // point names, which the next start removes, never a point whose
        // file is gone.
        self.write_series(&next)?;
        // The newest export's breakdown, kept beside it. It is derived from
        // the export, so its file is best effort: one that cannot be
        // written is logged, and built again from the export on start.
        let breakdown = Breakdown::of(&projected);
        if let Err(e) = self.write_breakdown(&breakdown) {
            tracing::warn!(network = %self.network, error = %e, "breakdown.json not written");
        }
        *self
            .breakdown
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(breakdown);
        *points = next;
        drop(points);
        // The explorer's index: the new export added and the retention
        // applied, built aside and swapped in. Its file is best effort, as
        // the breakdown's is: one not written is built again on start.
        let mut index = (*self
            .nodes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone())
        .clone();
        index.add(&projected, point_t);
        index.retain(&keep);
        if let Err(e) = self.write_nodes(&index) {
            tracing::warn!(network = %self.network, error = %e, "nodes.json.gz not written");
        }
        *self
            .nodes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(index);
        // Sizes of exports no longer kept; one left a moment longer is
        // never listed, since the archive lists the points.
        self.sizes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|t, _| keep.contains(t));
        for t in times.iter().filter(|t| !keep.contains(t)) {
            remove_if_there(&self.export_path(*t))?;
        }
        Ok(Ingested::Kept)
    }

    /// The kept exports, newest first; empty until the history is kept.
    pub fn archive(&self) -> Vec<ArchiveEntry> {
        if !self.is_kept() {
            return Vec::new();
        }
        // The points are copied out and their lock released before the
        // sizes' is taken: no lock here is held while another is waited
        // for, so this cannot wait on an ingest that holds the points.
        let points = self.points();
        let sizes = self
            .sizes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        points
            .iter()
            .rev()
            .map(|p| ArchiveEntry {
                timestamp: p.t,
                total_nodes: p.reachable.total,
                latest_height: p.latest_height,
                size_bytes: sizes.get(&p.t).copied().unwrap_or(0),
            })
            .collect()
    }

    /// The kept export named `t`, read back and checked again: `None` when
    /// no kept export has that name. Blocking: run it off the async
    /// workers.
    pub fn snapshot(&self, t: u64) -> Result<Option<Value>, HistoryError> {
        if !self.is_kept() || !self.points().iter().any(|p| p.t == t) {
            return Ok(None);
        }
        let path = self.export_path(t);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            // Pruned since the list was read.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(&path)(e)),
        };
        let export: Value =
            serde_json::from_reader(flate2::read::GzDecoder::new(file)).map_err(|source| {
                HistoryError::Json {
                    path: path.clone(),
                    source,
                }
            })?;
        let (projected, _) = check(&export)?;
        Ok(Some(projected))
    }

    fn write_series(&self, points: &[Point]) -> Result<(), HistoryError> {
        let path = self.dir.join("series.json");
        let bytes = serde_json::to_vec(points).map_err(|source| HistoryError::Json {
            path: path.clone(),
            source,
        })?;
        write_atomic(&path, &bytes)
    }

    /// Take the export every `every`, the first at once unless the last
    /// kept one is younger than that. Failures are logged once per outage;
    /// a refused export is logged every time, since it is never expected.
    pub async fn run(self: std::sync::Arc<Self>, client: ExportClient, every: Duration) {
        // Read what is kept before taking anything new. Until it is read the
        // network is served as keeping no history; a read that fails is
        // tried again each interval, logged once.
        let mut failing = false;
        loop {
            let history = self.clone();
            let read = match tokio::task::spawn_blocking(move || history.reconcile()).await {
                Ok(read) => read.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match read {
                Ok(()) => break,
                Err(e) => {
                    if !failing {
                        tracing::error!(
                            network = %self.network, error = %e,
                            "crawl history cannot be read; not kept until it can"
                        );
                    }
                    failing = true;
                    tokio::time::sleep(every).await;
                }
            }
        }
        let since = self
            .latest()
            .map_or(u64::MAX, |t| unix_now().saturating_sub(t));
        let first = every.saturating_sub(Duration::from_secs(since.min(every.as_secs())));
        tokio::time::sleep(first).await;
        let mut ticker = tokio::time::interval(every);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut failing = false;
        loop {
            ticker.tick().await;
            let answer = match client.dump_keyed().await {
                Ok(answer) => answer,
                Err(e) => {
                    if !failing {
                        tracing::warn!(network = %self.network, error = %e, "crawl export failed");
                    }
                    failing = true;
                    continue;
                }
            };
            if failing {
                tracing::info!(network = %self.network, "crawl export answering again");
            }
            failing = false;
            let history = self.clone();
            // Parsed off the async workers: it runs to megabytes.
            let kept = tokio::task::spawn_blocking(move || {
                let export = answer.result().map_err(Fetch::Node)?;
                history.ingest(&export, unix_now()).map_err(Fetch::History)
            })
            .await;
            match kept {
                Ok(Ok(Ingested::Kept)) => {}
                Ok(Ok(Ingested::NotNewer)) => tracing::info!(
                    network = %self.network,
                    "crawl export no newer than the last kept; skipped"
                ),
                Ok(Err(e)) => {
                    let hint = match &e {
                        Fetch::Node(e) => export_hint(e),
                        Fetch::History(_) => None,
                    };
                    match hint {
                        Some(hint) => tracing::warn!(
                            network = %self.network, error = %e, hint,
                            "crawl export not kept"
                        ),
                        None => tracing::warn!(
                            network = %self.network, error = %e, "crawl export not kept"
                        ),
                    }
                }
                Err(e) => {
                    tracing::warn!(network = %self.network, error = %e, "crawl export task failed")
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
