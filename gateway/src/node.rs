//! The gateway's client for the node's JSON-RPC.
//!
//! The only way to call the node is [`NodeClient::call`], which takes a
//! [`Method`]. The enum is the allowlist: a method that is not a variant
//! cannot be sent, whatever a visitor asks for.

use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::config::NetworkConfig;

/// Every node method the gateway may call. Read-only, and each one's answer
/// is projected field by field before anything is served (see `status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    GetBlockchainInfo,
    GetNetworkInfo,
    Uptime,
    /// The crawl's counts (satd 0.8 and later). Counts only: the node never
    /// puts an address or a user agent in it.
    GetCrawlInfo,
    /// The crawl's reachable set, keyed: a node ID per clearnet node, never
    /// an address. Sent only by [`ExportClient`], always with no parameters,
    /// which is the keyed form; the raw form (`raw=true`) cannot be asked
    /// for. Every answer is checked before it is kept (`crate::history`).
    DumpCrawlSnapshot,
    /// "Is my node counted?" (satd 0.8 and later): a live dial of one
    /// address, and the crawl book's record of it when the visitor's own
    /// address is that address's IP. Sent only by [`CheckClient`], with the
    /// visitor's address and the visitor's IP; the node writes nothing for
    /// it. Its answer is projected field by field (`crate::check`).
    CheckCrawlNode,
    /// The hash of the best chain's block at a height: the MCP mint's view
    /// of the chain's last blocks (`crate::mcp::chain`). Sent only by
    /// [`NodeClient::block_hash`], with a height.
    GetBlockHash,
    /// The NAP aggregator's report (`crate::nap`): weights and counts per
    /// key and value, no outpoint and no peer address. Read-only; the
    /// node computes it once per tip and set.
    GetNapReport,
    /// A visitor's NAP attestation, handed to the node to store and publish
    /// (`crate::nap_submit`). It adds to the node's store and changes
    /// nothing else; the node checks every rule and the signature first.
    /// Sent only by [`NapSubmitClient`], with the message and signature the
    /// gateway has checked the shape of. Its answer is projected field by
    /// field. Removing an attestation is not, and will not be, here.
    SubmitNapAttestation,
}

impl Method {
    pub const ALL: [Method; 9] = [
        Method::GetBlockchainInfo,
        Method::GetNetworkInfo,
        Method::Uptime,
        Method::GetCrawlInfo,
        Method::DumpCrawlSnapshot,
        Method::CheckCrawlNode,
        Method::GetBlockHash,
        Method::GetNapReport,
        Method::SubmitNapAttestation,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Method::GetBlockchainInfo => "getblockchaininfo",
            Method::GetNetworkInfo => "getnetworkinfo",
            Method::Uptime => "uptime",
            Method::GetCrawlInfo => "getcrawlinfo",
            Method::DumpCrawlSnapshot => "dumpcrawlsnapshot",
            Method::CheckCrawlNode => "checkcrawlnode",
            Method::GetBlockHash => "getblockhash",
            Method::GetNapReport => "getnapreport",
            Method::SubmitNapAttestation => "submitnapattestation",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("node unreachable: {0}")]
    Transport(String),
    #[error("node credentials: {0}")]
    Credentials(String),
    #[error("node answered HTTP {0}")]
    Http(u16),
    /// HTTP 429, whatever the body: the node's limit for this token, or its
    /// work queue full. `retry_after` is the node's `Retry-After`, if sent.
    #[error("node refused the call for its rate limit (HTTP 429)")]
    Limited { retry_after: Option<Duration> },
    #[error("node error {code}: {message}")]
    Rpc {
        code: i64,
        message: String,
        /// The error's `data`, when it has one: a check refused as too soon
        /// says when to try again there.
        data: Option<Value>,
    },
    #[error("node answer malformed: {0}")]
    Malformed(String),
}

#[derive(Debug, Clone)]
enum Auth {
    None,
    /// Read on every call: the node writes a new cookie at each start.
    CookieFile(PathBuf),
    Bearer(String),
}

#[derive(Debug, Clone)]
pub struct NodeClient {
    http: reqwest::Client,
    url: String,
    auth: Auth,
    max_bytes: usize,
}

/// A node answer larger than this is refused unread. The status methods
/// answer in a few kilobytes.
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// The keyed export's cap: on mainnet it is a few megabytes of JSON.
const MAX_EXPORT_BYTES: usize = 64 * 1024 * 1024;

fn read_token(path: &std::path::Path) -> Result<String, NodeError> {
    let token = std::fs::read_to_string(path)
        .map_err(|e| NodeError::Credentials(format!("{}: {e}", path.display())))?;
    let token = token.trim().to_owned();
    if token.is_empty() {
        return Err(NodeError::Credentials(format!("{}: empty", path.display())));
    }
    Ok(token)
}

fn http_client(timeout: Duration) -> Result<reqwest::Client, NodeError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(timeout)
        .build()
        .map_err(|e| NodeError::Transport(e.to_string()))
}

/// The client for the crawl's keyed export, and nothing else.
///
/// On satd 0.8.0 and later the keyed export needs only `crawl:export`, a
/// permission for that call alone; an older satd gives it only to
/// `rpc:write`, which could also stop the node. Either way the token is a
/// credential of its own (`crawl_export_token_file`), held only by this
/// client, and this client has one call: the keyed export, with no
/// parameters. The status poll keeps its read-only credential.
#[derive(Debug, Clone)]
pub struct ExportClient {
    inner: NodeClient,
}

impl ExportClient {
    /// `None` when the network has no export token: no history is kept.
    pub fn new(net: &NetworkConfig) -> Result<Option<Self>, NodeError> {
        let Some(path) = &net.crawl_export_token_file else {
            return Ok(None);
        };
        Ok(Some(Self {
            inner: NodeClient {
                http: http_client(Duration::from_secs(120))?,
                url: net.rpc_url.clone(),
                auth: Auth::Bearer(read_token(path)?),
                max_bytes: MAX_EXPORT_BYTES,
            },
        }))
    }

    /// `dumpcrawlsnapshot` with no parameters: the keyed export, read but
    /// not parsed ([`RawAnswer::result`] parses it).
    pub async fn dump_keyed(&self) -> Result<RawAnswer, NodeError> {
        self.inner.call_raw(Method::DumpCrawlSnapshot).await
    }
}

/// The client for the node check, and nothing else.
///
/// The node cannot verify the requester a check names: whoever holds this
/// token can learn the node ID of any clearnet address by naming its IP.
/// So the token is a credential of its own (`crawl_check_token_file`, which
/// needs only `crawl:check`), held only by this client, and this client has
/// one call. Its caller passes the visitor's address as the gateway saw it
/// ([`crate::http::client_addr`]), never one the visitor wrote.
#[derive(Debug, Clone)]
pub struct CheckClient {
    inner: NodeClient,
}

/// A check is bounded by the crawl's session cap: the node answers within
/// a minute.
const CHECK_TIMEOUT: Duration = Duration::from_secs(90);

impl CheckClient {
    /// `None` when the network has no check token: the site offers no check.
    pub fn new(net: &NetworkConfig) -> Result<Option<Self>, NodeError> {
        let Some(path) = &net.crawl_check_token_file else {
            return Ok(None);
        };
        Ok(Some(Self {
            inner: NodeClient {
                http: http_client(CHECK_TIMEOUT)?,
                url: net.rpc_url.clone(),
                auth: Auth::Bearer(read_token(path)?),
                max_bytes: MAX_ANSWER_BYTES,
            },
        }))
    }

    /// `checkcrawlnode address [requester]`. With no requester (an onion
    /// visitor, who has no address of its own) the node only dials.
    pub async fn check(
        &self,
        address: &str,
        requester: Option<std::net::IpAddr>,
    ) -> Result<Value, NodeError> {
        let params = match requester {
            Some(r) => json!([address, r.to_canonical().to_string()]),
            None => json!([address]),
        };
        self.inner
            .call_raw_with(Method::CheckCrawlNode, params)
            .await?
            .result()
    }
}

/// The client for NAP submissions, and nothing else.
///
/// A submission writes to the node's attestation store, so the token is a
/// credential of its own (`nap_submit_token_file`): on a satd with the
/// `nap:submit` capability it needs only that; an older satd gives the call
/// only to `rpc:write`, which could also stop the node. Either way only this
/// client holds the token, and this client has one call.
#[derive(Debug, Clone)]
pub struct NapSubmitClient {
    inner: NodeClient,
}

/// A submission verifies one signature, or finalizes one PSBT: the node
/// answers in well under a second unless it is very busy.
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(30);

impl NapSubmitClient {
    /// `None` when the network has no submission token: the site takes no
    /// attestations there.
    pub fn new(net: &NetworkConfig) -> Result<Option<Self>, NodeError> {
        let Some(path) = &net.nap_submit_token_file else {
            return Ok(None);
        };
        Ok(Some(Self {
            inner: NodeClient {
                http: http_client(SUBMIT_TIMEOUT)?,
                url: net.rpc_url.clone(),
                auth: Auth::Bearer(read_token(path)?),
                max_bytes: MAX_ANSWER_BYTES,
            },
        }))
    }

    /// `submitnapattestation message signature`.
    pub async fn submit(&self, message: &str, signature: &str) -> Result<Value, NodeError> {
        self.inner
            .call_raw_with(Method::SubmitNapAttestation, json!([message, signature]))
            .await?
            .result()
    }
}

impl NodeClient {
    pub fn new(net: &NetworkConfig) -> Result<Self, NodeError> {
        let auth = match (&net.rpc_cookie_file, &net.rpc_token_file) {
            (Some(path), None) => Auth::CookieFile(path.clone()),
            (None, Some(path)) => Auth::Bearer(read_token(path)?),
            (None, None) => Auth::None,
            (Some(_), Some(_)) => {
                return Err(NodeError::Credentials(
                    "both a cookie file and a token file".into(),
                ));
            }
        };
        Ok(Self {
            http: http_client(Duration::from_secs(10))?,
            url: net.rpc_url.clone(),
            auth,
            max_bytes: MAX_ANSWER_BYTES,
        })
    }

    async fn authorization(&self) -> Result<Option<String>, NodeError> {
        match &self.auth {
            Auth::None => Ok(None),
            Auth::Bearer(token) => Ok(Some(format!("Bearer {token}"))),
            Auth::CookieFile(path) => {
                let cookie = tokio::fs::read_to_string(path)
                    .await
                    .map_err(|e| NodeError::Credentials(format!("{}: {e}", path.display())))?;
                let encoded = base64::engine::general_purpose::STANDARD.encode(cookie.trim());
                Ok(Some(format!("Basic {encoded}")))
            }
        }
    }

    /// The same client, refusing an answer over `max` bytes instead.
    pub fn with_answer_cap(mut self, max: usize) -> Self {
        self.max_bytes = max;
        self
    }

    /// Call one allowlisted method with no parameters. The keyed export
    /// goes through [`ExportClient`] only.
    pub async fn call(&self, method: Method) -> Result<Value, NodeError> {
        let answer = self.call_raw(method).await?;
        answer.result()
    }

    /// `getblockhash height`: the best chain's block at `height`.
    pub async fn block_hash(&self, height: u64) -> Result<Value, NodeError> {
        self.call_raw_with(Method::GetBlockHash, json!([height]))
            .await?
            .result()
    }

    /// Send the call and read the answer whole, unparsed.
    async fn call_raw(&self, method: Method) -> Result<RawAnswer, NodeError> {
        self.call_raw_with(method, json!([])).await
    }

    async fn call_raw_with(&self, method: Method, params: Value) -> Result<RawAnswer, NodeError> {
        let body = json!({"jsonrpc": "2.0", "id": 0, "method": method.name(), "params": params});
        let mut request = self.http.post(&self.url).json(&body);
        if let Some(value) = self.authorization().await? {
            request = request.header(reqwest::header::AUTHORIZATION, value);
        }
        let response = request
            .send()
            .await
            .map_err(|e| NodeError::Transport(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        let retry_after = retry_after(response.headers());
        let bytes = read_capped(response, self.max_bytes).await?;
        Ok(RawAnswer {
            status,
            retry_after,
            bytes,
        })
    }
}

/// A node's answer as read, before it is parsed. The keyed export's runs to
/// megabytes, so it is parsed off the async workers.
#[derive(Debug)]
pub struct RawAnswer {
    status: u16,
    retry_after: Option<Duration>,
    bytes: Vec<u8>,
}

/// `Retry-After` in seconds, the form satd sends; a date is not read.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
        .map(Duration::from_secs)
}

impl RawAnswer {
    /// The call's `result`, or its error.
    pub fn result(&self) -> Result<Value, NodeError> {
        // A 429 is the node's limit, whatever its body says: satd's
        // work-queue shed answers one with a JSON-RPC error body.
        if self.status == 429 {
            return Err(NodeError::Limited {
                retry_after: self.retry_after,
            });
        }
        let ok = (200..300).contains(&self.status);
        // Core answers an RPC error with a non-2xx status and a JSON body,
        // so the body is read first and the status judged after.
        let mut answer: Value = match serde_json::from_slice(&self.bytes) {
            Ok(v) => v,
            Err(_) if !ok => return Err(NodeError::Http(self.status)),
            Err(e) => return Err(NodeError::Malformed(e.to_string())),
        };
        if let Some(error) = answer.get("error").filter(|e| !e.is_null()) {
            return Err(NodeError::Rpc {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                data: error.get("data").filter(|d| !d.is_null()).cloned(),
            });
        }
        if !ok {
            return Err(NodeError::Http(self.status));
        }
        match answer.get_mut("result") {
            Some(result) => Ok(result.take()),
            None => Err(NodeError::Malformed("no result".into())),
        }
    }
}

async fn read_capped(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, NodeError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| NodeError::Transport(e.without_url().to_string()))?
    {
        if bytes.len() + chunk.len() > max {
            return Err(NodeError::Malformed(format!("answer over {max} bytes")));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_429_is_the_nodes_limit_whatever_its_body() {
        // satd's work-queue shed: 429 with a JSON-RPC error body.
        let shed = RawAnswer {
            status: 429,
            retry_after: Some(Duration::from_secs(1)),
            bytes: br#"{"result":null,"error":{"code":-32603,"message":"Server busy: RPC work queue full"},"id":null}"#.to_vec(),
        };
        assert!(matches!(
            shed.result(),
            Err(NodeError::Limited { retry_after: Some(d) }) if d == Duration::from_secs(1)
        ));
        // A token's limit: 429 with plain text.
        let limited = RawAnswer {
            status: 429,
            retry_after: None,
            bytes: b"rate limited".to_vec(),
        };
        assert!(matches!(
            limited.result(),
            Err(NodeError::Limited { retry_after: None })
        ));
        // Another error status with a JSON-RPC body is still the RPC error.
        let rpc = RawAnswer {
            status: 500,
            retry_after: None,
            bytes: br#"{"result":null,"error":{"code":-8,"message":"no"},"id":0}"#.to_vec(),
        };
        assert!(matches!(rpc.result(), Err(NodeError::Rpc { code: -8, .. })));
    }

    #[test]
    fn retry_after_is_read_in_seconds() {
        let mut h = reqwest::header::HeaderMap::new();
        assert_eq!(retry_after(&h), None);
        h.insert(reqwest::header::RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(retry_after(&h), Some(Duration::from_secs(7)));
        h.insert(
            reqwest::header::RETRY_AFTER,
            "Wed, 21 Oct 2026 07:28:00 GMT".parse().unwrap(),
        );
        assert_eq!(retry_after(&h), None);
    }

    /// The allowlist holds read-only methods, the crawl's keyed export,
    /// which only `ExportClient` sends and only in its keyed form, the node
    /// check, which only `CheckClient` sends and which writes nothing on the
    /// node, and NAP submission, which only `NapSubmitClient` sends and
    /// which adds a visitor's attestation to the node's store and nothing
    /// more. NAP's report is read-only. `removenapattestation`, or any other
    /// method that removes, replays or exports attestations, is not here and
    /// must never be. A method that changes the node, or one whose answer the
    /// gateway does not check and project, must not be added without
    /// changing this test deliberately.
    #[test]
    fn allowlist_is_the_read_only_methods_the_keyed_export_the_check_and_nap_submission() {
        let names: Vec<_> = Method::ALL.iter().map(|m| m.name()).collect();
        assert_eq!(
            names,
            [
                "getblockchaininfo",
                "getnetworkinfo",
                "uptime",
                "getcrawlinfo",
                "dumpcrawlsnapshot",
                "checkcrawlnode",
                "getblockhash",
                "getnapreport",
                "submitnapattestation"
            ]
        );
        for never in [
            "removenapattestation",
            "exportnapsnapshot",
            "replaynapsnapshot",
        ] {
            assert!(!names.contains(&never), "{never} is allowlisted");
        }
    }
}
