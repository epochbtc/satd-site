//! Proof-of-work stamps: what a NAP submission over the onion carries
//! beside its circuit's bucket, since a circuit costs nothing to replace.
//!
//! A stamp is the mint's machinery at a lower price. Its challenge is a
//! token challenge's format (`satd_site_pow`): a random nonce, the tip's
//! height and hash, and the work asked, under the gateway's HMAC key with a
//! prefix of its own ([`super::Mint::stamp_challenge`]), so a stamp's cheap
//! challenge never mints a token and a token's never stamps a submission.
//! The work is the mint's Argon2id at the mint's memory and iterations, to
//! a difficulty of its own (`[onion] nap_stamp_difficulty`). A stamp is
//! accepted when its challenge was made here for the network, its block is
//! on the best chain and at most [`CHALLENGE_BLOCKS`] below the tip, its
//! nonce is unspent, and the counter does the work; its nonce is then
//! spent, in the mint's spent table, so each stamp serves one submission.
//!
//! A stamp is the JSON the command-line solver prints for a challenge,
//! `{"challenge": "...", "counter": N}`, so a visitor with script off can
//! paste it into the form as it is.

use serde::{Deserialize, Serialize};

use super::{CHALLENGE_BLOCKS, McpState, OnChain, Spend, mint};
use crate::nap_submit::Refusal;

/// The longest stamp text read: a challenge and a counter in JSON, with
/// room for a paste's whitespace.
pub const STAMP_TEXT_MAX: usize = 2048;

/// How long a submission told the stamp checker is busy waits, in seconds.
pub const BUSY_RETRY_SECS: u64 = 5;

/// A stamp as sent: the challenge and the counter that solves it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Stamp {
    pub challenge: String,
    pub counter: u64,
}

impl Stamp {
    /// A stamp from its text: the solver's line, pasted, whitespace around
    /// it ignored. `None` when it is not one.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.len() > STAMP_TEXT_MAX {
            return None;
        }
        serde_json::from_str(text).ok()
    }
}

/// A new stamp challenge, as the attest page and `GET
/// /api/v1/{network}/nap/stamp` give it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampChallenge {
    pub network: String,
    pub challenge: String,
    pub height: u64,
    pub block_hash: String,
    pub algorithm: String,
    pub memory_kib: u32,
    pub iterations: u32,
    /// The expected number of hashes a solution takes.
    pub difficulty: u64,
    /// The last tip height the stamp is accepted at.
    pub valid_through_height: u64,
}

/// A stamp whose work has been checked, its nonce not yet spent.
#[derive(Debug)]
pub struct Checked {
    nonce: [u8; satd_site_pow::NONCE_LEN],
    network: String,
    height: u64,
}

/// A stamp opened and found fresh and unspent, its work not yet checked.
#[derive(Debug)]
pub struct Opened(satd_site_pow::Signed);

/// Why a stamp is refused, and when to try again.
pub type Refused = (Refusal, Option<u64>);

impl McpState {
    /// Whether this listener's NAP submissions need a stamp.
    pub fn stamps_asked(&self) -> bool {
        self.stamp_work.is_some()
    }

    /// A new stamp challenge for `network` at its tip, or none when this
    /// listener asks no stamp or the chain is not known yet.
    pub fn stamp_challenge(&self, network: &str) -> Option<StampChallenge> {
        let work = self.stamp_work?;
        let (height, hash) = self.window(network)?.tip()?;
        Some(StampChallenge {
            network: network.to_owned(),
            challenge: self.mint.stamp_challenge(network, height, hash, work),
            height,
            block_hash: mint::encode_hex(&hash),
            algorithm: "argon2id".into(),
            memory_kib: work.memory_kib,
            iterations: work.iterations,
            difficulty: work.difficulty,
            valid_through_height: height + CHALLENGE_BLOCKS,
        })
    }

    /// The free checks: made here for `network`, its block on the best
    /// chain and recent enough, its nonce unspent. Nothing is hashed.
    pub fn open_stamp(&self, network: &str, stamp: &Stamp) -> Result<Opened, Refused> {
        if self.stamp_work.is_none() {
            return Err((Refusal::NotOffered, None));
        }
        let Some(window) = self.window(network) else {
            return Err((Refusal::NotOffered, None));
        };
        let signed = self
            .mint
            .open_stamp(network, &stamp.challenge)
            .map_err(|_| (Refusal::Stamp, None))?;
        let c = &signed.challenge;
        // From the highest tip seen, so a reorg that lowers the tip does
        // not bring a stale challenge back.
        let Some(tip) = window.highest_tip() else {
            // The gateway's own view of the chain is not built yet: not
            // the node's failure, and worth sending again shortly.
            return Err((Refusal::Retry, None));
        };
        if c.height < tip && tip - c.height > CHALLENGE_BLOCKS {
            return Err((Refusal::StampStale, None));
        }
        match window.on_best_chain(c.height, &c.block_hash) {
            OnChain::Yes => {}
            OnChain::No => return Err((Refusal::StampStale, None)),
            OnChain::Unknown => return Err((Refusal::Retry, None)),
        }
        if self.spent.contains(&c.nonce) {
            return Err((Refusal::StampSpent, None));
        }
        Ok(Opened(signed))
    }

    /// Check the work: one Argon2id hash, off the async workers, with at
    /// most `[mcp] verifiers` at once (the mint's and the stamps' together
    /// on this listener).
    pub async fn verify_stamp(&self, opened: Opened, counter: u64) -> Result<Checked, Refused> {
        let Ok(permit) = self.verifiers.clone().try_acquire_owned() else {
            return Err((Refusal::Busy, Some(BUSY_RETRY_SECS)));
        };
        let Opened(signed) = opened;
        let checked = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let solves = satd_site_pow::verify(&signed, counter).unwrap_or(false);
            solves.then(|| Checked {
                nonce: signed.challenge.nonce,
                network: signed.challenge.network.clone(),
                height: signed.challenge.height,
            })
        })
        .await;
        match checked {
            Ok(Some(c)) => Ok(c),
            Ok(None) => Err((Refusal::Stamp, None)),
            Err(_) => Err((Refusal::Unavailable, None)),
        }
    }

    /// Spend a checked stamp's nonce, synced to disk before it counts: from
    /// here the stamp serves no other submission.
    pub async fn spend_stamp(&self, checked: Checked) -> Result<(), Refused> {
        let spent = self.spent.clone();
        let done = tokio::task::spawn_blocking(move || {
            spent.spend(checked.nonce, &checked.network, checked.height)
        })
        .await;
        match done {
            Ok(Spend::Recorded) => Ok(()),
            Ok(Spend::Spent) => Err((Refusal::StampSpent, None)),
            Ok(Spend::Full | Spend::Unwritten) | Err(_) => Err((Refusal::Unavailable, None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_is_the_solvers_line_as_it_is_pasted() {
        let s = Stamp::parse("  {\"challenge\": \"AQ\", \"counter\": 7}\n").unwrap();
        assert_eq!(s.challenge, "AQ");
        assert_eq!(s.counter, 7);
        for bad in [
            "",
            "   ",
            "AQ 7",
            "{\"challenge\": \"AQ\"}",
            "{\"challenge\": \"AQ\", \"counter\": -1}",
            "{\"challenge\": 5, \"counter\": 1}",
            &format!(
                "{{\"challenge\": \"{}\", \"counter\": 1}}",
                "A".repeat(STAMP_TEXT_MAX)
            ),
        ] {
            assert_eq!(Stamp::parse(bad), None, "{bad:?}");
        }
    }
}
