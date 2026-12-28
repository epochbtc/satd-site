//! The node explorer: one row per node of the latest kept export, by its
//! keyed ID (an onion by its address), and each node's history across the
//! kept exports.
//!
//! Everything here is built from the projected exports `crate::history`
//! keeps, which carry no clearnet address; a node is only ever looked up
//! by the ID or onion the export lists it under, so nothing here turns an
//! address into an ID.
//!
//! The history is an index built as each export is kept, never a scan of
//! the kept files per request: for each node, the runs of consecutive kept
//! exports it was seen in, each with its user agent, protocol version and
//! services, and its height at the run's end. A new run starts when one of
//! those changes or the node was missing from an export. Retention thins
//! the exports as the series is thinned; a run keeps only the kept exports
//! it spans, and a run left with none is dropped.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::history::{family_class, is_node_id, is_onion};

/// Rows a page of the list holds.
pub const PER_PAGE: usize = 100;
/// A node this many blocks or fewer below the export's highest is at the tip.
pub const AT_TIP_BLOCKS: u64 = 6;
/// The longest user-agent filter read, in characters.
pub const UA_FILTER_MAX: usize = 80;

/// A node's implementation, as the survey's pages class it.
pub const IMPLEMENTATIONS: [&str; 11] = [
    "core",
    "satd",
    "rbitcoin",
    "btcd",
    "bcoin",
    "libbitcoin",
    "other",
    "claimed",
    "fake",
    "closed_early",
    "unknown",
];
pub const NETWORKS: [&str; 3] = ["ipv4", "ipv6", "onion"];
pub const TRANSPORTS: [&str; 5] = [
    "v2_and_v1",
    "v2_only",
    "v2_unconfirmed",
    "v1_v2_untried",
    "v1_only",
];
/// The service flags a list can be filtered by, with their bits.
pub const SERVICES: [(&str, u64); 7] = [
    ("network", 1),
    ("bloom", 1 << 2),
    ("witness", 1 << 3),
    ("compact_filters", 1 << 6),
    ("network_limited", 1 << 10),
    ("p2p_v2", 1 << 11),
    // satd's node attestations: a node that serves them (`crate::nap`).
    ("nap", crate::nap::NODE_NAP),
];
pub const HEIGHTS: [&str; 3] = ["tip", "behind", "unknown"];
/// Last seen within, before the export was taken.
pub const SEEN: [(&str, u64); 3] = [("1h", 3600), ("6h", 6 * 3600), ("24h", 86_400)];

/// One node of the latest kept export, as the explorer shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeRow {
    /// Its keyed ID, or its onion address.
    pub id: String,
    pub network: String,
    /// `default` or `other`.
    pub port: String,
    pub protocol_version: Option<u64>,
    /// Name and version: the comment is dropped when the export is kept.
    pub user_agent: Option<String>,
    pub height: Option<u64>,
    pub services: Option<u64>,
    pub transport: Option<String>,
    pub v2_advertised: Option<bool>,
    /// One of [`IMPLEMENTATIONS`].
    pub implementation: String,
    /// `high` or `low` for a named implementation; null otherwise.
    pub confidence: Option<String>,
    /// `AS<n>`, `other` below the export's minimum count, or null.
    pub asn: Option<String>,
    pub last_seen: Option<u64>,
}

fn opt_u64(v: &Value) -> Option<u64> {
    v.as_u64()
}

fn opt_string(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// The rows of one projected export (`crate::history::check`), by ID.
pub fn rows_of(projected: &Value) -> Vec<NodeRow> {
    let mut rows: Vec<NodeRow> = projected["nodes"]
        .as_object()
        .into_iter()
        .flatten()
        // The projection was checked; this is a second guard, not the first.
        .filter(|(id, _)| is_node_id(id) || is_onion(id))
        .map(|(id, node)| {
            let s = &node[13];
            let implementation = family_class(s);
            let named = !matches!(
                implementation,
                "claimed" | "fake" | "closed_early" | "unknown"
            );
            NodeRow {
                id: id.clone(),
                network: s["network"].as_str().unwrap_or("").to_owned(),
                port: s["port"].as_str().unwrap_or("").to_owned(),
                protocol_version: opt_u64(&node[0]),
                user_agent: opt_string(&node[1]),
                height: opt_u64(&node[4]),
                services: opt_u64(&node[3]),
                transport: opt_string(&s["transport"]),
                v2_advertised: s["v2_advertised"].as_bool(),
                implementation: implementation.to_owned(),
                confidence: if named {
                    opt_string(&s["confidence"]).filter(|c| c == "high" || c == "low")
                } else {
                    None
                },
                asn: opt_string(&node[11]),
                last_seen: opt_u64(&s["last_seen"]),
            }
        })
        .collect();
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

/// A run of consecutive kept exports a node was seen in, unchanged.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Run {
    /// The first and last kept export of the run, Unix seconds.
    pub from: u64,
    pub to: u64,
    pub user_agent: Option<String>,
    pub protocol_version: Option<u64>,
    pub services: Option<u64>,
    /// The height it reported in the last export the run was extended by.
    pub height: Option<u64>,
}

impl Run {
    fn of(row: &NodeRow, t: u64) -> Self {
        Self {
            from: t,
            to: t,
            user_agent: row.user_agent.clone(),
            protocol_version: row.protocol_version,
            services: row.services,
            height: row.height,
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.user_agent == other.user_agent
            && self.protocol_version == other.protocol_version
            && self.services == other.services
    }
}

/// The explorer's index for one network. Its `times` are the kept exports
/// it covers, ascending; it is built again from the kept files when they
/// differ from the history's.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeIndex {
    pub times: Vec<u64>,
    pub latest_height: Option<u64>,
    /// The latest export's nodes, by ID.
    pub rows: Vec<NodeRow>,
    /// Each node's runs, oldest first.
    pub runs: BTreeMap<String, Vec<Run>>,
}

impl NodeIndex {
    /// The latest export covered.
    pub fn latest(&self) -> Option<u64> {
        self.times.last().copied()
    }

    /// Add one projected export, taken at `t`, newer than every export
    /// covered: a node seen in the previous export unchanged extends its
    /// run, any other starts one.
    pub fn add(&mut self, projected: &Value, t: u64) {
        if self.latest().is_some_and(|last| t <= last) {
            return;
        }
        let previous = self.latest();
        let rows = rows_of(projected);
        for row in &rows {
            let run = Run::of(row, t);
            let runs = self.runs.entry(row.id.clone()).or_default();
            match runs.last_mut() {
                Some(last) if Some(last.to) == previous && last.same(&run) => {
                    last.to = t;
                    last.height = run.height;
                }
                _ => runs.push(run),
            }
        }
        self.times.push(t);
        self.latest_height = projected["latest_height"].as_u64();
        self.rows = rows;
    }

    /// Keep only the exports in `keep` (ascending). A run keeps the kept
    /// exports it spans and is dropped when it spans none; two runs left
    /// with no kept export between them and nothing changed are one.
    pub fn retain(&mut self, keep: &[u64]) {
        let latest = self.latest();
        self.times.retain(|t| keep.binary_search(t).is_ok());
        let times = &self.times;
        self.runs.retain(|_, runs| {
            runs.retain_mut(|run| {
                let first = times.partition_point(|t| *t < run.from);
                let past = times.partition_point(|t| *t <= run.to);
                if first >= past {
                    return false;
                }
                run.from = times[first];
                run.to = times[past - 1];
                true
            });
            let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
            for run in runs.drain(..) {
                match merged.last_mut() {
                    Some(last)
                        if last.same(&run)
                            && next_index(times, last.to) == index(times, run.from) =>
                    {
                        last.to = run.to;
                        last.height = run.height;
                    }
                    _ => merged.push(run),
                }
            }
            *runs = merged;
            !runs.is_empty()
        });
        // The rows are the latest export's: when it is no longer kept, they
        // describe nothing the index covers, and go until the next export.
        if self.latest() != latest {
            self.rows.clear();
            self.latest_height = None;
        }
    }

    /// The latest export's nodes that set every bit of `bits`.
    pub fn with_services(&self, bits: u64) -> usize {
        self.rows
            .iter()
            .filter(|r| r.services.unwrap_or(0) & bits == bits)
            .count()
    }

    /// One page of the latest export's nodes that pass `filters`.
    pub fn list(&self, filters: &Filters) -> ListPage {
        let t = self.latest();
        let matching: Vec<&NodeRow> = self
            .rows
            .iter()
            .filter(|r| filters.pass(r, t.unwrap_or(0), self.latest_height))
            .collect();
        let pages = matching.len().div_ceil(PER_PAGE).max(1);
        let page = filters.page.clamp(1, pages);
        let nodes = matching
            .iter()
            .skip((page - 1) * PER_PAGE)
            .take(PER_PAGE)
            .map(|r| (*r).clone())
            .collect();
        ListPage {
            t,
            latest_height: self.latest_height,
            total: self.rows.len(),
            matched: matching.len(),
            page,
            pages,
            per_page: PER_PAGE,
            filters: Filters {
                page,
                ..filters.clone()
            },
            nodes,
        }
    }

    /// One node's row in the latest export and its history, or `None` when
    /// no kept export lists it.
    pub fn node(&self, id: &str) -> Option<NodeView> {
        let runs = self.runs.get(id)?;
        let current = self
            .rows
            .binary_search_by(|r| r.id.as_str().cmp(id))
            .ok()
            .map(|i| self.rows[i].clone());
        let times = &self.times;
        let mut history = Vec::new();
        let mut seen_in = 0;
        // Oldest first, then reversed: the newest is shown first.
        let mut cursor = 0; // the index of the first export not yet described
        for run in runs {
            let from = index(times, run.from);
            let to = index(times, run.to);
            if from > cursor {
                history.push(Entry::missing(times, cursor, from - 1));
            }
            let snapshots = to + 1 - from;
            seen_in += snapshots;
            history.push(Entry {
                seen: true,
                from: run.from,
                to: run.to,
                snapshots,
                user_agent: run.user_agent.clone(),
                protocol_version: run.protocol_version,
                services: run.services,
                height: run.height,
            });
            cursor = to + 1;
        }
        if cursor < times.len() {
            history.push(Entry::missing(times, cursor, times.len() - 1));
        }
        history.reverse();
        Some(NodeView {
            id: id.to_owned(),
            t: self.latest(),
            kept: times.len(),
            seen_in,
            first_seen: runs.first().map(|r| r.from),
            last_seen_in: runs.last().map(|r| r.to),
            current,
            history,
        })
    }
}

/// The position of `t` in `times`; `t` is one of them.
fn index(times: &[u64], t: u64) -> usize {
    times.partition_point(|x| *x < t)
}

fn next_index(times: &[u64], t: u64) -> usize {
    index(times, t) + 1
}

/// What the list was asked for: each filter parsed, an unknown value
/// dropped, so nothing the visitor typed is kept but a user agent's text
/// and an ASN of the export's own form.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Filters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// Case-insensitive part of the user agent; in slashes
    /// (`/Satoshi:29.1.0/`), the whole of it, as the breakdown names it
    /// (`crate::breakdown::user_agent_name`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ua: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<String>,
    /// A service flag that must be set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    /// `AS<n>`, `other`, or `none`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asn: Option<String>,
    /// Last seen within, before the export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<String>,
    pub page: usize,
}

fn one_of(value: &str, allowed: &[&str]) -> Option<String> {
    allowed.contains(&value).then(|| value.to_owned())
}

fn asn_filter(value: &str) -> Option<String> {
    let v = value.trim();
    let upper = v.to_ascii_uppercase();
    if v == "other" || v == "none" {
        return Some(v.to_owned());
    }
    let digits = upper.strip_prefix("AS").unwrap_or(&upper);
    (!digits.is_empty() && digits.len() <= 10 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("AS{}", digits.trim_start_matches('0').max("0")))
}

/// Whether a node's user agent passes the `ua` filter: a filter in
/// slashes is the whole name or the whole user agent, any other a part of the user agent or of
/// its name (the breakdown's link for a name cut short is such a part),
/// case ignored either way.
pub fn ua_matches(filter: &str, have: &str) -> bool {
    let want = filter.to_lowercase();
    let have = have.to_lowercase();
    let name = crate::breakdown::user_agent_name(&have);
    if want.len() > 1 && want.starts_with('/') && want.ends_with('/') {
        name == want || have == want
    } else {
        have.contains(&want) || name.contains(&want)
    }
}

impl Filters {
    /// The filters in a query string (`network=ipv4&page=2`).
    pub fn parse(query: &str) -> Self {
        let mut f = Self {
            page: 1,
            ..Self::default()
        };
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let value = value.as_ref();
            if value.is_empty() {
                continue;
            }
            match key.as_ref() {
                "network" => f.network = one_of(value, &NETWORKS),
                "ua" => {
                    let ua: String = value
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(UA_FILTER_MAX)
                        .collect();
                    let ua = ua.trim();
                    f.ua = (!ua.is_empty()).then(|| ua.to_owned());
                }
                "height" => f.height = one_of(value, &HEIGHTS),
                "services" => {
                    let names: Vec<&str> = SERVICES.iter().map(|(n, _)| *n).collect();
                    f.services = one_of(value, &names);
                }
                "transport" => f.transport = one_of(value, &TRANSPORTS),
                "implementation" => f.implementation = one_of(value, &IMPLEMENTATIONS),
                "asn" => f.asn = asn_filter(value),
                "seen" => {
                    let names: Vec<&str> = SEEN.iter().map(|(n, _)| *n).collect();
                    f.seen = one_of(value, &names);
                }
                "page" => f.page = value.parse::<usize>().ok().filter(|p| *p >= 1).unwrap_or(1),
                _ => {}
            }
        }
        f
    }

    /// Whether any filter is set (the page is not).
    pub fn any(&self) -> bool {
        self.network.is_some()
            || self.ua.is_some()
            || self.height.is_some()
            || self.services.is_some()
            || self.transport.is_some()
            || self.implementation.is_some()
            || self.asn.is_some()
            || self.seen.is_some()
    }

    /// The query string for these filters at `page`; page 1 is left out.
    pub fn query(&self, page: usize) -> String {
        let mut q = form_urlencoded::Serializer::new(String::new());
        for (k, v) in [
            ("network", &self.network),
            ("ua", &self.ua),
            ("height", &self.height),
            ("services", &self.services),
            ("transport", &self.transport),
            ("implementation", &self.implementation),
            ("asn", &self.asn),
            ("seen", &self.seen),
        ] {
            if let Some(v) = v {
                q.append_pair(k, v);
            }
        }
        if page > 1 {
            q.append_pair("page", &page.to_string());
        }
        q.finish()
    }

    fn pass(&self, r: &NodeRow, t: u64, latest_height: Option<u64>) -> bool {
        if self.network.as_ref().is_some_and(|n| *n != r.network) {
            return false;
        }
        if let Some(ua) = &self.ua {
            let have = r.user_agent.as_deref().unwrap_or("");
            if !ua_matches(ua, have) {
                return false;
            }
        }
        if let Some(h) = &self.height {
            let class = match (r.height, latest_height) {
                (Some(n), Some(top)) if n.saturating_add(AT_TIP_BLOCKS) >= top => "tip",
                (Some(_), Some(_)) => "behind",
                _ => "unknown",
            };
            if class != h {
                return false;
            }
        }
        if let Some(s) = &self.services {
            let bit = SERVICES.iter().find(|(n, _)| n == s).map_or(0, |(_, b)| *b);
            if r.services.unwrap_or(0) & bit == 0 {
                return false;
            }
        }
        if self
            .transport
            .as_ref()
            .is_some_and(|tr| r.transport.as_deref() != Some(tr))
        {
            return false;
        }
        if self
            .implementation
            .as_ref()
            .is_some_and(|i| *i != r.implementation)
        {
            return false;
        }
        if let Some(a) = &self.asn {
            let ok = match (a.as_str(), r.asn.as_deref()) {
                ("none", None) => true,
                (want, Some(have)) => want == have,
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        if let Some(s) = &self.seen {
            let within = SEEN.iter().find(|(n, _)| n == s).map_or(0, |(_, w)| *w);
            match r.last_seen {
                Some(seen) if t.saturating_sub(seen) <= within => {}
                _ => return false,
            }
        }
        true
    }
}

/// One page of the list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListPage {
    /// The export the rows are from, Unix seconds; null before the first.
    pub t: Option<u64>,
    pub latest_height: Option<u64>,
    /// Nodes in the export.
    pub total: usize,
    /// Nodes that pass the filters.
    pub matched: usize,
    pub page: usize,
    pub pages: usize,
    pub per_page: usize,
    pub filters: Filters,
    pub nodes: Vec<NodeRow>,
}

/// One stretch of a node's history: seen in consecutive kept exports, or
/// missing from them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub seen: bool,
    /// The first and last kept export of the stretch.
    pub from: u64,
    pub to: u64,
    /// The kept exports it spans.
    pub snapshots: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u64>,
}

impl Entry {
    fn missing(times: &[u64], first: usize, last: usize) -> Self {
        Self {
            seen: false,
            from: times[first],
            to: times[last],
            snapshots: last + 1 - first,
            user_agent: None,
            protocol_version: None,
            services: None,
            height: None,
        }
    }
}

/// One node: its row in the latest export, if it is in it, and its
/// history across the kept exports, newest first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeView {
    pub id: String,
    /// The latest kept export.
    pub t: Option<u64>,
    /// Kept exports, and how many list this node.
    pub kept: usize,
    pub seen_in: usize,
    pub first_seen: Option<u64>,
    pub last_seen_in: Option<u64>,
    /// Its row in the latest export; null when that export does not list it.
    pub current: Option<NodeRow>,
    pub history: Vec<Entry>,
}

/// Whether `id` is a node's name in a keyed export: a 32-hex ID or a v3
/// onion, with its port when not the network's. Nothing else is looked up.
pub fn valid_id(id: &str) -> bool {
    is_node_id(id) || is_onion(id)
}

#[cfg(test)]
#[path = "nodes_tests.rs"]
mod tests;
