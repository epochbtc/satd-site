//! NAP submission: a visitor hands the site's node an attestation they
//! signed, from the attest page's form or the JSON API.
//!
//! The gateway checks the shape of what it is given (a message of the five
//! lines `createnapattestation` writes, a signature in base64 or hex, both
//! within their sizes) before it charges any limit or asks the node, and
//! sends it with a token that can make no other call
//! ([`crate::node::NapSubmitClient`]). The node checks every rule and the
//! signature, and stores and publishes what it takes. What it answers is
//! projected field by field.
//!
//! Over the onion a submission also carries a proof-of-work stamp
//! ([`crate::mcp::stamp`]): the form's `stamp` field, or the API's `stamp`.
//! The page there carries a fresh challenge, and the command that solves it,
//! for a visitor with script off.
//!
//! Nothing of a submission is logged at any level, kept or cached: the
//! answer goes to the visitor who sent it, and the attestation itself is
//! public from then on, served by the node to every peer that asks.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::node::NodeError;
use crate::page::count;

/// The longest message accepted, in bytes. A message is at most about 450:
/// a header, an outpoint, a key and a value of up to 128 bytes each, and
/// an anchor.
pub const MESSAGE_MAX: usize = 1024;

/// The longest signature accepted, in characters once whitespace is taken
/// out. A BIP 322 signature is a few hundred; a signed PSBT carrying key
/// origins and a multisig script a few kilobytes.
pub const SIGNATURE_MAX: usize = 32 * 1024;

/// The most a request's body may hold, in bytes: a form's escaping can
/// triple a base64 signature.
pub const BODY_MAX: usize = 4 * SIGNATURE_MAX;

/// The first line of every message.
const HEADER: &str = "NAP attestation v1";

/// The page's text markers.
pub const SLOTS: &[&str] = &[
    // Whether this site takes attestations on the network: `yes` or `no`.
    "ns_offered",
    // `none` (nothing sent), `accepted` or `refused`.
    "ns_state",
    // Why a submission was refused: a [`Refusal`]'s name.
    "ns_reason",
    // A refusal's "try again in", as words.
    "ns_retry",
    // What the visitor sent, shown back in the form's fields.
    "ns_message",
    "ns_signature",
    // The attestation the node took.
    "ns_id",
    "ns_outpoint",
    "ns_key",
    "ns_value",
    "ns_anchor",
    // `yes` when it replaced one the node held for the same coin and key.
    "ns_replaced",
    // Whether a submission here needs a proof-of-work stamp: `no`, `yes`
    // (a challenge is on the page), or `wait` (none can be made now).
    "ns_stamp",
    // The challenge, its expected hashes, and the last tip it is good at.
    "ns_stamp_challenge",
    "ns_stamp_difficulty",
    "ns_stamp_through",
    // The stamp a refused form sent, shown back when it is still unspent.
    "ns_stamp_value",
];

/// Why a submission was not taken. Each is shown as a sentence on the page.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Not a message and signature of the right shape: refused unasked.
    Invalid,
    /// This site holds no submission token for the network, or its node
    /// does not publish.
    NotOffered,
    /// The form came from another site.
    CrossSite,
    /// This site's limit for the visitor.
    Limited,
    /// Everyone's submissions together are at this site's limit, or the
    /// node's.
    Busy,
    /// The site has taken as many new attestations this hour as it will.
    Ceiling,
    /// The node could not read the message or the signature.
    Malformed,
    /// The signature does not verify for the coin, or is in a format the
    /// coin's script does not take.
    Signature,
    /// The coin does not exist at the node's tip: never created, or spent.
    CoinMissing,
    /// The coin holds less than 10,000 sats.
    CoinSmall,
    /// The coin confirmed too recently before the anchor.
    CoinYoung,
    /// The anchor block is not on the node's best chain.
    Anchor,
    /// The anchor is too old.
    Stale,
    /// A timelocked proof is not valid until a later block.
    NotYetValid,
    /// The node holds a newer attestation for the coin and key.
    Superseded,
    /// The node holds the most keys it takes for one coin.
    KeyLimit,
    /// The node's store is full.
    StoreFull,
    /// The chain moved during the submission, or is too short yet.
    Retry,
    /// The node could not be reached, or refused in a way not listed.
    Unavailable,
    /// No proof-of-work stamp where one is needed, or one that is not this
    /// site's or does not do its work.
    Stamp,
    /// The stamp's challenge is too old, or its block left the best chain.
    StampStale,
    /// The stamp has already served a submission.
    StampSpent,
}

impl Refusal {
    pub fn name(self) -> &'static str {
        match self {
            Refusal::Invalid => "invalid",
            Refusal::NotOffered => "not_offered",
            Refusal::CrossSite => "cross_site",
            Refusal::Limited => "limited",
            Refusal::Busy => "busy",
            Refusal::Ceiling => "ceiling",
            Refusal::Malformed => "malformed",
            Refusal::Signature => "signature",
            Refusal::CoinMissing => "coin_missing",
            Refusal::CoinSmall => "coin_small",
            Refusal::CoinYoung => "coin_young",
            Refusal::Anchor => "anchor",
            Refusal::Stale => "stale",
            Refusal::NotYetValid => "not_yet_valid",
            Refusal::Superseded => "superseded",
            Refusal::KeyLimit => "key_limit",
            Refusal::StoreFull => "store_full",
            Refusal::Retry => "retry",
            Refusal::Unavailable => "unavailable",
            Refusal::Stamp => "stamp",
            Refusal::StampStale => "stamp_stale",
            Refusal::StampSpent => "stamp_spent",
        }
    }

    /// The answer's HTTP status, on the page and from the API alike.
    pub fn status(self) -> u16 {
        match self {
            Refusal::Invalid => 400,
            Refusal::NotOffered => 404,
            Refusal::CrossSite => 403,
            Refusal::Limited | Refusal::Busy | Refusal::Ceiling => 429,
            Refusal::Retry | Refusal::Unavailable => 503,
            _ => 422,
        }
    }

    /// One line for the API's `error`.
    pub fn sentence(self) -> &'static str {
        match self {
            Refusal::Invalid => "not a NAP message and a signature",
            Refusal::NotOffered => "this site takes no attestations on this network",
            Refusal::CrossSite => "the request came from another site",
            Refusal::Limited | Refusal::Busy => "rate limited",
            Refusal::Ceiling => "this site has taken as many attestations as it will this hour",
            Refusal::Malformed => "the node could not read the message or the signature",
            Refusal::Signature => "the signature does not verify for the coin",
            Refusal::CoinMissing => "the coin does not exist at the node's tip, or is spent",
            Refusal::CoinSmall => "the coin holds less than 10,000 sats",
            Refusal::CoinYoung => "the coin confirmed too recently before the anchor",
            Refusal::Anchor => "the anchor block is not on the node's best chain",
            Refusal::Stale => "the anchor is too old",
            Refusal::NotYetValid => "the proof's timelock is not met yet",
            Refusal::Superseded => "the node holds a newer attestation for this coin and key",
            Refusal::KeyLimit => "the node holds the most keys it takes for this coin",
            Refusal::StoreFull => "the node's attestation store is full",
            Refusal::Retry => "the chain moved during the submission; try again",
            Refusal::Unavailable => "the node did not answer",
            Refusal::Stamp => {
                "a proof-of-work stamp is needed: solve this site's challenge and send what the solver prints"
            }
            Refusal::StampStale => "the stamp's challenge is too old: solve a new one",
            Refusal::StampSpent => "the stamp has already been used: solve a new challenge",
        }
    }
}

/// The attestation the node took, projected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Accepted {
    /// The attestation's ID, 64 hex characters.
    pub id: String,
    /// `<txid>:<vout>`.
    pub outpoint: String,
    pub key: String,
    pub value: String,
    pub anchor_height: u64,
    /// Whether it replaced one the node held for the same coin and key.
    pub replaced: bool,
}

/// One submission's outcome, as the page and the API show it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubmitView {
    pub accepted: Option<Accepted>,
    pub refusal: Option<Refusal>,
    /// For the refusals that say when to try again.
    pub retry_after_secs: Option<u64>,
    /// What the visitor sent, to fill the form again on the page that
    /// answers it. Never in the API's answer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signature: String,
    /// The stamp the visitor sent, while it is unspent: on the page only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stamp: String,
}

impl SubmitView {
    pub fn refused(refusal: Refusal, retry_after_secs: Option<u64>) -> Self {
        Self {
            refusal: Some(refusal),
            retry_after_secs,
            ..Self::default()
        }
    }

    pub fn accepted(accepted: Accepted) -> Self {
        Self {
            accepted: Some(accepted),
            ..Self::default()
        }
    }
}

/// The fields of the attest form, as sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormFields {
    pub message: String,
    pub signature: String,
    /// The stamp field: the solver's line, pasted. Empty when not sent.
    pub stamp: String,
}

/// The message, signature and stamp fields of an urlencoded form body.
pub fn form_fields(body: &[u8]) -> FormFields {
    let mut f = FormFields::default();
    for (k, v) in form_urlencoded::parse(body) {
        match &*k {
            "message" => f.message = v.into_owned(),
            "signature" => f.signature = v.into_owned(),
            "stamp" => f.stamp = v.into_owned(),
            _ => {}
        }
    }
    f
}

/// Whether a submission on this page needs a stamp, and the challenge the
/// page offers for one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StampOffer {
    /// Whether submissions here need a stamp.
    pub asked: bool,
    /// A fresh challenge, when one could be made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<crate::mcp::StampChallenge>,
}

fn printable(s: &str) -> bool {
    s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// The message as the node reads it, or none when it cannot be one.
///
/// A form sends a text area's line breaks as CRLF and a paste may add a
/// line break at either end; a message has neither (it is printable ASCII
/// and LF, with no trailing newline), so both are taken out. Anything else
/// is left as given: the node accepts only the exact text that was signed.
/// The shape checked here is the five lines in order; the node checks
/// their contents.
pub fn message(raw: &str) -> Option<String> {
    if raw.len() > MESSAGE_MAX + 16 {
        return None;
    }
    let text = raw.replace("\r\n", "\n");
    let text = text.trim_matches(|c| c == '\n' || c == '\r');
    if text.is_empty() || text.len() > MESSAGE_MAX {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let prefixes = ["outpoint: ", "key: ", "value: ", "anchor: "];
    let shaped = lines.len() == 5
        && lines[0] == HEADER
        && lines[1..]
            .iter()
            .zip(prefixes)
            .all(|(line, p)| line.starts_with(p) && printable(line));
    shaped.then(|| text.to_owned())
}

/// The signature as the node reads it, or none when it cannot be one: base64
/// (a BIP 322 signature, a signed PSBT, a legacy signature) or hex (a
/// signed transaction), with any whitespace a wallet wrapped it in taken
/// out.
pub fn signature(raw: &str) -> Option<String> {
    if raw.len() > 2 * SIGNATURE_MAX {
        return None;
    }
    let s: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let shaped = !s.is_empty()
        && s.len() <= SIGNATURE_MAX
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    shaped.then_some(s)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `<txid>:<vout>` as the node writes it.
fn is_outpoint(s: &str) -> bool {
    s.split_once(':').is_some_and(|(txid, vout)| {
        is_hex64(txid)
            && !vout.is_empty()
            && vout.len() <= 10
            && vout.bytes().all(|b| b.is_ascii_digit())
    })
}

impl Accepted {
    /// The node's answer, field by field. Its signature and message are not
    /// copied: the visitor has them.
    pub fn project(answer: &Value) -> Result<Self, NodeError> {
        let malformed = |m: &str| NodeError::Malformed(format!("submitnapattestation: {m}"));
        let text = |name: &str| answer.get(name).and_then(Value::as_str);
        let id = text("id")
            .filter(|id| is_hex64(id))
            .ok_or_else(|| malformed("no id"))?;
        let outpoint = text("outpoint")
            .filter(|o| is_outpoint(o))
            .ok_or_else(|| malformed("no outpoint"))?;
        let key = text("key")
            .filter(|k| !k.is_empty() && k.len() <= 128 && printable(k))
            .ok_or_else(|| malformed("no key"))?;
        let value = text("value")
            .filter(|v| v.len() <= 128 && printable(v))
            .ok_or_else(|| malformed("no value"))?;
        let anchor_height = answer
            .get("anchor_height")
            .and_then(Value::as_u64)
            .ok_or_else(|| malformed("no anchor"))?;
        Ok(Self {
            id: id.to_owned(),
            outpoint: outpoint.to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
            anchor_height,
            // The ID of the attestation it replaced, or null: nothing else
            // says one was.
            replaced: text("replaced").is_some_and(is_hex64),
        })
    }
}

/// The JSON-RPC codes the node refuses a submission with.
const REJECTED: i64 = -26;
const INVALID_PARAMETER: i64 = -8;
const MISC_ERROR: i64 = -1;
const METHOD_NOT_FOUND: i64 = -32601;
/// satd's "the token lacks the capability".
const FORBIDDEN: i64 = -32004;

/// A rule's refusal, by the rule's stable name.
fn by_rule(rule: &str) -> Option<Refusal> {
    Some(match rule {
        "signature-invalid" | "signature-inconclusive" | "wrong-format" => Refusal::Signature,
        "coin-not-found" => Refusal::CoinMissing,
        "coin-too-small" => Refusal::CoinSmall,
        "coin-too-young" => Refusal::CoinYoung,
        "anchor-not-on-chain" => Refusal::Anchor,
        "stale" => Refusal::Stale,
        "not-yet-valid" => Refusal::NotYetValid,
        "superseded" => Refusal::Superseded,
        "key-limit" => Refusal::KeyLimit,
        "store-full" => Refusal::StoreFull,
        "format" => Refusal::Malformed,
        "chain-too-short" | "busy" => Refusal::Retry,
        _ => return None,
    })
}

/// Why the node refused a submission, from its error. The node's message is
/// read for its rule only and never shown or logged.
pub fn refusal(error: &NodeError) -> (Refusal, Option<u64>) {
    match error {
        NodeError::Rpc {
            code,
            message,
            data,
        } => {
            // With extended errors the rule is in `data.debug.rule`; without,
            // the message starts `rejected (<rule>): `.
            let rule = data
                .as_ref()
                .and_then(|d| d.pointer("/debug/rule"))
                .and_then(Value::as_str)
                .or_else(|| {
                    message
                        .strip_prefix("rejected (")
                        .and_then(|r| r.split_once(')'))
                        .map(|(rule, _)| rule)
                });
            let m = message.to_ascii_lowercase();
            let kind = match *code {
                REJECTED => rule.and_then(by_rule).unwrap_or(Refusal::Unavailable),
                INVALID_PARAMETER => Refusal::Malformed,
                METHOD_NOT_FOUND | FORBIDDEN => Refusal::NotOffered,
                MISC_ERROR if m.contains("disabled") => Refusal::NotOffered,
                MISC_ERROR if m.contains("kept changing") || m.contains("shorter than") => {
                    Refusal::Retry
                }
                _ => Refusal::Unavailable,
            };
            (kind, None)
        }
        NodeError::Http(401 | 403) => (Refusal::NotOffered, None),
        // Every 429 says when to try again: the node's wait, or a short
        // one when it sent none.
        NodeError::Limited { retry_after } => (
            Refusal::Busy,
            Some(retry_after.map_or(NODE_LIMITED_RETRY_SECS, |d| d.as_secs().max(1))),
        ),
        _ => (Refusal::Unavailable, None),
    }
}

/// The wait a node's 429 is answered with when it names none.
pub const NODE_LIMITED_RETRY_SECS: u64 = 30;

/// Whether the node certainly took nothing: it answered with a refusal. A
/// lost connection or a timeout may come after it stored the attestation.
pub fn took_nothing(error: &NodeError) -> bool {
    matches!(
        error,
        NodeError::Rpc { .. } | NodeError::Limited { .. } | NodeError::Http(400..=499)
    )
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.into()
}

/// The page's words, under [`SLOTS`]' names.
pub fn values(
    offered: bool,
    view: Option<&SubmitView>,
    stamp: Option<&StampOffer>,
    set: &mut impl FnMut(&'static str, String),
) {
    set("ns_offered", yes_no(offered));
    match stamp {
        Some(StampOffer {
            asked: true,
            challenge: Some(c),
        }) => {
            set("ns_stamp", "yes".into());
            set("ns_stamp_challenge", c.challenge.clone());
            set("ns_stamp_difficulty", count(c.difficulty));
            set("ns_stamp_through", count(c.valid_through_height));
        }
        Some(StampOffer { asked: true, .. }) => set("ns_stamp", "wait".into()),
        _ => set("ns_stamp", "no".into()),
    }
    if let Some(v) = view {
        set("ns_stamp_value", v.stamp.clone());
    }
    let Some(v) = view else {
        set("ns_state", "none".into());
        return;
    };
    set("ns_message", v.message.clone());
    set("ns_signature", v.signature.clone());
    if let Some(r) = v.refusal {
        set("ns_state", "refused".into());
        set("ns_reason", r.name().into());
        if let Some(secs) = v.retry_after_secs {
            set("ns_retry", crate::page::duration(secs.max(60)));
        }
        return;
    }
    let Some(a) = &v.accepted else {
        set("ns_state", "none".into());
        return;
    };
    set("ns_state", "accepted".into());
    set("ns_id", a.id.clone());
    set("ns_outpoint", a.outpoint.clone());
    set("ns_key", a.key.clone());
    set("ns_value", a.value.clone());
    set("ns_anchor", count(a.anchor_height));
    set("ns_replaced", yes_no(a.replaced));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    const TXID: &str = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";

    fn good_message() -> String {
        format!(
            "NAP attestation v1\noutpoint: {TXID}:0\nkey: bip_xyz.support\nvalue: yes\nanchor: 120 {TXID}"
        )
    }

    #[test]
    fn a_message_is_taken_as_signed_with_only_its_line_breaks_mended() {
        let good = good_message();
        assert_eq!(message(&good).as_deref(), Some(good.as_str()));
        // A form's CRLF, and a paste's line breaks at either end.
        let pasted = format!("\r\n{}\r\n", good.replace('\n', "\r\n"));
        assert_eq!(message(&pasted).as_deref(), Some(good.as_str()));
        // An empty value is a withdrawal, and is a message.
        let withdraw = good.replace("value: yes", "value: ");
        assert!(message(&withdraw).is_some());
        for bad in [
            String::new(),
            "hello".into(),
            good.replace("NAP attestation v1", "NAP attestation v2"),
            good.replace("key: ", "kee: "),
            format!("{good}\nextra: line"),
            good.replace("yes", "yes\u{7f}"),
            good.replace("yes", "j\u{e4}"),
            good.replace("yes", &"v".repeat(MESSAGE_MAX)),
            good.replace('\n', "\r"),
        ] {
            assert_eq!(message(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_signature_is_base64_or_hex_with_its_wrapping_taken_out() {
        assert_eq!(
            signature(" AkcwRAIg+/x=\n AbC ").as_deref(),
            Some("AkcwRAIg+/x=AbC")
        );
        assert_eq!(signature("0200000001ab").as_deref(), Some("0200000001ab"));
        for bad in [
            "",
            "   ",
            "<script>",
            "abc;def",
            "smp\u{e4}",
            &"A".repeat(SIGNATURE_MAX + 1),
        ] {
            assert_eq!(signature(bad), None, "{bad:?}");
        }
        assert_eq!(
            form_fields(b"x=1&signature=Ak%2B%3D&message=a%0D%0Ab&stamp=%7B%7D"),
            FormFields {
                message: "a\r\nb".into(),
                signature: "Ak+=".into(),
                stamp: "{}".into(),
            }
        );
    }

    fn answer() -> Value {
        json!({
            "id": "ab".repeat(32), "outpoint": format!("{TXID}:3"), "key": "bip_xyz.support",
            "value": "yes", "anchor_height": 120, "anchor_hash": TXID, "format": "simple",
            "signature": "smpAAAA", "message": good_message(), "status": "valid",
            "amount": 0.5, "replaced": null
        })
    }

    #[test]
    fn the_nodes_answer_is_projected_field_by_field() {
        let a = Accepted::project(&answer()).unwrap();
        assert_eq!(a.outpoint, format!("{TXID}:3"));
        assert_eq!(a.anchor_height, 120);
        assert!(!a.replaced);
        let served = serde_json::to_string(&a).unwrap();
        for absent in ["smpAAAA", "simple", "NAP attestation", "amount"] {
            assert!(!served.contains(absent), "{absent} in {served}");
        }
        let mut replaced = answer();
        replaced["replaced"] = json!("cd".repeat(32));
        assert!(Accepted::project(&replaced).unwrap().replaced);
        // Only an attestation's ID says one was replaced.
        for odd in [json!(false), json!(0), json!("yes"), json!({})] {
            let mut not = answer();
            not["replaced"] = odd.clone();
            assert!(!Accepted::project(&not).unwrap().replaced, "{odd}");
        }
        for (field, odd) in [
            ("id", json!("<script>")),
            ("outpoint", json!("x:1")),
            ("key", json!("")),
            ("value", json!("a\nb")),
            ("anchor_height", json!("120")),
        ] {
            let mut bad = answer();
            bad[field] = odd;
            assert!(Accepted::project(&bad).is_err(), "{field}");
        }
    }

    #[test]
    fn a_refusal_is_read_for_its_rule() {
        let rpc = |code, message: &str, data| NodeError::Rpc {
            code,
            message: message.into(),
            data,
        };
        let cases = [
            (
                rpc(
                    -26,
                    "rejected (signature-invalid): the signature does not verify",
                    None,
                ),
                Refusal::Signature,
            ),
            (
                rpc(-26, "rejected (coin-not-found): no such coin", None),
                Refusal::CoinMissing,
            ),
            (
                rpc(-26, "rejected (coin-too-small): x", None),
                Refusal::CoinSmall,
            ),
            (
                rpc(-26, "rejected (coin-too-young): x", None),
                Refusal::CoinYoung,
            ),
            (
                rpc(-26, "rejected (anchor-not-on-chain): x", None),
                Refusal::Anchor,
            ),
            (rpc(-26, "rejected (stale): x", None), Refusal::Stale),
            (
                rpc(-26, "rejected (not-yet-valid): x", None),
                Refusal::NotYetValid,
            ),
            (
                rpc(
                    -26,
                    "rejected (superseded): the attestation published",
                    None,
                ),
                Refusal::Superseded,
            ),
            (rpc(-26, "rejected (key-limit): x", None), Refusal::KeyLimit),
            (
                rpc(-26, "rejected (store-full): x", None),
                Refusal::StoreFull,
            ),
            (
                rpc(
                    -26,
                    "rejected: something",
                    Some(json!({"category": "nap.rejected", "debug": {"rule": "wrong-format"}})),
                ),
                Refusal::Signature,
            ),
            (
                rpc(-26, "rejected (a-new-rule): x", None),
                Refusal::Unavailable,
            ),
            (rpc(-8, "outpoint: malformed", None), Refusal::Malformed),
            (rpc(-1, "NAP is disabled", None), Refusal::NotOffered),
            (
                rpc(-1, "the chain tip kept changing; try again", None),
                Refusal::Retry,
            ),
            (
                rpc(
                    -1,
                    "the chain is shorter than the anchor depth (6 blocks)",
                    None,
                ),
                Refusal::Retry,
            ),
            (
                rpc(-1, "writing nap/store: disk full", None),
                Refusal::Unavailable,
            ),
            (
                rpc(
                    -32004,
                    "method submitnapattestation requires nap:submit",
                    None,
                ),
                Refusal::NotOffered,
            ),
            (rpc(-32601, "Method not found", None), Refusal::NotOffered),
            (NodeError::Http(403), Refusal::NotOffered),
            (NodeError::Transport("refused".into()), Refusal::Unavailable),
        ];
        for (error, want) in cases {
            assert_eq!(refusal(&error), (want, None), "{error}");
        }
        let limited = NodeError::Limited {
            retry_after: Some(std::time::Duration::from_secs(3)),
        };
        assert_eq!(refusal(&limited), (Refusal::Busy, Some(3)));
        // A 429 that names no wait still gets one.
        let limited = NodeError::Limited { retry_after: None };
        assert_eq!(
            refusal(&limited),
            (Refusal::Busy, Some(NODE_LIMITED_RETRY_SECS))
        );
    }

    #[test]
    fn only_a_refusal_says_the_node_took_nothing() {
        let rpc = NodeError::Rpc {
            code: -26,
            message: "rejected (stale): x".into(),
            data: None,
        };
        assert!(took_nothing(&rpc));
        assert!(took_nothing(&NodeError::Limited { retry_after: None }));
        assert!(took_nothing(&NodeError::Http(403)));
        for maybe in [
            NodeError::Transport("timed out".into()),
            NodeError::Malformed("cut short".into()),
            NodeError::Credentials("gone".into()),
            NodeError::Http(502),
        ] {
            assert!(!took_nothing(&maybe), "{maybe}");
        }
    }

    #[test]
    fn words_match_the_frontends_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../../web/src/lib/nap-submit-vectors.json"))
                .unwrap();
        for case in vectors["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let view: Option<SubmitView> = serde_json::from_value(case["view"].clone()).unwrap();
            let stamp: Option<StampOffer> =
                serde_json::from_value(case.get("stamp").cloned().unwrap_or(Value::Null)).unwrap();
            let mut text = HashMap::new();
            values(
                case["offered"].as_bool().unwrap(),
                view.as_ref(),
                stamp.as_ref(),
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
