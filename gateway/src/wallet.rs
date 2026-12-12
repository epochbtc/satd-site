//! The wallet onion: where wallets reach the node's Electrum and Esplora
//! servers (plan D24, amended 2026-12-11).
//!
//! It is an onion service of its own, apart from the site's: tor forwards
//! it straight to the node's servers, with no PROXY line, so the gateway
//! never sees its traffic and limits none of it (tor's defences and the
//! node's caps do; deploy/README.md). Broadcast is open there and needs no
//! stamp, since a wallet cannot solve one. What the gateway does is say
//! where it is: on the pages, and at `GET /api/v1/{network}/wallet`.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header::CACHE_CONTROL};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::config::WalletOnionConfig;
use crate::http::AppState;

/// What a page or `GET /api/v1/{network}/wallet` says of a network's wallet
/// servers.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct WalletInfo {
    /// The wallet onion serves the network.
    pub offered: bool,
    /// The wallet onion's address, `<56 characters>.onion`; empty when the
    /// network is not served.
    pub address: String,
    /// Electrum over plain TCP, as `<address>:<port>`; empty when not
    /// served.
    pub electrum: String,
    /// Esplora, as `http://<address>:<port>`; empty when not served.
    pub esplora: String,
}

impl WalletInfo {
    pub fn of(wallet: Option<&WalletOnionConfig>, network: &str) -> Self {
        let Some((wallet, ports)) = wallet.and_then(|w| Some((w, w.network(network)?))) else {
            return Self::default();
        };
        let address = &wallet.address;
        WalletInfo {
            offered: true,
            address: address.clone(),
            electrum: ports
                .electrum_port
                .map(|p| format!("{address}:{p}"))
                .unwrap_or_default(),
            esplora: ports
                .esplora_port
                .map(|p| format!("http://{address}:{p}"))
                .unwrap_or_default(),
        }
    }
}

/// `GET /api/v1/{network}/wallet`.
pub async fn info(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no such network"})),
        )
            .into_response();
    }
    let info = WalletInfo::of(state.wallet.as_ref(), &network);
    let mut response = Json(json!({
        "network": network,
        "offered": info.offered,
        "address": info.address,
        "electrum": info.electrum,
        "esplora": info.esplora,
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WalletNetworkConfig;

    const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";

    fn wallet() -> WalletOnionConfig {
        WalletOnionConfig {
            address: ONION.into(),
            networks: vec![
                WalletNetworkConfig {
                    name: "main".into(),
                    electrum_port: Some(50001),
                    esplora_port: Some(3000),
                },
                WalletNetworkConfig {
                    name: "signet".into(),
                    electrum_port: Some(60601),
                    esplora_port: None,
                },
            ],
        }
    }

    #[test]
    fn a_served_network_has_its_addresses() {
        let w = wallet();
        let main = WalletInfo::of(Some(&w), "main");
        assert!(main.offered);
        assert_eq!(main.address, ONION);
        assert_eq!(main.electrum, format!("{ONION}:50001"));
        assert_eq!(main.esplora, format!("http://{ONION}:3000"));
        let signet = WalletInfo::of(Some(&w), "signet");
        assert!(signet.offered);
        assert_eq!(signet.electrum, format!("{ONION}:60601"));
        assert_eq!(signet.esplora, "");
    }

    #[test]
    fn a_network_not_listed_or_no_wallet_onion_is_not_offered() {
        let w = wallet();
        assert_eq!(WalletInfo::of(Some(&w), "testnet4"), WalletInfo::default());
        assert_eq!(WalletInfo::of(None, "main"), WalletInfo::default());
        assert!(!WalletInfo::default().offered);
    }
}
