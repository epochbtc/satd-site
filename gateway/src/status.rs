//! The node status snapshot: what the home page shows about the node.
//!
//! A poller asks the node on a timer and stores the projected answer. A
//! request is answered from the stored snapshot and never reaches the node.
//! When the node cannot be asked, the last snapshot stays and is marked
//! stale, so the site degrades to old numbers instead of errors.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::crawl::Crawl;
use crate::node::{Method, NodeClient, NodeError};

/// How often `getcrawlinfo` is asked by default: its counts move by the
/// minute, and the node walks its whole book to answer.
pub const CRAWL_POLL_SECS: u64 = 60;

/// The node's status as served. Every field is copied out of the node's
/// answer by name: nothing else the node says is passed on. In particular
/// `getnetworkinfo`'s `localaddresses` (the node's own addresses) and its
/// warnings are left behind.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NodeStatus {
    pub chain: String,
    pub height: u64,
    pub headers: u64,
    pub best_block_hash: String,
    pub initial_block_download: bool,
    /// The node's user agent, `/satd:0.8.0/`.
    pub user_agent: String,
    pub protocol_version: u64,
    pub connections: u64,
    pub connections_in: u64,
    pub connections_out: u64,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub network: String,
    /// When the node last answered, Unix seconds.
    pub fetched_at: u64,
    /// The node did not answer the latest poll: `node` is from `fetched_at`.
    pub stale: bool,
    pub node: NodeStatus,
    /// The crawl's counts, served by `/api/v1/{network}/network` and not
    /// by `/status`. `None` until `getcrawlinfo` has answered once.
    #[serde(skip)]
    pub crawl: Option<Crawl>,
    /// When `getcrawlinfo` was last asked, answered or not, Unix seconds.
    #[serde(skip)]
    pub crawl_asked_at: u64,
}

impl Snapshot {
    /// The crawl as served: stale if it was not answered at its last ask,
    /// or if the node did not answer the latest poll at all.
    pub fn crawl_served(&self) -> Option<Crawl> {
        self.crawl.clone().map(|mut c| {
            c.stale |= self.stale;
            c
        })
    }
}

fn field<'a>(value: &'a Value, method: Method, name: &str) -> Result<&'a Value, NodeError> {
    value
        .get(name)
        .ok_or_else(|| NodeError::Malformed(format!("{}: no {name}", method.name())))
}

fn string(value: &Value, method: Method, name: &str) -> Result<String, NodeError> {
    field(value, method, name)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| NodeError::Malformed(format!("{}: {name} is not a string", method.name())))
}

fn number(value: &Value, method: Method, name: &str) -> Result<u64, NodeError> {
    field(value, method, name)?
        .as_u64()
        .ok_or_else(|| NodeError::Malformed(format!("{}: {name} is not a count", method.name())))
}

impl NodeStatus {
    pub fn project(chain: &Value, network: &Value, uptime: &Value) -> Result<Self, NodeError> {
        use Method::{GetBlockchainInfo as C, GetNetworkInfo as N};
        Ok(Self {
            chain: string(chain, C, "chain")?,
            height: number(chain, C, "blocks")?,
            headers: number(chain, C, "headers")?,
            best_block_hash: string(chain, C, "bestblockhash")?,
            initial_block_download: field(chain, C, "initialblockdownload")?
                .as_bool()
                .ok_or_else(|| {
                    NodeError::Malformed(
                        "getblockchaininfo: initialblockdownload is not a boolean".into(),
                    )
                })?,
            user_agent: string(network, N, "subversion")?,
            protocol_version: number(network, N, "protocolversion")?,
            connections: number(network, N, "connections")?,
            connections_in: number(network, N, "connections_in")?,
            connections_out: number(network, N, "connections_out")?,
            uptime_secs: uptime
                .as_u64()
                .ok_or_else(|| NodeError::Malformed("uptime: not a count".into()))?,
        })
    }

    pub async fn fetch(client: &NodeClient) -> Result<Self, NodeError> {
        let chain = client.call(Method::GetBlockchainInfo).await?;
        let network = client.call(Method::GetNetworkInfo).await?;
        let uptime = client.call(Method::Uptime).await?;
        Self::project(&chain, &network, &uptime)
    }
}

/// One network's stored snapshot. `None` until the node has answered once.
#[derive(Debug)]
pub struct StatusCache {
    network: String,
    inner: RwLock<Option<Arc<Snapshot>>>,
    /// `getcrawlinfo` failed at its last ask: logged once per outage.
    crawl_failing: AtomicBool,
    /// `getcrawlinfo` is asked at most this often, in seconds.
    crawl_every: u64,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl StatusCache {
    pub fn new(network: impl Into<String>) -> Self {
        Self::with_crawl_every(network, CRAWL_POLL_SECS)
    }

    pub fn with_crawl_every(network: impl Into<String>, crawl_every: u64) -> Self {
        Self {
            network: network.into(),
            inner: RwLock::new(None),
            crawl_failing: AtomicBool::new(false),
            crawl_every,
        }
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    pub fn get(&self) -> Option<Arc<Snapshot>> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn store(&self, node: NodeStatus, crawl: Option<Crawl>, crawl_asked_at: u64) {
        let snapshot = Snapshot {
            network: self.network.clone(),
            fetched_at: unix_now(),
            stale: false,
            node,
            crawl,
            crawl_asked_at,
        };
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(snapshot));
    }

    /// The node did not answer: keep what is stored and mark it stale.
    pub fn mark_stale(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = guard.as_ref()
            && !current.stale
        {
            let mut snapshot = (**current).clone();
            snapshot.stale = true;
            *guard = Some(Arc::new(snapshot));
        }
    }

    /// The crawl's latest ask, set into the stored snapshot: the node's
    /// status there is not touched.
    fn store_crawl(&self, crawl: Option<Crawl>, asked_at: u64) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = guard.as_ref() {
            let mut snapshot = (**current).clone();
            snapshot.crawl = crawl;
            snapshot.crawl_asked_at = asked_at;
            *guard = Some(Arc::new(snapshot));
        }
    }

    /// One poll: ask the node, store or mark stale. Returns the error, if
    /// any, for the caller to log.
    ///
    /// The node's status is stored as soon as it answers. The crawl is
    /// asked after it, at most every `crawl_every` seconds, and fails on its
    /// own: when the node answers its status but not `getcrawlinfo`, the
    /// last counts are kept, marked stale. A slow `getcrawlinfo` (the node
    /// walks its whole book) holds back nothing but the crawl.
    pub async fn refresh(&self, client: &NodeClient) -> Result<(), NodeError> {
        let node = match NodeStatus::fetch(client).await {
            Ok(node) => node,
            Err(e) => {
                self.mark_stale();
                return Err(e);
            }
        };
        let now = unix_now();
        let last = self.get();
        let (kept, asked_at) = last
            .as_ref()
            .map_or((None, 0), |l| (l.crawl.clone(), l.crawl_asked_at));
        self.store(node, kept.clone(), asked_at);
        if last.is_some() && now.saturating_sub(asked_at) < self.crawl_every {
            return Ok(());
        }
        let crawl = match Crawl::fetch(client, now).await {
            Ok(crawl) => {
                if self.crawl_failing.swap(false, Ordering::Relaxed) {
                    tracing::info!(network = %self.network, "getcrawlinfo answering again");
                }
                Some(crawl)
            }
            Err(e) => {
                if !self.crawl_failing.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        network = %self.network, error = %e,
                        "getcrawlinfo failed; the last counts are kept, marked stale"
                    );
                }
                kept.map(|mut c| {
                    c.stale = true;
                    c
                })
            }
        };
        self.store_crawl(crawl, now);
        Ok(())
    }

    /// Poll for ever. The first poll happens at once.
    pub async fn run(self: Arc<Self>, client: NodeClient, interval: Duration) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut failing = false;
        loop {
            ticker.tick().await;
            match self.refresh(&client).await {
                Ok(()) => {
                    if failing {
                        tracing::info!(network = %self.network, "node answering again");
                    }
                    failing = false;
                }
                Err(e) => {
                    // Logged once per outage, not once per poll.
                    if !failing {
                        tracing::warn!(network = %self.network, error = %e, "node poll failed");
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
    use serde_json::json;

    pub(crate) fn chain() -> Value {
        json!({"chain": "regtest", "blocks": 101, "headers": 101,
               "bestblockhash": "00".repeat(32), "initialblockdownload": false,
               "warnings": ["do not serve me"]})
    }
    pub(crate) fn network() -> Value {
        json!({"subversion": "/satd:0.8.0/", "protocolversion": 70016,
               "connections": 10, "connections_in": 2, "connections_out": 8,
               "localaddresses": [{"address": "203.0.113.7", "port": 8333, "score": 1}]})
    }

    #[test]
    fn projection_copies_named_fields_only() {
        let status = NodeStatus::project(&chain(), &network(), &json!(42)).unwrap();
        assert_eq!(status.height, 101);
        assert_eq!(status.user_agent, "/satd:0.8.0/");
        assert_eq!(status.uptime_secs, 42);
        // The node's own address and its warnings are not in what is served.
        let served = serde_json::to_string(&status).unwrap();
        assert!(!served.contains("203.0.113.7"), "{served}");
        assert!(!served.contains("do not serve me"), "{served}");
    }

    #[test]
    fn a_missing_field_is_an_error_not_a_default() {
        let mut c = chain();
        c.as_object_mut().unwrap().remove("blocks");
        let e = NodeStatus::project(&c, &network(), &json!(1)).unwrap_err();
        assert!(e.to_string().contains("blocks"), "{e}");
    }

    #[test]
    fn stale_keeps_the_last_snapshot() {
        let cache = StatusCache::new("regtest");
        assert!(cache.get().is_none());
        cache.mark_stale();
        assert!(
            cache.get().is_none(),
            "nothing to mark before a first answer"
        );
        cache.store(
            NodeStatus::project(&chain(), &network(), &json!(1)).unwrap(),
            None,
            0,
        );
        assert!(!cache.get().unwrap().stale);
        cache.mark_stale();
        let snapshot = cache.get().unwrap();
        assert!(snapshot.stale);
        assert_eq!(snapshot.node.height, 101);
        cache.store(
            NodeStatus::project(&chain(), &network(), &json!(2)).unwrap(),
            None,
            0,
        );
        assert!(!cache.get().unwrap().stale);
    }
}
