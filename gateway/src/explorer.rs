//! The node explorer's pages in words and markup: the list's rows, its
//! filter form and pager, and one node's fields and history.
//!
//! The frontend writes the same (`web/src/lib/nodes.js`); both are tested
//! against `web/src/lib/nodes-vectors.json`, so a page reads the same
//! before and after its script runs. Every value is escaped: a user agent
//! and the filter a visitor typed are text from outside.

use crate::nodes::{Entry, Filters, ListPage, NodeRow, NodeView, SERVICES};
use crate::page::{count, datetime, duration, escape_html, family_name};

/// The list's rows, form, pager and words; one node's history and words.
pub const NODE_ROWS: &str = "node_rows";
pub const NODE_FILTERS: &str = "node_filters";
pub const NODE_PAGER: &str = "node_pager";
pub const NODE_HISTORY: &str = "node_history";
pub const MARKUP: [&str; 4] = [NODE_ROWS, NODE_FILTERS, NODE_PAGER, NODE_HISTORY];

/// The text markers of the list page.
pub const LIST_SLOTS: [&str; 7] = [
    "nl_state",
    "nl_query",
    "nl_total",
    "nl_matched",
    "nl_when",
    "nl_page",
    "nl_pages",
];

/// The text markers of a node's page.
pub const NODE_SLOTS: [&str; 18] = [
    "nd_state",
    "nd_id",
    "nd_network",
    "nd_port",
    "nd_ua",
    "nd_version",
    "nd_height",
    "nd_services",
    "nd_transport",
    "nd_v2adv",
    "nd_impl",
    "nd_asn",
    "nd_last_seen",
    "nd_seen_in",
    "nd_kept",
    "nd_first",
    "nd_last_in",
    "nd_when",
];

const DASH: &str = "—";

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    escape_html(s, &mut out);
    out
}

/// The path prefix of a network's pages: none for mainnet.
pub fn prefix(network: &str) -> String {
    if network == "main" {
        String::new()
    } else {
        format!("/{network}")
    }
}

pub fn list_path(network: &str) -> String {
    format!("{}/network/nodes", prefix(network))
}

pub fn node_path(network: &str, id: &str) -> String {
    format!("{}/network/nodes/{id}", prefix(network))
}

pub fn network_label(n: &str) -> String {
    match n {
        "ipv4" => "IPv4".into(),
        "ipv6" => "IPv6".into(),
        "onion" => "Tor onion".into(),
        other => other.into(),
    }
}

pub fn transport_label(t: Option<&str>) -> String {
    match t {
        Some("v2_and_v1") => "v2 and v1".into(),
        Some("v2_only") => "v2 only".into(),
        Some("v2_unconfirmed") => "v2, v1 unchecked".into(),
        Some("v1_v2_untried") => "v1, v2 not offered".into(),
        Some("v1_only") => "v1 only".into(),
        Some(other) => other.into(),
        None => DASH.into(),
    }
}

pub fn implementation_label(key: &str) -> String {
    match key {
        "claimed" => "Claimed only".into(),
        "fake" => "Not what they claim".into(),
        "closed_early" => "Closed early".into(),
        "unknown" => "Unknown".into(),
        k => family_name(k),
    }
}

/// An implementation with its confidence: `Bitcoin Core (high)`.
pub fn implementation_words(key: &str, confidence: Option<&str>) -> String {
    match confidence {
        Some(c) => format!("{} ({c})", implementation_label(key)),
        None => implementation_label(key),
    }
}

/// The service flags a node sets that the explorer names, or `none`.
pub fn services_words(bits: Option<u64>) -> String {
    let Some(bits) = bits else {
        return DASH.into();
    };
    let names: Vec<&str> = SERVICES
        .iter()
        .filter(|(_, bit)| bits & bit != 0)
        .map(|(name, _)| service_label(name))
        .collect();
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

pub fn service_label(name: &str) -> &'static str {
    match name {
        "network" => "network",
        "bloom" => "bloom",
        "witness" => "witness",
        "compact_filters" => "filters",
        "network_limited" => "limited",
        "p2p_v2" => "v2",
        "nap" => "NAP",
        _ => "",
    }
}

pub fn asn_words(asn: Option<&str>) -> String {
    match asn {
        None => DASH.into(),
        Some("other") => "Other".into(),
        Some(a) => a.into(),
    }
}

fn height_words(h: Option<u64>) -> String {
    h.map_or_else(|| DASH.into(), count)
}

/// How long before the export a node was last seen.
pub fn seen_words(t: Option<u64>, last_seen: Option<u64>) -> String {
    match (t, last_seen) {
        (Some(t), Some(s)) => duration(t.saturating_sub(s)),
        _ => DASH.into(),
    }
}

/// The list's rows: each node by its ID, linking to its page.
pub fn node_rows(network: &str, list: &ListPage) -> String {
    let mut out = String::with_capacity(list.nodes.len() * 400);
    for r in &list.nodes {
        out.push_str("<tr><th scope=\"row\"><a class=\"id\" href=\"");
        out.push_str(&esc(&node_path(network, &r.id)));
        out.push_str("\">");
        out.push_str(&esc(&r.id));
        out.push_str("</a></th>");
        let cells = [
            ("", network_label(&r.network)),
            ("", r.user_agent.clone().unwrap_or_else(|| DASH.into())),
            (" class=\"num\"", height_words(r.height)),
            ("", services_words(r.services)),
            ("", transport_label(r.transport.as_deref())),
            (
                "",
                implementation_words(&r.implementation, r.confidence.as_deref()),
            ),
            ("", asn_words(r.asn.as_deref())),
            (" class=\"num\"", seen_words(list.t, r.last_seen)),
        ];
        for (class, text) in cells {
            out.push_str("<td");
            out.push_str(class);
            out.push('>');
            out.push_str(&esc(&text));
            out.push_str("</td>");
        }
        out.push_str("</tr>");
    }
    out
}

fn select(
    out: &mut String,
    name: &str,
    label: &str,
    chosen: Option<&str>,
    options: &[(&str, String)],
) {
    out.push_str(&format!(
        "<div class=\"field\"><label for=\"nf-{name}\">{label}</label><select id=\"nf-{name}\" name=\"{name}\"><option value=\"\">Any</option>"
    ));
    for (value, words) in options {
        out.push_str("<option value=\"");
        out.push_str(&esc(value));
        out.push('"');
        if chosen == Some(*value) {
            out.push_str(" selected");
        }
        out.push('>');
        out.push_str(&esc(words));
        out.push_str("</option>");
    }
    out.push_str("</select></div>");
}

fn text_input(
    out: &mut String,
    name: &str,
    label: &str,
    value: Option<&str>,
    max: usize,
    hint: &str,
) {
    out.push_str(&format!(
        "<div class=\"field\"><label for=\"nf-{name}\">{label}</label><input id=\"nf-{name}\" name=\"{name}\" type=\"search\" maxlength=\"{max}\" placeholder=\"{hint}\" value=\""
    ));
    out.push_str(&esc(value.unwrap_or("")));
    out.push_str("\"></div>");
}

/// The filter form's controls, each set to what the list was asked for.
pub fn node_filters(f: &Filters) -> String {
    let mut out = String::with_capacity(4096);
    fn words(keys: &[&'static str], label: fn(&str) -> String) -> Vec<(&'static str, String)> {
        keys.iter().map(|k| (*k, label(k))).collect()
    }
    let networks = words(&crate::nodes::NETWORKS, network_label);
    select(
        &mut out,
        "network",
        "Network",
        f.network.as_deref(),
        &networks,
    );
    text_input(
        &mut out,
        "ua",
        "User agent",
        f.ua.as_deref(),
        crate::nodes::UA_FILTER_MAX,
        "Satoshi:29",
    );
    let heights: Vec<(&str, String)> = vec![
        ("tip", "At the tip".into()),
        ("behind", "Behind".into()),
        ("unknown", "Not reported".into()),
    ];
    select(&mut out, "height", "Height", f.height.as_deref(), &heights);
    let services: Vec<(&str, String)> = SERVICES
        .iter()
        .map(|(n, _)| (*n, service_label(n).to_owned()))
        .collect();
    select(
        &mut out,
        "services",
        "Service",
        f.services.as_deref(),
        &services,
    );
    let transports = words(&crate::nodes::TRANSPORTS, |k| transport_label(Some(k)));
    select(
        &mut out,
        "transport",
        "Transport",
        f.transport.as_deref(),
        &transports,
    );
    let impls = words(&crate::nodes::IMPLEMENTATIONS, implementation_label);
    select(
        &mut out,
        "implementation",
        "Implementation",
        f.implementation.as_deref(),
        &impls,
    );
    text_input(
        &mut out,
        "asn",
        "Autonomous system",
        f.asn.as_deref(),
        12,
        "AS64496",
    );
    let seen: Vec<(&str, String)> = vec![
        ("1h", "Within an hour".into()),
        ("6h", "Within 6 hours".into()),
        ("24h", "Within a day".into()),
    ];
    select(&mut out, "seen", "Last seen", f.seen.as_deref(), &seen);
    out
}

/// The list's pages: a link to the one before and after, where there is one.
pub fn node_pager(network: &str, list: &ListPage) -> String {
    let base = list_path(network);
    let href = |page: usize| {
        let q = list.filters.query(page);
        if q.is_empty() {
            base.clone()
        } else {
            format!("{base}?{q}")
        }
    };
    let mut out = String::new();
    if list.page > 1 {
        out.push_str("<a rel=\"prev\" href=\"");
        out.push_str(&esc(&href(list.page - 1)));
        out.push_str("\">Previous page</a>");
    }
    out.push_str("<span>Page ");
    out.push_str(&esc(&count(list.page as u64)));
    out.push_str(" of ");
    out.push_str(&esc(&count(list.pages as u64)));
    out.push_str("</span>");
    if list.page < list.pages {
        out.push_str("<a rel=\"next\" href=\"");
        out.push_str(&esc(&href(list.page + 1)));
        out.push_str("\">Next page</a>");
    }
    out
}

/// A stretch of kept exports: one time, or the first and last, the date
/// once when both are on one UTC day: `2026-11-30 18:00 to 22:00 UTC`.
pub fn span_words(from: u64, to: u64) -> String {
    let start = datetime(from);
    let end = datetime(to);
    if from == to {
        start
    } else if start[..10] == end[..10] {
        format!("{} to {}", &start[..16], &end[11..])
    } else {
        format!("{} to {end}", &start[..16])
    }
}

/// One node's history, newest first.
pub fn node_history(view: &NodeView) -> String {
    let mut out = String::with_capacity(view.history.len() * 300);
    for e in &view.history {
        let Entry {
            seen,
            from,
            to,
            snapshots,
            ..
        } = e;
        out.push_str("<tr");
        if !seen {
            out.push_str(" class=\"missing\"");
        }
        out.push_str("><th scope=\"row\">");
        out.push_str(&esc(&span_words(*from, *to)));
        out.push_str("</th>");
        let cells: [(&str, String); 6] = if *seen {
            [
                ("", "Listed".into()),
                (" class=\"num\"", count(*snapshots as u64)),
                ("", e.user_agent.clone().unwrap_or_else(|| DASH.into())),
                (
                    " class=\"num\"",
                    e.protocol_version
                        .map_or_else(|| DASH.into(), |v| v.to_string()),
                ),
                ("", services_words(e.services)),
                (" class=\"num\"", height_words(e.height)),
            ]
        } else {
            [
                ("", "Not listed".into()),
                (" class=\"num\"", count(*snapshots as u64)),
                ("", String::new()),
                (" class=\"num\"", String::new()),
                ("", String::new()),
                (" class=\"num\"", String::new()),
            ]
        };
        for (class, text) in cells {
            out.push_str("<td");
            out.push_str(class);
            out.push('>');
            out.push_str(&esc(&text));
            out.push_str("</td>");
        }
        out.push_str("</tr>");
    }
    out
}

/// The list page's words.
pub fn list_slots(kept: bool, list: Option<&ListPage>, set: &mut impl FnMut(&'static str, String)) {
    let state = match list {
        _ if !kept => "none",
        None => "empty",
        Some(l) if l.t.is_none() => "empty",
        Some(l) if l.matched == 0 => "nomatch",
        Some(_) => "ready",
    };
    set("nl_state", state.into());
    if let Some(l) = list {
        // The list's own query, for links to the same list elsewhere.
        let q = l.filters.query(l.page);
        set("nl_query", if q.is_empty() { q } else { format!("?{q}") });
        set("nl_total", count(l.total as u64));
        set("nl_matched", count(l.matched as u64));
        set("nl_page", count(l.page as u64));
        set("nl_pages", count(l.pages as u64));
        if let Some(t) = l.t {
            set("nl_when", datetime(t));
        }
    }
}

/// A node's page words: from its row in the latest export, or, for a node
/// no longer in it, from the newest stretch it was listed in.
pub fn node_slots(kept: bool, view: Option<&NodeView>, set: &mut impl FnMut(&'static str, String)) {
    let state = match view {
        _ if !kept => "none",
        None => "unknown",
        Some(v) if v.current.is_some() => "current",
        Some(_) => "gone",
    };
    set("nd_state", state.into());
    let Some(v) = view else { return };
    set("nd_id", v.id.clone());
    set("nd_seen_in", count(v.seen_in as u64));
    set("nd_kept", count(v.kept as u64));
    if let Some(t) = v.first_seen {
        set("nd_first", datetime(t));
    }
    if let Some(t) = v.last_seen_in {
        set("nd_last_in", datetime(t));
    }
    if let Some(t) = v.t {
        set("nd_when", datetime(t));
    }
    let fallback = || {
        let e = v.history.iter().find(|e| e.seen);
        NodeRow {
            id: v.id.clone(),
            network: String::new(),
            port: String::new(),
            protocol_version: e.and_then(|e| e.protocol_version),
            user_agent: e.and_then(|e| e.user_agent.clone()),
            height: e.and_then(|e| e.height),
            services: e.and_then(|e| e.services),
            transport: None,
            v2_advertised: None,
            implementation: String::new(),
            confidence: None,
            asn: None,
            last_seen: None,
        }
    };
    let r = v.current.clone().unwrap_or_else(fallback);
    let or_dash = |s: &str| {
        if s.is_empty() {
            DASH.to_owned()
        } else {
            s.to_owned()
        }
    };
    set("nd_network", or_dash(&network_label(&r.network)));
    set(
        "nd_port",
        match r.port.as_str() {
            "default" => "The network’s default".into(),
            "other" => "Another".into(),
            _ => DASH.into(),
        },
    );
    set("nd_ua", r.user_agent.clone().unwrap_or_else(|| DASH.into()));
    set(
        "nd_version",
        r.protocol_version
            .map_or_else(|| DASH.into(), |p| p.to_string()),
    );
    set("nd_height", height_words(r.height));
    set("nd_services", services_words(r.services));
    set("nd_transport", transport_label(r.transport.as_deref()));
    set(
        "nd_v2adv",
        match r.v2_advertised {
            Some(true) => "Yes".into(),
            Some(false) => "No".into(),
            None => DASH.into(),
        },
    );
    set(
        "nd_impl",
        if r.implementation.is_empty() {
            DASH.into()
        } else {
            implementation_words(&r.implementation, r.confidence.as_deref())
        },
    );
    set("nd_asn", asn_words(r.asn.as_deref()));
    set("nd_last_seen", seen_words(v.t, r.last_seen));
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::config::SiteConfig;
    use crate::page::{Embedded, Values};

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../web/src/lib/nodes-vectors.json")).unwrap()
    }

    fn words(f: impl FnOnce(&mut dyn FnMut(&'static str, String))) -> Value {
        let mut out = serde_json::Map::new();
        f(&mut |k, v| {
            out.insert(k.to_owned(), Value::String(v));
        });
        Value::Object(out)
    }

    #[test]
    fn the_list_matches_the_frontends_vectors() {
        for case in vectors()["lists"].as_array().unwrap() {
            let network = case["network"].as_str().unwrap();
            let kept = case["kept"].as_bool().unwrap();
            let list: Option<ListPage> = serde_json::from_value(case["list"].clone()).unwrap();
            let filters = list.as_ref().map(|l| l.filters.clone()).unwrap_or_default();
            assert_eq!(node_filters(&filters), case["filters"], "{network}");
            if let Some(l) = &list {
                assert_eq!(node_rows(network, l), case["rows"], "{network}");
                assert_eq!(node_pager(network, l), case["pager"], "{network}");
            }
            let got = words(|set| list_slots(kept, list.as_ref(), &mut |k, v| set(k, v)));
            assert_eq!(got, case["slots"], "{network}");
            // The page writes the same, from what it embeds.
            let site = SiteConfig::default();
            let mut embedded = Embedded::new(network, vec![network], &site, None);
            embedded.history = kept;
            embedded.nodes = list;
            let t = crate::page::Template::parse(
                "<table>__SATD_node_rows__</table><form>__SATD_node_filters__</form>\
                 <nav>__SATD_node_pager__</nav><p>__SATD_nl_state__</p>",
                std::path::Path::new("t.html"),
            )
            .unwrap();
            let html = t.render(&Values::new(&embedded));
            let want = format!(
                "<table>{}</table><form>{}</form><nav>{}</nav><p>{}</p>",
                case["rows"].as_str().unwrap(),
                case["filters"].as_str().unwrap(),
                case["pager"].as_str().unwrap(),
                case["slots"]["nl_state"].as_str().unwrap()
            );
            assert_eq!(html, want, "{network}");
        }
    }

    #[test]
    fn a_node_matches_the_frontends_vectors() {
        for case in vectors()["nodes"].as_array().unwrap() {
            let kept = case["kept"].as_bool().unwrap();
            let view: Option<NodeView> = serde_json::from_value(case["view"].clone()).unwrap();
            if let Some(v) = &view {
                assert_eq!(node_history(v), case["history"], "{}", v.id);
            }
            let got = words(|set| node_slots(kept, view.as_ref(), &mut |k, v| set(k, v)));
            assert_eq!(got, case["slots"]);
        }
    }

    #[test]
    fn nothing_a_visitor_typed_becomes_markup() {
        let f =
            crate::nodes::Filters::parse("ua=%22%3E%3Cscript%3Ealert(1)%3C%2Fscript%3E&asn=x%22");
        let html = node_filters(&f);
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("value=\"&quot;&gt;&lt;script&gt;"), "{html}");
    }
}
