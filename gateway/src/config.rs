//! The gateway's configuration: one TOML file.
//!
//! Unknown keys are an error, so a misspelt limit cannot silently leave the
//! default in force.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("config: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where the gateway listens. Loopback unless a proxy on another host
    /// fronts it.
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    /// The built frontend. Without it only the JSON API is served.
    #[serde(default)]
    pub static_dir: Option<PathBuf>,
    /// Where the gateway keeps what it collects: the crawl's keyed exports
    /// and the history built from them, one directory per network. Needed
    /// when any network has a `crawl_export_token_file`.
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
    /// Proxies whose `X-Forwarded-For` is believed. A request from any
    /// other peer is limited by its socket address.
    #[serde(default)]
    pub trusted_proxies: Vec<IpAddr>,
    #[serde(default)]
    pub limits: Limits,
    /// Who runs the site, for its about page.
    #[serde(default)]
    pub site: SiteConfig,
    /// The MCP token mint. Without it the site mints no tokens.
    #[serde(default)]
    pub mcp: Option<McpConfig>,
    /// The public JSON-RPC endpoint. Without it the site serves none.
    #[serde(default)]
    pub rpc: Option<RpcConfig>,
    /// The public event stream for the SDKs (gRPC). Without it the site
    /// serves none.
    #[serde(default)]
    pub events: Option<EventsConfig>,
    /// The onion service's listener. Without it the gateway has one
    /// listener, `listen`.
    #[serde(default)]
    pub onion: Option<OnionConfig>,
    /// The wallet onion: a second onion service, of its own, carrying the
    /// node's Electrum and Esplora servers for wallets (plan D24). The
    /// gateway does not serve it; the pages only say where it is.
    #[serde(default)]
    pub wallet_onion: Option<WalletOnionConfig>,
    /// The traffic counters' listener ([`crate::metrics`]). Without it the
    /// gateway counts nothing.
    #[serde(default)]
    pub metrics: Option<MetricsConfig>,
    /// The networks served, in the order given. At least one.
    #[serde(rename = "network")]
    pub networks: Vec<NetworkConfig>,
}

/// What the site says about who runs it. Both are shown as plain text.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// A name for whoever runs the site.
    #[serde(default)]
    pub operator: Option<String>,
    /// Where node operators can reach them: an `https://` URL, which the
    /// about and survey method pages link to.
    #[serde(default)]
    pub contact: Option<String>,
    /// The addresses the node's crawl dials from, published on the
    /// survey's method page so an operator can tell the crawler in their
    /// logs. The node does not report them (`getcrawlinfo` says only
    /// whether a bind address or a proxy is set), so they are given here.
    #[serde(default)]
    pub crawler_addresses: Vec<IpAddr>,
    /// The credit the node's country file asks for, shown as text under
    /// the countries table: DB-IP's free file, for one, asks published
    /// counts to name it ("IP to Country Lite by DB-IP").
    #[serde(default)]
    pub country_credit: Option<String>,
    /// A mainnet address (`bc1...`, segwit) to take donations at, shown on
    /// the donate page whatever network the page is under. Without one the
    /// page says the site takes none, and the footer has no link to it.
    #[serde(default)]
    pub donate_address: Option<String>,
}

/// The onion service's own listener ([`crate::onion`]).
///
/// tor's onion service forwards to `listen` with
/// `HiddenServiceExportCircuitID haproxy`, so each connection starts with a
/// PROXY line naming the circuit it came on; a connection without one is
/// closed. Onion clients are limited per circuit, with the same `[limits]`
/// as clearnet clients but in buckets and ceilings of their own, so neither
/// side can spend the other's. No peer of this listener is a trusted proxy.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnionConfig {
    /// Where tor's `HiddenServicePort` points. Loopback only: tor runs on
    /// this host, and anyone who can reach this port names their own
    /// circuit.
    pub listen: SocketAddr,
    /// The service's address (`<56 characters>.onion`). When given, the
    /// site's clearnet pages carry an `Onion-Location` header pointing at
    /// the same page on it, and every page, on both sides, shows it.
    #[serde(default)]
    pub address: Option<String>,
    /// The expected number of hashes a NAP submission's proof-of-work
    /// stamp takes over the onion, at `[mcp]`'s memory and iterations
    /// (plan D22). A stamp needs `[mcp]`: without it the onion side takes
    /// no attestations. The default is meant to be about 20 to 30 seconds
    /// of one core; measure the browser's solver in Tor Browser before
    /// relying on it.
    #[serde(default = "default_nap_stamp_difficulty")]
    pub nap_stamp_difficulty: u64,
}

/// The traffic counters' own listener (`[metrics]`): `GET /metrics` in
/// Prometheus' text format, and nothing else. Loopback only: the counters
/// are the operator's, and neither public listener serves them.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsConfig {
    pub listen: SocketAddr,
}

/// Whether two listen addresses would take the same port: the same
/// address, or the same port where either is the unspecified address. Port
/// 0 is any free port, never the other's.
fn same_listener(a: SocketAddr, b: SocketAddr) -> bool {
    a.port() != 0
        && a.port() == b.port()
        && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}

/// The wallet onion (`[wallet_onion]`): an onion service apart from the
/// site's, on which tor forwards straight to the node's Electrum and
/// Esplora servers, one pair of ports per network (plan D24). It carries no
/// PROXY line and never reaches the gateway, so the gateway neither serves
/// nor limits it: tor's defences and the node's own caps do
/// (deploy/README.md). The pages list it as the wallet onion address.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletOnionConfig {
    /// The service's address (`<56 characters>.onion`): not the site's.
    pub address: String,
    /// The ports it serves each network on, one block per network
    /// (`[[wallet_onion.network]]`). A network without one is not listed.
    #[serde(default, rename = "network")]
    pub networks: Vec<WalletNetworkConfig>,
}

/// The ports the wallet onion serves one network's Electrum and Esplora on:
/// the onion's virtual ports, as tor's `HiddenServicePort` lines name them.
/// At least one of the two.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletNetworkConfig {
    /// A `[[network]]`'s name.
    pub name: String,
    /// Electrum over plain TCP (tor encrypts the link).
    #[serde(default)]
    pub electrum_port: Option<u16>,
    /// Esplora over plain HTTP, at the root (`-esploraprefix` left at `/`).
    #[serde(default)]
    pub esplora_port: Option<u16>,
}

impl WalletOnionConfig {
    /// The ports for `network`, if the wallet onion serves it.
    pub fn network(&self, network: &str) -> Option<&WalletNetworkConfig> {
        self.networks.iter().find(|n| n.name == network)
    }

    fn validate(
        &self,
        networks: &[NetworkConfig],
        site_onion: Option<&str>,
    ) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        if !valid_onion_address(&self.address) {
            return invalid(format!(
                "wallet_onion.address: {:?} is not a version 3 onion address \
                 (56 lowercase base32 characters, then .onion)",
                self.address
            ));
        }
        // One service cannot be both: the site's sends a PROXY line to every
        // port, which the node's Electrum and Esplora servers do not read.
        if site_onion == Some(self.address.as_str()) {
            return invalid(
                "wallet_onion.address must differ from onion.address: the wallet onion is a \
                 service of its own"
                    .into(),
            );
        }
        let mut seen = BTreeSet::new();
        let mut ports = BTreeSet::new();
        for n in &self.networks {
            if !networks.iter().any(|net| net.name == n.name) {
                return invalid(format!(
                    "wallet_onion.network: {:?} is not a [[network]] served",
                    n.name
                ));
            }
            if !seen.insert(n.name.as_str()) {
                return invalid(format!("wallet_onion.network: {:?} is given twice", n.name));
            }
            if n.electrum_port.is_none() && n.esplora_port.is_none() {
                return invalid(format!(
                    "wallet_onion.network {:?}: give electrum_port, esplora_port or both",
                    n.name
                ));
            }
            // One address for every network: each port is one server.
            for port in [n.electrum_port, n.esplora_port].into_iter().flatten() {
                if port == 0 {
                    return invalid(format!("wallet_onion.network {:?}: port 0", n.name));
                }
                if !ports.insert(port) {
                    return invalid(format!(
                        "wallet_onion.network {:?}: port {port} is used twice; each server \
                         needs a port of its own on the one address",
                        n.name
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The default stamp difficulty: about 23 seconds of one desktop core
/// natively at the mint's default memory and iterations (29 ms a hash), and
/// about twice that for one browser worker.
pub const NAP_STAMP_DIFFICULTY: u64 = 800;

fn default_nap_stamp_difficulty() -> u64 {
    NAP_STAMP_DIFFICULTY
}

/// A version 3 onion address: 56 characters of lowercase base32, then
/// `.onion`, decoding to a public key, a checksum that matches it and the
/// version byte 3 (tor's `rend-spec-v3`), so a mistyped address is refused.
pub fn valid_onion_address(address: &str) -> bool {
    use sha3::Digest as _;
    let Some(name) = address.strip_suffix(".onion") else {
        return false;
    };
    if name.len() != 56 {
        return false;
    }
    // Base32 (RFC 4648, lowercase, no padding): 56 characters, 35 bytes.
    let mut bytes = Vec::with_capacity(35);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in name.bytes() {
        let v = match b {
            b'a'..=b'z' => b - b'a',
            b'2'..=b'7' => b - b'2' + 26,
            _ => return false,
        };
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    let (pubkey, rest) = bytes.split_at(32);
    let (checksum, version) = rest.split_at(2);
    if version != [3] {
        return false;
    }
    let mut hash = sha3::Sha3_256::new();
    hash.update(b".onion checksum");
    hash.update(pubkey);
    hash.update(version);
    hash.finalize()[..2] == *checksum
}

/// The longest `operator` or `contact` accepted.
pub const SITE_TEXT_MAX: usize = 200;

/// A contact the pages can put in an `href`: `https://` with a host right
/// after it, and nothing a browser would read as the end of the URL. The
/// gateway escapes it as well, so this keeps the link meaningful, not safe.
/// The text is linked as written, so it must also parse with a host as is:
/// `https://#x` or `https://?x` would leave the link with none.
fn contact_is_link(c: &str) -> bool {
    let Some(rest) = c.strip_prefix("https://") else {
        return false;
    };
    !rest.starts_with(['/', '\\', '?', '#'])
        && !rest
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | '\\'))
        && reqwest::Url::parse(c)
            .is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// A donation address the pages can show and put in a `bitcoin:` link: a
/// mainnet segwit address in lowercase, with a checksum that matches (bech32
/// for version 0, bech32m for 1 and up) and a program of a valid length, so
/// a mistyped or testnet address is refused at load rather than published.
pub fn valid_donate_address(address: &str) -> bool {
    // segwit::decode takes an address in all capitals too; the page shows
    // what is configured, so it must already be in the usual form.
    if address
        .chars()
        .any(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit())
    {
        return false;
    }
    bech32::segwit::decode(address).is_ok_and(|(hrp, _, _)| hrp == bech32::hrp::BC)
}

/// The most `crawler_addresses`: one each of IPv4 and IPv6 for a direct
/// crawl and a proxy's, with room to spare.
pub const CRAWLER_ADDRESSES_MAX: usize = 8;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkConfig {
    /// The name in URLs: `main`, `signet`, `testnet4`, `testnet5` or
    /// `regtest`.
    pub name: String,
    /// The node's JSON-RPC endpoint, `http://127.0.0.1:8332` for example.
    pub rpc_url: String,
    /// A Core-style cookie file, read again on every call so a node restart
    /// needs no gateway restart.
    #[serde(default)]
    pub rpc_cookie_file: Option<PathBuf>,
    /// A file holding a bearer token for the node, read at startup.
    #[serde(default)]
    pub rpc_token_file: Option<PathBuf>,
    /// How often the node is asked for its tip, in seconds.
    #[serde(default = "default_poll_secs")]
    pub poll_secs: u64,
    /// How often the node is asked for its crawl's counts, in seconds. The
    /// node walks its whole crawl book to answer.
    #[serde(default = "default_crawl_poll_secs")]
    pub crawl_poll_secs: u64,
    /// A bearer token for the crawl's keyed export (`dumpcrawlsnapshot`),
    /// read at startup. Without it no history is kept. satd gives the
    /// export only to a token with `rpc:write`, so this token is used for
    /// that one call and nothing else; the status poll keeps the
    /// credential above.
    #[serde(default)]
    pub crawl_export_token_file: Option<PathBuf>,
    /// How often the keyed export is taken, in seconds.
    #[serde(default = "default_crawl_export_secs")]
    pub crawl_export_secs: u64,
    /// A bearer token for the node check (`checkcrawlnode`, satd 0.8.0 and
    /// later), read at startup; it needs only `crawl:check`. Without it the
    /// check page says the site offers no check. The node cannot verify the
    /// visitor's address the gateway passes with each check, so whoever
    /// holds this token can learn the node ID of any address: keep it as
    /// private as the node's export key.
    #[serde(default)]
    pub crawl_check_token_file: Option<PathBuf>,
    /// A bearer token for NAP submissions from the attest page
    /// (`submitnapattestation`), read at startup. On a satd with the
    /// `nap:submit` capability give it only that; satd 0.8.0 gives the call
    /// only to `rpc:write`. The gateway uses it for that one call and
    /// nothing else. Without it the attest page says the site takes no
    /// attestations on the network.
    #[serde(default)]
    pub nap_submit_token_file: Option<PathBuf>,
}

/// The MCP token mint: proof of work for a token (`crate::mcp`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// The HMAC key challenges and tokens are made under: at least 32
    /// bytes as hex (`openssl rand -hex 32`), read at startup. Replacing
    /// it ends every challenge and every token at once.
    pub key_file: PathBuf,
    /// Argon2id's memory per hash, in KiB.
    #[serde(default = "default_mcp_memory_kib")]
    pub memory_kib: u32,
    /// Argon2id's iterations per hash.
    #[serde(default = "default_mcp_iterations")]
    pub iterations: u32,
    /// The expected number of hashes a solution takes. With the memory and
    /// iterations, it sets how long a mint takes; raise it to make tokens
    /// dearer.
    #[serde(default = "default_mcp_difficulty")]
    pub difficulty: u64,
    /// The most solutions checked at once. Each check is one hash, with its
    /// memory.
    #[serde(default = "default_mcp_verifiers")]
    pub verifiers: usize,
    /// The public MCP endpoint, one per network that serves it
    /// (`[[mcp.endpoint]]`). Without any, the site mints tokens but serves
    /// no endpoint.
    #[serde(default, rename = "endpoint")]
    pub endpoints: Vec<McpEndpointConfig>,
    /// A session no request has used for this long, with no stream open,
    /// is closed at the node and its token may open another, in seconds.
    #[serde(default = "default_mcp_session_idle_secs")]
    pub session_idle_secs: u64,
    /// The largest request body read from a client, in bytes.
    #[serde(default = "default_mcp_max_request_bytes")]
    pub max_request_bytes: usize,
    /// The most bytes of one answer passed on to a client; the answer is
    /// cut there. A stream a client keeps open (`GET`) is not capped.
    #[serde(default = "default_mcp_max_answer_bytes")]
    pub max_answer_bytes: usize,
    /// Requests one token may have at the node at once.
    #[serde(default = "default_mcp_in_flight")]
    pub in_flight: u32,
    /// Streams (`GET`) open at the node for every token together. Each
    /// holds a connection to the node for as long as its client keeps it.
    #[serde(default = "default_mcp_max_streams")]
    pub max_streams: usize,
    /// A token refused for its limits this many times within an hour is
    /// dropped: it must be minted again.
    #[serde(default = "default_mcp_drop_after")]
    pub drop_after: u32,
}

/// One network's public MCP endpoint: where the node's MCP server is, and
/// the gateway's own token for it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpEndpointConfig {
    /// A `[[network]]`'s name.
    pub network: String,
    /// The node's MCP server (`-mcpport`), `http://127.0.0.1:<port>/`.
    pub url: String,
    /// A bearer token for it, read at startup. It must hold `mcp:read` and
    /// nothing more: every visitor's call goes out under it, and the node
    /// never sees a visitor's own token.
    pub token_file: PathBuf,
}

/// The public JSON-RPC endpoint (`crate::rpc`): `POST /rpc`, `/signet/rpc`,
/// ..., for a token the mint issued. It needs `[mcp]`, whose tokens open it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcConfig {
    /// One per network that serves it (`[[rpc.endpoint]]`).
    #[serde(default, rename = "endpoint")]
    pub endpoints: Vec<RpcEndpointConfig>,
    /// The most calls in one batch. Each is charged as a call.
    #[serde(default = "default_rpc_max_batch")]
    pub max_batch: usize,
    /// The largest request body read from a client, in bytes. The default
    /// holds the largest standard transaction as hex.
    #[serde(default = "default_rpc_max_request_bytes")]
    pub max_request_bytes: usize,
    /// The most bytes of results one request is answered with, a batch's
    /// together; a call whose result would pass it is answered with an
    /// error instead.
    #[serde(default = "default_rpc_max_answer_bytes")]
    pub max_answer_bytes: usize,
    /// Requests one token may have at the node at once.
    #[serde(default = "default_rpc_in_flight")]
    pub in_flight: u32,
    /// Requests every token together may have at one network's node at
    /// once. Each may hold up to `max_answer_bytes` of the gateway's memory.
    #[serde(default = "default_rpc_max_in_flight")]
    pub max_in_flight: u32,
}

/// One network's public JSON-RPC endpoint. Calls go to the network's
/// `rpc_url` under its `rpc_token_file`, which is required: a cookie is the
/// operator's credential, and is not used to forward a visitor's call.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcEndpointConfig {
    /// A `[[network]]`'s name.
    pub network: String,
    /// A bearer token for `sendrawtransaction`, read at startup. It needs
    /// `rpc:submit` and nothing more. The gateway uses it for that one
    /// call. Without it the endpoint refuses to broadcast.
    #[serde(default)]
    pub broadcast_token_file: Option<PathBuf>,
}

impl RpcConfig {
    /// The endpoint for `network`, if it serves one.
    pub fn endpoint(&self, network: &str) -> Option<&RpcEndpointConfig> {
        self.endpoints.iter().find(|e| e.network == network)
    }

    fn validate(&self, networks: &[NetworkConfig]) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        let mut seen = BTreeSet::new();
        for e in &self.endpoints {
            let Some(net) = networks.iter().find(|n| n.name == e.network) else {
                return invalid(format!(
                    "rpc.endpoint: network {:?} is not a [[network]] served",
                    e.network
                ));
            };
            if !seen.insert(e.network.as_str()) {
                return invalid(format!(
                    "rpc.endpoint: network {:?} is given twice",
                    e.network
                ));
            }
            if net.rpc_token_file.is_none() {
                return invalid(format!(
                    "rpc.endpoint {:?}: the network needs rpc_token_file (a token with rpc:read): \
                     visitors' calls are not forwarded under a cookie or with no credential",
                    e.network
                ));
            }
        }
        if !(1..=RPC_MAX_BATCH_MAX).contains(&self.max_batch) {
            return invalid(format!("rpc.max_batch: 1 to {RPC_MAX_BATCH_MAX}"));
        }
        if self.max_request_bytes < 1024 || self.max_answer_bytes < 1024 {
            return invalid(
                "rpc.max_request_bytes and rpc.max_answer_bytes must be at least 1024".into(),
            );
        }
        if self.in_flight == 0 || self.max_in_flight == 0 {
            return invalid("rpc.in_flight and rpc.max_in_flight must be at least 1".into());
        }
        Ok(())
    }
}

/// The public event stream (`crate::events`): satd's `satd.events.v1` gRPC
/// service, which the Rust and Go SDKs speak, for a token the mint issued.
/// It needs `[mcp]`, whose tokens open it. gRPC lives at fixed paths, so it
/// is served at the root of a name of its own (`address`), over HTTP/2.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsConfig {
    /// One per network that serves it (`[[events.endpoint]]`). A visitor's
    /// token names its network, and its streams go to that network's node.
    #[serde(default, rename = "endpoint")]
    pub endpoints: Vec<EventsEndpointConfig>,
    /// The name (and port, if not 443) clients reach the stream at over
    /// clearnet: `events.example.org`. The pages show `https://` and it.
    /// Without it the clearnet pages do not show the stream, though it is
    /// served.
    #[serde(default)]
    pub address: Option<String>,
    /// Streams open for every token together, on each listener (clearnet
    /// and onion each have this many). Each holds a stream at the node.
    #[serde(default = "default_events_max_streams")]
    pub max_streams: usize,
    /// Streams one token may have open at once, on each listener.
    #[serde(default = "default_events_token_streams")]
    pub token_streams: u32,
    /// Scripts one stream may watch.
    #[serde(default = "default_events_max_watches")]
    pub max_watches: usize,
    /// How far below the tip a resume cursor may be, in blocks.
    #[serde(default = "default_events_max_replay_blocks")]
    pub max_replay_blocks: u32,
    /// The largest message read from a client, in bytes.
    #[serde(default = "default_events_max_message_bytes")]
    pub max_message_bytes: usize,
    /// How often an open stream checks its token, in seconds: a stream
    /// whose token was dropped or has expired ends within this, events or
    /// none.
    #[serde(default = "default_events_check_secs")]
    pub check_secs: u64,
}

/// One network's event stream: where the node's events gRPC server is, and
/// the gateway's own token for it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsEndpointConfig {
    /// A `[[network]]`'s name.
    pub network: String,
    /// The node's events gRPC server (`-eventsgrpcbind`), as
    /// `http://127.0.0.1:<port>`.
    pub url: String,
    /// A bearer token for it, read at startup. It must hold
    /// `stream:subscribe` and `stream:watch` and nothing more (no `rpc:read`,
    /// which would open the node's health events): every visitor's stream
    /// goes out under it.
    pub token_file: PathBuf,
}

impl EventsConfig {
    /// The endpoint for `network`, if it serves one.
    pub fn endpoint(&self, network: &str) -> Option<&EventsEndpointConfig> {
        self.endpoints.iter().find(|e| e.network == network)
    }

    fn validate(&self, networks: &[NetworkConfig]) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        let mut seen = BTreeSet::new();
        for e in &self.endpoints {
            if !networks.iter().any(|n| n.name == e.network) {
                return invalid(format!(
                    "events.endpoint: network {:?} is not a [[network]] served",
                    e.network
                ));
            }
            if !seen.insert(e.network.as_str()) {
                return invalid(format!(
                    "events.endpoint: network {:?} is given twice",
                    e.network
                ));
            }
            // As for rpc_url: no TLS client, the node is on loopback.
            match reqwest::Url::parse(&e.url) {
                Ok(url) if url.scheme() == "http" && url.has_host() => {}
                _ => {
                    return invalid(format!(
                        "events.endpoint {:?}: url must be an http:// URL with a host (the \
                         node's events gRPC server on loopback; https is not supported)",
                        e.network
                    ));
                }
            }
        }
        if let Some(a) = &self.address
            && (a.is_empty()
                || a.len() > 253
                || a.contains("://")
                || a.contains('/')
                || !a
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')))
        {
            return invalid(
                "events.address: a name and an optional port (events.example.org), no scheme \
                 or path"
                    .into(),
            );
        }
        if self.max_streams == 0 || self.token_streams == 0 || self.max_watches == 0 {
            return invalid(
                "events.max_streams, events.token_streams and events.max_watches must be at \
                 least 1"
                    .into(),
            );
        }
        if self.max_watches > EVENTS_MAX_WATCHES_MAX {
            return invalid(format!(
                "events.max_watches: at most {EVENTS_MAX_WATCHES_MAX}"
            ));
        }
        if self.max_replay_blocks > EVENTS_MAX_REPLAY_MAX {
            return invalid(format!(
                "events.max_replay_blocks: at most {EVENTS_MAX_REPLAY_MAX} (the node's own \
                 replay window)"
            ));
        }
        if !(1..=3600).contains(&self.check_secs) {
            return invalid("events.check_secs: 1 to 3600".into());
        }
        if !(1024..=EVENTS_MAX_MESSAGE_MAX).contains(&self.max_message_bytes) {
            return invalid(format!(
                "events.max_message_bytes: 1024 to {EVENTS_MAX_MESSAGE_MAX}"
            ));
        }
        Ok(())
    }
}

/// The most `[events] max_watches`.
pub const EVENTS_MAX_WATCHES_MAX: usize = 10_000;
/// The most `[events] max_replay_blocks`: satd replays at most this many.
pub const EVENTS_MAX_REPLAY_MAX: u32 = 10_000;
/// The most `[events] max_message_bytes`.
pub const EVENTS_MAX_MESSAGE_MAX: usize = 4 * 1024 * 1024;

/// The most `[rpc] max_batch`.
pub const RPC_MAX_BATCH_MAX: usize = 100;

impl McpConfig {
    pub fn work(&self) -> satd_site_pow::Work {
        satd_site_pow::Work {
            memory_kib: self.memory_kib,
            iterations: self.iterations,
            difficulty: self.difficulty,
        }
    }
}

impl McpConfig {
    /// A mint under `key_file` with every other setting at its default,
    /// and no endpoint.
    pub fn new(key_file: PathBuf) -> Self {
        Self {
            key_file,
            memory_kib: default_mcp_memory_kib(),
            iterations: default_mcp_iterations(),
            difficulty: default_mcp_difficulty(),
            verifiers: default_mcp_verifiers(),
            endpoints: Vec::new(),
            session_idle_secs: default_mcp_session_idle_secs(),
            max_request_bytes: default_mcp_max_request_bytes(),
            max_answer_bytes: default_mcp_max_answer_bytes(),
            in_flight: default_mcp_in_flight(),
            max_streams: default_mcp_max_streams(),
            drop_after: default_mcp_drop_after(),
        }
    }

    /// The endpoint for `network`, if it serves one.
    pub fn endpoint(&self, network: &str) -> Option<&McpEndpointConfig> {
        self.endpoints.iter().find(|e| e.network == network)
    }

    fn validate_endpoints(&self, networks: &[NetworkConfig]) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        let mut seen = BTreeSet::new();
        for e in &self.endpoints {
            if !networks.iter().any(|n| n.name == e.network) {
                return invalid(format!(
                    "mcp.endpoint: network {:?} is not a [[network]] served",
                    e.network
                ));
            }
            if !seen.insert(e.network.as_str()) {
                return invalid(format!(
                    "mcp.endpoint: network {:?} is given twice",
                    e.network
                ));
            }
            // As for rpc_url: no TLS client, the node is on loopback.
            match reqwest::Url::parse(&e.url) {
                Ok(url) if url.scheme() == "http" && url.has_host() => {}
                _ => {
                    return invalid(format!(
                        "mcp.endpoint {:?}: url must be an http:// URL with a host (the node's \
                         MCP server on loopback; https is not supported)",
                        e.network
                    ));
                }
            }
        }
        if self.session_idle_secs == 0 {
            return invalid("mcp.session_idle_secs must be at least 1".into());
        }
        if self.max_request_bytes < 1024 || self.max_answer_bytes < 1024 {
            return invalid(
                "mcp.max_request_bytes and mcp.max_answer_bytes must be at least 1024".into(),
            );
        }
        if self.in_flight == 0 || self.max_streams == 0 || self.drop_after == 0 {
            return invalid(
                "mcp.in_flight, mcp.max_streams and mcp.drop_after must be at least 1".into(),
            );
        }
        Ok(())
    }
}

/// The most `[mcp] verifiers`.
pub const MCP_VERIFIERS_MAX: usize = 16;

/// The shortest `crawl_export_secs`: the node builds the whole export for
/// each call.
pub const CRAWL_EXPORT_SECS_MIN: u64 = 600;

impl NetworkConfig {
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.poll_secs)
    }
}

/// Requests a client may make. Each class is a token bucket: `burst`
/// requests at once, refilled at `per_minute`.
#[derive(Debug, Clone, Copy, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "default_page")]
    pub page: Bucket,
    /// Snapshot downloads, per client, charged as well as `page`.
    #[serde(default = "default_download")]
    pub download: Bucket,
    /// Snapshot downloads by every client together: one bucket.
    #[serde(default = "default_download_global")]
    pub download_global: Bucket,
    /// Node checks, per client, charged as well as `page`. The node adds
    /// its own: one check of an address every ten minutes, four at once.
    #[serde(default = "default_check")]
    pub check: Bucket,
    /// MCP challenges, per client, charged as well as `page`.
    #[serde(default = "default_mcp_challenge")]
    pub mcp_challenge: Bucket,
    /// MCP challenges for every client together: one bucket.
    #[serde(default = "default_mcp_challenge_global")]
    pub mcp_challenge_global: Bucket,
    /// MCP token requests (each checks a solution's work), per client,
    /// charged as well as `page`.
    #[serde(default = "default_mcp_token")]
    pub mcp_token: Bucket,
    /// MCP token requests for every client together: one bucket.
    #[serde(default = "default_mcp_token_global")]
    pub mcp_token_global: Bucket,
    /// MCP tokens minted, per client: charged only for a token issued.
    #[serde(default = "default_mcp_mint")]
    pub mcp_mint: Bucket,
    /// MCP tool calls (`tools/call`), per token.
    #[serde(default = "default_mcp_calls")]
    pub mcp_calls: Bucket,
    /// Every other request to the MCP endpoint (`initialize`, `tools/list`,
    /// pings, a stream, a session's end), per token.
    #[serde(default = "default_mcp_requests")]
    pub mcp_requests: Bucket,
    /// Everything the MCP endpoint sends the node, for every token
    /// together: one bucket, a tool call counting as one.
    #[serde(default = "default_mcp_global")]
    pub mcp_global: Bucket,
    /// Calls to the JSON-RPC endpoint, per token: each call of a batch is
    /// one. Apart from the token's MCP buckets.
    #[serde(default = "default_rpc_calls")]
    pub rpc_calls: Bucket,
    /// Calls the JSON-RPC endpoint sends a network's node, for every token
    /// together: one bucket per network.
    #[serde(default = "default_rpc_global")]
    pub rpc_global: Bucket,
    /// Transactions broadcast through the JSON-RPC endpoint
    /// (`sendrawtransaction`), per token, charged as well as `rpc_calls`.
    #[serde(default = "default_rpc_broadcast")]
    pub rpc_broadcast: Bucket,
    /// Transactions broadcast through a network's JSON-RPC endpoint, for
    /// every token together: one bucket per network.
    #[serde(default = "default_rpc_broadcast_global")]
    pub rpc_broadcast_global: Bucket,
    /// Event streams opened, per token.
    #[serde(default = "default_events_opens")]
    pub events_opens: Bucket,
    /// Event streams opened to a network's node, for every token together:
    /// one bucket per network.
    #[serde(default = "default_events_opens_global")]
    pub events_opens_global: Bucket,
    /// Watches added, watch-sets and cursors sent to a network's node, for
    /// every token together: one bucket per network. The node charges each
    /// to the gateway's one token, whose rate_limit every visitor shares.
    #[serde(default = "default_events_controls_global")]
    pub events_controls_global: Bucket,
    /// Messages a token sends on its watch streams (a watch added or
    /// removed, a cursor, a change of categories), all its streams together.
    #[serde(default = "default_events_controls")]
    pub events_controls: Bucket,
    /// NAP submissions, per client, on every network together, charged as
    /// well as `page`. A submission the gateway refuses unasked (malformed,
    /// or over another limit) costs none.
    #[serde(default = "default_nap_submit")]
    pub nap_submit: Bucket,
    /// NAP submissions that reach a network's node, for every client
    /// together: one bucket per network.
    #[serde(default = "default_nap_submit_global")]
    pub nap_submit_global: Bucket,
    /// New attestations a network's node takes from this site: one bucket
    /// per network, charged before the node is asked and given back when the
    /// node refuses or only replaces one it holds. It bounds how fast the
    /// site fills the node's store; the node's own `-napmaxattestations` is
    /// the backstop.
    #[serde(default = "default_nap_submit_hourly")]
    pub nap_submit_hourly: Bucket,
    /// Buckets idle this long are dropped, in seconds.
    #[serde(default = "default_idle_secs")]
    pub idle_secs: u64,
    /// The most clients tracked at once. Past it, a new client is refused
    /// until idle ones are dropped, so the table cannot be grown without
    /// bound.
    #[serde(default = "default_max_clients")]
    pub max_clients: usize,
}

/// A token bucket: `burst` at once, refilled at `per_minute` or
/// `per_hour` (exactly one of the two is set).
#[derive(Debug, Clone, Copy, Default, Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bucket {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub per_minute: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub per_hour: u32,
    pub burst: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Bucket {
    /// `burst` at once, `n` more a minute.
    pub const fn per_minute(n: u32, burst: u32) -> Self {
        Self {
            per_minute: n,
            per_hour: 0,
            burst,
        }
    }

    /// `burst` at once, `n` more an hour.
    pub const fn per_hour(n: u32, burst: u32) -> Self {
        Self {
            per_minute: 0,
            per_hour: n,
            burst,
        }
    }

    /// Requests added back each second.
    pub fn per_sec(self) -> f64 {
        if self.per_hour > 0 {
            f64::from(self.per_hour) / 3600.0
        } else {
            f64::from(self.per_minute) / 60.0
        }
    }

    /// How long an emptied bucket takes to refill, in seconds.
    pub fn refill_secs(self) -> u64 {
        let (n, secs) = if self.per_hour > 0 {
            (self.per_hour, 3600)
        } else {
            (self.per_minute, 60)
        };
        (u64::from(self.burst) * secs).div_ceil(u64::from(n.max(1)))
    }
}

impl Limits {
    /// How long a client's download bucket is kept while idle: `idle_secs`,
    /// or the bucket's refill time if that is longer, so a client cannot
    /// get its downloads back early by going quiet.
    pub fn download_idle(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.idle_secs.max(self.download.refill_secs()))
    }

    /// The same for a client's check bucket.
    pub fn check_idle(&self) -> std::time::Duration {
        self.idle_for(self.check)
    }

    /// The same for a client's NAP submission bucket.
    pub fn nap_submit_idle(&self) -> std::time::Duration {
        self.idle_for(self.nap_submit)
    }

    /// How long a client's bucket of `bucket`'s size is kept while idle.
    pub fn idle_for(&self, bucket: Bucket) -> std::time::Duration {
        std::time::Duration::from_secs(self.idle_secs.max(bucket.refill_secs()))
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            page: default_page(),
            download: default_download(),
            download_global: default_download_global(),
            check: default_check(),
            mcp_challenge: default_mcp_challenge(),
            mcp_challenge_global: default_mcp_challenge_global(),
            mcp_token: default_mcp_token(),
            mcp_token_global: default_mcp_token_global(),
            mcp_mint: default_mcp_mint(),
            mcp_calls: default_mcp_calls(),
            mcp_requests: default_mcp_requests(),
            mcp_global: default_mcp_global(),
            rpc_calls: default_rpc_calls(),
            rpc_global: default_rpc_global(),
            rpc_broadcast: default_rpc_broadcast(),
            rpc_broadcast_global: default_rpc_broadcast_global(),
            events_opens: default_events_opens(),
            events_opens_global: default_events_opens_global(),
            events_controls_global: default_events_controls_global(),
            events_controls: default_events_controls(),
            nap_submit: default_nap_submit(),
            nap_submit_global: default_nap_submit_global(),
            nap_submit_hourly: default_nap_submit_hourly(),
            idle_secs: default_idle_secs(),
            max_clients: default_max_clients(),
        }
    }
}

fn default_listen() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8080))
}
fn default_poll_secs() -> u64 {
    5
}
fn default_crawl_export_secs() -> u64 {
    3600
}
fn default_crawl_poll_secs() -> u64 {
    crate::status::CRAWL_POLL_SECS
}
fn default_page() -> Bucket {
    Bucket::per_minute(60, 30)
}
/// A mainnet export is a megabyte or more: a few in a row, then one each
/// half minute.
fn default_download() -> Bucket {
    Bucket::per_minute(2, 6)
}
/// One a second for every client together, on average.
fn default_download_global() -> Bucket {
    Bucket::per_minute(60, 60)
}
/// A check takes up to a minute of the node's time: three in a row, then
/// one a minute.
fn default_check() -> Bucket {
    Bucket::per_minute(1, 3)
}
/// A challenge costs one HMAC: a few in a row, then two a minute.
fn default_mcp_challenge() -> Bucket {
    Bucket::per_minute(2, 10)
}
fn default_mcp_challenge_global() -> Bucket {
    Bucket::per_minute(600, 600)
}
/// A token request costs the gateway one Argon2id hash, and a client needs
/// one token a month: three tries, then one a minute.
fn default_mcp_token() -> Bucket {
    Bucket::per_minute(1, 3)
}
/// One a second for every client together, on average.
fn default_mcp_token_global() -> Bucket {
    Bucket::per_minute(60, 60)
}
/// One token an hour per client (plan), whatever its tries cost.
fn default_mcp_mint() -> Bucket {
    Bucket::per_hour(1, 1)
}
/// Thirty tool calls a minute per token (plan: "to start").
fn default_mcp_calls() -> Bucket {
    Bucket::per_minute(30, 30)
}
/// A session's handshake, list and pings: well above what a client sends
/// between its tool calls.
fn default_mcp_requests() -> Bucket {
    Bucket::per_minute(120, 60)
}
/// Ten a second for every token together, on average.
fn default_mcp_global() -> Bucket {
    Bucket::per_minute(600, 300)
}
/// Sixty calls a minute per token: a script reading blocks, not a crawler.
fn default_rpc_calls() -> Bucket {
    Bucket::per_minute(60, 60)
}
/// Ten a second for every token together on a network, on average.
fn default_rpc_global() -> Bucket {
    Bucket::per_minute(600, 300)
}
/// Ten broadcasts an hour per token.
fn default_rpc_broadcast() -> Bucket {
    Bucket::per_hour(10, 10)
}
/// One broadcast every six seconds for every token together on a network,
/// on average.
fn default_rpc_broadcast_global() -> Bucket {
    Bucket::per_minute(10, 20)
}
/// A client that reconnects after a drop, with room for a few at once.
fn default_events_opens() -> Bucket {
    Bucket::per_minute(2, 6)
}
/// Two a second for every token together on a network, on average.
fn default_events_opens_global() -> Bucket {
    Bucket::per_minute(120, 60)
}
/// Five a second for every token together on a network, on average: with
/// the opens, under the node token's rate_limit for both listeners.
fn default_events_controls_global() -> Bucket {
    Bucket::per_minute(300, 150)
}
/// One a second, on average, for a wallet adding addresses as it goes.
fn default_events_controls() -> Bucket {
    Bucket::per_minute(60, 60)
}
fn default_events_max_streams() -> usize {
    64
}
fn default_events_token_streams() -> u32 {
    2
}
fn default_events_max_watches() -> usize {
    100
}
/// A week of blocks.
fn default_events_max_replay_blocks() -> u32 {
    1008
}
fn default_events_check_secs() -> u64 {
    30
}
fn default_events_max_message_bytes() -> usize {
    64 * 1024
}
fn default_rpc_max_batch() -> usize {
    10
}
/// The largest standard transaction is 400,000 weight units, at most
/// 400,000 bytes, 800,000 characters of hex: this holds one and the call
/// around it.
fn default_rpc_max_request_bytes() -> usize {
    1024 * 1024
}
/// A full block as hex is 8 MB.
fn default_rpc_max_answer_bytes() -> usize {
    16 * 1024 * 1024
}
fn default_rpc_in_flight() -> u32 {
    4
}
fn default_rpc_max_in_flight() -> u32 {
    32
}
/// Two an hour: a visitor who pastes a wrong signature has a second try.
fn default_nap_submit() -> Bucket {
    Bucket::per_hour(2, 2)
}
/// Each submission costs the node a signature check or a PSBT to finalize.
fn default_nap_submit_global() -> Bucket {
    Bucket::per_minute(10, 20)
}
/// A hundred new attestations an hour: 2,400 a day at most.
fn default_nap_submit_hourly() -> Bucket {
    Bucket::per_hour(100, 100)
}
fn default_mcp_session_idle_secs() -> u64 {
    120
}
fn default_mcp_max_request_bytes() -> usize {
    256 * 1024
}
fn default_mcp_max_answer_bytes() -> usize {
    32 * 1024 * 1024
}
fn default_mcp_in_flight() -> u32 {
    4
}
fn default_mcp_max_streams() -> usize {
    32
}
fn default_mcp_drop_after() -> u32 {
    20
}
fn default_mcp_memory_kib() -> u32 {
    65536
}
fn default_mcp_iterations() -> u32 {
    1
}
fn default_mcp_difficulty() -> u64 {
    MCP_DIFFICULTY
}
fn default_mcp_verifiers() -> usize {
    2
}

/// The default difficulty: about ten minutes of one desktop core at the
/// default memory and iterations (measured, deploy/README.md).
pub const MCP_DIFFICULTY: u64 = 22_000;

fn default_idle_secs() -> u64 {
    600
}
fn default_max_clients() -> usize {
    100_000
}

pub const NETWORK_NAMES: [&str; 5] = ["main", "signet", "testnet4", "testnet5", "regtest"];

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        let config: Config = toml::from_str(&text).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        config.finish()
    }

    /// Expand a leading `~/` in every path, then validate.
    fn finish(mut self) -> Result<Self, ConfigError> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        self.expand_home(home.as_deref())?;
        self.validate()?;
        self.check_files()?;
        Ok(self)
    }

    /// What must exist on disk for the configuration to work. The file
    /// server looks a path up only when asked for it, so without this a
    /// misspelt `static_dir` would start and answer 404 to every page.
    pub fn check_files(&self) -> Result<(), ConfigError> {
        if let Some(mcp) = &self.mcp {
            crate::mcp::Key::load(&mcp.key_file)
                .map_err(|e| ConfigError::Invalid(format!("mcp.key_file: {e}")))?;
        }
        if let Some(dir) = &self.static_dir {
            let shell = dir.join("index.html");
            if !shell.is_file() {
                return Err(ConfigError::Invalid(format!(
                    "static_dir: {} is not a file (build the frontend, or remove static_dir)",
                    shell.display()
                )));
            }
            // A page the gateway cannot fill is refused here, not served
            // with gaps.
            crate::page::Pages::load(dir)
                .map_err(|e| ConfigError::Invalid(format!("static_dir: {e}")))?;
        }
        Ok(())
    }

    /// Replace a leading `~/` in each configured path with `home`. Nothing
    /// else is expanded: no `~user`, no environment variables.
    pub fn expand_home(&mut self, home: Option<&Path>) -> Result<(), ConfigError> {
        let expand = |path: &mut Option<PathBuf>| -> Result<(), ConfigError> {
            let Some(p) = path.as_ref() else {
                return Ok(());
            };
            let Ok(rest) = p.strip_prefix("~") else {
                return Ok(());
            };
            let Some(home) = home else {
                return Err(ConfigError::Invalid(format!(
                    "{}: HOME is not set, so ~ cannot be expanded",
                    p.display()
                )));
            };
            *path = Some(home.join(rest));
            Ok(())
        };
        expand(&mut self.static_dir)?;
        expand(&mut self.data_dir)?;
        if let Some(mcp) = &mut self.mcp {
            let mut key = Some(mcp.key_file.clone());
            expand(&mut key)?;
            mcp.key_file = key.unwrap_or_default();
            for endpoint in &mut mcp.endpoints {
                let mut token = Some(endpoint.token_file.clone());
                expand(&mut token)?;
                endpoint.token_file = token.unwrap_or_default();
            }
        }
        if let Some(rpc) = &mut self.rpc {
            for endpoint in &mut rpc.endpoints {
                expand(&mut endpoint.broadcast_token_file)?;
            }
        }
        if let Some(events) = &mut self.events {
            for endpoint in &mut events.endpoints {
                let mut token = Some(endpoint.token_file.clone());
                expand(&mut token)?;
                endpoint.token_file = token.unwrap_or_default();
            }
        }
        for net in &mut self.networks {
            expand(&mut net.rpc_cookie_file)?;
            expand(&mut net.rpc_token_file)?;
            expand(&mut net.crawl_export_token_file)?;
            expand(&mut net.crawl_check_token_file)?;
            expand(&mut net.nap_submit_token_file)?;
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let invalid = |m: String| Err(ConfigError::Invalid(m));
        if self.networks.is_empty() {
            return invalid("at least one [[network]] is needed".into());
        }
        let mut seen = BTreeSet::new();
        for net in &self.networks {
            if !NETWORK_NAMES.contains(&net.name.as_str()) {
                return invalid(format!(
                    "network name {:?} is not one of {NETWORK_NAMES:?}",
                    net.name
                ));
            }
            if !seen.insert(net.name.as_str()) {
                return invalid(format!("network {:?} is configured twice", net.name));
            }
            if net.rpc_cookie_file.is_some() && net.rpc_token_file.is_some() {
                return invalid(format!(
                    "network {:?}: give rpc_cookie_file or rpc_token_file, not both",
                    net.name
                ));
            }
            // The gateway is built without a TLS client: it is meant to sit
            // on the node's host and reach it over loopback. An https URL
            // would pass a looser check and then fail on every call.
            match reqwest::Url::parse(&net.rpc_url) {
                Ok(url) if url.scheme() == "http" && url.has_host() => {}
                Ok(url) if url.scheme() == "https" => {
                    return invalid(format!(
                        "network {:?}: rpc_url must be an http:// URL (https is not supported; \
                         run the gateway on the node's host)",
                        net.name
                    ));
                }
                Ok(_) => {
                    return invalid(format!(
                        "network {:?}: rpc_url must be an http:// URL with a host",
                        net.name
                    ));
                }
                Err(e) => {
                    return invalid(format!("network {:?}: rpc_url: {e}", net.name));
                }
            }
            if net.crawl_export_token_file.is_some() && self.data_dir.is_none() {
                return invalid(format!(
                    "network {:?}: crawl_export_token_file needs data_dir, to keep the exports in",
                    net.name
                ));
            }
            if net.crawl_export_secs < CRAWL_EXPORT_SECS_MIN {
                return invalid(format!(
                    "network {:?}: crawl_export_secs must be at least {CRAWL_EXPORT_SECS_MIN}",
                    net.name
                ));
            }
            if net.poll_secs == 0 || net.crawl_poll_secs == 0 {
                return invalid(format!(
                    "network {:?}: poll_secs and crawl_poll_secs must be at least 1",
                    net.name
                ));
            }
        }
        for (key, value) in [
            ("site.operator", &self.site.operator),
            ("site.contact", &self.site.contact),
            ("site.country_credit", &self.site.country_credit),
        ] {
            if let Some(v) = value
                && (v.trim().is_empty()
                    || v.len() > SITE_TEXT_MAX
                    || v.chars().any(char::is_control))
            {
                return invalid(format!(
                    "{key}: give 1 to {SITE_TEXT_MAX} bytes of text on one line, or leave it out"
                ));
            }
        }
        if let Some(c) = &self.site.contact
            && !contact_is_link(c)
        {
            return invalid(
                "site.contact: give an https:// URL with no spaces; the pages link to it".into(),
            );
        }
        if let Some(a) = &self.site.donate_address
            && !valid_donate_address(a)
        {
            return invalid(
                "site.donate_address: give a mainnet bc1 address, in lowercase, with nothing around it"
                    .into(),
            );
        }
        let addresses = &self.site.crawler_addresses;
        if addresses.len() > CRAWLER_ADDRESSES_MAX {
            return invalid(format!(
                "site.crawler_addresses: at most {CRAWLER_ADDRESSES_MAX}"
            ));
        }
        if addresses.iter().collect::<BTreeSet<_>>().len() != addresses.len() {
            return invalid("site.crawler_addresses: an address is given twice".into());
        }
        let l = &self.limits;
        for (name, b) in [
            ("page", l.page),
            ("download", l.download),
            ("download_global", l.download_global),
            ("check", l.check),
            ("mcp_challenge", l.mcp_challenge),
            ("mcp_challenge_global", l.mcp_challenge_global),
            ("mcp_token", l.mcp_token),
            ("mcp_token_global", l.mcp_token_global),
            ("mcp_mint", l.mcp_mint),
            ("mcp_calls", l.mcp_calls),
            ("mcp_requests", l.mcp_requests),
            ("mcp_global", l.mcp_global),
            ("rpc_calls", l.rpc_calls),
            ("rpc_global", l.rpc_global),
            ("rpc_broadcast", l.rpc_broadcast),
            ("rpc_broadcast_global", l.rpc_broadcast_global),
            ("events_opens", l.events_opens),
            ("events_opens_global", l.events_opens_global),
            ("events_controls", l.events_controls),
            ("events_controls_global", l.events_controls_global),
            ("nap_submit", l.nap_submit),
            ("nap_submit_global", l.nap_submit_global),
            ("nap_submit_hourly", l.nap_submit_hourly),
        ] {
            if (b.per_minute == 0) == (b.per_hour == 0) {
                return invalid(format!(
                    "limits.{name}: give per_minute or per_hour, one of the two"
                ));
            }
            if b.burst == 0 {
                return invalid(format!("limits.{name}: burst must be at least 1"));
            }
        }
        // A bucket dropped as idle comes back full. If that could happen
        // before an emptied bucket has refilled by itself, going quiet would
        // be a way to get the burst back early, and at zero every sweep
        // would empty the table. The download, check and NAP submission
        // buckets keep their own idle time (`Limits::download_idle`,
        // `Limits::idle_for`), so they add nothing here.
        let refill_secs = l.page.refill_secs();
        if self.limits.idle_secs < refill_secs.max(1) {
            return invalid(format!(
                "limits.idle_secs must be at least {} (the time an empty bucket takes to refill)",
                refill_secs.max(1)
            ));
        }
        if let Some(mcp) = &self.mcp {
            // The spent nonces must outlive a restart, or a solution could
            // be traded for a second token after one.
            if self.data_dir.is_none() {
                return invalid(
                    "mcp needs data_dir, to keep the spent challenges in across restarts".into(),
                );
            }
            mcp.work()
                .check()
                .map_err(|e| ConfigError::Invalid(format!("mcp: {e}")))?;
            if !(1..=MCP_VERIFIERS_MAX).contains(&mcp.verifiers) {
                return invalid(format!("mcp.verifiers: 1 to {MCP_VERIFIERS_MAX}"));
            }
            mcp.validate_endpoints(&self.networks)?;
        }
        if let Some(rpc) = &self.rpc {
            // Its tokens are the mint's.
            if self.mcp.is_none() {
                return invalid("rpc needs [mcp]: the mint's tokens open the endpoint".into());
            }
            rpc.validate(&self.networks)?;
            // A batch the token's bucket could never hold would be refused
            // for ever.
            if rpc.max_batch > self.limits.rpc_calls.burst as usize {
                return invalid(
                    "rpc.max_batch must be at most limits.rpc_calls.burst, or a full batch could \
                     never be paid for"
                        .into(),
                );
            }
            if rpc.max_batch > self.limits.rpc_global.burst as usize {
                return invalid(
                    "rpc.max_batch must be at most limits.rpc_global.burst, or a full batch could \
                     never be sent"
                        .into(),
                );
            }
        }
        if let Some(events) = &self.events {
            if self.mcp.is_none() {
                return invalid("events needs [mcp]: the mint's tokens open the stream".into());
            }
            events.validate(&self.networks)?;
        }
        if self.limits.max_clients == 0 {
            return invalid("limits.max_clients must be at least 1".into());
        }
        if let Some(onion) = &self.onion {
            if !onion.listen.ip().is_loopback() {
                return invalid(
                    "onion.listen must be a loopback address: tor forwards to it on this host, \
                     and whoever reaches it names their own circuit"
                        .into(),
                );
            }
            if same_listener(onion.listen, self.listen) {
                return invalid("onion.listen must differ from listen".into());
            }
            if !(1..=satd_site_pow::DIFFICULTY_MAX).contains(&onion.nap_stamp_difficulty) {
                return invalid(format!(
                    "onion.nap_stamp_difficulty: 1 to {}",
                    satd_site_pow::DIFFICULTY_MAX
                ));
            }
            if let Some(address) = &onion.address
                && !valid_onion_address(address)
            {
                return invalid(format!(
                    "onion.address: {address:?} is not a version 3 onion address \
                     (56 lowercase base32 characters, then .onion)"
                ));
            }
        }
        if let Some(metrics) = &self.metrics {
            if !metrics.listen.ip().is_loopback() {
                return invalid(
                    "metrics.listen must be a loopback address: the counters are the \
                     operator's, not the public's"
                        .into(),
                );
            }
            if same_listener(metrics.listen, self.listen) {
                return invalid("metrics.listen must differ from listen".into());
            }
            if let Some(onion) = &self.onion
                && same_listener(metrics.listen, onion.listen)
            {
                return invalid("metrics.listen must differ from onion.listen".into());
            }
        }
        if let Some(wallet) = &self.wallet_onion {
            wallet.validate(
                &self.networks,
                self.onion.as_ref().and_then(|o| o.address.as_deref()),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Config, ConfigError> {
        let mut config: Config = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: "test".into(),
            source: Box::new(source),
        })?;
        config.expand_home(Some(Path::new("/home/op")))?;
        config.validate()?;
        Ok(config)
    }

    #[test]
    fn a_leading_tilde_is_expanded_in_every_path() {
        let c = parse(
            "static_dir = \"~/site\"\n[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\nrpc_cookie_file=\"~/.bitcoin/.cookie\"\n",
        )
        .unwrap();
        assert_eq!(c.static_dir.unwrap(), Path::new("/home/op/site"));
        assert_eq!(
            c.networks[0].rpc_cookie_file.as_deref().unwrap(),
            Path::new("/home/op/.bitcoin/.cookie")
        );
        // Only a leading `~` component: `~user` and a `~` further in stay.
        let c = parse(
            "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\nrpc_token_file=\"/etc/~x/~user\"\n",
        )
        .unwrap();
        assert_eq!(
            c.networks[0].rpc_token_file.as_deref().unwrap(),
            Path::new("/etc/~x/~user")
        );
    }

    #[test]
    fn a_tilde_without_home_is_an_error() {
        let mut c: Config = toml::from_str(
            "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\nrpc_cookie_file=\"~/.cookie\"\n",
        )
        .unwrap();
        let e = c.expand_home(None).unwrap_err();
        assert!(e.to_string().contains("HOME"), "{e}");
    }

    /// The shipped example must load as it stands.
    #[test]
    fn the_example_config_is_valid() {
        let text = include_str!("../../satd-site.example.toml");
        let c = parse(text).unwrap();
        assert_eq!(
            c.networks[0].rpc_cookie_file.as_deref().unwrap(),
            Path::new("/home/op/.bitcoin/.cookie")
        );
    }

    #[test]
    fn idle_secs_shorter_than_a_refill_is_refused() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let zero = format!("[limits]\nidle_secs = 0\n{net}");
        assert!(parse(&zero).unwrap_err().to_string().contains("idle_secs"));
        // 30 tokens at 60 a minute refill in 30 s.
        let fast = "download = { per_minute = 60, burst = 30 }\n";
        let short = format!("[limits]\n{fast}idle_secs = 29\n{net}");
        assert!(
            parse(&short)
                .unwrap_err()
                .to_string()
                .contains("at least 30")
        );
        let exact = format!("[limits]\n{fast}idle_secs = 30\n{net}");
        parse(&exact).unwrap();
        // The download bucket does not: a configuration valid before it
        // stays valid, and the bucket keeps itself as long as its refill.
        let c = parse(&format!("[limits]\nidle_secs = 30\n{net}")).unwrap();
        // 6 at 2 a minute refill in 180 s.
        assert_eq!(
            c.limits.download_idle(),
            std::time::Duration::from_secs(180)
        );
        let c = parse(&format!("[limits]\nidle_secs = 600\n{net}")).unwrap();
        assert_eq!(
            c.limits.download_idle(),
            std::time::Duration::from_secs(600)
        );
        // Every bucket needs a rate and a burst.
        for name in ["page", "download", "download_global"] {
            let zero = format!("[limits]\n{name} = {{ per_minute = 0, burst = 1 }}\n{net}");
            let e = parse(&zero).unwrap_err().to_string();
            assert!(e.contains(&format!("limits.{name}:")), "{e}");
        }
    }

    #[test]
    fn a_static_dir_without_the_shell_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "static_dir = {:?}\n[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n",
            dir.path()
        );
        let config = parse(&text).unwrap();
        let e = config.check_files().unwrap_err();
        assert!(e.to_string().contains("index.html"), "{e}");
        std::fs::write(dir.path().join("index.html"), "x").unwrap();
        config.check_files().unwrap();
        // A page with a marker the gateway cannot fill is refused too.
        std::fs::write(dir.path().join("about.html"), "__SATD_nope__").unwrap();
        let e = config.check_files().unwrap_err();
        assert!(e.to_string().contains("__SATD_nope__"), "{e}");
        std::fs::remove_file(dir.path().join("about.html")).unwrap();
        // No static_dir at all is fine: the API is served alone.
        parse("[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n")
            .unwrap()
            .check_files()
            .unwrap();
    }

    /// `--check` must refuse a URL no call could be sent to.
    #[test]
    fn a_malformed_node_url_is_refused() {
        for bad in [
            "http://",
            "http://:8332",
            "http://127.0.0.1:port",
            "http://[::1",
            "ftp://127.0.0.1",
        ] {
            let text = format!("[[network]]\nname=\"main\"\nrpc_url=\"{bad}\"\n");
            let e = parse(&text).unwrap_err();
            assert!(e.to_string().contains("rpc_url"), "{bad}: {e}");
        }
        for good in [
            "http://127.0.0.1:8332",
            "http://[::1]:8332/",
            "http://localhost:8332/wallet",
        ] {
            let text = format!("[[network]]\nname=\"main\"\nrpc_url=\"{good}\"\n");
            parse(&text).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
    }

    #[test]
    fn the_export_needs_a_data_dir_and_a_sane_interval() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\ncrawl_export_token_file=\"~/export.token\"\n";
        let e = parse(net).unwrap_err();
        assert!(e.to_string().contains("data_dir"), "{e}");
        let c = parse(&format!("data_dir = \"~/site-data\"\n{net}")).unwrap();
        assert_eq!(c.data_dir.as_deref(), Some(Path::new("/home/op/site-data")));
        assert_eq!(
            c.networks[0].crawl_export_token_file.as_deref(),
            Some(Path::new("/home/op/export.token"))
        );
        assert_eq!(c.networks[0].crawl_export_secs, 3600);
        let e = parse(&format!(
            "data_dir = \"/d\"\n{net}crawl_export_secs = 599\n"
        ))
        .unwrap_err();
        assert!(e.to_string().contains("at least 600"), "{e}");
    }

    #[test]
    fn an_https_node_url_is_refused() {
        let e =
            parse("[[network]]\nname=\"main\"\nrpc_url=\"https://127.0.0.1:8332\"\n").unwrap_err();
        assert!(e.to_string().contains("https is not supported"), "{e}");
    }

    #[test]
    fn minimal_config_takes_defaults() {
        let c = parse("[[network]]\nname = \"regtest\"\nrpc_url = \"http://127.0.0.1:18443\"\n")
            .unwrap();
        assert_eq!(c.listen, default_listen());
        assert_eq!(c.limits.page, default_page());
        assert_eq!(c.networks[0].poll_secs, 5);
        assert_eq!(c.networks[0].crawl_poll_secs, 60);
        let zero = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\ncrawl_poll_secs=0\n";
        assert!(
            parse(zero)
                .unwrap_err()
                .to_string()
                .contains("crawl_poll_secs")
        );
        assert!(c.static_dir.is_none());
    }

    #[test]
    fn site_text_must_be_one_short_line() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let ok = parse(&format!(
            "[site]\noperator = \"A. Operator\"\ncontact = \"https://example.org/ops\"\n{net}"
        ))
        .unwrap();
        assert_eq!(ok.site.operator.as_deref(), Some("A. Operator"));
        assert_eq!(ok.site.contact.as_deref(), Some("https://example.org/ops"));
        for bad in [
            "operator = \"\"".to_owned(),
            "operator = \"  \"".to_owned(),
            "contact = \"a\\nb\"".to_owned(),
            format!("contact = \"https://{}\"", "x".repeat(SITE_TEXT_MAX)),
            "contact = \"ops@example.org\"".to_owned(),
            "contact = \"@ops on X\"".to_owned(),
            "contact = \"http://example.org\"".to_owned(),
            "contact = \"javascript:alert(1)\"".to_owned(),
            "contact = \"https://\"".to_owned(),
            "contact = \"https:///x\"".to_owned(),
            "contact = \"https://example.org/a b\"".to_owned(),
            "contact = \"https://#ops\"".to_owned(),
            "contact = \"https://?x\"".to_owned(),
            "contact = \"https://\\\\x\"".to_owned(),
            "contact = \"https://x\\\\y\"".to_owned(),
            "contact = \"https://:443/x\"".to_owned(),
        ] {
            let e = parse(&format!("[site]\n{bad}\n{net}")).unwrap_err();
            assert!(e.to_string().contains("site."), "{bad}: {e}");
        }
        let e = parse(&format!("[site]\nowner = \"x\"\n{net}")).unwrap_err();
        assert!(e.to_string().contains("owner"), "{e}");
    }

    #[test]
    fn a_donate_address_must_be_a_mainnet_segwit_address() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        // BIP 173 and BIP 350 vectors: version 0 (bech32), and version 1
        // with a 32-byte program (bech32m).
        for good in [
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3",
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0",
        ] {
            let ok = parse(&format!("[site]\ndonate_address = \"{good}\"\n{net}"))
                .unwrap_or_else(|e| panic!("{good}: {e}"));
            assert_eq!(ok.site.donate_address.as_deref(), Some(good));
        }
        assert!(parse(net).unwrap().site.donate_address.is_none());
        for bad in [
            // Testnet (BIP 173's vector).
            "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
            // One character changed: the checksum fails.
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5",
            // Version 0 with a bech32m checksum.
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kemeawh",
            // Version 1 with a bech32 checksum.
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqh2y7hd",
            // Version 0 with a 16-byte program.
            "bc1qr508d6qejxtdg4y5r3zarvaryv98gj9p",
            // In capitals, or mixed.
            "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4",
            "bc1qW508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            // Base58.
            "1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2",
            // Space around it, a URI, nothing, junk.
            " bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4 ",
            "bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
            "",
            "bc1",
            "donate here",
        ] {
            let e = parse(&format!("[site]\ndonate_address = \"{bad}\"\n{net}")).unwrap_err();
            assert!(e.to_string().contains("site.donate_address"), "{bad}: {e}");
        }
        // The capitals are refused for their case alone.
        assert!(bech32::segwit::decode("BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4").is_ok());
        // Well-formed addresses for the other networks: refused for the
        // network alone.
        let program = [0x75; 20];
        for hrp in [bech32::hrp::TB, bech32::hrp::BCRT] {
            let other = bech32::segwit::encode_v0(hrp, &program).unwrap();
            assert!(bech32::segwit::decode(&other).is_ok(), "{other}");
            assert!(!valid_donate_address(&other), "{other}");
        }
        let main = bech32::segwit::encode_v0(bech32::hrp::BC, &program).unwrap();
        assert!(valid_donate_address(&main), "{main}");
    }

    #[test]
    fn crawler_addresses_are_addresses_a_few_and_once_each() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let ok = parse(&format!(
            "[site]\ncrawler_addresses = [\"192.0.2.1\", \"2001:db8::1\"]\n{net}"
        ))
        .unwrap();
        assert_eq!(ok.site.crawler_addresses.len(), 2);
        for bad in ["[\"crawler.example.org\"]", "[\"192.0.2.1/24\"]"] {
            assert!(parse(&format!("[site]\ncrawler_addresses = {bad}\n{net}")).is_err());
        }
        let twice = format!("[site]\ncrawler_addresses = [\"192.0.2.1\", \"192.0.2.1\"]\n{net}");
        assert!(parse(&twice).unwrap_err().to_string().contains("twice"));
        let many: Vec<String> = (1..=9).map(|i| format!("\"192.0.2.{i}\"")).collect();
        let many = format!("[site]\ncrawler_addresses = [{}]\n{net}", many.join(","));
        assert!(parse(&many).unwrap_err().to_string().contains("at most"));
    }

    #[test]
    fn unknown_key_is_refused() {
        let e =
            parse("lisen = \"127.0.0.1:1\"\n[[network]]\nname=\"main\"\nrpc_url=\"http://x\"\n")
                .unwrap_err();
        assert!(e.to_string().contains("lisen"), "{e}");
    }

    #[test]
    fn no_network_is_refused() {
        // `network` is a required key, so its absence is a parse error.
        assert!(parse("listen = \"127.0.0.1:1\"\n").is_err());
        assert!(matches!(
            parse("network = []\n").unwrap_err(),
            ConfigError::Invalid(_)
        ));
    }

    #[test]
    fn duplicate_and_unknown_networks_are_refused() {
        let dup = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n[[network]]\nname=\"main\"\nrpc_url=\"http://b\"\n";
        assert!(parse(dup).unwrap_err().to_string().contains("twice"));
        let unknown = "[[network]]\nname=\"mainnet\"\nrpc_url=\"http://a\"\n";
        assert!(parse(unknown).unwrap_err().to_string().contains("mainnet"));
    }

    #[test]
    fn testnet5_is_a_network() {
        let c =
            parse("[[network]]\nname=\"testnet5\"\nrpc_url=\"http://127.0.0.1:18352\"\n").unwrap();
        assert_eq!(c.networks[0].name, "testnet5");
    }

    #[test]
    fn both_credentials_are_refused() {
        let both = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\nrpc_cookie_file=\"/c\"\nrpc_token_file=\"/t\"\n";
        assert!(parse(both).unwrap_err().to_string().contains("not both"));
    }

    #[test]
    fn the_mint_needs_a_data_dir() {
        let mcp = "[mcp]\nkey_file = \"/k\"\n";
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let e = parse(&format!("{mcp}{net}")).unwrap_err();
        assert!(e.to_string().contains("mcp needs data_dir"), "{e}");
        let c = parse(&format!("data_dir = \"/d\"\n{mcp}{net}")).unwrap();
        assert_eq!(c.mcp.unwrap().difficulty, MCP_DIFFICULTY);
    }

    #[test]
    fn an_mcp_endpoint_names_a_network_served_once_over_http() {
        let base = "data_dir = \"/d\"\n[mcp]\nkey_file = \"~/mcp.key\"\n";
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let endpoint = |network: &str, url: &str| {
            format!(
                "[[mcp.endpoint]]\nnetwork = \"{network}\"\nurl = \"{url}\"\ntoken_file = \"~/m.token\"\n"
            )
        };
        let ok = parse(&format!(
            "{base}session_idle_secs = 60\n{}{net}",
            endpoint("main", "http://127.0.0.1:8335/")
        ))
        .unwrap();
        let mcp = ok.mcp.unwrap();
        assert_eq!(mcp.session_idle_secs, 60);
        let e = mcp.endpoint("main").unwrap();
        assert_eq!(e.token_file, Path::new("/home/op/m.token"));
        assert!(mcp.endpoint("signet").is_none());
        assert_eq!(ok.limits.mcp_calls.per_minute, 30);

        let e = parse(&format!("{base}{}{net}", endpoint("signet", "http://a/"))).unwrap_err();
        assert!(e.to_string().contains("not a [[network]] served"), "{e}");
        let twice = format!(
            "{}{}",
            endpoint("main", "http://a/"),
            endpoint("main", "http://b/")
        );
        let e = parse(&format!("{base}{twice}{net}")).unwrap_err();
        assert!(e.to_string().contains("twice"), "{e}");
        let e = parse(&format!("{base}{}{net}", endpoint("main", "https://a/"))).unwrap_err();
        assert!(e.to_string().contains("http://"), "{e}");
        let e = parse(&format!("{base}in_flight = 0\n{net}")).unwrap_err();
        assert!(e.to_string().contains("in_flight"), "{e}");
    }

    #[test]
    fn the_rpc_endpoint_needs_the_mint_and_a_token_for_the_node() {
        let mint = "data_dir = \"/d\"\n[mcp]\nkey_file = \"~/mcp.key\"\n";
        let net = |credential: &str| {
            format!("[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n{credential}\n")
        };
        let token = net("rpc_token_file = \"~/main.token\"");
        let endpoint = "[[rpc.endpoint]]\nnetwork = \"main\"\n";
        let ok = parse(&format!(
            "{mint}[rpc]\nmax_batch = 5\n{endpoint}broadcast_token_file = \"~/b.token\"\n{token}"
        ))
        .unwrap();
        let rpc = ok.rpc.unwrap();
        assert_eq!(rpc.max_batch, 5);
        assert_eq!(rpc.max_request_bytes, 1024 * 1024);
        assert_eq!(rpc.max_answer_bytes, 16 * 1024 * 1024);
        assert_eq!((rpc.in_flight, rpc.max_in_flight), (4, 32));
        let e = rpc.endpoint("main").unwrap();
        assert_eq!(
            e.broadcast_token_file.as_deref().unwrap(),
            Path::new("/home/op/b.token")
        );
        assert!(rpc.endpoint("signet").is_none());
        assert_eq!(ok.limits.rpc_calls, Bucket::per_minute(60, 60));
        assert_eq!(ok.limits.rpc_broadcast, Bucket::per_hour(10, 10));
        // Off unless asked for.
        assert!(parse(&format!("{mint}{token}")).unwrap().rpc.is_none());

        let refused = |text: String, why: &str| {
            let e = parse(&text).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        };
        // No mint: no tokens to open it.
        refused(format!("[rpc]\n{endpoint}{token}"), "rpc needs [mcp]");
        // A cookie, or no credential, is not what visitors' calls go under.
        refused(
            format!("{mint}{endpoint}{}", net("rpc_cookie_file = \"~/.cookie\"")),
            "rpc_token_file",
        );
        refused(format!("{mint}{endpoint}{}", net("")), "rpc_token_file");
        refused(
            format!("{mint}[[rpc.endpoint]]\nnetwork = \"signet\"\n{token}"),
            "not a [[network]] served",
        );
        refused(format!("{mint}{endpoint}{endpoint}{token}"), "twice");
        refused(format!("{mint}[rpc]\nmax_batch = 0\n{token}"), "max_batch");
        refused(
            format!("{mint}[rpc]\nmax_batch = 101\n{token}"),
            "max_batch",
        );
        // A batch the token's bucket could never pay for.
        refused(
            format!(
                "data_dir = \"/d\"\n[limits]\nrpc_calls = {{ per_minute = 60, burst = 5 }}\n[mcp]\nkey_file = \"~/mcp.key\"\n[rpc]\nmax_batch = 6\n{token}"
            ),
            "rpc_calls.burst",
        );
        refused(
            format!(
                "data_dir = \"/d\"\n[limits]\nrpc_global = {{ per_minute = 60, burst = 5 }}\n[mcp]\nkey_file = \"~/mcp.key\"\n[rpc]\nmax_batch = 6\n{token}"
            ),
            "rpc_global.burst",
        );
        refused(format!("{mint}[rpc]\nin_flight = 0\n{token}"), "in_flight");
        refused(
            format!("{mint}[rpc]\nmax_request_bytes = 10\n{token}"),
            "max_request_bytes",
        );
        refused(
            format!("{mint}[rpc]\nnetworks = []\n{token}"),
            "unknown field",
        );
    }

    #[test]
    fn zero_limits_are_refused() {
        let zero = "[limits]\npage = { per_minute = 0, burst = 1 }\n[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        assert!(parse(zero).unwrap_err().to_string().contains("per_minute"));
    }

    #[test]
    fn a_bucket_refills_by_the_minute_or_by_the_hour() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        // The mint's default: one token an hour, kept for that hour.
        let c = parse(net).unwrap();
        assert_eq!(c.limits.mcp_mint, Bucket::per_hour(1, 1));
        assert_eq!(c.limits.mcp_mint.refill_secs(), 3600);
        assert_eq!(
            c.limits.idle_for(c.limits.mcp_mint),
            std::time::Duration::from_secs(3600)
        );
        let c = parse(&format!(
            "[limits]\nmcp_mint = {{ per_hour = 2, burst = 3 }}\n{net}"
        ))
        .unwrap();
        assert_eq!(c.limits.mcp_mint, Bucket::per_hour(2, 3));
        assert_eq!(c.limits.mcp_mint.refill_secs(), 5400);
        assert!((c.limits.mcp_mint.per_sec() - 2.0 / 3600.0).abs() < 1e-12);
        assert!((Bucket::per_minute(30, 1).per_sec() - 0.5).abs() < 1e-12);
        // One of the two, never both or neither.
        for bucket in [
            "{ per_minute = 1, per_hour = 1, burst = 1 }",
            "{ burst = 1 }",
            "{ per_hour = 0, burst = 1 }",
        ] {
            let e = parse(&format!("[limits]\nmcp_mint = {bucket}\n{net}"))
                .unwrap_err()
                .to_string();
            assert!(
                e.contains("limits.mcp_mint: give per_minute or per_hour"),
                "{e}"
            );
        }
        let e = parse(&format!(
            "[limits]\nmcp_mint = {{ per_hour = 1, burst = 0 }}\n{net}"
        ))
        .unwrap_err()
        .to_string();
        assert!(e.contains("limits.mcp_mint: burst"), "{e}");
        // As the API states it: only the rate that is set.
        let json = serde_json::to_value(Bucket::per_hour(1, 1)).unwrap();
        assert_eq!(json, serde_json::json!({"per_hour": 1, "burst": 1}));
        let json = serde_json::to_value(Bucket::per_minute(60, 30)).unwrap();
        assert_eq!(json, serde_json::json!({"per_minute": 60, "burst": 30}));
    }

    const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";

    #[test]
    fn the_onion_listener_is_on_loopback_on_a_port_of_its_own() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let c = parse(&format!(
            "[onion]\nlisten=\"127.0.0.1:8081\"\naddress=\"{ONION}\"\n{net}"
        ))
        .unwrap();
        let onion = c.onion.unwrap();
        assert_eq!(onion.listen, "127.0.0.1:8081".parse().unwrap());
        assert_eq!(onion.address.as_deref(), Some(ONION));
        assert_eq!(onion.nap_stamp_difficulty, NAP_STAMP_DIFFICULTY);
        assert!(parse(&format!("[onion]\nlisten=\"[::1]:8081\"\n{net}")).is_ok());
        let c = parse(&format!(
            "[onion]\nlisten=\"127.0.0.1:8081\"\nnap_stamp_difficulty=50\n{net}"
        ))
        .unwrap();
        assert_eq!(c.onion.unwrap().nap_stamp_difficulty, 50);
        for bad in [
            "[onion]\nlisten=\"0.0.0.0:8081\"\n",
            "[onion]\nlisten=\"192.0.2.1:8081\"\n",
            "[onion]\nlisten=\"127.0.0.1:8080\"\n",
            "listen=\"0.0.0.0:8081\"\n[onion]\nlisten=\"127.0.0.1:8081\"\n",
            "[onion]\nlisten=\"127.0.0.1:8081\"\naddress=\"example.org\"\n",
            "[onion]\nlisten=\"127.0.0.1:8081\"\ntrusted_proxies=[\"127.0.0.1\"]\n",
            "[onion]\nlisten=\"127.0.0.1:8081\"\nnap_stamp_difficulty=0\n",
            "[onion]\nlisten=\"127.0.0.1:8081\"\nnap_stamp_difficulty=1099511627777\n",
        ] {
            assert!(parse(&format!("{bad}{net}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_metrics_listener_is_on_loopback_on_a_port_of_its_own() {
        let net = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n";
        let c = parse(net).unwrap();
        assert!(c.metrics.is_none());
        let c = parse(&format!("[metrics]\nlisten=\"127.0.0.1:9184\"\n{net}")).unwrap();
        assert_eq!(c.metrics.unwrap().listen, "127.0.0.1:9184".parse().unwrap());
        assert!(parse(&format!("[metrics]\nlisten=\"[::1]:9184\"\n{net}")).is_ok());
        for bad in [
            "[metrics]\nlisten=\"0.0.0.0:9184\"\n",
            "[metrics]\nlisten=\"[::]:9184\"\n",
            "[metrics]\nlisten=\"192.0.2.1:9184\"\n",
            // The main listener's port, named or under the unspecified address.
            "[metrics]\nlisten=\"127.0.0.1:8080\"\n",
            "listen=\"0.0.0.0:9184\"\n[metrics]\nlisten=\"127.0.0.1:9184\"\n",
            // The onion listener's.
            "[onion]\nlisten=\"127.0.0.1:8081\"\n[metrics]\nlisten=\"127.0.0.1:8081\"\n",
            "[metrics]\nlisten=\"127.0.0.1:9184\"\npath=\"/m\"\n",
            "[metrics]\n",
        ] {
            assert!(parse(&format!("{bad}{net}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_onion_address_is_version_3() {
        assert!(valid_onion_address(ONION));
        assert!(!valid_onion_address(&ONION.to_uppercase()));
        assert!(!valid_onion_address(&ONION.replace('a', "1")));
        // One character off: the checksum no longer matches.
        assert!(!valid_onion_address(&ONION.replacen('q', "r", 1)));
        // Right length and alphabet, but no key, checksum or version.
        assert!(!valid_onion_address(
            "abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrstuvwx.onion"
        ));
        assert!(!valid_onion_address("abcdefghijklmnop.onion"));
        assert!(!valid_onion_address(ONION.trim_end_matches(".onion")));
    }

    /// A second valid address, for a wallet onion beside the site's.
    const WALLET_ONION: &str = "aebagbafaydqqcikbmga2dqpcaireeyuculbogazdinryhi6d4qcmeqd.onion";

    #[test]
    fn the_wallet_onion_lists_ports_for_networks_served() {
        let nets = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n\
                    [[network]]\nname=\"signet\"\nrpc_url=\"http://b\"\n";
        let c = parse(&format!(
            "[onion]\nlisten=\"127.0.0.1:8081\"\naddress=\"{ONION}\"\n\
             [wallet_onion]\naddress=\"{WALLET_ONION}\"\n\
             [[wallet_onion.network]]\nname=\"main\"\nelectrum_port=50001\nesplora_port=3000\n\
             [[wallet_onion.network]]\nname=\"signet\"\nelectrum_port=60601\n{nets}"
        ))
        .unwrap();
        let w = c.wallet_onion.unwrap();
        assert_eq!(w.address, WALLET_ONION);
        let main = w.network("main").unwrap();
        assert_eq!(
            (main.electrum_port, main.esplora_port),
            (Some(50001), Some(3000))
        );
        let signet = w.network("signet").unwrap();
        assert_eq!(
            (signet.electrum_port, signet.esplora_port),
            (Some(60601), None)
        );
        // Without the site's onion, and with no network listed yet.
        let c = parse(&format!(
            "[wallet_onion]\naddress=\"{WALLET_ONION}\"\n{nets}"
        ))
        .unwrap();
        assert!(c.wallet_onion.unwrap().network("main").is_none());
        assert!(parse(nets).unwrap().wallet_onion.is_none());
    }

    #[test]
    fn a_wrong_wallet_onion_is_refused() {
        let nets = "[[network]]\nname=\"main\"\nrpc_url=\"http://a\"\n\
                    [[network]]\nname=\"signet\"\nrpc_url=\"http://b\"\n";
        let w = format!("[wallet_onion]\naddress=\"{WALLET_ONION}\"\n");
        let net =
            |name: &str, ports: &str| format!("[[wallet_onion.network]]\nname=\"{name}\"\n{ports}");
        for bad in [
            // Not an onion address, or the site's own.
            "[wallet_onion]\naddress=\"example.org\"\n".to_string(),
            format!(
                "[wallet_onion]\naddress=\"{}\"\n",
                WALLET_ONION.to_uppercase()
            ),
            format!("[onion]\nlisten=\"127.0.0.1:8081\"\naddress=\"{WALLET_ONION}\"\n{w}"),
            // A network not served, or given twice.
            format!("{w}{}", net("testnet4", "electrum_port=40001\n")),
            format!(
                "{w}{}{}",
                net("main", "electrum_port=50001\n"),
                net("main", "esplora_port=3000\n")
            ),
            // No port, port 0, one port twice.
            format!("{w}{}", net("main", "")),
            format!("{w}{}", net("main", "electrum_port=0\n")),
            format!(
                "{w}{}",
                net("main", "electrum_port=3000\nesplora_port=3000\n")
            ),
            format!(
                "{w}{}{}",
                net("main", "electrum_port=50001\n"),
                net("signet", "esplora_port=50001\n")
            ),
            // Unknown keys.
            format!(
                "{w}{}",
                net("main", "electrum_port=50001\nssl_port=50002\n")
            ),
            format!("[wallet_onion]\naddress=\"{WALLET_ONION}\"\nlisten=\"127.0.0.1:1\"\n"),
        ] {
            assert!(parse(&format!("{bad}{nets}")).is_err(), "{bad}");
        }
    }
}
