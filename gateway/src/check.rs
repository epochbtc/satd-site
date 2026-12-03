//! "Is my node counted?": the survey's check form.
//!
//! A visitor gives an address; the gateway asks the node to check it
//! (`checkcrawlnode address requester`), naming as the requester the
//! visitor's own address as the gateway saw it: the socket's peer, or a
//! trusted proxy's `X-Forwarded-For` ([`crate::http::client_addr`]), never
//! anything the visitor wrote. The node gives the crawl book's record of the
//! address, and its node ID, only when that requester is the address's own
//! IP; for anything else (another IP, an onion) it dials and reports what
//! the dial saw, and reads nothing from its book.
//!
//! What the node answers is projected field by field. The address is shown
//! back to the visitor who gave it, in the page that answers their form and
//! nowhere else: it is not logged, not kept, and not cached.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::breakdown::user_agent_name;
use crate::crawl::FAMILIES;
use crate::history::is_node_id;
use crate::node::NodeError;
use crate::page::{count, datetime, duration, family_name};

/// The longest address accepted: an IPv6 address in brackets with a port,
/// or a v3 onion with one, fits well inside.
pub const ADDRESS_MAX: usize = 100;

/// The most a form's body may hold, in bytes.
pub const BODY_MAX: usize = 2048;

/// The page's text markers.
pub const SLOTS: &[&str] = &[
    // Whether this site offers the check for the network: `yes` or `no`.
    "ck_offered",
    // `none` (no check asked), `answer` or `refused`.
    "ck_state",
    // Why a check was refused: a [`Refusal`]'s name.
    "ck_reason",
    // A refusal's "try again in", as words.
    "ck_retry",
    // The address as given, shown back to the visitor who gave it.
    "ck_address",
    "ck_network",
    "ck_own",
    "ck_reachable",
    "ck_transport",
    "ck_v2adv",
    "ck_family",
    "ck_confidence",
    // `none` (not the visitor's own address: the book is not read),
    // `missing` (own, but the book holds no record), or `present`.
    "ck_record",
    "ck_id",
    // `yes` when the record has an ID to link to.
    "ck_has_id",
    "ck_counted",
    "ck_last_reachable",
    "ck_last_dialled",
    "ck_rec_transport",
    "ck_rec_family",
    "ck_rec_confidence",
    "ck_rec_ua",
    "ck_rec_height",
];

/// Why no answer came. Each is shown as a sentence on the page.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Not an IP address, `ip:port` or onion.
    Invalid,
    /// This site holds no check token for the network.
    NotOffered,
    /// The form came from another site.
    CrossSite,
    /// This site's own limit for the visitor.
    Limited,
    /// The node checked this IP (or onion) less than ten minutes ago.
    TooSoon,
    /// The node is checking as many addresses as it will at once.
    Busy,
    /// The node's crawl is off, held or stopped.
    NotRunning,
    /// The crawl does not dial the address: not public, a network it does
    /// not dial, a port Core never dials, banned, or the node's own.
    NotDialled,
    /// The way out to the address failed: nothing is known of it.
    DialFailed,
    /// The node could not be reached, or refused in a way not listed.
    Unavailable,
}

impl Refusal {
    pub fn name(self) -> &'static str {
        match self {
            Refusal::Invalid => "invalid",
            Refusal::NotOffered => "not_offered",
            Refusal::CrossSite => "cross_site",
            Refusal::Limited => "limited",
            Refusal::TooSoon => "too_soon",
            Refusal::Busy => "busy",
            Refusal::NotRunning => "not_running",
            Refusal::NotDialled => "not_dialled",
            Refusal::DialFailed => "dial_failed",
            Refusal::Unavailable => "unavailable",
        }
    }
}

/// What one dial saw.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Dial {
    pub reachable: bool,
    /// `v2`, `v1`, or none when unreached.
    pub transport: Option<String>,
    pub v2_advertised: bool,
    /// A family this site names, `other`, or none when not told apart.
    pub family: Option<String>,
    /// `high` or `low`, when the dial matched a family.
    pub confidence: Option<String>,
}

/// The crawl book's record of the visitor's own address.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Record {
    /// The node ID the keyed export lists the address under; none when the
    /// crawl keeps no files.
    pub id: Option<String>,
    /// Whether the address is in the reachable set an export lists now.
    pub counted: bool,
    pub last_reachable: Option<u64>,
    pub last_dialled: Option<u64>,
    /// One of the five transport classes, as the export names them.
    pub transport: Option<String>,
    pub family: Option<String>,
    pub confidence: Option<String>,
    /// Name and version: the comment is dropped, as everywhere on the site.
    pub user_agent: Option<String>,
    pub height: Option<u64>,
}

/// The node's answer, projected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Answer {
    /// `ipv4`, `ipv6` or `onion`.
    pub network: String,
    /// Whether the address is on the visitor's own IP.
    pub own: bool,
    pub check: Dial,
    /// Only for the visitor's own address; none when the book holds no
    /// record of it.
    pub record: Option<Record>,
}

/// One check, as the page that answers the form shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckView {
    /// The address as given (trimmed), shown back to the one who gave it.
    pub address: String,
    pub answer: Option<Answer>,
    pub refusal: Option<Refusal>,
    /// For [`Refusal::TooSoon`] and [`Refusal::Limited`].
    pub retry_after_secs: Option<u64>,
}

impl CheckView {
    pub fn refused(address: &str, refusal: Refusal, retry_after_secs: Option<u64>) -> Self {
        Self {
            address: address.to_owned(),
            answer: None,
            refusal: Some(refusal),
            retry_after_secs,
        }
    }
}

/// The address field of an urlencoded form body: trimmed, or none when the
/// form has no such field.
pub fn form_address(body: &[u8]) -> Option<String> {
    form_urlencoded::parse(body)
        .find(|(k, _)| k == "address")
        .map(|(_, v)| v.trim().to_owned())
}

/// Whether `address` could be an address the node parses: short, and made
/// only of what an IP address, a port, brackets and an onion use. The node
/// judges the rest. Anything else is refused here, unasked, and shown back
/// escaped.
pub fn plausible(address: &str) -> bool {
    !address.is_empty()
        && address.len() <= ADDRESS_MAX
        && address
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'[' | b']'))
}

fn word(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).map(str::to_owned)
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// A family this site names, `other` for any other the node judged, and
/// none for "not told apart".
fn family(value: &Value) -> Option<String> {
    match value.get("family").and_then(Value::as_str) {
        None | Some("unknown") => None,
        Some(f) if FAMILIES.contains(&f) => Some(f.to_owned()),
        Some(_) => Some("other".into()),
    }
}

/// The confidence a fingerprint (`core/high`) carries, when it is one of
/// the two the survey shows.
fn confidence(value: &Value) -> Option<String> {
    let fp = value.get("fingerprint").and_then(Value::as_str)?;
    match fp.rsplit_once('/') {
        Some((_, c @ ("high" | "low"))) => Some(c.to_owned()),
        _ => None,
    }
}

const CLASSES: [&str; 5] = [
    "v2_and_v1",
    "v2_only",
    "v2_unconfirmed",
    "v1_v2_untried",
    "v1_only",
];

impl Answer {
    /// The node's answer, field by field. Its `address` is not copied: the
    /// page shows the address the visitor gave.
    pub fn project(answer: &Value) -> Result<Self, NodeError> {
        let malformed = |m: &str| NodeError::Malformed(format!("checkcrawlnode: {m}"));
        let network = match answer.get("network").and_then(Value::as_str) {
            Some(n @ ("ipv4" | "ipv6" | "onion")) => n.to_owned(),
            _ => return Err(malformed("no known network")),
        };
        let own = flag(answer, "own");
        let check = answer
            .get("check")
            .filter(|c| c.is_object())
            .ok_or_else(|| malformed("no check"))?;
        let dial = Dial {
            reachable: flag(check, "reachable"),
            transport: word(check, "transport").filter(|t| t == "v2" || t == "v1"),
            v2_advertised: flag(check, "v2_advertised"),
            family: family(check),
            confidence: confidence(check),
        };
        // The book is read only for the visitor's own address: a record on
        // any other answer is not shown, whatever the node sent.
        let record = match answer.get("record") {
            Some(r) if own && r.is_object() => Some(Record {
                id: word(r, "id").filter(|id| is_node_id(id)),
                counted: flag(r, "counted"),
                last_reachable: r.get("last_reachable").and_then(Value::as_u64),
                last_dialled: r.get("last_dialled").and_then(Value::as_u64),
                transport: word(r, "transport").filter(|t| CLASSES.contains(&t.as_str())),
                family: family(r),
                confidence: confidence(r),
                user_agent: word(r, "user_agent")
                    .map(|ua| user_agent_name(&ua))
                    .filter(|ua| !ua.is_empty()),
                height: r.get("height").and_then(Value::as_u64),
            }),
            _ => None,
        };
        Ok(Self {
            network,
            own,
            check: dial,
            record,
        })
    }
}

/// The JSON-RPC codes the node answers a refused check with.
const INVALID_PARAMETER: i64 = -8;
const METHOD_NOT_FOUND: i64 = -32601;
/// satd's "the token lacks the capability".
const FORBIDDEN: i64 = -32004;

/// Why the node refused a check, from its error. The node's message is
/// read for its kind only and never shown or logged.
pub fn refusal(error: &NodeError) -> (Refusal, Option<u64>) {
    match error {
        NodeError::Rpc {
            code,
            message,
            data,
        } => {
            if let Some(secs) = data
                .as_ref()
                .and_then(|d| d.get("retry_after_secs"))
                .and_then(Value::as_u64)
            {
                return (Refusal::TooSoon, Some(secs));
            }
            let m = message.to_ascii_lowercase();
            let kind = match *code {
                INVALID_PARAMETER => Refusal::Invalid,
                METHOD_NOT_FOUND | FORBIDDEN => Refusal::NotOffered,
                _ if m.contains("busy") || m.contains("under way") => Refusal::Busy,
                _ if m.contains("does not dial") => Refusal::NotDialled,
                _ if m.contains("crawl is off")
                    || m.contains("has stopped")
                    || m.contains("is held") =>
                {
                    Refusal::NotRunning
                }
                _ if m.contains("failed the dial") || m.contains("proxy") => Refusal::DialFailed,
                _ => Refusal::Unavailable,
            };
            (kind, None)
        }
        NodeError::Http(401 | 403) => (Refusal::NotOffered, None),
        // The node's limit for the check token, or its work queue full.
        NodeError::Limited { retry_after } => {
            (Refusal::Busy, retry_after.map(|d| d.as_secs().max(1)))
        }
        _ => (Refusal::Unavailable, None),
    }
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}

fn transport_word(t: Option<&str>) -> String {
    match t {
        Some("v2") => "v2 (BIP 324)",
        Some("v1") => "v1",
        Some("v2_and_v1") => "v2 and v1",
        Some("v2_only") => "v2 only",
        Some("v2_unconfirmed") => "v2, not yet confirmed",
        Some("v1_v2_untried") => "v1; v2 not tried",
        Some("v1_only") => "v1 only",
        _ => "none",
    }
    .into()
}

fn family_word(f: Option<&str>) -> String {
    f.map_or_else(|| "Not told apart".into(), family_name)
}

fn network_word(n: &str) -> String {
    match n {
        "ipv4" => "IPv4",
        "ipv6" => "IPv6",
        "onion" => "Onion",
        _ => "",
    }
    .into()
}

fn when(t: Option<u64>) -> String {
    t.map_or_else(|| "never".into(), datetime)
}

/// The page's words, under [`SLOTS`]' names.
pub fn values(offered: bool, view: Option<&CheckView>, set: &mut impl FnMut(&'static str, String)) {
    set("ck_offered", yes_no(offered));
    let Some(v) = view else {
        set("ck_state", "none".into());
        return;
    };
    set("ck_address", v.address.clone());
    if let Some(r) = v.refusal {
        set("ck_state", "refused".into());
        set("ck_reason", r.name().into());
        if let Some(secs) = v.retry_after_secs {
            set("ck_retry", duration(secs.max(60)));
        }
        return;
    }
    let Some(a) = &v.answer else {
        set("ck_state", "none".into());
        return;
    };
    set("ck_state", "answer".into());
    set("ck_network", network_word(&a.network));
    set("ck_own", yes_no(a.own));
    set("ck_reachable", yes_no(a.check.reachable));
    set("ck_transport", transport_word(a.check.transport.as_deref()));
    set("ck_v2adv", yes_no(a.check.v2_advertised));
    set("ck_family", family_word(a.check.family.as_deref()));
    set(
        "ck_confidence",
        a.check.confidence.clone().unwrap_or_default(),
    );
    let record = match (&a.record, a.own) {
        (_, false) => "none",
        (None, true) => "missing",
        (Some(_), true) => "present",
    };
    set("ck_record", record.into());
    if let (Some(r), true) = (&a.record, a.own) {
        set("ck_has_id", yes_no(r.id.is_some()));
        set("ck_id", r.id.clone().unwrap_or_default());
        set("ck_counted", yes_no(r.counted));
        set("ck_last_reachable", when(r.last_reachable));
        set("ck_last_dialled", when(r.last_dialled));
        set("ck_rec_transport", transport_word(r.transport.as_deref()));
        set("ck_rec_family", family_word(r.family.as_deref()));
        set(
            "ck_rec_confidence",
            r.confidence.clone().unwrap_or_default(),
        );
        set(
            "ck_rec_ua",
            r.user_agent.clone().unwrap_or_else(|| "none".into()),
        );
        set(
            "ck_rec_height",
            r.height.map_or_else(|| "none".into(), count),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn own_answer() -> Value {
        json!({
            "address": "192.0.2.7:8333", "network": "ipv4", "own": true,
            "check": {"reachable": true, "transport": "v2", "v2_advertised": true,
                      "family": "core", "fingerprint": "core/high", "extra": 1},
            "record": {"id": "3f0c00112233445566778899aabbccdd", "counted": true,
                       "last_reachable": 1795000000, "last_dialled": 1795000060,
                       "transport": "v2_and_v1", "family": "core", "fingerprint": "core/high",
                       "user_agent": "/Satoshi:32.1.0(my home node)/", "height": 925000,
                       "address": "192.0.2.7"}
        })
    }

    #[test]
    fn an_own_answer_is_projected_field_by_field() {
        let a = Answer::project(&own_answer()).unwrap();
        assert_eq!(a.network, "ipv4");
        assert!(a.own);
        assert_eq!(a.check.transport.as_deref(), Some("v2"));
        assert_eq!(a.check.confidence.as_deref(), Some("high"));
        let r = a.record.as_ref().unwrap();
        assert_eq!(r.id.as_deref(), Some("3f0c00112233445566778899aabbccdd"));
        // The comment, where an operator writes what they like, is dropped.
        assert_eq!(r.user_agent.as_deref(), Some("/Satoshi:32.1.0/"));
        let served = serde_json::to_string(&a).unwrap();
        for absent in ["192.0.2.7", "extra", "fingerprint", "my home node"] {
            assert!(!served.contains(absent), "{absent} in {served}");
        }
    }

    #[test]
    fn a_record_is_shown_only_for_the_visitors_own_address() {
        let mut other = own_answer();
        other["own"] = json!(false);
        assert_eq!(Answer::project(&other).unwrap().record, None);
        let mut text = HashMap::new();
        let view = CheckView {
            address: "192.0.2.7".into(),
            answer: Some(Answer::project(&other).unwrap()),
            refusal: None,
            retry_after_secs: None,
        };
        values(true, Some(&view), &mut |k, v| {
            text.insert(k, v);
        });
        assert_eq!(text["ck_record"], "none");
        assert!(!text.contains_key("ck_id"));
    }

    #[test]
    fn an_odd_value_is_dropped_not_shown() {
        let mut odd = own_answer();
        odd["record"]["id"] = json!("<script>");
        odd["record"]["transport"] = json!("v3");
        odd["check"]["transport"] = json!("carrier pigeon");
        odd["check"]["family"] = json!("knotsnext");
        let a = Answer::project(&odd).unwrap();
        assert_eq!(a.record.as_ref().unwrap().id, None);
        assert_eq!(a.record.as_ref().unwrap().transport, None);
        assert_eq!(a.check.transport, None);
        assert_eq!(a.check.family.as_deref(), Some("other"));
        odd["network"] = json!("i2p");
        assert!(Answer::project(&odd).is_err());
    }

    #[test]
    fn a_refusal_is_read_for_its_kind() {
        let rpc = |code, message: &str, data| NodeError::Rpc {
            code,
            message: message.into(),
            data,
        };
        let cases = [
            (
                rpc(-8, "not an IP address, ip:port or onion", None),
                Refusal::Invalid,
            ),
            (
                rpc(-1, "The check is busy (4 in flight): try again later", None),
                Refusal::Busy,
            ),
            (
                rpc(
                    -1,
                    "The crawl does not dial this address (not public, ...)",
                    None,
                ),
                Refusal::NotDialled,
            ),
            (
                rpc(-1, "The crawl is off (-crawl)", None),
                Refusal::NotRunning,
            ),
            (
                rpc(-1, "The crawl is held (connect): no check dials now", None),
                Refusal::NotRunning,
            ),
            (
                rpc(
                    -1,
                    "The crawl proxy failed the dial: nothing is known of the address, try again later",
                    None,
                ),
                Refusal::DialFailed,
            ),
            (
                rpc(-32004, "method checkcrawlnode requires crawl:check", None),
                Refusal::NotOffered,
            ),
            (rpc(-32601, "Method not found", None), Refusal::NotOffered),
            (rpc(-1, "something new", None), Refusal::Unavailable),
            (NodeError::Http(403), Refusal::NotOffered),
            (NodeError::Transport("refused".into()), Refusal::Unavailable),
        ];
        for (error, want) in cases {
            assert_eq!(refusal(&error), (want, None), "{error}");
        }
        let soon = rpc(
            -1,
            "This address was checked recently: try again in 412 s",
            Some(json!({"retry_after_secs": 412})),
        );
        assert_eq!(refusal(&soon), (Refusal::TooSoon, Some(412)));
        // A 429, its body aside: the node is busy, and says for how long.
        let limited = NodeError::Limited {
            retry_after: Some(std::time::Duration::from_secs(1)),
        };
        assert_eq!(refusal(&limited), (Refusal::Busy, Some(1)));
        let limited = NodeError::Limited { retry_after: None };
        assert_eq!(refusal(&limited), (Refusal::Busy, None));
    }

    #[test]
    fn only_address_shaped_input_reaches_the_node() {
        for ok in [
            "192.0.2.7",
            "192.0.2.7:8333",
            "[2001:db8::1]:8333",
            "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion:8333",
        ] {
            assert!(plausible(ok), "{ok}");
        }
        for bad in ["", "a b", "<script>", "x/y", "1.2.3.4?x", &"1".repeat(101)] {
            assert!(!plausible(bad), "{bad}");
        }
        assert_eq!(
            form_address(b"x=1&address=+192.0.2.7%3A8333+").as_deref(),
            Some("192.0.2.7:8333")
        );
        assert_eq!(form_address(b"x=1"), None);
    }

    #[test]
    fn words_match_the_frontends_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../../web/src/lib/check-vectors.json")).unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let view: Option<CheckView> = serde_json::from_value(case["view"].clone()).unwrap();
            let mut text = HashMap::new();
            values(
                case["offered"].as_bool().unwrap(),
                view.as_ref(),
                &mut |k, v| {
                    text.insert(k, v);
                },
            );
            for slot in SLOTS {
                assert_eq!(
                    text.get(slot).map_or("", String::as_str),
                    case["slots"][*slot].as_str().unwrap_or(""),
                    "{name} {slot}"
                );
            }
        }
    }
}
