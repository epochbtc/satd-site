<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, statusSlots, follow, followCrawl, askRpc, askEvents, askWallet } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { networkName } from '#lib/format.js';
	import { claudeCommand, endpointPath } from '#lib/mcp-page.js';
	import { curlCall, rpcPath, torCurlCall, yesNo } from '#lib/rpc-page.js';
	import { GO_SDK, RUST_SDK, goSnippet, reach, rustSnippet, torForward } from '#lib/events-page.js';
	import { served } from '#lib/wallet-page.js';
	import Connect from '#lib/Connect.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const s = $derived(/** @type {Record<string, string | undefined>} */ (statusSlots(site.status[net])));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);

	$effect(() => follow(net));
	$effect(() => followCrawl(net));

	// A new block: mark the tip once. The first value is the one the page was
	// served with, and is not new.
	/** @type {string | undefined} */
	let seen;
	let fresh = $state(false);
	$effect(() => {
		const height = s.height;
		if (seen !== undefined && height !== undefined && height !== seen) {
			fresh = false;
			requestAnimationFrame(() => (fresh = true));
		}
		seen = height;
	});

	// The site's own address, once the page runs: an onion visitor sees the
	// onion's. Before that, and with script off, the addresses say SITE.
	let origin = $state('https://SITE');
	let mounted = $state(false);
	let onOnion = $state(false);
	onMount(() => {
		origin = location.origin;
		onOnion = site.onion !== null && location.hostname === site.onion;
		mounted = true;
	});

	// The same endpoints over Tor, at the site's onion, where it has one. A
	// visitor on the onion already sees them at the origin, so once the page
	// runs they are not repeated there; with script off, data-onion on
	// <html> hides them where the site has no onion.
	const onionUrl = $derived(`http://${slot('site_onion', site.onion ?? undefined)}`);
	const showOverTor = $derived(mounted ? site.onion !== null && !onOnion : true);

	// Whether this site serves the JSON-RPC endpoint for the network: the
	// gateway says so in the page, and hides the entry where it does not.
	// Once the page runs the entry is in the list only where it is served.
	const rpc = $derived(site.rpc[net]);
	$effect(() => askRpc(net));
	const showRpc = $derived(mounted ? rpc?.offered === true : true);

	// The event stream for the SDKs: on a name of its own, which the gateway
	// writes into the page, or at the site's onion, or both. `reach` says
	// which (events-page.js); with script off the gateway's events_reach
	// hides the entry, or the lines of the way it is not offered.
	const events = $derived(site.events[net]);
	$effect(() => askEvents(net));
	const eventsReach = $derived(reach(events));
	const showEvents = $derived(mounted ? eventsReach !== undefined && eventsReach !== 'no' : true);
	const eventsDirect = $derived(!mounted || eventsReach === 'direct');
	const eventsViaTor = $derived(!mounted || eventsReach === 'onion' || eventsReach === 'tor');
	const eventsUrl = $derived(slot('events_url', events?.url));
	const eventsOnionUrl = $derived(slot('events_onion_url', events?.onion_url));

	// The wallet onion: an onion service of its own carrying the node's
	// Electrum and Esplora, which the gateway names in the page where it is
	// configured. With script off the gateway's yes and no hide the entry,
	// or the one server of the two a network lacks.
	const wallet = $derived(site.wallet[net]);
	$effect(() => askWallet(net));
	const showWallet = $derived(mounted ? wallet?.offered === true : true);
	const walletEndpoints = $derived(
		[
			{ id: 'connect-wallet-electrum', label: 'Electrum (TCP, no SSL)', text: slot('wallet_electrum', wallet?.electrum) },
			{ id: 'connect-wallet-esplora', label: 'Esplora', text: slot('wallet_esplora', wallet?.esplora) }
		].filter((e) => !mounted || e.text !== '')
	);

	// The site's own onion, for Tor Browser: the same address whichever way
	// the visitor came. The gateway writes it into the page where `[onion]
	// address` is set; without one, data-onion on <html> hides the entry with
	// script off, and once the page runs it is not in the list.
	const showTor = $derived(mounted ? site.onion !== null : true);
	const torUrl = $derived(`http://${slot('site_onion', site.onion ?? undefined)}/`);

	// Whether this site serves the MCP endpoint for the network: asked once
	// the page runs. Until it says no, the entry is shown.
	let mcp = $state(/** @type {Record<string, boolean>} */ ({}));
	$effect(() => {
		const n = net;
		fetch(`/api/v1/${n}/mcp/tools`)
			.then((r) => (r.ok ? r.json() : null))
			.then((v) => {
				if (v && typeof v.offered === 'boolean') mcp[n] = v.offered;
			})
			.catch(() => {});
	});

	/**
	 * The ways in that are live. Another (a wallet's server, an onion
	 * address) is another entry here.
	 * @type {import('#lib/Connect.svelte').Method[]}
	 */
	const methods = $derived([
		...(mcp[net] === false
			? []
			: [
					{
						id: 'agent',
						tab: 'AI agent',
						hint: 'MCP server',
						title: 'Give your agent a Bitcoin node',
						pitch:
							'The chain, the mempool, fees, the network census and attestations as read-only MCP tools. A token is free: your browser earns it with a few minutes of work.',
						endpoints: [
							{ label: 'Claude Code', text: claudeCommand(origin + endpointPath(net), net) },
							{ label: 'Any MCP client', text: origin + endpointPath(net) },
							...(showOverTor
								? [
										{
											id: 'connect-agent-tor',
											label: 'An MCP client that connects through Tor',
											text: onionUrl + endpointPath(net)
										}
									]
								: [])
						],
						actions: [{ label: 'Get a token', href: `${prefix}/mcp`, primary: true }]
					}
				]),
		...(showRpc
			? [
					{
						id: 'rpc',
						tab: 'Your code',
						hint: 'JSON-RPC',
						title: 'Call the node from your code',
						pitch:
							'Bitcoin’s JSON-RPC, read-only: blocks, transactions, the mempool and fees. The token you get for MCP opens it too.',
						endpoints: [
							{ label: 'Endpoint', text: origin + rpcPath(net) },
							{ label: 'curl', text: curlCall(origin + rpcPath(net)) },
							...(showOverTor
								? [{ id: 'connect-rpc-tor', label: 'curl over Tor', text: torCurlCall(onionUrl + rpcPath(net)) }]
								: [])
						],
						actions: [
							{ label: 'Get a token', href: `${prefix}/mcp#get-h`, primary: true },
							{ label: 'Methods and limits', href: `${prefix}/api#rpc` }
						]
					}
				]
			: []),
		...(showEvents
			? [
					{
						id: 'events',
						tab: 'Your code',
						hint: 'Rust and Go SDKs',
						title: 'Stream the chain to your code',
						pitch:
							'New blocks, the mempool, and payments to the addresses you watch, as they happen. Over gRPC with satd’s Rust and Go SDKs, for the same token.',
						points: [
							...(!mounted || eventsReach === 'tor'
								? [
										{
											id: 'connect-events-tor-only',
											text: 'Over Tor only on this site for now: your code reaches the onion through a Tor client’s SOCKS port.'
										}
									]
								: [])
						],
						endpoints: [
							...(eventsDirect
								? [
										{ id: 'connect-events-url', label: 'Endpoint', text: eventsUrl },
										{ id: 'connect-events-rust', label: 'Rust', text: rustSnippet(eventsUrl) },
										{ id: 'connect-events-go', label: 'Go', text: goSnippet(eventsUrl) }
									]
								: []),
							...(eventsViaTor || (eventsDirect && showOverTor)
								? [{ id: 'connect-events-onion', label: 'Over Tor', text: eventsOnionUrl }]
								: []),
							...(eventsViaTor
								? [
										{
											id: 'connect-events-forward',
											label: 'Rust: forward a local port through Tor',
											text: torForward(onionUrl)
										},
										{
											id: 'connect-events-rust-tor',
											label: 'Rust over Tor',
											text: rustSnippet(onionUrl, { tor: true })
										},
										{ id: 'connect-events-go-tor', label: 'Go over Tor', text: goSnippet(onionUrl, { tor: true }) }
									]
								: [])
						],
						actions: [
							{ label: 'Get a token', href: `${prefix}/mcp#get-h`, primary: true },
							{ label: 'Rust SDK', href: RUST_SDK, external: true },
							{ label: 'Go SDK', href: GO_SDK, external: true },
							{ label: 'What it streams', href: `${prefix}/api#events` }
						]
					}
				]
			: []),
		...(showWallet
			? [
					{
						id: 'wallet',
						tab: 'Your wallet',
						hint: 'Electrum, Esplora',
						title: 'Point your wallet at this node',
						pitch:
							'Electrum and Esplora over Tor, at an onion address of their own: balances, history, fees, and broadcasting your transactions. No account and no token.',
						points: [
							'Tor only: use a wallet that connects through Tor, such as Sparrow or Electrum with a Tor proxy.',
							'Electrum is plain TCP: Tor already encrypts the link, so leave SSL off.'
						],
						endpoints: walletEndpoints,
						actions: [{ label: 'Ports and limits', href: `${prefix}/api#wallet` }]
					}
				]
			: []),
		...(showTor
			? [
					{
						id: 'tor',
						tab: 'Tor Browser',
						hint: 'This site on Tor',
						title: 'Open this site over Tor',
						pitch:
							'The same pages, the MCP endpoint and the API at an onion address of the site’s own, for Tor Browser.',
						endpoints: [{ label: 'Onion address', text: torUrl }]
					}
				]
			: []),
		{
			id: 'api',
			tab: 'Site API',
			hint: 'The site’s numbers',
			title: 'Read it as JSON',
			pitch: 'The node’s status, the census and the attestation report over plain GET requests.',
			endpoints: [
				{ label: 'Node status', text: `curl ${origin}/api/v1/${net}/status` },
				{ label: 'Census counts', text: `curl ${origin}/api/v1/${net}/network` }
			],
			actions: [{ label: 'See every endpoint', href: `${prefix}/api` }]
		}
	]);
</script>

<svelte:head>
	<title>satd public {name} node</title>
	<meta
		name="description"
		content="A free, public Bitcoin {name} node: connect an AI agent over MCP, read its JSON API, and see the network it counts."
	/>
</svelte:head>

<article>
	<section class="hero">
		<div>
			<h1>A free, public Bitcoin node.</h1>
			<p class="sub">
				Connect your AI agent over MCP. No account: an anonymous proof-of-work token is all the
				node asks for. The site’s own numbers are open as JSON.
			</p>
			<div class="cta">
				<a class="btn primary" href="{prefix}/mcp">Get an MCP token</a>
				<a class="btn" href="{prefix}/api">Use the API</a>
				<a class="btn" href="{prefix}/network">See the network</a>
			</div>
		</div>
		<aside
			class="live"
			aria-label="Node status"
			data-fresh={slot('fresh', s.fresh)}
			data-sync={slot('sync', s.sync)}
			data-crawl={slot('crawl', c.crawl)}
		>
			<div class="live-head" aria-live="polite">
				<span><span class="net">{name}</span> node</span>
				<span class="pill off if-none">No answer yet</span>
				<span class="pill warn if-stale">No answer since {slot('fetched', s.fetched)}</span>
				<span class="pill if-synced">In sync</span>
				<span class="pill warn if-syncing">Syncing</span>
			</div>
			<p class="tip-line if-answered" aria-live="polite">
				<span class="tip num" class:fresh>{slot('height', s.height)}</span>
			</p>
			<p class="tip-line if-none"><span class="tip">–</span></p>
			<p class="tip-label if-synced">Block height, updated live</p>
			<p class="tip-label if-syncing">
				Block height, of <span class="num">{slot('headers', s.headers)}</span> headers
			</p>
			<p class="tip-label if-stale">Block height at {slot('fetched', s.fetched)}, the node’s last answer</p>
			<p class="tip-label if-none">Its numbers appear once the node answers.</p>
			<dl class="facts if-answered">
				<div><dt>Connected to</dt><dd class="num">{slot('peers', s.peers)}</dd></div>
				<div><dt>Running for</dt><dd>{slot('uptime', s.uptime)}</dd></div>
				<div><dt>Version</dt><dd class="ua">{slot('user_agent', s.user_agent)}</dd></div>
				<div class="if-counting">
					<dt>Network seen</dt>
					<dd><span class="num">{slot('reach_total', c.reach_total)}</span> nodes</dd>
				</div>
			</dl>
		</aside>
	</section>

	<section
		class="band"
		id="connect"
		aria-labelledby="connect-h"
		data-rpc={slot('rpc_offered', yesNo(rpc, 'offered'))}
		data-events-reach={slot('events_reach', eventsReach)}
		data-wallet={slot('wallet_offered', served(wallet))}
		data-wallet-electrum={slot('wallet_has_electrum', served(wallet, 'electrum'))}
		data-wallet-esplora={slot('wallet_has_esplora', served(wallet, 'esplora'))}
	>
		<h2 id="connect-h">Connect to the node</h2>
		<p class="h2sub">Every address below is copy and paste.</p>
		<Connect {methods} />
		<noscript><p class="note">SITE stands for this site’s address.</p></noscript>
	</section>

	<section class="band" aria-labelledby="sees" data-crawl={slot('crawl', c.crawl)}>
		<h2 id="sees">What this node sees</h2>
		<p class="h2sub">Open data, counted by the node itself.</p>
		<div class="explore">
			<a href="{prefix}/network">
				<span class="big num if-counting">{slot('reach_total', c.reach_total)}</span>
				<span class="big if-not-counting">Count</span>
				<span class="what">Network census</span>
				<span class="cap">Reachable nodes by software, country and transport.</span>
			</a>
			<a href="{prefix}/network/transport">
				<span class="big num if-counting">{slot('tr_v2_any_pct', c.tr_v2_any_pct)}</span>
				<span class="big if-not-counting">v2</span>
				<span class="what">Encrypted transport</span>
				<span class="cap">Share of nodes that speak BIP 324 v2.</span>
			</a>
			<a href="{prefix}/nap">
				<span class="big">Sign</span>
				<span class="what">Node attestations</span>
				<span class="cap">Coin holders sign statements with their coins. Add yours.</span>
			</a>
		</div>
	</section>

	<section class="band own">
		<p>
			<strong>Want this at home?</strong> Everything here is one satd node. Yours answers only to you.
		</p>
		<a class="btn" href="https://epochbtc.github.io/satd/installing.html">Install satd</a>
	</section>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getblockchaininfo
{cli} getnetworkinfo
{cli} uptime</code></pre>
		<p>Asked every few seconds; the last answer is served to everyone.</p>
	</details>
</article>

<style>
	.hero,
	.band {
		margin-top: 0;
	}
	.hero {
		display: grid;
		grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
		gap: 32px;
		padding-block: 48px 40px;
		align-items: center;
	}
	.hero h1 {
		font-size: clamp(2.125rem, 5.2vw, 3.375rem);
		line-height: 1.05;
	}
	.live {
		background: var(--surface);
		border: 1px solid var(--line);
		border-radius: var(--radius);
		padding: 20px;
		min-width: 0;
	}
	.live-head {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		align-items: center;
		gap: 4px 12px;
		font-size: var(--tiny);
		color: var(--ink-2);
	}
	.net {
		text-transform: capitalize;
	}
	.tip-line {
		margin: 10px 0 2px;
		font: 600 clamp(2.5rem, 6vw, 3.75rem) / 1 var(--cond);
		color: var(--accent-text);
	}
	.tip {
		text-decoration: underline 3px transparent;
		text-underline-offset: 0.12em;
	}
	/* A new block: the tip is underlined, then the line fades. */
	.tip.fresh {
		animation: tip 3s ease-out;
	}
	@keyframes tip {
		from {
			text-decoration-color: currentColor;
		}
		to {
			text-decoration-color: transparent;
		}
	}
	.tip-label {
		font-size: var(--tiny);
		color: var(--ink-3);
	}
	.facts {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 12px;
		margin: 18px 0 0;
		padding-top: 14px;
		border-top: 1px solid var(--line);
	}
	.facts dt {
		font-size: 0.75rem;
		color: var(--ink-3);
	}
	.facts dd {
		margin: 0;
		font: 500 1.125rem/1.3 var(--cond);
		overflow-wrap: anywhere;
	}
	.facts .ua {
		font: 500 var(--small) / 1.6 var(--mono);
	}

	/* The gateway sets data-fresh, data-sync and data-crawl; every variant is
	   in the page and these pick the one that is true. */
	[data-fresh='none'] :is(.if-stale, .if-synced, .if-syncing, .if-answered),
	[data-fresh='live'] :is(.if-none, .if-stale),
	[data-fresh='stale'] :is(.if-none, .pill.if-synced, .pill.if-syncing, .tip-label:not(.if-stale)),
	[data-sync='synced'] .if-syncing,
	[data-sync='syncing'] .if-synced,
	[data-crawl]:not([data-crawl='counting']) .if-counting,
	[data-crawl='counting'] .if-not-counting,
	[data-rpc='no'] :global(#connect-rpc),
	[data-events-reach='no'] :global(#connect-events),
	[data-events-reach='direct'] :global(:is(#connect-events-tor-only, #connect-events-forward, #connect-events-rust-tor, #connect-events-go-tor)),
	:is([data-events-reach='onion'], [data-events-reach='tor']) :global(:is(#connect-events-url, #connect-events-rust, #connect-events-go)),
	[data-events-reach='onion'] :global(#connect-events-tor-only),
	:global(html:not([data-onion='yes'])) :global(:is(#connect-agent-tor, #connect-rpc-tor, #connect-events-onion)),
	[data-wallet='no'] :global(#connect-wallet),
	[data-wallet-electrum='no'] :global(#connect-wallet-electrum),
	[data-wallet-esplora='no'] :global(#connect-wallet-esplora),
	:global(html:not([data-onion='yes'])) :global(#connect-tor) {
		display: none;
	}
	[data-fresh='stale'] .tip-line,
	[data-fresh='none'] .tip-line {
		color: var(--ink-3);
	}

	.band {
		padding-block: 28px 8px;
	}
	.band h2 {
		font-size: 1.625rem;
		margin: 0 0 4px;
	}
	.h2sub {
		color: var(--ink-2);
		margin: 0 0 20px;
	}

	.explore {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 16px;
	}
	.explore a {
		text-decoration: none;
		background: var(--surface);
		border: 1px solid var(--line);
		border-radius: var(--radius);
		padding: 18px;
		display: grid;
		gap: 4px;
		align-content: start;
	}
	.explore a:hover {
		border-color: var(--ink-3);
	}
	.big {
		font: 600 2.125rem/1 var(--cond);
	}
	.what {
		font-weight: 600;
	}
	.cap {
		color: var(--ink-2);
		font-size: var(--small);
	}

	.own {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		margin-top: 36px;
		padding-block: 28px 0;
		border-top: 1px solid var(--line);
	}
	.own p {
		color: var(--ink-2);
	}
	.own strong {
		color: var(--ink);
		font-weight: 600;
	}

	@media (max-width: 760px) {
		.hero {
			grid-template-columns: minmax(0, 1fr);
			padding-block: 28px 24px;
			gap: 24px;
		}
		.explore {
			grid-template-columns: minmax(0, 1fr);
		}
	}
</style>
