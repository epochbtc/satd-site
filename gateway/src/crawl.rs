//! The crawl's counts: what the network survey pages show.
//!
//! `getcrawlinfo` carries counts only, but the projection below still copies
//! each field by name, so whatever a later satd adds to the answer is not
//! served until this module names it. A node without the method (Bitcoin
//! Core, a satd before 0.8) is a state of its own, `unsupported`, not an
//! error: the rest of the site works as before.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::node::{Method, NodeClient, NodeError};

/// JSON-RPC's "method not found".
const METHOD_NOT_FOUND: i64 = -32601;

/// The families the survey's pages name, in the order they are drawn. A
/// family the node reports that is not here is counted under `other`.
pub const FAMILIES: [&str; 6] = ["core", "satd", "rbitcoin", "btcd", "bcoin", "libbitcoin"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CrawlState {
    /// The node has no `getcrawlinfo`.
    Unsupported,
    /// The crawl is not turned on (`-crawl`).
    Off,
    /// No session may start: see `held_by`.
    Held,
    /// A crawl task panicked; the node keeps running.
    Stopped,
    Running,
}

/// Why sessions are held, as the node names it. A reason this gateway does
/// not know is not passed on.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    InitialBlockDownload,
    Connect,
    NetworkInactive,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Reachable {
    pub total: u64,
    pub ipv4: u64,
    pub ipv6: u64,
    pub onion: u64,
}

/// The five transport classes add up to `reachable.total`;
/// `v2_advertised` is counted apart and overlaps them.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transport {
    pub v2_and_v1: u64,
    pub v2_only: u64,
    pub v2_unconfirmed: u64,
    pub v1_v2_untried: u64,
    pub v1_only: u64,
    pub v2_advertised: u64,
}

/// Every reachable address once: a family judged by behaviour, `unknown`,
/// a claim no row matched, a fake, or closed early. These add up to
/// `reachable.total`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Families {
    pub core: u64,
    pub satd: u64,
    pub rbitcoin: u64,
    pub btcd: u64,
    pub bcoin: u64,
    pub libbitcoin: u64,
    /// Families the node judged that this gateway does not name.
    pub other: u64,
    pub unknown: u64,
    pub claimed: u64,
    pub fake: u64,
    pub closed_early: u64,
}

impl Families {
    fn named_mut(&mut self, family: &str) -> &mut u64 {
        match family {
            "core" => &mut self.core,
            "satd" => &mut self.satd,
            "rbitcoin" => &mut self.rbitcoin,
            "btcd" => &mut self.btcd,
            "bcoin" => &mut self.bcoin,
            "libbitcoin" => &mut self.libbitcoin,
            "unknown" => &mut self.unknown,
            _ => &mut self.other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Crawl {
    /// When the node last answered `getcrawlinfo`, Unix seconds.
    pub fetched_at: u64,
    /// The node did not answer `getcrawlinfo` at its last ask, or did not
    /// answer at all: these counts are from `fetched_at`.
    pub stale: bool,
    pub state: CrawlState,
    pub held_by: Vec<HeldBy>,
    /// The window an address counts as reachable in, seconds.
    pub liveness_secs: u64,
    pub reachable: Reachable,
    pub transport: Transport,
    pub families: Families,
    /// Reachable addresses whose user agent names one family and whose
    /// handshake shows another.
    pub mismatches: u64,
    /// The reachable nodes per country, when the node has a country file
    /// (`-countryfile`); null without one, and on a node too old to count
    /// them.
    pub countries: Option<Countries>,
}

/// The reachable nodes per country: totals only. The node folds every
/// country with fewer nodes than its export's minimum into `other`, so no
/// count here singles out a handful of nodes. These add up to
/// `reachable.total`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Countries {
    /// Each country with its own count, most nodes first, then by code.
    pub by_country: Vec<CountryCount>,
    /// The countries under the node's minimum, together.
    pub other: u64,
    /// IPv4 and IPv6 nodes the country file has no country for.
    pub unknown: u64,
    /// Onion nodes, which have no country.
    pub onion: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CountryCount {
    /// An ISO 3166-1 alpha-2 code, uppercase.
    pub code: String,
    pub count: u64,
}

/// Whether `key` has the shape of an ISO 3166-1 alpha-2 code.
pub fn is_country_code(key: &str) -> bool {
    key.len() == 2 && key.bytes().all(|b| b.is_ascii_uppercase())
}

impl Countries {
    /// `getcrawlinfo`'s `countries`. A key that is neither a code nor one of
    /// the three named totals is counted under `other`, never served by
    /// its name.
    fn project(map: &Map<String, Value>) -> Result<Self, NodeError> {
        let mut out = Countries::default();
        for (key, n) in counts(map, "countries")? {
            let slot = match key.as_str() {
                "other" => &mut out.other,
                "unknown" => &mut out.unknown,
                "onion" => &mut out.onion,
                code if is_country_code(code) => {
                    out.by_country.push(CountryCount {
                        code: code.to_owned(),
                        count: n,
                    });
                    continue;
                }
                _ => &mut out.other,
            };
            *slot = slot.saturating_add(n);
        }
        out.by_country
            .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.code.cmp(&b.code)));
        Ok(out)
    }
}

fn malformed(what: impl std::fmt::Display) -> NodeError {
    NodeError::Malformed(format!("getcrawlinfo: {what}"))
}

fn object<'a>(value: &'a Value, name: &str) -> Result<&'a Map<String, Value>, NodeError> {
    value
        .get(name)
        .and_then(Value::as_object)
        .ok_or_else(|| malformed(format_args!("{name} is not an object")))
}

fn count(value: &Value, path: &str) -> Result<u64, NodeError> {
    value
        .as_u64()
        .ok_or_else(|| malformed(format_args!("{path} is not a count")))
}

fn count_at(value: &Value, name: &str, path: &str) -> Result<u64, NodeError> {
    count(
        value
            .get(name)
            .ok_or_else(|| malformed(format_args!("no {path}")))?,
        path,
    )
}

/// `{"<key>": {"count": n, "share": x}, ...}`: each key's count.
fn counts(map: &Map<String, Value>, of: &str) -> Result<Vec<(String, u64)>, NodeError> {
    map.iter()
        .map(|(k, v)| Ok((k.clone(), count_at(v, "count", &format!("{of}.{k}.count"))?)))
        .collect()
}

impl Crawl {
    /// What is served for a node without the method.
    pub fn unsupported(fetched_at: u64) -> Self {
        Self {
            fetched_at,
            stale: false,
            state: CrawlState::Unsupported,
            held_by: Vec::new(),
            liveness_secs: 0,
            reachable: Reachable::default(),
            transport: Transport::default(),
            families: Families::default(),
            mismatches: 0,
            countries: None,
        }
    }

    pub fn project(info: &Value, fetched_at: u64) -> Result<Self, NodeError> {
        let state = match info.get("state").and_then(Value::as_str) {
            Some("off") => CrawlState::Off,
            Some("held") => CrawlState::Held,
            Some("stopped") => CrawlState::Stopped,
            Some("running") => CrawlState::Running,
            Some(other) => return Err(malformed(format_args!("unknown state {other:?}"))),
            None => return Err(malformed("no state")),
        };
        if state == CrawlState::Off {
            // Off, every count is zero and the limits are not in force.
            return Ok(Self {
                state,
                ..Self::unsupported(fetched_at)
            });
        }
        let held_by = info
            .get("held_by")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("held_by is not a list"))?
            .iter()
            .filter_map(|r| match r.as_str()? {
                "initial_block_download" => Some(HeldBy::InitialBlockDownload),
                "connect" => Some(HeldBy::Connect),
                "network_inactive" => Some(HeldBy::NetworkInactive),
                _ => None,
            })
            .collect();
        let limits = object(info, "limits")?;
        let liveness_secs = count_at(
            &Value::Object(limits.clone()),
            "liveness",
            "limits.liveness",
        )?;

        let reach = Value::Object(object(info, "reachable")?.clone());
        let reachable = Reachable {
            total: count_at(&reach, "total", "reachable.total")?,
            ipv4: count_at(&reach, "ipv4", "reachable.ipv4")?,
            ipv6: count_at(&reach, "ipv6", "reachable.ipv6")?,
            onion: count_at(&reach, "onion", "reachable.onion")?,
        };

        let tr = Value::Object(object(info, "transport")?.clone());
        let class = |name: &str| -> Result<u64, NodeError> {
            let entry = tr
                .get(name)
                .ok_or_else(|| malformed(format_args!("no transport.{name}")))?;
            count_at(entry, "count", &format!("transport.{name}.count"))
        };
        let transport = Transport {
            v2_and_v1: class("v2_and_v1")?,
            v2_only: class("v2_only")?,
            v2_unconfirmed: class("v2_unconfirmed")?,
            v1_v2_untried: class("v1_v2_untried")?,
            v1_only: class("v1_only")?,
            v2_advertised: class("v2_advertised")?,
        };

        let mut families = Families::default();
        // The node's counts are added up here, and saturate: they come from
        // outside, and a sum must not wrap or panic whatever it says.
        for (family, n) in counts(object(info, "families")?, "families")? {
            let slot = families.named_mut(&family);
            *slot = slot.saturating_add(n);
        }
        let total = |of: &str| -> Result<u64, NodeError> {
            Ok(counts(object(info, of)?, of)?
                .iter()
                .fold(0u64, |sum, (_, n)| sum.saturating_add(*n)))
        };
        // Per claimed family on the node; one total each here.
        families.claimed = total("claimed")?;
        families.fake = total("fake")?;
        let closed = Value::Object(object(info, "closed_early")?.clone());
        families.closed_early = count_at(&closed, "count", "closed_early.count")?;
        // Null without a country file; absent on a satd before country
        // totals. Either way there is nothing to show.
        let countries = match info.get("countries") {
            None | Some(Value::Null) => None,
            Some(Value::Object(map)) => Some(Countries::project(map)?),
            Some(_) => return Err(malformed("countries is not an object")),
        };

        Ok(Self {
            fetched_at,
            stale: false,
            state,
            held_by,
            liveness_secs,
            reachable,
            transport,
            families,
            mismatches: count_at(info, "mismatches", "mismatches")?,
            countries,
        })
    }

    pub async fn fetch(client: &NodeClient, now: u64) -> Result<Self, NodeError> {
        match client.call(Method::GetCrawlInfo).await {
            Ok(info) => Self::project(&info, now),
            Err(NodeError::Rpc {
                code: METHOD_NOT_FOUND,
                ..
            }) => Ok(Self::unsupported(now)),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// `getcrawlinfo` as the manual shows it, with a family this gateway
    /// does not name and fields it does not serve.
    pub(crate) fn info() -> Value {
        json!({
            "enabled": true, "state": "running", "held_by": [], "stopped_by": null,
            "started": true, "peersurvey_superseded": false,
            "limits": {"concurrency": 32, "tor_concurrency": 8, "rate": 10,
                       "liveness": 7200, "max_age": 432000, "probes": true,
                       "networks": ["ipv4", "ipv6", "onion"], "bind": false},
            "proxy": {"set": true, "failures": 3},
            "book": {"entries": 61234, "max_entries": 250000,
                     "learned": {"ipv4": 41000}, "ever_reached": {"ipv4": 14000}},
            "reachable": {"total": 21000, "ipv4": 12500, "ipv6": 2600, "onion": 5900},
            "transport": {"v2_and_v1": {"count": 9000, "share": 0.4286},
                          "v1_only": {"count": 1500, "share": 0.0714},
                          "v1_v2_untried": {"count": 10000, "share": 0.4762},
                          "v2_only": {"count": 40, "share": 0.0019},
                          "v2_unconfirmed": {"count": 460, "share": 0.0219},
                          "v2_advertised": {"count": 9400, "share": 0.4476}},
            "families": {"core": {"count": 19000, "share": 0.9},
                         "satd": {"count": 300, "share": 0.01},
                         "knotsnext": {"count": 50, "share": 0.002},
                         "unknown": {"count": 100, "share": 0.0048}},
            "claimed": {"core": {"count": 350, "share": 0.0167},
                        "btcd": {"count": 10, "share": 0.0005}},
            "fake": {"core": {"count": 140, "share": 0.0067}},
            "closed_early": {"count": 100, "share": 0.0048},
            "mismatches": 12,
            "retries": {"pending": 60, "exhausted": 14},
            "countries": {"DE": {"count": 4100, "share": 0.1952}},
            "sessions": {"reached": 50213, "unreached": 140022,
                         "in_flight": {"clearnet": 31, "tor": 8}},
            "totals": {"totalbytessent": 81234567, "totalbytesrecv": 912345678}
        })
    }

    #[test]
    fn projection_copies_named_counts_only() {
        let crawl = Crawl::project(&info(), 7).unwrap();
        assert_eq!(crawl.state, CrawlState::Running);
        assert_eq!(crawl.liveness_secs, 7200);
        assert_eq!(crawl.reachable.total, 21000);
        assert_eq!(crawl.reachable.onion, 5900);
        assert_eq!(crawl.transport.v1_v2_untried, 10000);
        assert_eq!(crawl.transport.v2_advertised, 9400);
        assert_eq!(crawl.families.core, 19000);
        // A family this gateway does not name is counted, under other.
        assert_eq!(crawl.families.other, 50);
        assert_eq!(crawl.families.claimed, 360);
        assert_eq!(crawl.families.fake, 140);
        assert_eq!(crawl.families.closed_early, 100);
        assert_eq!(crawl.mismatches, 12);
        let countries = crawl.countries.as_ref().unwrap();
        assert_eq!(
            countries.by_country,
            [CountryCount {
                code: "DE".into(),
                count: 4100
            }]
        );
        let served = serde_json::to_string(&crawl).unwrap();
        for absent in [
            "knotsnext",
            "proxy",
            "failures",
            "book",
            "sessions",
            "totalbytes",
            "retries",
            "concurrency",
            "share",
        ] {
            assert!(!served.contains(absent), "{absent} in {served}");
        }
    }

    #[test]
    fn countries_are_codes_and_three_named_totals() {
        let mut i = info();
        i["countries"] = json!({
            "US": {"count": 3900, "share": 0.18}, "DE": {"count": 4100, "share": 0.19},
            "FR": {"count": 3900, "share": 0.18},
            "other": {"count": 310, "share": 0.01}, "unknown": {"count": 20, "share": 0.001},
            "onion": {"count": 5900, "share": 0.28},
            // Not a code: counted under other, never served by its name.
            "de": {"count": 1, "share": 0.0}, "USA": {"count": 2, "share": 0.0},
            "198.51.100.23": {"count": 3, "share": 0.0}
        });
        let c = Crawl::project(&i, 7).unwrap().countries.unwrap();
        let codes: Vec<_> = c.by_country.iter().map(|c| c.code.as_str()).collect();
        assert_eq!(codes, ["DE", "FR", "US"]);
        assert_eq!((c.other, c.unknown, c.onion), (316, 20, 5900));
        let served = serde_json::to_string(&c).unwrap();
        for absent in ["198.51.100.23", "USA", "\"de\"", "share"] {
            assert!(!served.contains(absent), "{absent} in {served}");
        }
        // No country file: null. A satd before country totals: no key.
        i["countries"] = json!(null);
        assert_eq!(Crawl::project(&i, 7).unwrap().countries, None);
        i.as_object_mut().unwrap().remove("countries");
        assert_eq!(Crawl::project(&i, 7).unwrap().countries, None);
        i["countries"] = json!({"DE": {"count": "many"}});
        assert!(Crawl::project(&i, 7).is_err());
        i["countries"] = json!([1]);
        assert!(Crawl::project(&i, 7).is_err());
    }

    #[test]
    fn a_crawl_that_is_off_serves_zeros() {
        // Off, the node answers zeros and its limits; nothing is copied.
        let mut off = info();
        off["state"] = json!("off");
        off["enabled"] = json!(false);
        let crawl = Crawl::project(&off, 7).unwrap();
        assert_eq!(crawl.state, CrawlState::Off);
        assert_eq!(crawl.reachable, Reachable::default());
        assert_eq!(crawl.liveness_secs, 0);
    }

    #[test]
    fn held_reasons_are_the_known_ones_only() {
        let mut held = info();
        held["state"] = json!("held");
        held["held_by"] = json!(["initial_block_download", "something new", "connect"]);
        let crawl = Crawl::project(&held, 7).unwrap();
        assert_eq!(crawl.state, CrawlState::Held);
        assert_eq!(
            crawl.held_by,
            [HeldBy::InitialBlockDownload, HeldBy::Connect]
        );
    }

    #[test]
    fn a_missing_or_odd_count_is_an_error_not_a_zero() {
        for (path, bad) in [
            ("/reachable/total", json!(null)),
            ("/transport/v1_only/count", json!(-1)),
            ("/families/core/count", json!("19000")),
            ("/closed_early/count", json!(1.5)),
            ("/state", json!("dancing")),
        ] {
            let mut i = info();
            *i.pointer_mut(path).unwrap() = bad;
            let e = Crawl::project(&i, 7).unwrap_err();
            assert!(matches!(e, NodeError::Malformed(_)), "{path}: {e}");
        }
        let mut i = info();
        i.as_object_mut().unwrap().remove("mismatches");
        assert!(Crawl::project(&i, 7).is_err());
    }

    #[test]
    fn sums_of_the_nodes_counts_saturate() {
        let mut i = info();
        i["families"] = json!({"x": {"count": u64::MAX}, "y": {"count": u64::MAX}});
        i["claimed"] = json!({"core": {"count": u64::MAX}, "btcd": {"count": 2}});
        let crawl = Crawl::project(&i, 7).unwrap();
        assert_eq!(crawl.families.other, u64::MAX);
        assert_eq!(crawl.families.claimed, u64::MAX);
    }
}
