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
pub mod explorer;
pub mod history;
pub mod http;
pub mod limit;
pub mod mcp;
pub mod nap;
pub mod nap_submit;
pub mod node;
pub mod nodes;
pub mod page;
pub mod rpc;
pub mod status;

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
    #[error("cannot listen on {addr}: {source}")]
    Listen {
        addr: SocketAddr,
        source: std::io::Error,
    },
}

/// A started gateway: its bound address and the task serving it.
pub struct Running {
    pub addr: SocketAddr,
    pub state: Arc<http::AppState>,
    pub server: tokio::task::JoinHandle<std::io::Result<()>>,
}

/// Bind, start one poller per network and the bucket sweeper, and serve.
pub async fn start(config: &Config) -> Result<Running, StartError> {
    let frontend = match &config.static_dir {
        Some(dir) => Some(http::Frontend {
            dir: dir.clone(),
            pages: page::Pages::load(dir)?,
        }),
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
            submits.push(http::NapSubmit::new(
                net.name.clone(),
                client,
                &config.limits,
            ));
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
    let idle = Duration::from_secs(config.limits.idle_secs);
    let mcp = match (&config.mcp, spent) {
        (Some(mcp), Some(spent)) => {
            let key = mcp::Key::load(&mcp.key_file).map_err(StartError::Mcp)?;
            // The token table is the RPC endpoint's too: it is kept when
            // either endpoint is served.
            let rpc_served = config.rpc.as_ref().is_some_and(|r| !r.endpoints.is_empty());
            let endpoint = if mcp.endpoints.is_empty() && !rpc_served {
                None
            } else {
                let mut nodes = Vec::new();
                for e in &mcp.endpoints {
                    let node = Arc::new(
                        mcp::endpoint::NodeMcp::new(e)
                            .map_err(|err| StartError::Mcp(format!("endpoint: {err}")))?,
                    );
                    tokio::spawn(node.clone().run());
                    nodes.push(node);
                }
                let endpoint = Arc::new(mcp::endpoint::Endpoint::new(
                    nodes,
                    mcp::endpoint::Settings::new(mcp, config.rpc.as_ref(), &config.limits),
                ));
                tokio::spawn(endpoint.clone().run_sweeper(windows.clone()));
                Some(endpoint)
            };
            Some(mcp::McpState::new(
                mcp::Mint::new(key, mcp.work()),
                windows,
                spent,
                &config.limits,
                mcp.verifiers,
                endpoint,
            ))
        }
        _ => None,
    };
    let state = Arc::new(http::AppState {
        networks,
        histories,
        naps,
        limiter: limit::RateLimiter::new(config.limits.page, idle, config.limits.max_clients),
        limits: config.limits,
        downloads: limit::RateLimiter::new(
            config.limits.download,
            config.limits.download_idle(),
            config.limits.max_clients,
        ),
        // One bucket for everyone: never idle long enough to be dropped,
        // since it is never swept.
        downloads_global: limit::RateLimiter::new(config.limits.download_global, idle, 1),
        trusted_proxies: config.trusted_proxies.clone(),
        checks,
        check_limiter: limit::RateLimiter::new(
            config.limits.check,
            config.limits.check_idle(),
            config.limits.max_clients,
        ),
        submits,
        submit_limiter: limit::RateLimiter::new(
            config.limits.nap_submit,
            config.limits.nap_submit_idle(),
            config.limits.max_clients,
        ),
        site: config.site.clone(),
        frontend,
        mcp,
        rpc: rpc::RpcState::new(config).map_err(StartError::Rpc)?,
    });
    let sweeper = state.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            let now = std::time::Instant::now();
            sweeper.limiter.sweep_at(now);
            sweeper.downloads.sweep_at(now);
            sweeper.check_limiter.sweep_at(now);
            sweeper.submit_limiter.sweep_at(now);
            if let Some(mcp) = &sweeper.mcp {
                mcp.sweep_at(now);
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .map_err(|source| StartError::Listen {
            addr: config.listen,
            source,
        })?;
    let addr = listener.local_addr().map_err(|source| StartError::Listen {
        addr: config.listen,
        source,
    })?;
    let app = http::router(state.clone());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await
    });
    Ok(Running {
        addr,
        state,
        server,
    })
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
