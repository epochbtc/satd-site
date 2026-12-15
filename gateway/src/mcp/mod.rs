//! MCP access tokens, minted for proof of work.
//!
//! | Route | Answers |
//! |---|---|
//! | `GET /api/v1/{network}/mcp/challenge` | a new challenge at the network's tip |
//! | `POST /api/v1/{network}/mcp/token` | a token, for a challenge and a counter that solves it |
//! | `GET /api/v1/{network}/mcp/tools` | whether the network's endpoint is served, and its tools ([`endpoint`]) |
//! | `/mcp/`, `/signet/mcp/`, ... | the public MCP endpoint, for a token ([`endpoint`]) |
//!
//! The same machinery, at a lower price and under a MAC of its own, stamps a
//! NAP submission over the onion ([`stamp`]).
//!
//! The challenge carries a random nonce, the tip's height and hash, and the
//! work asked for, under the gateway's HMAC key ([`mint`]): nothing is
//! stored per challenge. A solution is accepted when the challenge was made
//! here for this network, its block is still on the best chain
//! ([`chain`]) and at most [`CHALLENGE_BLOCKS`] below the tip, its nonce
//! has not been spent ([`spent`]), and the counter does the work
//! (`satd_site_pow`). The token is valid for [`TOKEN_BLOCKS`] blocks of its
//! own network from the challenge's height; [`McpState::verify_token`]
//! checks one, statelessly.
//!
//! Both endpoints are charged to a bucket of their own per client and to
//! one for everyone, on top of the API's own: a challenge once the mint can
//! issue one, a token request once its free checks pass and its work is
//! about to be checked, so retries through an outage cost nothing. Checking the work costs the
//! gateway one Argon2id hash (its memory included), so at most
//! `[mcp] verifiers` run at once. No challenge, solution or token is ever
//! logged.

pub mod chain;
pub mod endpoint;
pub mod mint;
pub mod spent;
pub mod stamp;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use crate::config::Limits;
use crate::http::{AppState, limited, same_origin};
use crate::limit::{Charged, ClientKey, Decision, RateLimiter};

pub use chain::{ChainWindow, OnChain};
pub use mint::{
    CHALLENGE_BLOCKS, ChallengeRefusal, Key, Mint, TOKEN_BLOCKS, TOKEN_PREFIX, TokenInfo,
    TokenRefusal,
};
pub use spent::{Spend, Spent};
pub use stamp::{Stamp, StampChallenge};

use satd_site_pow::Work;

/// The largest token request read: a challenge and a counter in JSON.
const BODY_MAX: usize = 2048;

/// The key every client's mint requests share.
const EVERYONE: ClientKey = ClientKey::V4([0; 4]);

/// How long a client told the mint is busy waits.
const BUSY_RETRY_SECS: u64 = 5;

/// The mint's state, when the gateway mints at all.
#[derive(Debug)]
pub struct McpState {
    pub mint: Mint,
    /// One per network served.
    pub windows: Vec<Arc<ChainWindow>>,
    pub spent: Arc<Spent>,
    challenges: RateLimiter,
    challenges_global: RateLimiter,
    tokens: RateLimiter,
    tokens_global: RateLimiter,
    /// Tokens issued, per client: charged before the work is checked and
    /// given back if no token comes of it.
    mints: RateLimiter,
    verifiers: Arc<tokio::sync::Semaphore>,
    /// The public endpoint, when any network serves one.
    pub endpoint: Option<Arc<endpoint::Endpoint>>,
    /// The work a NAP submission's stamp asks, on a listener that asks one
    /// (the onion's: [`stamp`]).
    stamp_work: Option<Work>,
}

impl McpState {
    pub fn new(
        mint: Mint,
        windows: Vec<Arc<ChainWindow>>,
        spent: Arc<Spent>,
        limits: &Limits,
        verifiers: usize,
        endpoint: Option<Arc<endpoint::Endpoint>>,
    ) -> Self {
        Self::with_stamps(mint, windows, spent, limits, verifiers, endpoint, None)
    }

    /// As [`McpState::new`], asking NAP submissions for a stamp of
    /// `stamp_work` when it is given.
    pub fn with_stamps(
        mint: Mint,
        windows: Vec<Arc<ChainWindow>>,
        spent: Arc<Spent>,
        limits: &Limits,
        verifiers: usize,
        endpoint: Option<Arc<endpoint::Endpoint>>,
        stamp_work: Option<Work>,
    ) -> Self {
        let per_client = |b| RateLimiter::new(b, limits.idle_for(b), limits.max_clients);
        // One bucket for everyone: never swept.
        let global = |b| RateLimiter::new(b, Duration::from_secs(limits.idle_secs), 1);
        Self {
            mint,
            windows,
            spent,
            challenges: per_client(limits.mcp_challenge),
            challenges_global: global(limits.mcp_challenge_global),
            tokens: per_client(limits.mcp_token),
            tokens_global: global(limits.mcp_token_global),
            mints: per_client(limits.mcp_mint),
            verifiers: Arc::new(tokio::sync::Semaphore::new(verifiers.max(1))),
            endpoint,
            stamp_work,
        }
    }

    pub fn window(&self, network: &str) -> Option<&Arc<ChainWindow>> {
        self.windows.iter().find(|w| w.network() == network)
    }

    /// `network`'s tip as the mint last saw it.
    pub fn tip_height(&self, network: &str) -> Option<u64> {
        self.window(network).and_then(|w| w.tip()).map(|(h, _)| h)
    }

    /// The highest tip the mint has seen on `network`: a reorg never lowers
    /// it.
    pub fn highest_tip(&self, network: &str) -> Option<u64> {
        self.window(network).and_then(|w| w.highest_tip())
    }

    /// Check a token presented on `network`, whose tip is `tip_height`.
    /// Stateless: the MAC, the network and the expiry height. The expiry is
    /// measured against the higher of `tip_height` and the highest tip the
    /// mint has seen, so a reorg that lowers the tip does not bring an
    /// expired token back. A refusal's `Display` is the message for the
    /// client, and gives the expiry height; a valid token's [`TokenInfo`]
    /// gives the blocks left.
    pub fn verify_token(
        &self,
        network: &str,
        token: &str,
        tip_height: u64,
    ) -> Result<TokenInfo, TokenRefusal> {
        let tip = tip_height.max(self.highest_tip(network).unwrap_or(0));
        self.mint.verify_token(network, token, tip)
    }

    pub fn sweep_at(&self, now: Instant) {
        self.challenges.sweep_at(now);
        self.tokens.sweep_at(now);
        self.mints.sweep_at(now);
    }

    /// Clients the mint's hourly bucket is tracking.
    pub fn mint_clients(&self) -> usize {
        self.mints.tracked()
    }
}

/// Charge a request to its client's bucket, then to everyone's: `Some` is
/// the 429 to send. A request everyone's bucket refuses gives the client's
/// token back.
fn charge(client: &RateLimiter, global: &RateLimiter, key: ClientKey) -> Option<Response> {
    if let Some(refused) = limited(client.check(key)) {
        return Some(no_store(refused));
    }
    let refused = limited(global.check(EVERYONE));
    if refused.is_some() {
        client.refund(key);
    }
    refused.map(no_store)
}

/// The refusal of a client that has had its tokens for now (`[limits]
/// mcp_mint`), with when it may mint again.
fn minted(decision: Decision) -> Option<Response> {
    let Decision::Limited { retry_after } = decision else {
        return None;
    };
    let secs = retry_after.as_secs_f64().ceil().max(1.0) as u64;
    let mut response = refuse(
        StatusCode::TOO_MANY_REQUESTS,
        "minted",
        format!(
            "this address has minted its token for now: mint again in {}",
            crate::page::duration(secs.div_ceil(60) * 60)
        ),
    );
    response
        .headers_mut()
        .insert(RETRY_AFTER, HeaderValue::from(secs));
    Some(response)
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A refusal: `reason` is a stable code, `error` a message for people.
fn refuse(status: StatusCode, reason: &str, error: impl std::fmt::Display) -> Response {
    no_store(
        (
            status,
            Json(json!({"error": error.to_string(), "reason": reason})),
        )
            .into_response(),
    )
}

fn busy() -> Response {
    let mut response = refuse(
        StatusCode::SERVICE_UNAVAILABLE,
        "busy",
        "the mint is checking other solutions: send this one again in a few seconds",
    );
    response
        .headers_mut()
        .insert(RETRY_AFTER, HeaderValue::from(BUSY_RETRY_SECS));
    response
}

fn not_offered() -> Response {
    refuse(
        StatusCode::NOT_FOUND,
        "not_offered",
        "this site does not mint MCP tokens",
    )
}

fn no_network() -> Response {
    refuse(StatusCode::NOT_FOUND, "no_network", "no such network")
}

/// Why the node's view of `network` cannot be minted against now, if it
/// cannot: the status poll must be answering, and the node past its
/// initial sync.
fn node_unready(state: &AppState, network: &str) -> Option<Response> {
    let unavailable = |why: &str| Some(refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable", why));
    match state.network(network).and_then(|c| c.get()) {
        None => unavailable("the node has not been reached yet"),
        Some(s) if s.stale => unavailable("the node is not answering: try again later"),
        Some(s) if s.node.initial_block_download => {
            unavailable("the node is still syncing: try again later")
        }
        Some(_) => None,
    }
}

/// `GET /api/v1/{network}/mcp/challenge`: a new challenge at the tip.
pub async fn challenge(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(network): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if state.network(&network).is_none() {
        return no_network();
    }
    let Some(mcp) = &state.mcp else {
        return not_offered();
    };
    let Some(window) = mcp.window(&network) else {
        return no_network();
    };
    // Another site's page could otherwise spend its visitors' challenges,
    // and everyone's, with requests whose answers it cannot even read.
    if !same_origin(&headers, uri.authority().map(|a| a.as_str())) {
        return refuse(
            StatusCode::FORBIDDEN,
            "cross_site",
            "a challenge is asked for from this site's own pages or a client of its own, not another site's",
        );
    }
    // The free checks first: a client retrying through an outage spends
    // none of its challenges.
    if let Some(refused) = node_unready(&state, &network) {
        return refused;
    }
    let Some((height, hash)) = window.tip() else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "the mint does not know the chain yet: try again shortly",
        );
    };
    let key = state.client_key(peer, &headers);
    // A client whose token for the hour is spent is told now, before its
    // work, not after.
    if let Some(minted) = minted(mcp.mints.peek(key)) {
        return minted;
    }
    if let Some(limited) = charge(&mcp.challenges, &mcp.challenges_global, key) {
        return limited;
    }
    let work = mcp.mint.work();
    let text = mcp.mint.challenge(&network, height, hash);
    no_store(
        Json(json!({
            "network": network,
            "challenge": text,
            "height": height,
            "block_hash": mint::encode_hex(&hash),
            "algorithm": "argon2id",
            "memory_kib": work.memory_kib,
            "iterations": work.iterations,
            "difficulty": work.difficulty,
            "valid_through_height": height + CHALLENGE_BLOCKS,
            "token_blocks": TOKEN_BLOCKS,
        }))
        .into_response(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Solution {
    challenge: String,
    counter: u64,
}

/// What checking the work came to.
enum Checked {
    NoWork,
    Spent,
    Full,
    Minted,
}

/// `POST /api/v1/{network}/mcp/token` with `{"challenge": "...",
/// "counter": N}`: a token, or why not.
pub async fn token(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(network): Path<String>,
    request: Request,
) -> Response {
    if state.network(&network).is_none() {
        return no_network();
    }
    let Some(mcp) = &state.mcp else {
        return not_offered();
    };
    let Some(window) = mcp.window(&network).cloned() else {
        return no_network();
    };
    let headers = request.headers().clone();
    let authority = request.uri().authority().map(|a| a.as_str().to_owned());
    if !same_origin(&headers, authority.as_deref()) {
        return refuse(
            StatusCode::FORBIDDEN,
            "cross_site",
            "a token is minted from this site's own pages or a client of its own, not another site's",
        );
    }
    let key = state.client_key(peer, &headers);
    let Ok(body) = axum::body::to_bytes(request.into_body(), BODY_MAX).await else {
        return refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "malformed",
            "send {\"challenge\": ..., \"counter\": ...} and nothing more",
        );
    };
    let Ok(solution) = serde_json::from_slice::<Solution>(&body) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "malformed",
            "send {\"challenge\": ..., \"counter\": ...} as JSON",
        );
    };
    let signed = match mcp.mint.open_challenge(&network, &solution.challenge) {
        Ok(signed) => signed,
        Err(ChallengeRefusal::Malformed(why)) => {
            return refuse(StatusCode::BAD_REQUEST, "malformed", why);
        }
        Err(ChallengeRefusal::Unknown) => {
            return refuse(
                StatusCode::FORBIDDEN,
                "unknown_challenge",
                "not a challenge this site issued, or the site's key has changed since: get a new one",
            );
        }
        Err(ChallengeRefusal::OtherNetwork { challenge, asked }) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                "other_network",
                format!("this challenge is for {challenge}, not {asked}"),
            );
        }
    };
    if let Some(refused) = node_unready(&state, &network) {
        return refused;
    }
    let c = &signed.challenge;
    // Measured from the highest tip seen, so a reorg that lowers the tip
    // does not bring a stale challenge back.
    let Some(tip) = window.highest_tip() else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "the mint does not know the chain yet: try again shortly",
        );
    };
    if c.height < tip && tip - c.height > CHALLENGE_BLOCKS {
        return refuse(
            StatusCode::GONE,
            "stale",
            format!(
                "the challenge's block {} is {} blocks below the tip {tip}, more than \
                 {CHALLENGE_BLOCKS}: get a new challenge",
                c.height,
                tip - c.height
            ),
        );
    }
    match window.on_best_chain(c.height, &c.block_hash) {
        OnChain::Yes => {}
        OnChain::No => {
            return refuse(
                StatusCode::CONFLICT,
                "not_best_chain",
                format!(
                    "the challenge's block {} is no longer on the best chain: get a new challenge",
                    c.height
                ),
            );
        }
        OnChain::Unknown => {
            return refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "the mint cannot place the challenge's block yet: try again shortly",
            );
        }
    }
    if mcp.spent.contains(&c.nonce) {
        return refuse(
            StatusCode::CONFLICT,
            "spent",
            "this challenge has already been turned into a token: get a new one",
        );
    }
    let Ok(permit) = mcp.verifiers.clone().try_acquire_owned() else {
        return busy();
    };
    // Charged only now, as the work is about to be checked: a request the
    // checks above refuse (the node down, a stale or spent challenge) costs
    // the gateway nothing and the client none of its budget. The token
    // itself is charged first, so a client with its hour's token spent is
    // refused before any hash, and given back below if none is issued.
    if let Some(minted) = minted(mcp.mints.check(key)) {
        return minted;
    }
    // Given back on every way out but a token issued, a client that goes
    // away while its work is checked included.
    let mint_charge = Charged::new(&mcp.mints, key);
    if let Some(limited) = charge(&mcp.tokens, &mcp.tokens_global, key) {
        return limited;
    }
    let spent = mcp.spent.clone();
    let (nonce, height, chain) = (c.nonce, c.height, network.clone());
    let difficulty = c.work.difficulty;
    let counter = solution.counter;
    let checked = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match satd_site_pow::verify(&signed, counter) {
            Ok(true) => match spent.spend(nonce, &chain, height) {
                Spend::Recorded => Checked::Minted,
                Spend::Spent => Checked::Spent,
                Spend::Full | Spend::Unwritten => Checked::Full,
            },
            _ => Checked::NoWork,
        }
    })
    .await;
    match checked {
        Ok(Checked::Minted) => mint_charge.keep(),
        Ok(Checked::NoWork) => {
            return refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                "no_work",
                "the counter does not solve the challenge",
            );
        }
        Ok(Checked::Spent) => {
            return refuse(
                StatusCode::CONFLICT,
                "spent",
                "this challenge has already been turned into a token: get a new one",
            );
        }
        Ok(Checked::Full) => {
            return refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "the mint cannot record a spent challenge now: send this one again later",
            );
        }
        Err(_) => {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unavailable",
                "the work could not be checked",
            );
        }
    }
    let token = mcp.mint.issue_token(&network, height, difficulty);
    if let Some(metrics) = &state.metrics {
        metrics.token_minted(state.side, &network);
    }
    let expiry_height = height + TOKEN_BLOCKS;
    no_store(
        Json(json!({
            "network": network,
            "token": token,
            "issued_height": height,
            "expiry_height": expiry_height,
            "blocks_left": expiry_height.saturating_sub(tip),
            "difficulty": difficulty,
        }))
        .into_response(),
    )
}
