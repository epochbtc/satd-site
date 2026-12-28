//! What the latest kept export says beyond the counts `getcrawlinfo` gives:
//! each implementation's confidence, what nodes claim against what they do,
//! user agents, the transport per network, and autonomous systems. Built
//! from the projected export (`crate::history`), never from an address.
//!
//! User agents are given as their name and version only: a comment in
//! parentheses is dropped, since that is where an operator's own text goes,
//! and a user agent on fewer nodes than the export's minimum count is
//! folded into `other`, as the export folds an autonomous system.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crawl::FAMILIES;

/// User agents and autonomous systems listed by name; the rest are `other`.
pub const TOP: usize = 15;
/// Pairs of claimed and observed implementation listed.
pub const TOP_MISMATCHES: usize = 8;
/// The fold for user agents when the export gives no minimum count.
pub const DEFAULT_MIN_COUNT: u64 = 10;
/// The longest user agent kept, in characters.
pub const UA_MAX_CHARS: usize = 80;
/// The most user agents listed under `other`; those past it are counted
/// in `user_agents_other` and `user_agents_unlisted` only.
pub const UA_REST_MAX: usize = 500;
/// The marker of the Software page's list of the user agents in `other`.
pub const UA_REST_ROWS: &str = "bd_ua_rest";

/// The implementations named, then `other`.
pub fn family_keys() -> impl Iterator<Item = &'static str> {
    FAMILIES.iter().copied().chain(["other"])
}

fn family_key(name: &str) -> &'static str {
    FAMILIES
        .iter()
        .copied()
        .find(|f| *f == name)
        .unwrap_or("other")
}

/// One implementation's nodes by what the crawl made of them.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Confidence {
    /// Matched one implementation's capture.
    pub high: u64,
    /// Matched only by what the `version` message said.
    pub low: u64,
    /// Matched, with a user agent naming another implementation.
    pub mismatch: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub count: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mismatch {
    /// What the user agent says.
    pub claimed: String,
    /// What the handshake showed.
    pub observed: String,
    pub count: u64,
}

/// The transport classes of one network's nodes.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransportCounts {
    pub v2_and_v1: u64,
    pub v2_only: u64,
    pub v2_unconfirmed: u64,
    pub v1_v2_untried: u64,
    pub v1_only: u64,
    pub v2_advertised: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ByNetwork {
    pub ipv4: TransportCounts,
    pub ipv6: TransportCounts,
    pub onion: TransportCounts,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Breakdown {
    /// The export's timestamp, Unix seconds.
    pub t: u64,
    /// Nodes in the export.
    pub total: u64,
    /// Per implementation (the named ones, then `other`).
    pub confidence: BTreeMap<String, Confidence>,
    /// Nodes no capture matched, by the implementation their user agent
    /// names.
    pub claimed: BTreeMap<String, u64>,
    /// Nodes that say they are one implementation and act as none, by the
    /// one they claim.
    pub fake: BTreeMap<String, u64>,
    /// Closed before the handshake settled: no fingerprint.
    pub closed_early: u64,
    /// Settled, and matched nothing, with a user agent naming nothing.
    /// Every node is in one of `confidence`, `claimed`, `fake`,
    /// `closed_early` and `unknown`.
    pub unknown: u64,
    /// The most common pairs, most first.
    pub mismatches: Vec<Mismatch>,
    pub mismatches_other: u64,
    /// The most common user agents, most first.
    pub user_agents: Vec<Named>,
    /// Every other user agent, folded and beyond the top.
    pub user_agents_other: u64,
    /// The user agents counted in `user_agents_other`, most first, at most
    /// [`UA_REST_MAX`].
    #[serde(default)]
    pub user_agents_rest: Vec<Named>,
    /// The user agents in `user_agents_other` past [`UA_REST_MAX`].
    #[serde(default)]
    pub user_agents_unlisted: u64,
    /// Nodes that sent no user agent.
    pub user_agents_none: u64,
    /// A user agent on fewer nodes than this is in `user_agents_other`.
    pub user_agent_min_count: u64,
    pub transport: ByNetwork,
    /// The most common autonomous systems, most first.
    pub asns: Vec<Named>,
    /// The export's own `other` and those beyond the top.
    pub asns_other: u64,
    /// Nodes with no ASN: the node has no ASN map, or none for the address.
    pub asns_unknown: u64,
    /// The export's minimum count for an autonomous system, if it gave one.
    pub asn_min_count: Option<u64>,
    /// I2P and CJDNS addresses learned, never dialled; `None` if the export
    /// did not say.
    pub learned_i2p: Option<u64>,
    pub learned_cjdns: Option<u64>,
}

/// The node list's `ua` filter for the nodes a listed user agent counts:
/// the name itself, which in slashes matches a whole user agent
/// ([`crate::nodes::Filters`]). A name cut at [`UA_MAX_CHARS`] loses its
/// ellipsis, and a slash it was cut after, and matches as part of one.
pub fn user_agent_query(name: &str) -> String {
    let q = match name.strip_suffix('…') {
        Some(cut) => cut.strip_suffix('/').unwrap_or(cut),
        None => name,
    };
    form_urlencoded::Serializer::new(String::new())
        .append_pair("ua", q)
        .finish()
}

/// The rows of the Software page's list of the user agents in `other`:
/// each a link to the nodes it counts, and its count. Every value in it is
/// escaped. The frontend writes the same markup (`agentRestRows` in
/// `web/src/lib/breakdown.js`).
pub fn rest_rows(network: &str, b: &Breakdown) -> String {
    let list = crate::explorer::list_path(network);
    let mut out = String::new();
    for n in &b.user_agents_rest {
        out.push_str("<li><a href=\"");
        crate::page::escape_html(&format!("{list}?{}", user_agent_query(&n.name)), &mut out);
        out.push_str("\">");
        crate::page::escape_html(&n.name, &mut out);
        out.push_str("</a> <span class=\"n\">");
        out.push_str(&crate::page::count(n.count));
        out.push_str("</span></li>");
    }
    if b.user_agents_unlisted > 0 {
        out.push_str("<li class=\"more\">");
        out.push_str(&crate::page::count(b.user_agents_unlisted));
        out.push_str(" more, each on fewer nodes</li>");
    }
    out
}

/// A user agent as listed: its components with any comment dropped, on one
/// line, at most [`UA_MAX_CHARS`]. `/Satoshi:28.1.0(home)/Knots:1/` is
/// `/Satoshi:28.1.0/Knots:1/`.
pub fn user_agent_name(ua: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in ua.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if depth == 0 && !c.is_control() => out.push(c),
            _ => {}
        }
    }
    let trimmed = out.trim();
    if trimmed.chars().count() > UA_MAX_CHARS {
        let cut: String = trimmed.chars().take(UA_MAX_CHARS - 1).collect();
        format!("{cut}…")
    } else {
        trimmed.to_owned()
    }
}

/// The most common `counts` (most first, then by name), up to `top`, the
/// sum of the rest, and the rest themselves, in the same order. Names on
/// fewer than `min` nodes are always folded.
fn top(counts: BTreeMap<String, u64>, top: usize, min: u64) -> (Vec<Named>, u64, Vec<Named>) {
    let mut named: Vec<Named> = counts
        .into_iter()
        .map(|(name, count)| Named { name, count })
        .collect();
    named.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    let mut rest = 0u64;
    let mut kept = Vec::new();
    let mut folded = Vec::new();
    for n in named {
        if kept.len() < top && n.count >= min {
            kept.push(n);
        } else {
            rest = rest.saturating_add(n.count);
            folded.push(n);
        }
    }
    (kept, rest, folded)
}

fn add(map: &mut BTreeMap<String, u64>, key: &str) {
    let n = map.entry(key.to_owned()).or_default();
    *n = n.saturating_add(1);
}

impl Breakdown {
    /// The breakdown of a projected export (`crate::history::check`'s).
    pub fn of(projected: &Value) -> Self {
        let summary = &projected["satd"];
        let min = summary["asn_min_count"]
            .as_u64()
            .unwrap_or(DEFAULT_MIN_COUNT)
            .max(1);
        let mut b = Breakdown {
            t: projected["timestamp"].as_u64().unwrap_or(0),
            user_agent_min_count: min,
            asn_min_count: summary["asn_min_count"].as_u64(),
            learned_i2p: summary["learned_not_dialled"]["i2p"].as_u64(),
            learned_cjdns: summary["learned_not_dialled"]["cjdns"].as_u64(),
            ..Breakdown::default()
        };
        for f in family_keys() {
            b.confidence.insert(f.to_owned(), Confidence::default());
            b.claimed.insert(f.to_owned(), 0);
            b.fake.insert(f.to_owned(), 0);
        }
        let mut agents = BTreeMap::new();
        let mut asns = BTreeMap::new();
        let mut pairs: BTreeMap<(String, String), u64> = BTreeMap::new();
        for node in projected["nodes"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            let s = &node[13];
            b.total = b.total.saturating_add(1);

            match node[1].as_str() {
                Some(ua) if !user_agent_name(ua).is_empty() => {
                    add(&mut agents, &user_agent_name(ua))
                }
                _ => b.user_agents_none = b.user_agents_none.saturating_add(1),
            }
            match node[11].as_str() {
                Some("other") => b.asns_other = b.asns_other.saturating_add(1),
                Some(asn) => add(&mut asns, asn),
                None => b.asns_unknown = b.asns_unknown.saturating_add(1),
            }

            let tr = match s["network"].as_str() {
                Some("ipv4") => &mut b.transport.ipv4,
                Some("ipv6") => &mut b.transport.ipv6,
                _ => &mut b.transport.onion,
            };
            let one = |n: &mut u64| *n = n.saturating_add(1);
            match s["transport"].as_str() {
                Some("v2_and_v1") => one(&mut tr.v2_and_v1),
                Some("v2_only") => one(&mut tr.v2_only),
                Some("v2_unconfirmed") => one(&mut tr.v2_unconfirmed),
                Some("v1_v2_untried") => one(&mut tr.v1_v2_untried),
                Some("v1_only") => one(&mut tr.v1_only),
                _ => {}
            }
            if s["v2_advertised"] == true {
                one(&mut tr.v2_advertised);
            }

            // The same classes as `crate::history::aggregate`.
            let fingerprint = s["fingerprint"].as_str().unwrap_or("");
            let claimed = s["claimed"].as_str().map(family_key);
            if fingerprint == "closed-early" {
                b.closed_early = b.closed_early.saturating_add(1);
                continue;
            }
            if let Some(f) = fingerprint.strip_prefix("fake/") {
                add(&mut b.fake, family_key(f));
            } else if let Some(family) = s["family"].as_str() {
                let key = family_key(family);
                let c = b.confidence.entry(key.to_owned()).or_default();
                if s["mismatch"] == true {
                    one(&mut c.mismatch);
                    let pair = (claimed.unwrap_or("other").to_owned(), key.to_owned());
                    *pairs.entry(pair).or_default() += 1;
                } else if s["confidence"] == "low" {
                    one(&mut c.low);
                } else {
                    one(&mut c.high);
                }
            } else if s["confidence"] == "claimed" {
                add(&mut b.claimed, claimed.unwrap_or("other"));
            } else {
                b.unknown = b.unknown.saturating_add(1);
            }
        }
        let (named, rest, mut folded) = top(agents, TOP, min);
        b.user_agents = named;
        b.user_agents_other = rest;
        b.user_agents_unlisted = folded.len().saturating_sub(UA_REST_MAX) as u64;
        folded.truncate(UA_REST_MAX);
        b.user_agents_rest = folded;
        let (named, rest, _) = top(asns, TOP, 1);
        b.asns = named;
        b.asns_other = b.asns_other.saturating_add(rest);
        let mut pairs: Vec<Mismatch> = pairs
            .into_iter()
            .map(|((claimed, observed), count)| Mismatch {
                claimed,
                observed,
                count,
            })
            .collect();
        pairs.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| (&a.claimed, &a.observed).cmp(&(&b.claimed, &b.observed)))
        });
        b.mismatches_other = pairs.iter().skip(TOP_MISMATCHES).map(|m| m.count).sum();
        pairs.truncate(TOP_MISMATCHES);
        b.mismatches = pairs;
        b
    }
}

#[cfg(test)]
#[path = "breakdown_tests.rs"]
mod tests;
