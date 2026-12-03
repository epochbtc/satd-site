//! The last blocks of one network's best chain, so the mint can tell
//! whether a challenge's block is still on it without asking the node per
//! request.
//!
//! A task follows the status poll's tip. When the tip changes it asks the
//! node `getblockhash` for each height of the window, from the tip down,
//! until a height whose hash it already holds: below that the chains agree.
//! A new block costs one call; a reorg as many as it is deep; a start
//! [`WINDOW`]. Then the window's lowest height, its middle and the tip are
//! asked again, three calls more, and the window is installed only if all
//! three still match (see `update` for what that cannot catch). A window is
//! swapped in whole, so a refusal never comes from a half-made one.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use crate::node::{NodeClient, NodeError};
use crate::status::StatusCache;

use super::mint::{CHALLENGE_BLOCKS, decode_hex};
use super::spent::Spent;

/// How many blocks below the tip are kept: as far down as a challenge may
/// be.
pub const WINDOW: u64 = CHALLENGE_BLOCKS;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    tip_height: u64,
    tip_hash: [u8; 32],
    /// `tip_height - WINDOW` (or 0) to `tip_height`.
    hashes: BTreeMap<u64, [u8; 32]>,
}

/// One network's window.
#[derive(Debug)]
pub struct ChainWindow {
    network: String,
    inner: RwLock<Option<Arc<Window>>>,
    /// The highest tip a window was built for since the gateway started.
    /// A reorg can lower the tip; what has passed its height limit at the
    /// highest stays past it (`highest_tip`).
    highest: AtomicU64,
}

/// Whether a block is on the best chain, as far as the window knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnChain {
    Yes,
    No,
    /// Below the window, or the window is not built yet.
    Unknown,
}

pub fn parse_hash(hex: &str) -> Option<[u8; 32]> {
    decode_hex(hex)?.try_into().ok()
}

/// Waits between tries of a call the node refused for its rate limit
/// (HTTP 429) when it says nothing of when to come back: a build is one
/// call per height, so a node limit below the window's size refuses some
/// of them, and starting the build over would never finish it. Retried
/// this way, the build goes at the node's pace.
const PACED_WAITS: [Duration; 7] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

/// The longest a node's own `Retry-After` is waited for, per try.
const PACED_WAIT_MAX: Duration = Duration::from_secs(30);

/// `call`, tried again while the node refuses it for its limit: after the
/// node's `Retry-After` when it sends one (at most [`PACED_WAIT_MAX`]),
/// else after each of [`PACED_WAITS`] in turn. Any other error, or a
/// refusal after the last try, is returned.
async fn paced<T, F, Fut>(mut call: F) -> Result<T, NodeError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, NodeError>>,
{
    for wait in PACED_WAITS {
        match call().await {
            Err(NodeError::Limited { retry_after }) => {
                tokio::time::sleep(retry_after.map_or(wait, |r| r.min(PACED_WAIT_MAX))).await;
            }
            other => return other,
        }
    }
    call().await
}

impl ChainWindow {
    pub fn new(network: impl Into<String>) -> Self {
        Self {
            network: network.into(),
            inner: RwLock::new(None),
            highest: AtomicU64::new(0),
        }
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    /// Start from a highest tip recorded before a restart
    /// ([`Spent::highest`]).
    pub fn with_highest(self, height: u64) -> Self {
        self.highest.store(height, Ordering::SeqCst);
        self
    }

    fn get(&self) -> Option<Arc<Window>> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The tip the window was last built for.
    pub fn tip(&self) -> Option<(u64, [u8; 32])> {
        self.get().map(|w| (w.tip_height, w.tip_hash))
    }

    /// The highest tip height seen, never lowered by a reorg: what a
    /// challenge's age, a spent nonce's pruning and a token's expiry are
    /// measured against, so a reorg that lowers the tip reopens none of
    /// them. `None` until a window is built.
    pub fn highest_tip(&self) -> Option<u64> {
        self.get()
            .map(|w| w.tip_height.max(self.highest.load(Ordering::SeqCst)))
    }

    pub fn on_best_chain(&self, height: u64, hash: &[u8; 32]) -> OnChain {
        let Some(w) = self.get() else {
            return OnChain::Unknown;
        };
        if height > w.tip_height {
            return OnChain::No;
        }
        match w.hashes.get(&height) {
            Some(h) if h == hash => OnChain::Yes,
            Some(_) => OnChain::No,
            None => OnChain::Unknown,
        }
    }

    /// Build the window for a new tip, asking `block_hash` for the heights
    /// it does not already hold. Nothing changes unless every call answers
    /// and the tip is still the best chain's at the end: the calls are made
    /// one after another, and a reorg among them would mix two chains.
    /// `Ok(false)` when the chain moved: the last window stays, and the
    /// next poll builds again.
    pub async fn update<F, Fut>(
        &self,
        tip_height: u64,
        tip_hash: [u8; 32],
        block_hash: F,
    ) -> Result<bool, NodeError>
    where
        F: Fn(u64) -> Fut,
        Fut: Future<Output = Result<[u8; 32], NodeError>>,
    {
        let old = self.get();
        if old
            .as_ref()
            .is_some_and(|w| w.tip_height == tip_height && w.tip_hash == tip_hash)
        {
            return Ok(true);
        }
        let low = tip_height.saturating_sub(WINDOW);
        let mut hashes = BTreeMap::new();
        hashes.insert(tip_height, tip_hash);
        let mut h = tip_height;
        while h > low {
            h -= 1;
            let hash = block_hash(h).await?;
            let agrees = old
                .as_ref()
                .is_some_and(|w| w.hashes.get(&h) == Some(&hash));
            hashes.insert(h, hash);
            if agrees {
                // The chains agree from here down.
                if let Some(old) = &old {
                    hashes.extend(old.hashes.range(low..h).map(|(k, v)| (*k, *v)));
                }
                break;
            }
        }
        // A window carried over from a lower tip may have heights missing
        // at its bottom; fill them.
        let mut missing: Vec<u64> = (low..=tip_height)
            .filter(|h| !hashes.contains_key(h))
            .collect();
        missing.reverse();
        for h in missing {
            hashes.insert(h, block_hash(h).await?);
        }
        // Every hash was asked of the best chain at some moment, so a reorg
        // between the calls would leave a window of two chains. Ask again,
        // now, for the window's lowest height, its middle and the tip: if
        // any differs from what the window holds, the chain moved, and
        // nothing is installed.
        //
        // This does not close the gap: a chain that went to another branch
        // and back during the build (A, B, A) can leave B's hashes at
        // heights these three miss. Closing it needs each block's parent
        // (getblockheader), which the gateway does not call. The effect is
        // bounded: such a window gives wrong answers for those heights only
        // until the next tip change builds it again.
        let middle = low + (tip_height - low) / 2;
        let mut recheck = vec![low, middle, tip_height];
        recheck.dedup();
        for h in recheck {
            if hashes.get(&h) != Some(&block_hash(h).await?) {
                return Ok(false);
            }
        }
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Window {
            tip_height,
            tip_hash,
            hashes,
        }));
        self.highest.fetch_max(tip_height, Ordering::SeqCst);
        Ok(true)
    }

    /// Follow `cache`'s tip for ever, and prune the spent nonces of this
    /// network as it rises. A stale snapshot (the node down) is not
    /// followed: the window keeps the last tip it saw.
    pub async fn run(
        self: Arc<Self>,
        cache: Arc<StatusCache>,
        client: NodeClient,
        spent: Arc<Spent>,
        interval: Duration,
    ) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut failing = false;
        loop {
            ticker.tick().await;
            let Some(snapshot) = cache.get().filter(|s| !s.stale) else {
                continue;
            };
            let Some(hash) = parse_hash(&snapshot.node.best_block_hash) else {
                continue;
            };
            let height = snapshot.node.height;
            if self.tip() == Some((height, hash)) {
                continue;
            }
            let client = &client;
            let fetch = |h: u64| async move {
                let v = paced(|| client.block_hash(h)).await?;
                v.as_str()
                    .and_then(parse_hash)
                    .ok_or_else(|| NodeError::Malformed("getblockhash: not a hash".into()))
            };
            match self.update(height, hash, fetch).await {
                Ok(false) => {
                    tracing::debug!(network = %self.network, "chain moved while the MCP mint's window was built; building again");
                }
                Ok(true) => {
                    if failing {
                        tracing::info!(network = %self.network, "MCP mint's chain window built again");
                    }
                    failing = false;
                    let spent = spent.clone();
                    let network = self.network.clone();
                    let height = self.highest_tip().unwrap_or(height);
                    // The highest tip is on disk before anything is pruned
                    // against it, so a restart cannot measure from lower.
                    // Both write files: off the workers.
                    let _ = tokio::task::spawn_blocking(move || {
                        spent.raise(&network, height);
                        spent.prune(&network, spent.highest(&network));
                    })
                    .await;
                }
                Err(e) => {
                    if !failing {
                        tracing::warn!(
                            network = %self.network, error = %e,
                            "MCP mint's chain window not built; minting waits for it"
                        );
                    }
                    failing = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_call_the_node_limits_is_tried_again_at_its_pace() {
        // Refused three times, then answered: the call succeeds.
        let tries = Mutex::new(0);
        let started = tokio::time::Instant::now();
        let got = paced(|| {
            let n = {
                let mut t = tries.lock().unwrap();
                *t += 1;
                *t
            };
            std::future::ready(if n <= 3 {
                Err(NodeError::Limited { retry_after: None })
            } else {
                Ok(n)
            })
        })
        .await;
        assert_eq!(got.unwrap(), 4);
        assert_eq!(started.elapsed(), Duration::from_millis(1750));

        // Always refused: given up after the last wait, with the 429.
        let tries = Mutex::new(0u32);
        let got: Result<(), _> = paced(|| {
            *tries.lock().unwrap() += 1;
            std::future::ready(Err(NodeError::Limited { retry_after: None }))
        })
        .await;
        assert!(matches!(got, Err(NodeError::Limited { .. })));
        assert_eq!(*tries.lock().unwrap(), PACED_WAITS.len() as u32 + 1);

        // The node's Retry-After is what is waited, capped.
        for (asked, waited) in [(3, 3), (90, 30)] {
            let tries = Mutex::new(0u32);
            let started = tokio::time::Instant::now();
            let got = paced(|| {
                let n = {
                    let mut t = tries.lock().unwrap();
                    *t += 1;
                    *t
                };
                std::future::ready(if n == 1 {
                    Err(NodeError::Limited {
                        retry_after: Some(Duration::from_secs(asked)),
                    })
                } else {
                    Ok(n)
                })
            })
            .await;
            assert_eq!(got.unwrap(), 2);
            assert_eq!(started.elapsed(), Duration::from_secs(waited));
        }

        // Any other error is not retried.
        let tries = Mutex::new(0u32);
        let got: Result<(), _> = paced(|| {
            *tries.lock().unwrap() += 1;
            std::future::ready(Err(NodeError::Http(500)))
        })
        .await;
        assert!(matches!(got, Err(NodeError::Http(500))));
        assert_eq!(*tries.lock().unwrap(), 1);
    }
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// A chain whose block at each height is `[fork byte, height bytes]`,
    /// with a fork from a given height up.
    struct Chain {
        fork_from: u64,
        fork: u8,
        calls: Mutex<Vec<u64>>,
    }

    fn hash(fork: u8, h: u64) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0] = fork;
        out[24..].copy_from_slice(&h.to_be_bytes());
        out
    }

    impl Chain {
        fn at(&self, h: u64) -> [u8; 32] {
            hash(if h >= self.fork_from { self.fork } else { 0 }, h)
        }
    }

    async fn build(w: &ChainWindow, c: &Chain, tip: u64) {
        c.calls.lock().unwrap().clear();
        let built = w
            .update(tip, c.at(tip), |h| {
                c.calls.lock().unwrap().push(h);
                std::future::ready(Ok(c.at(h)))
            })
            .await
            .unwrap();
        assert!(built);
    }

    #[tokio::test]
    async fn the_window_follows_new_blocks_and_reorgs_cheaply() {
        let w = ChainWindow::new("regtest");
        let mut c = Chain {
            fork_from: u64::MAX,
            fork: 0,
            calls: Mutex::new(Vec::new()),
        };
        assert_eq!(w.on_best_chain(1, &[0; 32]), OnChain::Unknown);
        build(&w, &c, 1000).await;
        assert_eq!(c.calls.lock().unwrap().len(), WINDOW as usize + 3);
        assert_eq!(w.on_best_chain(1000, &c.at(1000)), OnChain::Yes);
        assert_eq!(w.on_best_chain(856, &c.at(856)), OnChain::Yes);
        assert_eq!(w.on_best_chain(855, &c.at(855)), OnChain::Unknown);
        assert_eq!(w.on_best_chain(1001, &c.at(1001)), OnChain::No);

        // One new block: one call below the tip.
        build(&w, &c, 1001).await;
        assert_eq!(
            *c.calls.lock().unwrap(),
            [1000, 857, 929, 1001],
            "one below, then the bottom, the middle and the tip again"
        );
        assert_eq!(w.on_best_chain(857, &c.at(857)), OnChain::Yes);
        assert_eq!(w.on_best_chain(856, &c.at(856)), OnChain::Unknown);

        // A reorg of the top three blocks, to a longer chain.
        c.fork_from = 999;
        c.fork = 1;
        build(&w, &c, 1002).await;
        assert_eq!(
            *c.calls.lock().unwrap(),
            [1001, 1000, 999, 998, 858, 930, 1002]
        );
        assert_eq!(w.on_best_chain(999, &hash(0, 999)), OnChain::No);
        assert_eq!(w.on_best_chain(999, &hash(1, 999)), OnChain::Yes);
        assert_eq!(w.on_best_chain(998, &hash(0, 998)), OnChain::Yes);

        // A reorg to a shorter chain drops the heights above its tip.
        c.fork_from = 1000;
        c.fork = 2;
        build(&w, &c, 1000).await;
        assert_eq!(w.on_best_chain(1001, &hash(1, 1001)), OnChain::No);
        assert_eq!(w.on_best_chain(1000, &hash(2, 1000)), OnChain::Yes);
        // ... and fills the bottom it now reaches again.
        assert_eq!(w.on_best_chain(856, &c.at(856)), OnChain::Yes);
    }

    /// A reorg between the calls of one build: the hashes asked before it
    /// are the old chain's and those after it the new one's. The window is
    /// not installed, and the next build (from the new tip) is clean.
    #[tokio::test]
    async fn a_reorg_during_a_build_installs_nothing() {
        let w = ChainWindow::new("regtest");
        let c = Chain {
            fork_from: u64::MAX,
            fork: 0,
            calls: Mutex::new(Vec::new()),
        };
        build(&w, &c, 900).await;
        // The node's tip was 1000 when polled; after five calls it reorgs
        // from 990.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let at = |h: u64| {
            let reorged = calls.fetch_add(1, Ordering::SeqCst) >= 5;
            hash(if reorged && h >= 990 { 7 } else { 0 }, h)
        };
        let built = w
            .update(1000, hash(0, 1000), |h| std::future::ready(Ok(at(h))))
            .await
            .unwrap();
        assert!(!built, "the tip moved during the build");
        assert_eq!(w.tip(), Some((900, c.at(900))), "the last window stays");
        assert_eq!(w.on_best_chain(992, &hash(7, 992)), OnChain::No);
        assert_eq!(w.highest_tip(), Some(900));
        // Built again from the new tip, the window is the new chain's.
        let built = w
            .update(1000, hash(7, 1000), |h| {
                std::future::ready(Ok(hash(if h >= 990 { 7 } else { 0 }, h)))
            })
            .await
            .unwrap();
        assert!(built);
        assert_eq!(w.on_best_chain(992, &hash(7, 992)), OnChain::Yes);
        assert_eq!(w.on_best_chain(989, &hash(0, 989)), OnChain::Yes);
    }

    /// The chain goes to another branch and back during one build (A, B,
    /// A): the tip is A's again at the end, but the window would hold B's
    /// hashes at the heights asked meanwhile. Rechecking the lowest and the
    /// middle height catches a flap over either.
    #[tokio::test]
    async fn a_flap_during_a_build_over_the_middle_or_bottom_installs_nothing() {
        // A fresh window for tip 1000 spans 856 to 1000; the walk asks 999,
        // 998, ... in call order, so call n asks height 1000 - n.
        for (calls, fork_from) in [(60..=80, 900), (139..=144, 850)] {
            let w = ChainWindow::new("regtest");
            let n = std::sync::atomic::AtomicU64::new(0);
            let built = w
                .update(1000, hash(0, 1000), |h| {
                    let call = n.fetch_add(1, Ordering::SeqCst) + 1;
                    let on_b = calls.contains(&call) && h >= fork_from;
                    std::future::ready(Ok(hash(if on_b { 9 } else { 0 }, h)))
                })
                .await
                .unwrap();
            assert!(!built, "a flap over calls {calls:?} was installed");
            assert_eq!(w.tip(), None);
        }
    }

    #[tokio::test]
    async fn a_failed_build_leaves_the_last_window_whole() {
        let w = ChainWindow::new("regtest");
        let c = Chain {
            fork_from: u64::MAX,
            fork: 0,
            calls: Mutex::new(Vec::new()),
        };
        build(&w, &c, 10).await;
        let answers: HashMap<u64, [u8; 32]> = HashMap::new();
        let e = w
            .update(12, c.at(12), |h| {
                std::future::ready(
                    answers
                        .get(&h)
                        .copied()
                        .ok_or(NodeError::Transport("down".into())),
                )
            })
            .await;
        assert!(e.is_err());
        assert_eq!(w.tip(), Some((10, c.at(10))));
        // A short chain: the window starts at genesis.
        assert_eq!(w.on_best_chain(0, &c.at(0)), OnChain::Yes);
    }
}
