//! The survey's countries page: the crawl's per-country totals as table
//! rows, and the words around them.
//!
//! The node counts countries itself, from its country file, and folds every
//! country under its export's minimum into `other` (`crate::crawl`), so a
//! row here never stands for a handful of nodes. Nothing finer than a
//! country exists anywhere in the gateway, and no node is given one.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::crawl::{Countries, Crawl, CrawlState};
use crate::page::{bar, count, datetime, escape_html, percent};

/// The marker the table's rows are written at: markup, every value in it
/// escaped. Countries listed run to a hundred or so.
pub const COUNTRY_ROWS: &str = "country_rows";

/// The page's text markers.
pub const SLOTS: &[&str] = &[
    // `none` before the crawl has answered; `off` when it does not count
    // (unsupported, off); `nofile` when the node has no country file;
    // `ready` with totals.
    "co_state",
    "co_fetched",
    "co_total",
    // How many countries have a row of their own.
    "co_listed",
    "co_other",
    "co_other_pct",
    "co_other_bar",
    "co_unknown",
    "co_unknown_pct",
    "co_unknown_bar",
    "co_onion",
    "co_onion_pct",
    "co_onion_bar",
];

/// English names by ISO 3166-1 alpha-2 code: the frontend's own list
/// (`web/src/lib/countries.json`, written by `web/scripts/make-countries.js`
/// from CLDR's names), so a page reads the same before and after its script
/// runs.
fn names() -> &'static HashMap<String, String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        serde_json::from_str(include_str!("../../web/src/lib/countries.json"))
            .expect("web/src/lib/countries.json is a map of codes to names")
    })
}

/// A country's name, or its code when the list has no name for it.
pub fn name(code: &str) -> &str {
    names().get(code).map_or(code, String::as_str)
}

/// The table's rows, most nodes first: the country (its name, then its
/// code), the count, its share of the reachable total, and a bar. The
/// frontend writes the same markup (`web/src/lib/countries.js`); both are
/// tested against `web/src/lib/countries-vectors.json`.
pub fn country_rows(countries: &Countries, total: u64) -> String {
    let mut out = String::with_capacity(countries.by_country.len() * 360);
    for c in &countries.by_country {
        out.push_str("<tr><th scope=\"row\">");
        escape_html(name(&c.code), &mut out);
        out.push_str(" <span class=\"cc\">");
        escape_html(&c.code, &mut out);
        out.push_str("</span></th><td class=\"num\">");
        escape_html(&count(c.count), &mut out);
        out.push_str("</td><td class=\"share\">");
        escape_html(&percent(c.count, total), &mut out);
        out.push_str(
            "</td><td class=\"bar\" aria-hidden=\"true\"><svg width=\"100%\" height=\"6\" \
             focusable=\"false\"><rect class=\"track\" x=\"0\" y=\"2.5\" width=\"100%\" \
             height=\"1\"></rect><rect class=\"fill\" x=\"0\" y=\"0\" width=\"",
        );
        escape_html(&bar(c.count, total), &mut out);
        out.push_str("\" height=\"6\" rx=\"3\"></rect></svg></td></tr>");
    }
    out
}

/// The page's words, under [`SLOTS`]' names, and its rows.
pub fn values(crawl: Option<&Crawl>, set: &mut impl FnMut(&'static str, String)) -> String {
    let Some(c) = crawl else {
        set("co_state", "none".into());
        return String::new();
    };
    set("co_fetched", datetime(c.fetched_at));
    if matches!(c.state, CrawlState::Unsupported | CrawlState::Off) {
        set("co_state", "off".into());
        return String::new();
    }
    let Some(countries) = &c.countries else {
        set("co_state", "nofile".into());
        return String::new();
    };
    set("co_state", "ready".into());
    let total = c.reachable.total;
    set("co_total", count(total));
    set("co_listed", count(countries.by_country.len() as u64));
    for (name, n) in [
        ("co_other", countries.other),
        ("co_unknown", countries.unknown),
        ("co_onion", countries.onion),
    ] {
        set(slot(name, ""), count(n));
        set(slot(name, "_pct"), percent(n, total));
        set(slot(name, "_bar"), bar(n, total));
    }
    country_rows(countries, total)
}

fn slot(name: &str, suffix: &str) -> &'static str {
    let full = format!("{name}{suffix}");
    SLOTS
        .iter()
        .find(|s| **s == full)
        .unwrap_or_else(|| panic!("no slot {full}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawl::CountryCount;
    use serde_json::Value;

    #[test]
    fn rows_and_words_match_the_frontends_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../../web/src/lib/countries-vectors.json")).unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let crawl: Option<Crawl> = serde_json::from_value(case["crawl"].clone()).unwrap();
            let mut text = HashMap::new();
            let rows = values(crawl.as_ref(), &mut |k, v| {
                text.insert(k, v);
            });
            let name = case["name"].as_str().unwrap();
            assert_eq!(rows, case["rows"], "{name}");
            for slot in SLOTS {
                assert_eq!(
                    text.get(slot).map_or("", String::as_str),
                    case["slots"][*slot].as_str().unwrap_or(""),
                    "{name} {slot}"
                );
            }
        }
    }

    #[test]
    fn every_code_has_a_name_and_an_unknown_code_shows_itself() {
        assert_eq!(name("DE"), "Germany");
        assert_eq!(name("US"), "United States");
        assert_eq!(name("QZ"), "QZ");
        assert!(names().len() >= 240, "{}", names().len());
        assert!(names().keys().all(|k| crate::crawl::is_country_code(k)));
    }

    #[test]
    fn a_value_in_a_row_is_escaped() {
        // A code is checked to be two capitals before it gets here; the
        // markup is escaped all the same.
        let c = Countries {
            by_country: vec![CountryCount {
                code: "<b".into(),
                count: 1,
            }],
            ..Default::default()
        };
        let rows = country_rows(&c, 1);
        assert!(rows.contains("&lt;b"), "{rows}");
        assert!(!rows.contains("<b"), "{rows}");
    }
}
