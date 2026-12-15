//! satd-site's gateway: the only thing the public reaches.
//!
//! It holds the node's credentials, calls a fixed allowlist of node methods
//! ([`node::Method`]), keeps what they answer in a snapshot cache
//! ([`status`]), and serves that cache over HTTP ([`http`]) under per-client
//! rate limits ([`limit`]). A page view never reaches the node.

pub mod breakdown;
pub mod check;
pub mod config;
pub mod countries;
pub mod crawl;
pub mod events;
pub mod explorer;
pub mod history;
pub mod http;
pub mod limit;
pub mod mcp;
pub mod metrics;
pub mod nap;
pub mod nap_submit;
pub mod node;
pub mod nodes;
pub mod onion;
pub mod page;
pub mod rpc;
pub mod status;
pub mod wallet;

use std::future::IntoFuture as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use config::Config;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Node(#[from] node::NodeError),
    #[error(transparent)]
    Page(#[from] page::PageError),
    #[error("mcp: {0}")]
    Mcp(String),
    #[error("rpc: {0}")]
    Rpc(String),
    #[error("events: {0}")]
    Events(String),
    #[error("cannot listen on {addr}: {source}")]
    Listen {
        addr: SocketAddr,
        source: std::io::Error,
    },
}

/// A started gateway: its bound addresses and the task serving them.
pub struct Running {
    pub addr: SocketAddr,
    /// The onion listener's address, when `[onion]` is configured.
    pub onion_addr: Option<SocketAddr>,
    pub state: Arc<http::AppState>,
    /// The onion listener's state: its own buckets and ceilings.
    pub onion_state: Option<Arc<http::AppState>>,
    /// The metrics listener's address, when `[metrics]` is configured.
    pub metrics_addr: Option<SocketAddr>,
    pub server: tokio::task::JoinHandle<std::io::Result<()>>,
}

/// Bind, start one poller per network and the bucket sweeper, and serve.
pub async fn start(config: &Config) -> Result<Running, StartError> {
    let frontend = match &config.static_dir {
        Some(dir) => Some(Arc::new(http::Frontend {
            dir: dir.clone(),
            pages: page::Pages::load(dir)?,
        })),
        None => None,
    };
    let mut networks = Vec::new();
    let mut histories = Vec::new();
    let mut checks = Vec::new();
    let mut submits = Vec::new();
    let mut windows = Vec::new();
    // The nonces already minted, kept across restarts in the data directory
    // (the configuration refuses [mcp] without one).
    let spent = match (&config.mcp, config.data_dir.as_deref()) {
        (None, _) => None,
        (Some(_), Some(dir)) => {
            Some(Arc::new(mcp::Spent::open(dir).map_err(|e| {
                StartError::Mcp(format!("spent nonces: {e}"))
            })?))
        }
        (Some(_), None) => {
            return Err(StartError::Mcp(
                "the mint needs data_dir, to keep the spent challenges in".into(),
            ));
        }
    };
    let mut naps = Vec::new();
    for net in &config.networks {
        if let (Some(export), Some(data_dir)) =
            (node::ExportClient::new(net)?, config.data_dir.as_deref())
        {
            // A history whose directory cannot be made is logged and left
            // out: the rest of the site does not depend on it. What it holds
            // is read by its task, off the async workers.
            match history::History::new(data_dir, &net.name) {
                Ok(history) => {
                    let history = Arc::new(history);
                    tokio::spawn(
                        history
                            .clone()
                            .run(export, Duration::from_secs(net.crawl_export_secs)),
                    );
                    histories.push(history);
                }
                Err(e) => tracing::error!(
                    network = %net.name, error = %e,
                    "crawl history not kept: its directory cannot be opened"
                ),
            }
        }
        if let Some(check) = node::CheckClient::new(net)? {
            checks.push((net.name.clone(), check));
        }
        if let Some(client) = node::NapSubmitClient::new(net)? {
            submits.push((net.name.clone(), client));
        }
        let client = node::NodeClient::new(net)?;
        let cache = Arc::new(status::StatusCache::with_crawl_every(
            net.name.clone(),
            net.crawl_poll_secs,
        ));
        // NAP's report: asked on each new tip the status poll sees.
        let nap = Arc::new(nap::NapCache::new(net.name.clone()));
        tokio::spawn(nap.clone().run(
            client.clone().with_answer_cap(nap::MAX_REPORT_BYTES),
            net.poll_interval(),
            cache.clone(),
        ));
        naps.push(nap);
        tokio::spawn(cache.clone().run(client, net.poll_interval()));
        if let Some(spent) = &spent {
            let window = Arc::new(
                mcp::ChainWindow::new(net.name.clone()).with_highest(spent.highest(&net.name)),
            );
            tokio::spawn(window.clone().run(
                cache.clone(),
                node::NodeClient::new(net)?,
                spent.clone(),
                net.poll_interval(),
            ));
            windows.push(window);
        }
        networks.push(cache);
    }
    let key = match &config.mcp {
        Some(mcp) => Some(mcp::Key::load(&mcp.key_file).map_err(StartError::Mcp)?),
        None => None,
    };
    let mut mcp_nodes = Vec::new();
    if let Some(mcp) = &config.mcp {
        for e in &mcp.endpoints {
            let node = Arc::new(
                mcp::endpoint::NodeMcp::new(e)
                    .map_err(|err| StartError::Mcp(format!("endpoint: {err}")))?,
            );
            tokio::spawn(node.clone().run());
            mcp_nodes.push(node);
        }
    }
    // The nodes' event streams: one connection to each, for both listeners.
    let mut events_nodes = Vec::new();
    if let Some(events) = &config.events {
        for e in &events.endpoints {
            events_nodes.push(events::NodeEvents::new(e).map_err(StartError::Events)?);
        }
    }
    // What both listeners share: the caches, the node clients and the
    // mint's key and spent nonces. What each has of its own: every bucket
    // and ceiling, so neither side can spend the other's.
    let shared = Shared {
        config,
        networks,
        histories,
        naps,
        checks,
        submits,
        frontend,
        key,
        windows,
        spent,
        mcp_nodes,
        events_nodes,
        metrics: config
            .metrics
            .as_ref()
            .map(|_| Arc::new(metrics::Metrics::new())),
    };
    let state = Arc::new(shared.state(http::Side::Clearnet)?);
    let onion_state = match &config.onion {
        Some(_) => Some(Arc::new(shared.state(http::Side::Onion)?)),
        None => None,
    };
    for s in std::iter::once(&state).chain(onion_state.as_ref()) {
        let sweeper = s.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(60));
            loop {
                ticker.tick().await;
                sweeper.sweep_at(std::time::Instant::now());
            }
        });
    }

    let bind = |addr: SocketAddr| async move {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|source| StartError::Listen { addr, source })?;
        let local = listener
            .local_addr()
            .map_err(|source| StartError::Listen { addr, source })?;
        Ok::<_, StartError>((listener, local))
    };
    let (listener, addr) = bind(config.listen).await?;
    let onion = match (&config.onion, &onion_state) {
        (Some(onion), Some(onion_state)) => {
            let (listener, local) = bind(onion.listen).await?;
            let listener =
                onion::OnionListener::new(listener).map_err(|source| StartError::Listen {
                    addr: onion.listen,
                    source,
                })?;
            Some((listener, local, onion_state.clone()))
        }
        _ => None,
    };
    let onion_addr = onion.as_ref().map(|(_, local, _)| *local);
    // The counters' own listener: loopback only (the configuration refuses
    // any other), apart from both public routers. It failing ends nothing
    // but itself: the site goes on serving, and the scraper sees it gone.
    let metrics_addr = match (&config.metrics, &shared.metrics) {
        (Some(m), Some(registry)) => {
            let (listener, local) = bind(m.listen).await?;
            let app = metrics::router(registry.clone());
            tokio::spawn(async move {
                if let Err(e) = axum::serve(listener, app)
                    .with_graceful_shutdown(shutdown_signal())
                    .await
                {
                    tracing::error!(error = %e, "metrics listener failed");
                }
            });
            Some(local)
        }
        _ => None,
    };
    let app = http::router(state.clone());
    let server = tokio::spawn(async move {
        let clearnet = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal());
        let Some((listener, _, onion_state)) = onion else {
            return clearnet.await;
        };
        let onion_app =
            http::router(onion_state).layer(axum::middleware::from_fn(onion::circuit_as_peer));
        let onion = axum::serve(
            listener,
            onion_app.into_make_service_with_connect_info::<onion::CircuitAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal());
        // The first listener to fail ends the gateway, so a dead side is
        // never left behind a live one.
        let (clearnet, onion) = (clearnet.into_future(), onion.into_future());
        tokio::pin!(clearnet, onion);
        tokio::select! {
            r = &mut clearnet => {
                r?;
                onion.await
            }
            r = &mut onion => {
                r?;
                clearnet.await
            }
        }
    });
    Ok(Running {
        addr,
        onion_addr,
        state,
        onion_state,
        metrics_addr,
        server,
    })
}

/// What the clearnet and onion listeners' states are built from.
struct Shared<'a> {
    config: &'a Config,
    networks: Vec<Arc<status::StatusCache>>,
    histories: Vec<Arc<history::History>>,
    naps: Vec<Arc<nap::NapCache>>,
    checks: Vec<(String, node::CheckClient)>,
    submits: Vec<(String, node::NapSubmitClient)>,
    frontend: Option<Arc<http::Frontend>>,
    key: Option<mcp::Key>,
    windows: Vec<Arc<mcp::ChainWindow>>,
    spent: Option<Arc<mcp::Spent>>,
    mcp_nodes: Vec<Arc<mcp::endpoint::NodeMcp>>,
    events_nodes: Vec<events::NodeEvents>,
    /// The traffic counters, one registry for both listeners.
    metrics: Option<Arc<metrics::Metrics>>,
}

impl Shared<'_> {
    /// One listener's state: the shared parts, and buckets and ceilings of
    /// its own, at the configured sizes.
    fn state(&self, side: http::Side) -> Result<http::AppState, StartError> {
        let config = self.config;
        let limits = &config.limits;
        let idle = Duration::from_secs(limits.idle_secs);
        let mcp = match (&config.mcp, &self.key, &self.spent) {
            (Some(mcp), Some(key), Some(spent)) => {
                // The token table is the RPC endpoint's and the event
                // stream's too: it is kept when any of them is served.
                let rpc_served = config.rpc.as_ref().is_some_and(|r| !r.endpoints.is_empty());
                let events_served = !self.events_nodes.is_empty();
                let endpoint =
                    (!self.mcp_nodes.is_empty() || rpc_served || events_served).then(|| {
                        let endpoint = Arc::new(mcp::endpoint::Endpoint::new(
                            self.mcp_nodes.clone(),
                            mcp::endpoint::Settings::new(
                                mcp,
                                config.rpc.as_ref(),
                                config.events.as_ref(),
                                limits,
                            ),
                        ));
                        tokio::spawn(endpoint.clone().run_sweeper(self.windows.clone()));
                        endpoint
                    });
                // Over the onion a NAP submission carries a stamp: the
                // mint's work at a difficulty of its own (plan D22).
                let stamp_work = match (side, &config.onion) {
                    (http::Side::Onion, Some(onion)) => Some(satd_site_pow::Work {
                        difficulty: onion.nap_stamp_difficulty,
                        ..mcp.work()
                    }),
                    _ => None,
                };
                Some(mcp::McpState::with_stamps(
                    mcp::Mint::new(key.clone(), mcp.work()),
                    self.windows.clone(),
                    spent.clone(),
                    limits,
                    mcp.verifiers,
                    endpoint,
                    stamp_work,
                ))
            }
            _ => None,
        };
        // NAP submissions over the onion need a proof-of-work stamp beside
        // the circuit's bucket (plan D22), and a stamp needs the mint's key
        // and spent table: without [mcp] the onion side offers none.
        let stamps = mcp.as_ref().is_some_and(mcp::McpState::stamps_asked);
        let submits = match side {
            http::Side::Onion if !stamps => Vec::new(),
            _ => self
                .submits
                .iter()
                .map(|(name, client)| http::NapSubmit::new(name.clone(), client.clone(), limits))
                .collect(),
        };
        let (trusted_proxies, onion_location) = match side {
            http::Side::Clearnet => (
                config.trusted_proxies.clone(),
                config.onion.as_ref().and_then(|o| o.address.clone()),
            ),
            // No peer of the onion listener is believed about anyone else.
            http::Side::Onion => (Vec::new(), None),
        };
        Ok(http::AppState {
            side,
            networks: self.networks.clone(),
            histories: self.histories.clone(),
            naps: self.naps.clone(),
            limiter: limit::RateLimiter::new(limits.page, idle, limits.max_clients),
            limits: *limits,
            downloads: limit::RateLimiter::new(
                limits.download,
                limits.download_idle(),
                limits.max_clients,
            ),
            // One bucket for everyone: never idle long enough to be
            // dropped, since it is never swept.
            downloads_global: limit::RateLimiter::new(limits.download_global, idle, 1),
            trusted_proxies,
            onion_location,
            checks: self.checks.clone(),
            check_limiter: limit::RateLimiter::new(
                limits.check,
                limits.check_idle(),
                limits.max_clients,
            ),
            submits,
            submit_limiter: limit::RateLimiter::new(
                limits.nap_submit,
                limits.nap_submit_idle(),
                limits.max_clients,
            ),
            site: config.site.clone(),
            frontend: self.frontend.clone(),
            mcp,
            rpc: rpc::RpcState::new(config).map_err(StartError::Rpc)?,
            events: events::EventsState::new(config, &self.events_nodes, side),
            wallet: config.wallet_onion.clone(),
            // Shown on both sides' pages, unlike `onion_location`.
            site_onion: config.onion.as_ref().and_then(|o| o.address.clone()),
            metrics: self.metrics.clone(),
        })
    }
}

/// Resolves on SIGINT or SIGTERM, so a service manager's stop lets
/// requests in flight finish.
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = match signal(SignalKind::terminate()) {
        Ok(term) => term,
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
            return;
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
