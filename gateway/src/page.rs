//! Pages: the built frontend's HTML, filled in from the cache.
//!
//! The frontend is built ahead of time (`web/`), with every live value
//! written as a marker, `__SATD_<name>__`. At startup the gateway reads each
//! built page and splits it at its markers; a request fills them from the
//! snapshot cache, so a visitor with script off reads the same numbers as
//! one with it on. The `__SATD_` prefix is reserved: anything a built page
//! holds that starts with it and is not a marker this module knows is a
//! startup error, since the frontend and the gateway disagree and a visitor
//! would read the raw text.
//!
//! What fills a marker is HTML-escaped (or, for `data`, JSON escaped for a
//! `<script>` element) and is never scanned for markers again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::breakdown::{Breakdown, TOP, TOP_MISMATCHES, family_keys};
use crate::config::{Bucket, Limits, SiteConfig};
use crate::crawl::{Crawl, CrawlState, HeldBy};
use crate::explorer;
use crate::history::ArchiveEntry;
use crate::node::Method;
use crate::nodes::{Filters, ListPage, NodeView};
use crate::status::Snapshot;

/// Every marker a built page may carry.
const SLOTS: &[&str] = &[
    // On <html>: the networks served, space separated.
    "served",
    // The site's own onion address (`[onion] address`): whether one is
    // configured (`yes` or `no`, on <html>), and the address.
    "site_onion_offered",
    "site_onion",
    // The JSON the app starts from (`web/src/lib/site.svelte.js`).
    "data",
    // The network's node status.
    "fresh",
    "sync",
    "height",
    "headers",
    "peers",
    "peers_out",
    "peers_in",
    "uptime",
    "user_agent",
    "fetched",
    // The operator, from `[site]`.
    "named",
    "operator",
    "has_contact",
    "contact",
    // The donation address (`[site] donate_address`): whether one is
    // configured (`yes` or `no`, on <html>), and the address.
    "has_donate",
    "donate_address",
    // The node methods the gateway may call.
    "methods",
    // The crawl (`crate::crawl`): its state, and for each count its share
    // of the reachable total, as text (`_pct`) and as a bar's width (`_bar`).
    // Whether the crawl's history is kept: the network page's charts.
    "has_history",
    "crawl",
    "crawl_fresh",
    "crawl_held",
    "crawl_fetched",
    "crawl_window",
    "crawler_ua",
    "has_crawler_addresses",
    "crawler_addresses",
    "reach_total",
    "reach_ipv4",
    "reach_ipv4_pct",
    "reach_ipv4_bar",
    "reach_ipv6",
    "reach_ipv6_pct",
    "reach_ipv6_bar",
    "reach_onion",
    "reach_onion_pct",
    "reach_onion_bar",
    "tr_v2_and_v1",
    "tr_v2_and_v1_pct",
    "tr_v2_and_v1_bar",
    "tr_v2_only",
    "tr_v2_only_pct",
    "tr_v2_only_bar",
    "tr_v2_unconfirmed",
    "tr_v2_unconfirmed_pct",
    "tr_v2_unconfirmed_bar",
    "tr_v1_v2_untried",
    "tr_v1_v2_untried_pct",
    "tr_v1_v2_untried_bar",
    "tr_v1_only",
    "tr_v1_only_pct",
    "tr_v1_only_bar",
    "tr_v2_advertised",
    "tr_v2_advertised_pct",
    "tr_v2_advertised_bar",
    "fam_core",
    "fam_core_pct",
    "fam_core_bar",
    "fam_satd",
    "fam_satd_pct",
    "fam_satd_bar",
    "fam_rbitcoin",
    "fam_rbitcoin_pct",
    "fam_rbitcoin_bar",
    "fam_btcd",
    "fam_btcd_pct",
    "fam_btcd_bar",
    "fam_bcoin",
    "fam_bcoin_pct",
    "fam_bcoin_bar",
    "fam_libbitcoin",
    "fam_libbitcoin_pct",
    "fam_libbitcoin_bar",
    "fam_other",
    "fam_other_pct",
    "fam_other_bar",
    "fam_unknown",
    "fam_unknown_pct",
    "fam_unknown_bar",
    "fam_claimed",
    "fam_claimed_pct",
    "fam_claimed_bar",
    "fam_fake",
    "fam_fake_pct",
    "fam_fake_bar",
    "fam_closed_early",
    "fam_closed_early_pct",
    "fam_closed_early_bar",
    "mismatches",
    "mismatches_pct",
    "mismatches_bar",
    // Nodes that speak v2 in any class: v2 and v1, v2 only, v2 unconfirmed.
    "tr_v2_any",
    "tr_v2_any_pct",
    "tr_v2_any_bar",
    // The archive of kept exports (`crate::history`): `none` when no
    // history is kept, `empty` before the first export, else `ready`; how
    // many, the newest and oldest; and the table's rows.
    "ar_state",
    "ar_count",
    "ar_newest",
    "ar_oldest",
    ARCHIVE_ROWS,
    // The request limits in force (`[limits]`), as words.
    "lim_page",
    "lim_download",
    "lim_download_global",
    "lim_check",
    "lim_mcp_challenge",
    "lim_mcp_challenge_global",
    "lim_mcp_token",
    "lim_mcp_token_global",
    "lim_mcp_mint",
    "lim_mcp_calls",
    "lim_mcp_requests",
    "lim_mcp_global",
    "lim_rpc_calls",
    "lim_rpc_global",
    "lim_rpc_broadcast",
    "lim_rpc_broadcast_global",
    // The JSON-RPC endpoint (`crate::rpc`): whether the network serves it
    // and whether it broadcasts (`yes` or `no`), its methods, and its caps.
    "rpc_offered",
    "rpc_broadcast",
    "rpc_methods",
    "rpc_max_batch",
    "rpc_max_request",
    "rpc_max_answer",
    // The event stream for the SDKs (`crate::events`): whether this
    // listener serves it for the network (`yes` or `no`), where, the
    // onion's address for it (empty without one), how the page offers it
    // (`direct`, `onion`, `tor` or `no`: `EventsInfo::reach`), and its caps.
    "events_offered",
    "events_url",
    "events_onion_url",
    "events_reach",
    "events_categories",
    "events_max_watches",
    "events_token_streams",
    "events_max_streams",
    "events_max_replay",
    "lim_events_opens",
    "lim_events_opens_global",
    "lim_events_controls",
    "lim_events_controls_global",
    // The wallet onion (`crate::wallet`): whether it serves the network
    // (`yes` or `no`), its address, and its Electrum and Esplora addresses,
    // with whether each is served.
    "wallet_offered",
    "wallet_address",
    "wallet_has_electrum",
    "wallet_electrum",
    "wallet_has_esplora",
    "wallet_esplora",
    "lim_nap_submit",
    "lim_nap_submit_global",
    "lim_nap_submit_hourly",
    // Whom the countries page credits for its country data, from `[site]`.
    "has_country_credit",
    "country_credit",
];

/// The one marker filled with markup rather than text: the archive's
/// table rows, which [`archive_rows`] writes, escaping every value. A
/// page's rows are as many as the exports kept (hundreds), too many for a
/// fixed set of numbered markers.
pub const ARCHIVE_ROWS: &str = "archive_rows";

/// Every marker: [`SLOTS`], then the breakdown's ([`breakdown_slots`]),
/// built once.
fn all_slots() -> &'static [&'static str] {
    static ALL: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        SLOTS
            .iter()
            .copied()
            .chain(explorer::LIST_SLOTS)
            .chain(explorer::NODE_SLOTS)
            .chain(explorer::MARKUP)
            .chain(crate::countries::SLOTS.iter().copied())
            .chain([crate::countries::COUNTRY_ROWS])
            .chain(crate::check::SLOTS.iter().copied())
            .chain(crate::nap_submit::SLOTS.iter().copied())
            .chain(crate::nap::SLOTS)
            .chain(crate::nap::KEY_SLOTS)
            .chain(crate::nap::MARKUP)
            .chain([crate::breakdown::UA_REST_ROWS])
            .chain(
                breakdown_slots()
                    .into_iter()
                    .map(|s| &*Box::leak(s.into_boxed_str())),
            )
            .collect()
    })
}

/// The transport classes, as the breakdown names them.
const TRANSPORT_CLASSES: [&str; 6] = [
    "v2_and_v1",
    "v2_only",
    "v2_unconfirmed",
    "v1_v2_untried",
    "v1_only",
    "v2_advertised",
];
const NETWORKS: [&str; 3] = ["ipv4", "ipv6", "onion"];

/// The breakdown's markers (`crate::breakdown`): `bd_` and a name. A list
/// has a fixed number of rows, each marker numbered from 1; a row no
/// entry fills is left empty and the page hides it.
fn breakdown_slots() -> Vec<String> {
    let mut out: Vec<String> = [
        "bd_state",
        "bd_fetched",
        "bd_total",
        "bd_ua_min",
        "bd_as_min",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let mut share = |name: String| {
        out.push(format!("{name}_pct"));
        out.push(format!("{name}_bar"));
        out.push(name);
    };
    for f in family_keys() {
        share(format!("bd_conf_{f}"));
        share(format!("bd_cl_{f}"));
        share(format!("bd_fake_{f}"));
    }
    for i in 1..=TOP_MISMATCHES {
        share(format!("bd_mm_{i}"));
    }
    share("bd_mm_other".into());
    share("bd_closed_early".into());
    share("bd_unknown".into());
    for i in 1..=TOP {
        share(format!("bd_ua_{i}"));
        share(format!("bd_as_{i}"));
    }
    for name in ["bd_ua_other", "bd_ua_none", "bd_as_other", "bd_as_unknown"] {
        share(name.into());
    }
    for f in family_keys() {
        for part in ["high", "low", "mismatch"] {
            out.push(format!("bd_conf_{f}_{part}"));
        }
    }
    for i in 1..=TOP_MISMATCHES {
        out.push(format!("bd_mm_{i}_claimed"));
        out.push(format!("bd_mm_{i}_observed"));
    }
    for i in 1..=TOP {
        out.push(format!("bd_ua_{i}_name"));
        out.push(format!("bd_ua_{i}_q"));
        out.push(format!("bd_as_{i}_name"));
    }
    for n in NETWORKS {
        out.push(format!("bd_tx_total_{n}"));
        for c in TRANSPORT_CLASSES {
            out.push(format!("bd_tx_{c}_{n}"));
            out.push(format!("bd_tx_{c}_{n}_pct"));
        }
    }
    out.push("bd_learned_i2p".into());
    out.push("bd_learned_cjdns".into());
    out
}

/// An implementation's name as the pages write it.
pub fn family_name(key: &str) -> String {
    match key {
        "core" => "Bitcoin Core".into(),
        "other" => "Other".into(),
        k => k.to_owned(),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PageError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "{path}: unknown marker __SATD_{name}__ (the __SATD_ prefix is reserved; is the gateway older than the frontend?)"
    )]
    UnknownSlot { path: PathBuf, name: String },
    #[error("{path}: a symbolic link in the built frontend (copy the files in instead)")]
    Symlink { path: PathBuf },
    #[error("{path}: not a regular file or directory")]
    NotAFile { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Slot(&'static str),
}

/// One built page, split at its markers.
#[derive(Debug, Clone)]
pub struct Template {
    parts: Vec<Part>,
}

impl Template {
    pub fn parse(html: &str, path: &Path) -> Result<Self, PageError> {
        const OPEN: &str = "__SATD_";
        let mut parts = Vec::new();
        let mut rest = html;
        while let Some(at) = rest.find(OPEN) {
            let after = &rest[at + OPEN.len()..];
            // The longest known name followed by `__`: names may hold single
            // underscores (`peers_out`) and may be followed by anything.
            let known = all_slots()
                .iter()
                .filter(|s| after.starts_with(*s) && after[s.len()..].starts_with("__"))
                .max_by_key(|s| s.len());
            let Some(slot) = known else {
                // The prefix is reserved: whatever follows it, it is not
                // text a visitor should read.
                let shown: String = after
                    .chars()
                    .take_while(|c| !c.is_whitespace() && !matches!(c, '<' | '>' | '"' | '\''))
                    .take(40)
                    .collect();
                return Err(PageError::UnknownSlot {
                    path: path.to_owned(),
                    name: shown.trim_end_matches('_').to_owned(),
                });
            };
            let name = *slot;
            parts.push(Part::Text(rest[..at].to_owned()));
            parts.push(Part::Slot(name));
            rest = &after[name.len() + 2..];
        }
        parts.push(Part::Text(rest.to_owned()));
        parts.retain(|p| !matches!(p, Part::Text(t) if t.is_empty()));
        Ok(Self { parts })
    }

    /// Whether the page carries the marker `name`.
    pub fn uses(&self, name: &str) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Slot(s) if *s == name))
    }

    pub fn render(&self, values: &Values) -> String {
        let mut out = String::with_capacity(8 * 1024);
        for part in &self.parts {
            match part {
                Part::Text(t) => out.push_str(t),
                Part::Slot("data") => out.push_str(&script_json(&values.data)),
                Part::Slot(ARCHIVE_ROWS) => out.push_str(&values.archive_rows),
                // The countries' rows, every value in them escaped.
                Part::Slot(crate::countries::COUNTRY_ROWS) => {
                    out.push_str(&values.country_rows);
                }
                // Markup the explorer writes, every value in it escaped.
                Part::Slot(name)
                    if explorer::MARKUP.contains(name)
                        || crate::nap::MARKUP.contains(name)
                        || *name == crate::breakdown::UA_REST_ROWS =>
                {
                    out.push_str(values.markup.get(name).map_or("", String::as_str));
                }
                Part::Slot(name) => {
                    escape_html(values.text.get(name).map_or("", String::as_str), &mut out)
                }
            }
        }
        out
    }
}

/// Every built page, by the path it is served at (`""`, `about`,
/// `signet`, `signet/about`), and the not-found page.
#[derive(Debug, Clone)]
pub struct Pages {
    pages: HashMap<String, Template>,
    not_found: Option<Template>,
}

impl Pages {
    /// Read every `.html` file under `dir`. `dir` itself may be a symbolic
    /// link; anything under it may not, so a link loop cannot hang startup
    /// and no page is read from outside `dir`.
    pub fn load(dir: &Path) -> Result<Self, PageError> {
        let mut pages = HashMap::new();
        let mut not_found = None;
        let mut stack = vec![dir.to_owned()];
        while let Some(d) = stack.pop() {
            let read = |source| PageError::Read {
                path: d.clone(),
                source,
            };
            for entry in std::fs::read_dir(&d).map_err(read)? {
                let entry = entry.map_err(read)?;
                let path = entry.path();
                // The entry's own type: a link is not followed.
                let kind = entry.file_type().map_err(|source| PageError::Read {
                    path: path.clone(),
                    source,
                })?;
                if kind.is_symlink() {
                    return Err(PageError::Symlink { path });
                }
                if kind.is_dir() {
                    stack.push(path);
                    continue;
                }
                // A pipe or device would block the read below for ever.
                if !kind.is_file() {
                    return Err(PageError::NotAFile { path });
                }
                let Some(rel) = path
                    .strip_prefix(dir)
                    .ok()
                    .and_then(|r| r.to_str())
                    .and_then(|r| r.strip_suffix(".html"))
                else {
                    continue;
                };
                let html = std::fs::read_to_string(&path).map_err(|source| PageError::Read {
                    path: path.clone(),
                    source,
                })?;
                let template = Template::parse(&html, &path)?;
                let key = rel.replace('\\', "/");
                match key.as_str() {
                    "404" => not_found = Some(template),
                    "index" => {
                        pages.insert(String::new(), template);
                    }
                    _ => {
                        pages.insert(key, template);
                    }
                }
            }
        }
        Ok(Self { pages, not_found })
    }

    /// The page served at `path` (no leading or trailing slash).
    pub fn get(&self, path: &str) -> Option<&Template> {
        self.pages.get(path)
    }

    pub fn not_found(&self) -> Option<&Template> {
        self.not_found.as_ref()
    }
}

/// The networks with a path prefix. Mainnet is the root.
pub const PREFIXED: [&str; 4] = ["signet", "testnet4", "testnet5", "regtest"];

/// Which network a page path is for, and the page within it:
/// `signet/about` is signet's `about`; `about` is mainnet's.
pub fn split_network(path: &str) -> (&str, &str) {
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    if PREFIXED.contains(&first) {
        (first, rest)
    } else {
        ("main", path)
    }
}

/// The path a network's page is served at.
pub fn page_path(network: &str, page: &str) -> String {
    match (network, page) {
        ("main", page) => page.to_owned(),
        (network, "") => network.to_owned(),
        (network, page) => format!("{network}/{page}"),
    }
}

/// What the app reads at startup, embedded in the page.
#[derive(Debug, Serialize)]
pub struct Embedded<'a> {
    pub network: &'a str,
    pub networks: Vec<&'a str>,
    pub site: &'a SiteConfig,
    pub methods: Vec<&'static str>,
    pub status: Option<&'a Snapshot>,
    /// The crawl's counts: `/api/v1/{network}/network`'s `crawl`.
    pub crawl: Option<Crawl>,
    /// Whether the crawl's history is kept: `/api/v1/{network}/network/history`.
    pub history: bool,
    /// The latest kept export's breakdown: `/api/v1/{network}/network/breakdown`.
    pub breakdown: Option<Breakdown>,
    /// The kept exports, newest first: `/api/v1/{network}/network/snapshots`.
    /// Only on a page that lists them, the archive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive: Option<Vec<ArchiveEntry>>,
    /// The request limits in force: the API page states them.
    pub limits: Option<Limits>,
    /// One page of the node explorer's list: on the list page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nodes: Option<ListPage>,
    /// What the list page was asked for, kept when there is no list.
    #[serde(skip)]
    pub filters: Filters,
    /// One node and its history: on a node's page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeView>,
    /// Whether this site offers the node check for the network.
    pub check_offered: bool,
    /// NAP's report, summarized as the overview shows it: on that page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nap: Option<crate::nap::Nap>,
    /// The reachable nodes serving NAP, from the crawl's latest kept export:
    /// on the overview only, and null there without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nap_peers: Option<crate::nap::NapPeers>,
    /// One key and the report's state: on a key's page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nap_key: Option<crate::nap::KeyView>,
    /// The check a visitor just asked for, on the page that answers their
    /// form only, and only to them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<crate::check::CheckView>,
    /// The network's JSON-RPC endpoint: whether it is served, and what it
    /// takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rpc: Option<crate::rpc::RpcInfo>,
    /// The network's event stream for the SDKs: whether it is served from
    /// this listener, where, and its caps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<crate::events::EventsInfo>,
    /// The wallet onion's addresses for the network, where it serves it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallet: Option<crate::wallet::WalletInfo>,
    /// The site's own onion address, `<56 characters>.onion`; null when
    /// none is configured.
    pub onion: Option<&'a str>,
    /// Whether this site takes NAP attestations on the network.
    pub nap_submit_offered: bool,
    /// The submission a visitor just sent, on the page that answers their
    /// form only, and only to them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nap_submit: Option<crate::nap_submit::SubmitView>,
    /// Whether a submission needs a proof-of-work stamp here, and a fresh
    /// challenge for one: on the attest page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nap_stamp: Option<crate::nap_submit::StampOffer>,
    /// Whether NAP submissions from this page's listener need a stamp (the
    /// onion's), so the attest page knows when it is reached in place.
    pub nap_stamp_asked: bool,
}

impl<'a> Embedded<'a> {
    pub fn new(
        network: &'a str,
        networks: Vec<&'a str>,
        site: &'a SiteConfig,
        status: Option<&'a Snapshot>,
    ) -> Self {
        Self {
            network,
            networks,
            site,
            methods: methods(),
            status,
            crawl: status.and_then(Snapshot::crawl_served),
            history: false,
            breakdown: None,
            archive: None,
            limits: None,
            nodes: None,
            filters: Filters::default(),
            node: None,
            check_offered: false,
            check: None,
            rpc: None,
            events: None,
            wallet: None,
            onion: None,
            nap_submit_offered: false,
            nap_submit: None,
            nap_stamp: None,
            nap_stamp_asked: false,
            nap: None,
            nap_peers: None,
            nap_key: None,
        }
    }
}

/// The values for one page view.
#[derive(Debug, Default)]
pub struct Values {
    text: HashMap<&'static str, String>,
    data: String,
    /// Markup: [`archive_rows`].
    archive_rows: String,
    /// Markup: [`crate::countries::country_rows`].
    country_rows: String,
    /// Markup: the explorer's ([`explorer::MARKUP`]).
    markup: HashMap<&'static str, String>,
}

impl Values {
    pub fn new(embedded: &Embedded<'_>) -> Self {
        let mut text = HashMap::new();
        let mut set = |k: &'static str, v: String| {
            text.insert(k, v);
        };
        set("served", embedded.networks.join(" "));
        set("site_onion_offered", yes_no(embedded.onion.is_some()));
        set("site_onion", embedded.onion.unwrap_or_default().into());
        set("methods", embedded.methods.join(", "));
        set("has_history", yes_no(embedded.history));
        match &embedded.breakdown {
            None => set("bd_state", "none".into()),
            Some(b) => breakdown_values(b, &mut set),
        }
        let site = embedded.site;
        set("named", yes_no(site.operator.is_some()));
        set("operator", site.operator.clone().unwrap_or_default());
        set("has_contact", yes_no(site.contact.is_some()));
        set("has_country_credit", yes_no(site.country_credit.is_some()));
        set(
            "country_credit",
            site.country_credit.clone().unwrap_or_default(),
        );
        set("contact", site.contact.clone().unwrap_or_default());
        set("has_donate", yes_no(site.donate_address.is_some()));
        set(
            "donate_address",
            site.donate_address.clone().unwrap_or_default(),
        );
        set(
            "has_crawler_addresses",
            yes_no(!site.crawler_addresses.is_empty()),
        );
        set(
            "crawler_addresses",
            site.crawler_addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        );
        set(
            "crawler_ua",
            crawler_user_agent(embedded.status.map(|s| s.node.user_agent.as_str())),
        );
        match &embedded.crawl {
            None => set("crawl", "none".into()),
            Some(c) => crawl_values(c, &mut set),
        }
        match embedded.status {
            None => {
                set("fresh", "none".into());
                set("sync", "synced".into());
            }
            Some(s) => {
                let n = &s.node;
                set("fresh", if s.stale { "stale" } else { "live" }.into());
                set(
                    "sync",
                    if n.initial_block_download {
                        "syncing"
                    } else {
                        "synced"
                    }
                    .into(),
                );
                set("height", count(n.height));
                set("headers", count(n.headers));
                set("peers", counted(n.connections, "peer", "peers"));
                set("peers_out", count(n.connections_out));
                set("peers_in", count(n.connections_in));
                set("uptime", duration(n.uptime_secs));
                set("user_agent", n.user_agent.clone());
                set("fetched", clock(s.fetched_at));
            }
        }
        if let Some(l) = &embedded.limits {
            set("lim_page", rate(l.page));
            set("lim_download", rate(l.download));
            set("lim_download_global", rate(l.download_global));
            set("lim_check", rate(l.check));
            set("lim_mcp_challenge", rate(l.mcp_challenge));
            set("lim_mcp_challenge_global", rate(l.mcp_challenge_global));
            set("lim_mcp_token", rate(l.mcp_token));
            set("lim_mcp_token_global", rate(l.mcp_token_global));
            set("lim_mcp_mint", rate(l.mcp_mint));
            set("lim_mcp_calls", rate(l.mcp_calls));
            set("lim_mcp_requests", rate(l.mcp_requests));
            set("lim_mcp_global", rate(l.mcp_global));
            set("lim_rpc_calls", rate(l.rpc_calls));
            set("lim_rpc_global", rate(l.rpc_global));
            set("lim_rpc_broadcast", rate(l.rpc_broadcast));
            set("lim_rpc_broadcast_global", rate(l.rpc_broadcast_global));
            set("lim_events_opens", rate(l.events_opens));
            set("lim_events_opens_global", rate(l.events_opens_global));
            set("lim_events_controls", rate(l.events_controls));
            set("lim_events_controls_global", rate(l.events_controls_global));
            set("lim_nap_submit", rate(l.nap_submit));
            set("lim_nap_submit_global", rate(l.nap_submit_global));
            set("lim_nap_submit_hourly", rate(l.nap_submit_hourly));
        }
        let rpc = embedded.rpc.as_ref();
        set("rpc_offered", yes_no(rpc.is_some_and(|r| r.offered)));
        set("rpc_broadcast", yes_no(rpc.is_some_and(|r| r.broadcast)));
        if let Some(r) = rpc {
            set("rpc_methods", r.methods.join(", "));
            set("rpc_max_batch", count(r.max_batch as u64));
            set("rpc_max_request", count(r.max_request_bytes as u64));
            set("rpc_max_answer", count(r.max_answer_bytes as u64));
        }
        let events = embedded.events.as_ref();
        set("events_offered", yes_no(events.is_some_and(|e| e.offered)));
        set("events_reach", events.map_or("no", |e| e.reach()).into());
        if let Some(e) = events {
            set("events_url", e.url.clone());
            set("events_onion_url", e.onion_url.clone());
            set("events_categories", e.categories.join(", "));
            set("events_max_watches", count(e.max_watches as u64));
            set("events_token_streams", count(u64::from(e.token_streams)));
            set("events_max_streams", count(e.max_streams as u64));
            set("events_max_replay", count(u64::from(e.max_replay_blocks)));
        }
        let wallet = embedded.wallet.clone().unwrap_or_default();
        set("wallet_offered", yes_no(wallet.offered));
        set("wallet_has_electrum", yes_no(!wallet.electrum.is_empty()));
        set("wallet_has_esplora", yes_no(!wallet.esplora.is_empty()));
        set("wallet_address", wallet.address);
        set("wallet_electrum", wallet.electrum);
        set("wallet_esplora", wallet.esplora);
        let archive = embedded.archive.as_deref().unwrap_or_default();
        set(
            "ar_state",
            match (embedded.history, archive.is_empty()) {
                (false, _) => "none",
                (true, true) => "empty",
                (true, false) => "ready",
            }
            .into(),
        );
        set("ar_count", count(archive.len() as u64));
        if let (Some(newest), Some(oldest)) = (archive.first(), archive.last()) {
            set("ar_newest", datetime(newest.timestamp));
            set("ar_oldest", datetime(oldest.timestamp));
        }
        let archive_rows = archive_rows(embedded.network, archive);
        let country_rows = crate::countries::values(embedded.crawl.as_ref(), &mut set);
        crate::check::values(embedded.check_offered, embedded.check.as_ref(), &mut set);
        crate::nap_submit::values(
            embedded.nap_submit_offered,
            embedded.nap_submit.as_ref(),
            embedded.nap_stamp.as_ref(),
            &mut set,
        );
        explorer::list_slots(embedded.history, embedded.nodes.as_ref(), &mut set);
        explorer::node_slots(embedded.history, embedded.node.as_ref(), &mut set);
        let mut markup = HashMap::new();
        let filters = embedded
            .nodes
            .as_ref()
            .map_or(&embedded.filters, |l| &l.filters);
        markup.insert(explorer::NODE_FILTERS, explorer::node_filters(filters));
        if let Some(list) = &embedded.nodes {
            markup.insert(
                explorer::NODE_ROWS,
                explorer::node_rows(embedded.network, list),
            );
            markup.insert(
                explorer::NODE_PAGER,
                explorer::node_pager(embedded.network, list),
            );
        }
        if let Some(view) = &embedded.node {
            markup.insert(explorer::NODE_HISTORY, explorer::node_history(view));
        }
        if let Some(b) = &embedded.breakdown {
            markup.insert(
                crate::breakdown::UA_REST_ROWS,
                crate::breakdown::rest_rows(embedded.network, b),
            );
        }
        markup.insert(
            crate::nap::NAP_KEY_ROWS,
            crate::nap::values(
                embedded.network,
                embedded.nap.as_ref(),
                embedded.nap_peers.as_ref(),
                &mut set,
            ),
        );
        if let Some(view) = &embedded.nap_key {
            let (rows, breakdowns) = crate::nap::key_values(embedded.network, view, &mut set);
            markup.insert(crate::nap::NAP_VALUE_ROWS, rows);
            markup.insert(crate::nap::NAP_BREAKDOWNS, breakdowns);
        }
        let data = serde_json::to_string(embedded).unwrap_or_else(|_| "null".into());
        Self {
            text,
            data,
            archive_rows,
            country_rows,
            markup,
        }
    }

    #[cfg(test)]
    fn text(&self, name: &str) -> Option<&str> {
        self.text.get(name).map(String::as_str)
    }
}

/// The words for one crawl, under the slot names the network pages use.
fn crawl_values(c: &Crawl, set: &mut impl FnMut(&'static str, String)) {
    let state = match c.state {
        CrawlState::Unsupported => "unsupported",
        CrawlState::Off => "off",
        CrawlState::Held => "held",
        CrawlState::Stopped => "stopped",
        CrawlState::Running if c.reachable.total == 0 => "starting",
        CrawlState::Running => "counting",
    };
    set("crawl", state.into());
    set("crawl_fresh", if c.stale { "stale" } else { "live" }.into());
    set("crawl_held", held_by(&c.held_by));
    set("crawl_fetched", datetime(c.fetched_at));
    set("crawl_window", duration(c.liveness_secs));
    let total = c.reachable.total;
    let mut both = |name: &'static str, n: u64| {
        set(name, count(n));
        set(slot_name(name, "_pct"), percent(n, total));
        set(slot_name(name, "_bar"), bar(n, total));
    };
    set_count_and_share(c, &mut both);
    set("reach_total", count(total));
}

/// The slot `name` + `suffix`, which [`all_slots`] must hold.
fn slot_name(name: &str, suffix: &str) -> &'static str {
    let full = format!("{name}{suffix}");
    all_slots()
        .iter()
        .find(|s| **s == full)
        .unwrap_or_else(|| panic!("no slot {full}"))
}

fn set_count_and_share(c: &Crawl, both: &mut impl FnMut(&'static str, u64)) {
    let r = &c.reachable;
    both("reach_ipv4", r.ipv4);
    both("reach_ipv6", r.ipv6);
    both("reach_onion", r.onion);
    let t = &c.transport;
    both("tr_v2_and_v1", t.v2_and_v1);
    both("tr_v2_only", t.v2_only);
    both("tr_v2_unconfirmed", t.v2_unconfirmed);
    both("tr_v1_v2_untried", t.v1_v2_untried);
    both("tr_v1_only", t.v1_only);
    both("tr_v2_advertised", t.v2_advertised);
    let f = &c.families;
    both("fam_core", f.core);
    both("fam_satd", f.satd);
    both("fam_rbitcoin", f.rbitcoin);
    both("fam_btcd", f.btcd);
    both("fam_bcoin", f.bcoin);
    both("fam_libbitcoin", f.libbitcoin);
    both("fam_other", f.other);
    both("fam_unknown", f.unknown);
    both("fam_claimed", f.claimed);
    both("fam_fake", f.fake);
    both("fam_closed_early", f.closed_early);
    both("mismatches", c.mismatches);
    let v2 = t
        .v2_and_v1
        .saturating_add(t.v2_only)
        .saturating_add(t.v2_unconfirmed);
    both("tr_v2_any", v2);
}

/// The words for one breakdown, under the `bd_` slot names. A list's rows
/// past its entries are not set: the page hides a row whose count is empty.
fn breakdown_values(b: &Breakdown, set: &mut impl FnMut(&'static str, String)) {
    let mut put = |name: &str, v: String| set(slot_name(name, ""), v);
    let total = b.total;
    put("bd_state", "ready".into());
    put("bd_fetched", datetime(b.t));
    put("bd_total", count(total));
    put("bd_ua_min", count(b.user_agent_min_count));
    put("bd_as_min", b.asn_min_count.map_or_else(String::new, count));
    let share = |put: &mut dyn FnMut(&str, String), name: &str, n: u64| {
        put(name, count(n));
        put(&format!("{name}_pct"), percent(n, total));
        put(&format!("{name}_bar"), bar(n, total));
    };
    for f in family_keys() {
        let c = b.confidence.get(f).copied().unwrap_or_default();
        let all = c.high.saturating_add(c.low).saturating_add(c.mismatch);
        share(&mut put, &format!("bd_conf_{f}"), all);
        put(&format!("bd_conf_{f}_high"), count(c.high));
        put(&format!("bd_conf_{f}_low"), count(c.low));
        put(&format!("bd_conf_{f}_mismatch"), count(c.mismatch));
        share(
            &mut put,
            &format!("bd_cl_{f}"),
            b.claimed.get(f).copied().unwrap_or(0),
        );
        share(
            &mut put,
            &format!("bd_fake_{f}"),
            b.fake.get(f).copied().unwrap_or(0),
        );
    }
    // A list's rows past its entries: no count, so the page hides them,
    // and a bar of no length, so the hidden bar is still a valid one.
    let mut unused = |prefix: &str, from: usize, to: usize| {
        for i in from + 1..=to {
            put(&format!("bd_{prefix}_{i}_bar"), "0%".into());
        }
    };
    unused("mm", b.mismatches.len().min(TOP_MISMATCHES), TOP_MISMATCHES);
    unused("ua", b.user_agents.len().min(TOP), TOP);
    unused("as", b.asns.len().min(TOP), TOP);
    for (i, m) in b.mismatches.iter().enumerate().take(TOP_MISMATCHES) {
        let name = format!("bd_mm_{}", i + 1);
        share(&mut put, &name, m.count);
        put(&format!("{name}_claimed"), family_name(&m.claimed));
        put(&format!("{name}_observed"), family_name(&m.observed));
    }
    share(&mut put, "bd_mm_other", b.mismatches_other);
    share(&mut put, "bd_closed_early", b.closed_early);
    share(&mut put, "bd_unknown", b.unknown);
    for (i, u) in b.user_agents.iter().enumerate().take(TOP) {
        let name = format!("bd_ua_{}", i + 1);
        share(&mut put, &name, u.count);
        put(&format!("{name}_name"), u.name.clone());
        put(
            &format!("{name}_q"),
            crate::breakdown::user_agent_query(&u.name),
        );
    }
    share(&mut put, "bd_ua_other", b.user_agents_other);
    share(&mut put, "bd_ua_none", b.user_agents_none);
    for (i, a) in b.asns.iter().enumerate().take(TOP) {
        let name = format!("bd_as_{}", i + 1);
        share(&mut put, &name, a.count);
        put(&format!("{name}_name"), a.name.clone());
    }
    share(&mut put, "bd_as_other", b.asns_other);
    share(&mut put, "bd_as_unknown", b.asns_unknown);
    for (n, tc) in [
        ("ipv4", &b.transport.ipv4),
        ("ipv6", &b.transport.ipv6),
        ("onion", &b.transport.onion),
    ] {
        let classes = [
            ("v2_and_v1", tc.v2_and_v1),
            ("v2_only", tc.v2_only),
            ("v2_unconfirmed", tc.v2_unconfirmed),
            ("v1_v2_untried", tc.v1_v2_untried),
            ("v1_only", tc.v1_only),
            ("v2_advertised", tc.v2_advertised),
        ];
        // The five classes add up to the network's nodes; v2_advertised
        // overlaps them.
        let net_total = classes[..5]
            .iter()
            .fold(0u64, |a, (_, v)| a.saturating_add(*v));
        put(&format!("bd_tx_total_{n}"), count(net_total));
        for (c, v) in classes {
            put(&format!("bd_tx_{c}_{n}"), count(v));
            put(&format!("bd_tx_{c}_{n}_pct"), percent(v, net_total));
        }
    }
    let reported = |n: Option<u64>| n.map_or_else(|| "not reported".to_owned(), count);
    put("bd_learned_i2p", reported(b.learned_i2p));
    put("bd_learned_cjdns", reported(b.learned_cjdns));
}

/// The archive table's rows, newest first: when, nodes, height, size and
/// a link to the export. The frontend writes the same markup
/// (`web/src/lib/archive.js`); both are tested against
/// `web/src/lib/archive-vectors.json`. Every value is escaped.
pub fn archive_rows(network: &str, entries: &[ArchiveEntry]) -> String {
    let mut out = String::with_capacity(entries.len() * 240);
    for e in entries {
        let when = datetime(e.timestamp);
        let iso = format!("{}T{}Z", &when[..10], &when[11..16]);
        let cells = [
            ("<tr><th scope=\"row\"><time datetime=\"", iso),
            ("\">", when),
            ("</time></th><td class=\"num\">", count(e.total_nodes)),
            (
                "</td><td class=\"num\">",
                e.latest_height.map_or_else(|| "—".to_owned(), count),
            ),
            ("</td><td class=\"num\">", size(e.size_bytes)),
            (
                "</td><td><a href=\"",
                crate::http::snapshot_path(network, e.timestamp),
            ),
            ("\" download=\"", format!("{network}-{}.json", e.timestamp)),
        ];
        for (markup, value) in cells {
            out.push_str(markup);
            escape_html(&value, &mut out);
        }
        out.push_str("\" rel=\"external\">JSON</a></td></tr>");
    }
    out
}

/// Why the crawl is held, as a clause: "the node is still syncing the chain".
pub fn held_by(reasons: &[HeldBy]) -> String {
    let words: Vec<&str> = reasons
        .iter()
        .map(|r| match r {
            HeldBy::InitialBlockDownload => "the node is still syncing the chain",
            HeldBy::Connect => "the node connects only to the peers it was given",
            HeldBy::NetworkInactive => "the node's networking is switched off",
        })
        .collect();
    if words.is_empty() {
        "the node is holding it".into()
    } else {
        words.join(", and ")
    }
}

/// The user agent the node's crawl declares, from the node's own:
/// `/satd:0.8.0/` crawls as `/satd:0.8.0(crawler)/`.
pub fn crawler_user_agent(node: Option<&str>) -> String {
    let version = node
        .and_then(|ua| ua.strip_prefix("/satd:"))
        .and_then(|rest| rest.split(['(', '/']).next())
        .filter(|v| !v.is_empty());
    format!("/satd:{}(crawler)/", version.unwrap_or("<version>"))
}

pub fn methods() -> Vec<&'static str> {
    Method::ALL.iter().map(|m| m.name()).collect()
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}

// The formatting below is the frontend's (`web/src/lib/format.js`): both
// are tested against `web/src/lib/format-vectors.json`.

pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn counted(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

pub fn duration(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = secs % 86_400 / 3_600;
    let minutes = secs % 3_600 / 60;
    let d = || counted(days, "day", "days");
    let h = || counted(hours, "hour", "hours");
    let m = || counted(minutes, "minute", "minutes");
    match (days, hours, minutes) {
        (1.., 1.., _) => format!("{}, {}", d(), h()),
        (1.., 0, _) => d(),
        (0, 1.., 1..) => format!("{}, {}", h(), m()),
        (0, 1.., 0) => h(),
        (0, 0, 1..) => m(),
        (0, 0, 0) => "less than a minute".into(),
    }
}

/// `n` as a share of `total`, to a tenth of a percent, rounded half up:
/// `42.9%`. A share too small to show as a tenth is `<0.1%`, not zero.
pub fn percent(n: u64, total: u64) -> String {
    if n == 0 || total == 0 {
        return "0%".into();
    }
    let n = u128::from(n);
    let total = u128::from(total);
    let tenths = (n * 2000 + total) / (2 * total);
    if tenths == 0 {
        "<0.1%".into()
    } else {
        format!("{}.{}%", tenths / 10, tenths % 10)
    }
}

/// A Unix time as `YYYY-MM-DD HH:MM UTC`.
pub fn datetime(unix: u64) -> String {
    // Days to a civil date (Howard Hinnant's `civil_from_days`).
    let z = (unix / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {}", clock(unix))
}

/// `n`'s share of `total` as an SVG length for a bar: as `percent`, but a
/// share under a tenth of a percent is `0.1%`, so a count that is there
/// is drawn, and every value is a length.
pub fn bar(n: u64, total: u64) -> String {
    match percent(n, total).as_str() {
        "<0.1%" => "0.1%".into(),
        p => p.into(),
    }
}

/// A size in bytes, in decimal units to a tenth, rounded half up: `512 B`,
/// `1.2 kB`, `3.4 MB`, `1.0 GB`.
pub fn size(bytes: u64) -> String {
    let b = u128::from(bytes);
    if b < 1000 {
        return format!("{b} B");
    }
    let tenths = |unit: u128| (b * 20 + unit) / (2 * unit);
    for (unit, name) in [(1_000, "kB"), (1_000_000, "MB")] {
        let t = tenths(unit);
        if t < 10_000 {
            return format!("{}.{} {name}", t / 10, t % 10);
        }
    }
    let t = tenths(1_000_000_000);
    format!("{}.{} GB", t / 10, t % 10)
}

/// A token bucket in words: `60 a minute, 30 at once` or `1 an hour, 1 at
/// once`.
pub fn rate(b: Bucket) -> String {
    let (n, per) = if b.per_hour > 0 {
        (b.per_hour, "an hour")
    } else {
        (b.per_minute, "a minute")
    };
    format!(
        "{} {per}, {} at once",
        count(u64::from(n)),
        count(u64::from(b.burst))
    )
}

/// A Unix time as `HH:MM UTC`.
pub fn clock(unix: u64) -> String {
    format!("{:02}:{:02} UTC", unix % 86_400 / 3_600, unix % 3_600 / 60)
}

pub(crate) fn escape_html(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// JSON that is safe inside `<script type="application/json">`: nothing in
/// it can close the element or open a comment.
fn script_json(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::NodeStatus;
    use serde_json::Value;

    fn path() -> PathBuf {
        PathBuf::from("test.html")
    }

    fn snapshot(stale: bool, ibd: bool) -> Snapshot {
        Snapshot {
            crawl: Some(Crawl::project(&crate::crawl::tests::info(), 1_795_000_000).unwrap()),
            crawl_asked_at: 1_795_000_000,
            network: "main".into(),
            fetched_at: 1_795_000_000,
            stale,
            node: NodeStatus {
                chain: "main".into(),
                height: 925_113,
                headers: 925_200,
                best_block_hash: "00".repeat(32),
                initial_block_download: ibd,
                user_agent: "/satd:0.8.0/".into(),
                protocol_version: 70016,
                connections: 10,
                connections_in: 2,
                connections_out: 8,
                uptime_secs: 90_000,
            },
        }
    }

    fn embedded<'a>(site: &'a SiteConfig, status: Option<&'a Snapshot>) -> Embedded<'a> {
        Embedded::new("main", vec!["main", "signet"], site, status)
    }

    #[test]
    fn formatting_matches_the_frontends_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../../web/src/lib/format-vectors.json")).unwrap();
        let cases = |name: &str| {
            vectors[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| (c[0].as_u64().unwrap(), c[1].as_str().unwrap().to_owned()))
                .collect::<Vec<_>>()
        };
        for (n, want) in cases("count") {
            assert_eq!(count(n), want, "count({n})");
        }
        for (n, want) in cases("peers") {
            assert_eq!(counted(n, "peer", "peers"), want, "peers({n})");
        }
        for (n, want) in cases("duration") {
            assert_eq!(duration(n), want, "duration({n})");
        }
        for (n, want) in cases("clock") {
            assert_eq!(clock(n), want, "clock({n})");
        }
        for (n, want) in cases("datetime") {
            assert_eq!(datetime(n), want, "datetime({n})");
        }
        for (n, want) in cases("size") {
            assert_eq!(size(n), want, "size({n})");
        }
        for case in vectors["rate"].as_array().unwrap() {
            let b = Bucket {
                per_minute: case[0].as_u64().unwrap() as u32,
                per_hour: case[1].as_u64().unwrap() as u32,
                burst: case[2].as_u64().unwrap() as u32,
            };
            assert_eq!(rate(b), case[3], "rate({b:?})");
        }
        for case in vectors["percent"].as_array().unwrap() {
            let (n, total) = (case[0].as_u64().unwrap(), case[1].as_u64().unwrap());
            assert_eq!(percent(n, total), case[2], "percent({n}, {total})");
            assert_eq!(bar(n, total), case[3], "bar({n}, {total})");
        }
    }

    #[test]
    fn archive_values_match_the_frontends_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../../web/src/lib/archive-vectors.json")).unwrap();
        let site = SiteConfig::default();
        for case in vectors["cases"].as_array().unwrap() {
            let network = case["network"].as_str().unwrap();
            let entries: Vec<ArchiveEntry> = case["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| ArchiveEntry {
                    timestamp: e["timestamp"].as_u64().unwrap(),
                    total_nodes: e["total_nodes"].as_u64().unwrap(),
                    latest_height: e["latest_height"].as_u64(),
                    size_bytes: e["size_bytes"].as_u64().unwrap(),
                })
                .collect();
            assert_eq!(archive_rows(network, &entries), case["rows"], "{network}");
            let mut embedded = Embedded::new(network, vec![network], &site, None);
            embedded.history = case["kept"].as_bool().unwrap();
            embedded.archive = Some(entries);
            let values = Values::new(&embedded);
            assert_eq!(values.archive_rows, case["rows"], "{network}");
            for name in ["ar_state", "ar_count", "ar_newest", "ar_oldest"] {
                assert_eq!(
                    values.text(name).unwrap_or(""),
                    case["slots"][name].as_str().unwrap_or(""),
                    "{network} {name}"
                );
            }
        }
    }

    #[test]
    fn the_archive_rows_are_markup_only_where_the_page_has_their_marker() {
        let t = Template::parse(
            "<tbody>__SATD_archive_rows__</tbody><p>__SATD_ar_count__</p>",
            &path(),
        )
        .unwrap();
        assert!(t.uses(ARCHIVE_ROWS));
        let site = SiteConfig::default();
        let mut embedded = Embedded::new("main", vec!["main"], &site, None);
        embedded.history = true;
        embedded.archive = Some(vec![ArchiveEntry {
            timestamp: 0,
            total_nodes: 1,
            latest_height: Some(2),
            size_bytes: 3,
        }]);
        let html = t.render(&Values::new(&embedded));
        assert!(html.starts_with("<tbody><tr><th scope=\"row\">"), "{html}");
        assert!(html.ends_with("</tr></tbody><p>1</p>"), "{html}");
        // A page without the marker does not embed the list.
        let plain = Template::parse("<p>__SATD_data__</p>", &path()).unwrap();
        assert!(!plain.uses(ARCHIVE_ROWS));
        let mut other = Embedded::new("main", vec!["main"], &site, None);
        other.history = true;
        assert!(!plain.render(&Values::new(&other)).contains("archive"));
    }

    #[test]
    fn markers_are_filled_and_escaped() {
        let t = Template::parse(
            r#"<html data-served="__SATD_served__"><b>__SATD_height__</b> <i>__SATD_operator__</i></html>"#,
            &path(),
        )
        .unwrap();
        let site = SiteConfig {
            operator: Some(r#"<script>alert("x")</script> & co"#.into()),
            contact: None,
            ..Default::default()
        };
        let s = snapshot(false, false);
        let html = t.render(&Values::new(&embedded(&site, Some(&s))));
        assert_eq!(
            html,
            r#"<html data-served="main signet"><b>925,113</b> <i>&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; co</i></html>"#
        );
    }

    #[test]
    fn the_sites_onion_is_named_where_configured_and_hidden_where_not() {
        const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";
        let t = Template::parse(
            r#"<html data-onion="__SATD_site_onion_offered__"><a href="http://__SATD_site_onion__/">__SATD_site_onion__</a></html>"#,
            &path(),
        )
        .unwrap();
        let site = SiteConfig::default();
        let mut embedded = Embedded::new("main", vec!["main"], &site, None);
        assert_eq!(
            t.render(&Values::new(&embedded)),
            r#"<html data-onion="no"><a href="http:///"></a></html>"#
        );
        embedded.onion = Some(ONION);
        assert_eq!(
            t.render(&Values::new(&embedded)),
            format!(r#"<html data-onion="yes"><a href="http://{ONION}/">{ONION}</a></html>"#)
        );
        let data = serde_json::to_value(&embedded).unwrap();
        assert_eq!(data["onion"], ONION);
        embedded.onion = None;
        assert!(serde_json::to_value(&embedded).unwrap()["onion"].is_null());
    }

    #[test]
    fn the_donate_address_is_shown_where_configured_and_hidden_where_not() {
        const ADDRESS: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
        let t = Template::parse(
            r#"<html data-donate="__SATD_has_donate__"><a href="bitcoin:__SATD_donate_address__">__SATD_donate_address__</a></html>"#,
            &path(),
        )
        .unwrap();
        let none = SiteConfig::default();
        assert_eq!(
            t.render(&Values::new(&embedded(&none, None))),
            r#"<html data-donate="no"><a href="bitcoin:"></a></html>"#
        );
        let site = SiteConfig {
            donate_address: Some(ADDRESS.into()),
            ..Default::default()
        };
        let view = embedded(&site, None);
        assert_eq!(
            t.render(&Values::new(&view)),
            format!(r#"<html data-donate="yes"><a href="bitcoin:{ADDRESS}">{ADDRESS}</a></html>"#)
        );
        let data = serde_json::to_value(&view).unwrap();
        assert_eq!(data["site"]["donate_address"], ADDRESS);
        // Escaped like any value, though the config allows nothing to escape.
        let odd = SiteConfig {
            donate_address: Some(r#""><script>"#.into()),
            ..Default::default()
        };
        assert!(
            t.render(&Values::new(&embedded(&odd, None)))
                .contains("&quot;&gt;&lt;script&gt;")
        );
    }

    #[test]
    fn the_streams_onion_address_and_reach_are_filled_in() {
        const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";
        let t = Template::parse(
            r#"<p data-events-reach="__SATD_events_reach__">__SATD_events_url__|__SATD_events_onion_url__</p>"#,
            &path(),
        )
        .unwrap();
        let site = SiteConfig::default();
        let mut embedded = Embedded::new("main", vec!["main"], &site, None);
        assert_eq!(
            t.render(&Values::new(&embedded)),
            r#"<p data-events-reach="no">|</p>"#
        );
        let info = |offered: bool, url: &str, onion_url: &str| crate::events::EventsInfo {
            offered,
            url: url.into(),
            onion_url: onion_url.into(),
            categories: crate::events::CATEGORY_NAMES.to_vec(),
            max_watches: 1,
            token_streams: 1,
            max_streams: 1,
            max_replay_blocks: 1,
        };
        let onion_url = format!("http://{ONION}");
        // Clearnet, with a name of its own and an onion.
        embedded.events = Some(info(true, "https://events.example.org", &onion_url));
        assert_eq!(
            t.render(&Values::new(&embedded)),
            format!(r#"<p data-events-reach="direct">https://events.example.org|{onion_url}</p>"#)
        );
        // Clearnet without a name of its own: the onion only.
        embedded.events = Some(info(false, "", &onion_url));
        assert_eq!(
            t.render(&Values::new(&embedded)),
            format!(r#"<p data-events-reach="tor">|{onion_url}</p>"#)
        );
        // The onion listener: its own address is the onion's.
        embedded.events = Some(info(true, &onion_url, &onion_url));
        assert_eq!(
            t.render(&Values::new(&embedded)),
            format!(r#"<p data-events-reach="onion">{onion_url}|{onion_url}</p>"#)
        );
        // Neither: no onion and no name.
        embedded.events = Some(info(false, "", ""));
        assert_eq!(
            t.render(&Values::new(&embedded)),
            r#"<p data-events-reach="no">|</p>"#
        );
        let data = serde_json::to_value(&embedded).unwrap();
        assert_eq!(data["events"]["onion_url"], "");
    }

    #[test]
    fn a_filled_value_is_not_scanned_for_markers() {
        let t = Template::parse("__SATD_operator__|__SATD_contact__", &path()).unwrap();
        let site = SiteConfig {
            operator: Some("__SATD_contact__".into()),
            contact: Some("c".into()),
            ..Default::default()
        };
        assert_eq!(
            t.render(&Values::new(&embedded(&site, None))),
            "__SATD_contact__|c"
        );
    }

    #[test]
    fn the_embedded_json_cannot_close_its_script_element() {
        let t = Template::parse(
            r#"<script type="application/json">__SATD_data__</script>"#,
            &path(),
        )
        .unwrap();
        let site = SiteConfig {
            operator: Some("</script><script>alert(1)</script><!--".into()),
            contact: None,
            ..Default::default()
        };
        let html = t.render(&Values::new(&embedded(&site, None)));
        let inner = html
            .strip_prefix(r#"<script type="application/json">"#)
            .and_then(|h| h.strip_suffix("</script>"))
            .unwrap();
        assert!(!inner.contains('<') && !inner.contains('>'), "{inner}");
        let back: Value = serde_json::from_str(inner).unwrap();
        assert_eq!(
            back["site"]["operator"],
            "</script><script>alert(1)</script><!--"
        );
        assert_eq!(back["network"], "main");
        assert_eq!(back["networks"], serde_json::json!(["main", "signet"]));
        assert!(back["status"].is_null());
    }

    #[test]
    fn an_unknown_marker_is_refused_at_load() {
        let e = Template::parse("<b>__SATD_nope__</b>", &path()).unwrap_err();
        assert!(e.to_string().contains("__SATD_nope__"), "{e}");
    }

    #[test]
    fn a_marker_with_digits_or_capitals_is_refused_too() {
        for text in ["__SATD_v2_tip__", "__SATD_PEERS__", "x __SATD_height2__ y"] {
            let e = Template::parse(text, &path()).unwrap_err();
            assert!(matches!(e, PageError::UnknownSlot { .. }), "{text}: {e}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_under_the_build_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "x").unwrap();
        Pages::load(dir.path()).unwrap();
        // A loop would otherwise be walked for ever.
        std::os::unix::fs::symlink(".", dir.path().join("loop")).unwrap();
        let e = Pages::load(dir.path()).unwrap_err();
        assert!(matches!(e, PageError::Symlink { .. }), "{e}");
        std::fs::remove_file(dir.path().join("loop")).unwrap();
        // A page from outside the build.
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x.html"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path().join("x.html"), dir.path().join("about.html"))
            .unwrap();
        let e = Pages::load(dir.path()).unwrap_err();
        assert!(matches!(e, PageError::Symlink { .. }), "{e}");
        // The build directory itself may be a link.
        std::fs::remove_file(dir.path().join("about.html")).unwrap();
        let link = outside.path().join("build");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        Pages::load(&link).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_the_build_is_refused_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "x").unwrap();
        let fifo = dir.path().join("about.html");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        // Reading the pipe would block until a writer came; the load must
        // refuse it instead.
        let e = Pages::load(dir.path()).unwrap_err();
        assert!(matches!(e, PageError::NotAFile { .. }), "{e}");
    }

    #[test]
    fn anything_with_the_reserved_prefix_is_refused() {
        for text in [
            "__SATD_",
            "__SATD_x",
            "__SATD___",
            "__SATD_foo-bar__",
            "__SATD_ __",
            "a __SATD_ b __SATD_height__",
            "<b>__SATD_heightx__</b>",
        ] {
            let e = Template::parse(text, &path()).unwrap_err();
            assert!(matches!(e, PageError::UnknownSlot { .. }), "{text}: {e}");
        }
        // Text that only resembles it is kept.
        for text in ["__SAT_height__", "_SATD_height__", "SATD_height"] {
            let t = Template::parse(text, &path()).unwrap();
            let site = SiteConfig::default();
            assert_eq!(t.render(&Values::new(&embedded(&site, None))), text);
        }
    }

    #[test]
    fn page_state_follows_the_snapshot() {
        let site = SiteConfig::default();
        let v = Values::new(&embedded(&site, None));
        assert_eq!(v.text("fresh"), Some("none"));
        assert_eq!(v.text("height"), None);
        let s = snapshot(true, true);
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("fresh"), Some("stale"));
        assert_eq!(v.text("sync"), Some("syncing"));
        assert_eq!(v.text("peers"), Some("10 peers"));
        assert_eq!(v.text("uptime"), Some("1 day, 1 hour"));
        assert_eq!(v.text("fetched"), Some("11:06 UTC"));
        assert_eq!(v.text("named"), Some("no"));
        assert_eq!(
            v.text("methods"),
            Some(
                "getblockchaininfo, getnetworkinfo, uptime, getcrawlinfo, dumpcrawlsnapshot, checkcrawlnode, getblockhash, getnapreport, submitnapattestation"
            )
        );
    }

    #[test]
    fn crawl_values_follow_the_crawl() {
        let site = SiteConfig::default();
        let v = Values::new(&embedded(&site, None));
        assert_eq!(v.text("crawl"), Some("none"));
        assert_eq!(v.text("reach_total"), None);
        assert_eq!(v.text("crawler_ua"), Some("/satd:<version>(crawler)/"));

        let mut s = snapshot(false, false);
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl"), Some("counting"));
        assert_eq!(v.text("reach_total"), Some("21,000"));
        assert_eq!(v.text("reach_onion_pct"), Some("28.1%"));
        assert_eq!(v.text("tr_v2_only"), Some("40"));
        assert_eq!(v.text("tr_v2_only_pct"), Some("0.2%"));
        assert_eq!(v.text("fam_other"), Some("50"));
        assert_eq!(v.text("fam_claimed"), Some("360"));
        assert_eq!(v.text("crawl_window"), Some("2 hours"));
        assert_eq!(v.text("crawler_ua"), Some("/satd:0.8.0(crawler)/"));
        assert_eq!(v.text("has_crawler_addresses"), Some("no"));

        let c = s.crawl.as_mut().unwrap();
        c.reachable = Default::default();
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl"), Some("starting"));
        assert_eq!(v.text("tr_v2_only_pct"), Some("0%"));

        let c = s.crawl.as_mut().unwrap();
        c.state = CrawlState::Held;
        c.held_by = vec![HeldBy::InitialBlockDownload, HeldBy::NetworkInactive];
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl"), Some("held"));
        assert_eq!(
            v.text("crawl_held"),
            Some("the node is still syncing the chain, and the node's networking is switched off")
        );
        s.crawl = Some(Crawl::unsupported(0));
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl"), Some("unsupported"));
        assert_eq!(v.text("crawl_fresh"), Some("live"));
        // The node did not answer the latest poll: its counts are stale too.
        s.stale = true;
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl_fresh"), Some("stale"));
        // Answered, but no crawl yet.
        s.crawl = None;
        let v = Values::new(&embedded(&site, Some(&s)));
        assert_eq!(v.text("crawl"), Some("none"));
    }

    /// The gateway's words for a crawl are the frontend's
    /// (`web/src/lib/crawl.js`): both are tested against these cases.
    #[test]
    fn crawl_values_match_the_frontends_vectors() {
        let cases: Value =
            serde_json::from_str(include_str!("../../web/src/lib/crawl-vectors.json")).unwrap();
        let site = SiteConfig::default();
        for case in cases.as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let crawl = Crawl::project(&case["info"], case["fetched_at"].as_u64().unwrap())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                serde_json::to_value(&crawl).unwrap(),
                case["crawl"],
                "{name}"
            );
            let mut s = snapshot(false, false);
            s.crawl = Some(crawl);
            let v = Values::new(&embedded(&site, Some(&s)));
            for (slot, want) in case["slots"].as_object().unwrap() {
                assert_eq!(v.text(slot), want.as_str(), "{name}: {slot}");
                assert!(
                    all_slots().contains(&slot.as_str()),
                    "{name}: {slot} is no slot"
                );
            }
        }
    }

    /// The gateway's breakdown and its words are the frontend's
    /// (`web/src/lib/breakdown.js`): both are tested against these cases.
    #[test]
    fn breakdown_values_match_the_frontends_vectors() {
        let cases: Value =
            serde_json::from_str(include_str!("../../web/src/lib/breakdown-vectors.json")).unwrap();
        let site = SiteConfig::default();
        for case in cases.as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let breakdown = Breakdown::of(&case["export"]);
            assert_eq!(
                serde_json::to_value(&breakdown).unwrap(),
                case["breakdown"],
                "{name}"
            );
            assert_eq!(
                crate::breakdown::rest_rows("main", &breakdown),
                case["rest_rows"].as_str().unwrap(),
                "{name}: rest_rows"
            );
            let mut e = embedded(&site, None);
            e.breakdown = Some(breakdown);
            let v = Values::new(&e);
            let slots = case["slots"].as_object().unwrap();
            for (slot, want) in slots {
                assert_eq!(v.text(slot), want.as_str(), "{name}: {slot}");
                assert!(
                    all_slots().contains(&slot.as_str()),
                    "{name}: {slot} is no slot"
                );
            }
            // Every bd_ slot the gateway set is one the frontend sets too.
            for slot in all_slots().iter().filter(|s| s.starts_with("bd_")) {
                if let Some(text) = v.text(slot) {
                    assert_eq!(
                        slots.get(*slot).and_then(Value::as_str),
                        Some(text),
                        "{name}: {slot}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_crawlers_user_agent_comes_from_the_nodes() {
        assert_eq!(
            crawler_user_agent(Some("/satd:0.8.0/")),
            "/satd:0.8.0(crawler)/"
        );
        assert_eq!(
            crawler_user_agent(Some("/satd:0.8.0(home)/")),
            "/satd:0.8.0(crawler)/"
        );
        assert_eq!(
            crawler_user_agent(Some("/Satoshi:28.1.0/")),
            "/satd:<version>(crawler)/"
        );
    }

    #[test]
    fn crawler_addresses_are_listed() {
        let site = SiteConfig {
            crawler_addresses: vec!["192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap()],
            ..Default::default()
        };
        let v = Values::new(&embedded(&site, None));
        assert_eq!(v.text("has_crawler_addresses"), Some("yes"));
        assert_eq!(v.text("crawler_addresses"), Some("192.0.2.1, 2001:db8::1"));
    }

    #[test]
    fn paths_split_into_network_and_page() {
        assert_eq!(split_network(""), ("main", ""));
        assert_eq!(split_network("about"), ("main", "about"));
        assert_eq!(split_network("signet"), ("signet", ""));
        assert_eq!(split_network("signet/about"), ("signet", "about"));
        assert_eq!(split_network("main/about"), ("main", "main/about"));
        assert_eq!(split_network("testnet5/network"), ("testnet5", "network"));
        assert_eq!(page_path("main", ""), "");
        assert_eq!(page_path("main", "about"), "about");
        assert_eq!(page_path("signet", ""), "signet");
        assert_eq!(page_path("signet", "about"), "signet/about");
    }
}
