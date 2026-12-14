<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, askRpc, askEvents, askWallet } from '#lib/site.svelte.js';
	import { count, networkName, rate } from '#lib/format.js';
	import { curlCall, rpcPath, torCurlCall, yesNo } from '#lib/rpc-page.js';
	import { GO_SDK, RUST_SDK, goSnippet, reach, rustSnippet, torForward } from '#lib/events-page.js';
	import { served } from '#lib/wallet-page.js';
	import Endpoint from '#lib/Endpoint.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const api = $derived(`/api/v1/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);

	// The site's own address, once the page runs; before that, SITE.
	let origin = $state('https://SITE');
	let mounted = $state(false);
	let onOnion = $state(false);
	onMount(() => {
		origin = location.origin;
		onOnion = site.onion !== null && location.hostname === site.onion;
		mounted = true;
	});

	// The same endpoints over Tor, at the site's onion, where it has one: not
	// repeated for a visitor already on the onion. With script off,
	// data-onion on <html> hides them where the site has no onion.
	const onionUrl = $derived(`http://${slot('site_onion', site.onion ?? undefined)}`);
	const showOverTor = $derived(mounted ? site.onion !== null && !onOnion : true);

	// The JSON-RPC endpoint: the gateway says in the page whether the
	// network serves it, what it passes on and its caps.
	const rpc = $derived(site.rpc[net]);
	$effect(() => askRpc(net));
	const rpcUrl = $derived(origin + rpcPath(net));

	// The event stream for the SDKs: at a name of its own, at the site's
	// onion, or both (`reach`, events-page.js).
	const events = $derived(site.events[net]);
	$effect(() => askEvents(net));
	const eventsUrl = $derived(slot('events_url', events?.url));
	const eventsOnionUrl = $derived(slot('events_onion_url', events?.onion_url));

	// The wallet onion's Electrum and Esplora, where it serves the network.
	const wallet = $derived(site.wallet[net]);
	$effect(() => askWallet(net));

	/** @typedef {keyof import('#lib/site.svelte.js').Limits} LimitName */
	/** @param {LimitName} k */
	const limit = (k) => {
		const b = site.limits?.[k];
		return slot(`lim_${k}`, b ? rate(b) : undefined);
	};

	/**
	 * Every endpoint, by what it serves. `path` is under `/api/v1/<network>`;
	 * `node` is what to ask your own satd for the same, without `sat-cli`.
	 * @type {{ id: string, title: string, page: string, rows: { method?: string, path: string, gives: string, node: string[] }[] }[]}
	 */
	const GROUPS = $derived([
		{
			id: 'node',
			title: 'The node',
			page: `${prefix}/`,
			rows: [
				{
					path: '/status',
					gives: 'The tip, version, peers and uptime',
					node: ['getblockchaininfo', 'getnetworkinfo', 'uptime']
				}
			]
		},
		{
			id: 'survey',
			title: 'The network census',
			page: `${prefix}/network/api`,
			rows: [
				{ path: '/network', gives: 'The crawl’s counts now', node: ['getcrawlinfo'] },
				{
					path: '/network/history',
					gives: 'The counts of each kept hourly snapshot, oldest first',
					node: ['dumpcrawlsnapshot']
				},
				{
					path: '/network/breakdown',
					gives: 'The newest snapshot’s breakdown',
					node: ['dumpcrawlsnapshot']
				},
				{
					path: '/network/snapshots',
					gives: 'The kept snapshots, as Bitnodes lists its own',
					node: ['dumpcrawlsnapshot']
				},
				{
					path: '/network/snapshots/<timestamp>',
					gives: 'One kept snapshot, in Bitnodes’ shape',
					node: ['dumpcrawlsnapshot']
				},
				{
					path: '/network/nodes',
					gives: 'One page of the newest snapshot’s nodes, filtered',
					node: ['dumpcrawlsnapshot']
				},
				{
					path: '/network/nodes/<id>',
					gives: 'One node and its history',
					node: ['dumpcrawlsnapshot']
				}
			]
		},
		{
			id: 'nap',
			title: 'Attestations',
			page: `${prefix}/nap`,
			rows: [
				{
					path: '/nap',
					gives: 'The report as its page draws it: the heaviest 100 keys with their heaviest 5 values, and the nodes serving attestations',
					node: ['getnapreport', 'dumpcrawlsnapshot']
				},
				{
					path: '/nap/keys',
					gives: 'Every key the report keeps, heaviest first, with its weights',
					node: ['getnapreport']
				},
				{
					path: '/nap/keys/<key>',
					gives: 'One key, each value broken down by coin value, anchor age, coin age and script type',
					node: ['getnapreport']
				},
				{
					method: 'POST',
					path: '/nap/submit',
					gives: 'Publish an attestation through this site’s node: JSON with the message and the signature in, the attestation the node took out, or a refusal naming the rule. Attestations are public. Over the onion it also takes a proof-of-work stamp',
					node: ['submitnapattestation']
				},
				{
					path: '/nap/stamp',
					gives: 'Over the onion only: a proof-of-work challenge for a submission’s stamp, bound to the chain’s latest block. satd-mcp-solve prints the stamp',
					node: []
				}
			]
		},
		{
			id: 'mcp',
			title: 'MCP tokens',
			page: `${prefix}/mcp`,
			rows: [
				{
					path: '/mcp/challenge',
					gives: 'A proof-of-work challenge, bound to the chain’s latest block',
					node: []
				},
				{
					method: 'POST',
					path: '/mcp/token',
					gives: 'A token, for a challenge and a counter that solves it',
					node: []
				},
				{
					path: '/mcp/tools',
					gives: 'Whether the endpoint is served, its path, and the tools the node offers it',
					node: []
				}
			]
		},
		{
			id: 'rpc',
			title: 'JSON-RPC',
			page: `${prefix}/api#rpc`,
			rows: [
				{
					path: '/rpc',
					gives: 'Whether the JSON-RPC endpoint is served, its path, its methods and its size limits',
					node: []
				}
			]
		},
		{
			id: 'wallet',
			title: 'Wallets',
			page: `${prefix}/api#wallet`,
			rows: [
				{
					path: '/wallet',
					gives: 'Whether the wallet onion serves the network, and its Electrum and Esplora addresses',
					node: []
				}
			]
		}
	]);
</script>

<svelte:head>
	<title>The satd site’s API</title>
	<meta
		name="description"
		content="Every JSON endpoint of this satd site for {name}, the limits on each, what an answer over a limit looks like, and how to ask your own satd node the same."
	/>
</svelte:head>

<article
	data-rpc={slot('rpc_offered', yesNo(rpc, 'offered'))}
	data-broadcast={slot('rpc_broadcast', yesNo(rpc, 'broadcast'))}
	data-events-reach={slot('events_reach', reach(events))}
	data-wallet={slot('wallet_offered', served(wallet))}
	data-wallet-electrum={slot('wallet_has_electrum', served(wallet, 'electrum'))}
	data-wallet-esplora={slot('wallet_has_esplora', served(wallet, 'esplora'))}
>
	<header class="pagehead">
		<div>
			<h1>The site’s API</h1>
			<p class="snap">
				Every number on this site, as JSON, for <span class="net">{name}</span>. No key, no account.
			</p>
		</div>
		<div class="try">
			<Endpoint label="Try it" text={`curl ${origin}${api}/status`} />
			<noscript><p class="note">SITE stands for this site’s address.</p></noscript>
		</div>
	</header>

	<div class="stack">
		<section class="card" aria-labelledby="endpoints">
			<h2 id="endpoints">Endpoints <em>each path is under <code>{api}</code></em></h2>
			<div class="fit">
			<table aria-labelledby="endpoints">
				<thead>
					<tr>
						<th scope="col">Endpoint</th>
						<th scope="col">Gives, and the same from your own node</th>
					</tr>
				</thead>
				{#each GROUPS as g (g.id)}
					<tbody aria-labelledby="group-{g.id}">
						<tr class="group">
							<th scope="rowgroup" colspan="2" id="group-{g.id}"
								>{g.title} <a href={g.page}>{g.id === 'survey' ? 'Fields and notes' : g.id === 'rpc' || g.id === 'wallet' ? 'Below' : 'Its page'}</a></th
							>
						</tr>
						{#each g.rows as e (e.path)}
							<tr>
								<th scope="row"
									>{#if e.method}<span class="verb">{e.method}</span>{/if}<code>{e.path}</code></th
								>
								<td>
									{e.gives}
									{#if e.node.length}<span class="cli"
											>{#each e.node as c (c)}<code>{cli} {c}</code>{/each}</span
										>{/if}
								</td>
							</tr>
						{/each}
					</tbody>
				{/each}
			</table>
		</div>
			<p class="note">
				<code>GET</code> unless marked, answered from what the site last heard from its node.
				<code>/api/v1/networks</code> lists the networks served, and its <code>onion</code> is
				the site’s own onion address for Tor Browser, or null without one. The
				<a href="{prefix}/mcp">MCP endpoint</a> is at <code>{prefix}/mcp/</code> and takes a token<span class="if-rpc">; so does <a href="#rpc">JSON-RPC</a> at <code>{rpcPath(net)}</code></span>.
				An <a href="{prefix}/nap/attest">attestation you publish</a> goes to the node, under the limits below.
			</p>
		</section>

		<section class="card if-rpc" id="rpc" aria-labelledby="rpc-h">
			<h2 id="rpc-h">JSON-RPC <em>the node’s own, read-only, for a token</em></h2>
			<Endpoint label="POST {rpcPath(net)}" text={curlCall(rpcUrl)} />
			{#if showOverTor}
				<Endpoint id="api-rpc-tor" label="Over Tor" text={torCurlCall(onionUrl + rpcPath(net))} />
			{/if}
			<ul class="points">
				<li>
					The token is the <a href="{prefix}/mcp">MCP token</a>, sent as
					<code>Authorization: Bearer</code>. One token opens both, each with its own budget.
				</li>
				<li>
					JSON-RPC 2.0, parameters as an array. A batch holds up to
					<span class="num">{slot('rpc_max_batch', rpc ? count(rpc.max_batch) : undefined)}</span> calls;
					each counts as one.
				</li>
				<li>
					A request is at most
					<span class="num">{slot('rpc_max_request', rpc ? count(rpc.max_request_bytes) : undefined)}</span>
					bytes; the results of one request at most
					<span class="num">{slot('rpc_max_answer', rpc ? count(rpc.max_answer_bytes) : undefined)}</span>.
				</li>
				<li>
					Not served: <code>getblock</code> and <code>getrawtransaction</code> above verbosity 1,
					verbose mempool lists, <code>getchaintxstats</code> past 4,320 blocks,
					<code>gettxoutproof</code> without its block hash, and anything about the node’s machine
					or its peers.
				</li>
				<li class="if-broadcast">
					<code>sendrawtransaction</code> takes the transaction alone, up to the largest standard
					size. The site sees the address a broadcast comes from, as any node you hand a transaction does.
				</li>
				<li class="if-no-broadcast">This site does not broadcast: no <code>sendrawtransaction</code>.</li>
				<li>
					Use <code>curl</code> or any HTTP client that can set the header. <code>sat-cli</code> cannot
					send a token yet.
				</li>
			</ul>
			<h3 id="rpc-methods">Methods</h3>
			<p class="methods"><code>{slot('rpc_methods', rpc?.methods.join(', '))}</code></p>
			<noscript><p class="note">SITE stands for this site’s address.</p></noscript>
		</section>

		<section class="card if-events" id="events" aria-labelledby="events-h">
			<h2 id="events-h">Event stream <em>for satd’s SDKs, over gRPC, for a token</em></h2>
			<div class="if-direct">
				<Endpoint label="Rust" text={rustSnippet(eventsUrl)} />
			</div>
			<div class="if-via-tor">
				<Endpoint label="Rust: forward a local port through Tor" text={torForward(onionUrl)} />
				<Endpoint label="Rust over Tor" text={rustSnippet(onionUrl, { tor: true })} />
			</div>
			{#if showOverTor}
				<div class="if-direct">
					<Endpoint id="api-events-tor" label="Over Tor" text={eventsOnionUrl} />
				</div>
			{/if}
			<ul class="points">
				<li>
					At <code class="if-direct">{eventsUrl}</code><code class="if-via-tor">{eventsOnionUrl}</code>,
					the service <code>satd.events.v1.NodeEventStream</code>:
					<code>Subscribe</code> and <code>Watch</code>. Use the
					<a href={RUST_SDK} rel="external">Rust SDK</a> or the
					<a href={GO_SDK} rel="external">Go SDK</a>.
				</li>
				<li class="if-tor-only">Over Tor only on this site for now.</li>
				<li>
					The token is the <a href="{prefix}/mcp">MCP token</a>, sent as
					<code>authorization: Bearer</code>. It names its network; its streams are that network’s.
				</li>
				<li>
					Streamed: <code>{slot('events_categories', events?.categories.join(', '))}</code>. That is
					new blocks and reorgs, each transaction entering or leaving the mempool, and heartbeats.
				</li>
				<li>
					Watches: scripts only, by scripthash, up to
					<span class="num">{slot('events_max_watches', events ? count(events.max_watches) : undefined)}</span>
					a stream. A watch past that, or of another kind, is refused in the stream.
				</li>
				<li>
					A resume cursor may be up to
					<span class="num">{slot('events_max_replay', events ? count(events.max_replay_blocks) : undefined)}</span>
					blocks below the tip.
				</li>
				<li>
					Streams: <span class="num">{slot('events_token_streams', events ? count(events.token_streams) : undefined)}</span>
					open per token, <span class="num">{slot('events_max_streams', events ? count(events.max_streams) : undefined)}</span>
					for everyone.
				</li>
				<li>
					Not served: silent-payment tweaks and scan keys, outpoint, transaction, descriptor and
					prefix watches, historical rescans, and the node’s health events.
				</li>
				<li>
					Over the onion, the address is <code>http://</code> and tor encrypts it. Go dials it through
					tor with <code>WithGRPCDialOption</code>; for Rust, forward a local port to it through tor.
				</li>
			</ul>
			<div class="if-direct">
				<Endpoint label="Go" text={goSnippet(eventsUrl)} />
			</div>
			<div class="if-via-tor">
				<Endpoint label="Go over Tor" text={goSnippet(onionUrl, { tor: true })} />
			</div>
		</section>

		<section class="card if-wallet" id="wallet" aria-labelledby="wallet-h">
			<h2 id="wallet-h">Wallets <em>Electrum and Esplora, over Tor, at an onion of their own</em></h2>
			<div class="if-wallet-electrum">
				<Endpoint label="Electrum, plain TCP" text={slot('wallet_electrum', wallet?.electrum)} />
			</div>
			<div class="if-wallet-esplora">
				<Endpoint label="Esplora" text={slot('wallet_esplora', wallet?.esplora)} />
			</div>
			<ul class="points">
				<li>
					The wallet onion address is <code>{slot('wallet_address', wallet?.address)}</code>. It is
					not this site’s onion: it carries the node’s Electrum and Esplora servers and nothing else,
					each network’s on ports of its own.
				</li>
				<li>
					Tor only. There is no Electrum or Esplora over clearnet. Electrum is plain TCP: Tor
					encrypts the link end to end, so a wallet leaves SSL off.
				</li>
				<li>
					No token, no account, no proof of work. Broadcasting is open: Electrum’s
					<code>blockchain.transaction.broadcast</code> and Esplora’s <code>POST /tx</code>, under
					the node’s own relay policy.
				</li>
				<li>
					The limits on this page are the site’s and do not apply there. The node’s own caps do:
					connections, requests in flight, subscriptions, batch and reply sizes, and history size.
					Tor limits how fast new circuits arrive, and asks a proof of work of its own when the
					service is under load.
				</li>
			</ul>
		</section>

		<section class="card" aria-labelledby="limits">
			<h2 id="limits">Limits <em>per IPv4 address or IPv6 /64, or per MCP token</em></h2>
			<div class="fit">
			<table class="limits" aria-labelledby="limits">
				<thead>
					<tr><th scope="col">Charged to</th><th scope="col">Allowance</th><th scope="col">Counts</th></tr>
				</thead>
				<tbody>
					<tr>
						<th scope="row">Requests</th>
						<td class="num">{limit('page')}</td>
						<td>Each page and each API request, per client</td>
					</tr>
					<tr>
						<th scope="row">Downloads</th>
						<td class="num">{limit('download')}</td>
						<td>Each snapshot, per client</td>
					</tr>
					<tr>
						<th scope="row">Downloads, everyone</th>
						<td class="num">{limit('download_global')}</td>
						<td>Each snapshot, for all clients together</td>
					</tr>
					<tr>
						<th scope="row">Node checks</th>
						<td class="num">{limit('check')}</td>
						<td>Each use of the <a href="{prefix}/network/check">node check</a>, per client</td>
					</tr>
					<tr>
						<th scope="row">Attestations</th>
						<td class="num">{limit('nap_submit')}</td>
						<td>Each attestation <a href="{prefix}/nap/attest">published here</a>, per client, on every network together; one refused unread costs none</td>
					</tr>
					<tr>
						<th scope="row">Attestations, everyone</th>
						<td class="num">{limit('nap_submit_global')}</td>
						<td>Each attestation sent to a network’s node, for all clients together</td>
					</tr>
					<tr>
						<th scope="row">New attestations</th>
						<td class="num">{limit('nap_submit_hourly')}</td>
						<td>Each attestation a network’s node takes that it did not hold, for all clients together</td>
					</tr>
					<tr>
						<th scope="row">Challenges</th>
						<td class="num">{limit('mcp_challenge')}</td>
						<td>Each MCP challenge, per client</td>
					</tr>
					<tr>
						<th scope="row">Challenges, everyone</th>
						<td class="num">{limit('mcp_challenge_global')}</td>
						<td>Each MCP challenge, for all clients together</td>
					</tr>
					<tr>
						<th scope="row">Token requests</th>
						<td class="num">{limit('mcp_token')}</td>
						<td>Each solution sent for checking, per client</td>
					</tr>
					<tr>
						<th scope="row">Token requests, everyone</th>
						<td class="num">{limit('mcp_token_global')}</td>
						<td>Each solution sent, for all clients together</td>
					</tr>
					<tr>
						<th scope="row">Tokens</th>
						<td class="num">{limit('mcp_mint')}</td>
						<td>Each token issued, per client; a refused solution costs none</td>
					</tr>
					<tr>
						<th scope="row">Tool calls</th>
						<td class="num">{limit('mcp_calls')}</td>
						<td>Each MCP tool call, per token</td>
					</tr>
					<tr>
						<th scope="row">Other MCP requests</th>
						<td class="num">{limit('mcp_requests')}</td>
						<td>A session’s start, the tool list, pings and the like, per token</td>
					</tr>
					<tr>
						<th scope="row">The node, everyone</th>
						<td class="num">{limit('mcp_global')}</td>
						<td>Everything the MCP endpoint sends the node, for all tokens together</td>
					</tr>
					<tr class="if-rpc">
						<th scope="row">JSON-RPC calls</th>
						<td class="num">{limit('rpc_calls')}</td>
						<td>Each <a href="#rpc">JSON-RPC</a> call, per token; a refused call counts</td>
					</tr>
					<tr class="if-rpc">
						<th scope="row">JSON-RPC calls, everyone</th>
						<td class="num">{limit('rpc_global')}</td>
						<td>Each call sent to a network’s node, for all tokens together</td>
					</tr>
					<tr class="if-rpc if-broadcast">
						<th scope="row">Broadcasts</th>
						<td class="num">{limit('rpc_broadcast')}</td>
						<td>Each <code>sendrawtransaction</code>, per token</td>
					</tr>
					<tr class="if-rpc if-broadcast">
						<th scope="row">Broadcasts, everyone</th>
						<td class="num">{limit('rpc_broadcast_global')}</td>
						<td>Each <code>sendrawtransaction</code> on a network, for all tokens together</td>
					</tr>
					<tr class="if-events">
						<th scope="row">Streams opened</th>
						<td class="num">{limit('events_opens')}</td>
						<td>Each <a href="#events">event stream</a> opened, per token</td>
					</tr>
					<tr class="if-events">
						<th scope="row">Streams opened, everyone</th>
						<td class="num">{limit('events_opens_global')}</td>
						<td>Each stream opened to a network’s node, for all tokens together</td>
					</tr>
					<tr class="if-events">
						<th scope="row">Stream messages</th>
						<td class="num">{limit('events_controls')}</td>
						<td>Each watch added or removed, cursor or category change, per token</td>
					</tr>
					<tr class="if-events">
						<th scope="row">Stream messages, everyone</th>
						<td class="num">{limit('events_controls_global')}</td>
						<td>Each watch added, watch-set or cursor sent to a network’s node, for all tokens together</td>
					</tr>
				</tbody>
			</table>
		</div>
		</section>


		<div class="grid2 pair">
			<section class="card" aria-labelledby="over">
				<h2 id="over">Over a limit</h2>
				<p class="context">
					<code>429</code> with <code>Retry-After</code> in seconds, and the same wait in the body:
				</p>
				<pre><code>{'{"error": "rate limited", "retry_after_secs": 12}'}</code></pre>
				<ul class="points">
					<li>Minting again within the hour: <code>"reason": "minted"</code>, and when you may.</li>
					<li>
						Over a token’s limits: <code>rate_limited</code> or <code>in_flight</code>. A token that
						keeps going over is dropped.
					</li>
					<li>A shared allowance is used up: <code>"reason": "busy"</code>. Everyone waits a little.</li>
				</ul>
			</section>

			<section class="card" aria-labelledby="errors">
				<h2 id="errors">Errors</h2>
				<ul class="points">
					<li>JSON with an <code>error</code> that says what went wrong.</li>
					<li><code>404</code>: a network or path this site does not serve.</li>
					<li><code>503</code>: the node has not answered yet.</li>
					<li>The token endpoints add a <code>reason</code>, one word a program can act on.</li>
					<li>The attestation endpoint adds a <code>refusal</code>, one word for the rule it was refused by (<code>signature</code>, <code>coin_missing</code>, <code>limited</code>, …).</li>
					<li>The MCP endpoint answers with a JSON-RPC error whose <code>data.reason</code> is that word.</li>
					<li class="if-events">
						The event stream answers with a gRPC status: <code>UNAUTHENTICATED</code> without a valid
						token, <code>RESOURCE_EXHAUSTED</code> over a limit (with <code>retry-after</code>),
						<code>INVALID_ARGUMENT</code> for what it does not stream.
					</li>
					<li class="if-rpc">
						So does JSON-RPC when the site refuses: <code>401</code> without a token,
						<code>429</code> over a limit, and inside a <code>200</code> for one call
						(<code>not_allowed</code>, <code>params</code>, <code>too_large</code>, <code>busy</code>).
						A node error keeps its code; its text only when it is about your call.
					</li>
				</ul>
			</section>
		</div>

		<section class="own" aria-labelledby="own">
			<p>
				<strong id="own">Need more?</strong> No limit can be bought. Your own satd node answers all of
				this with no limit but yours: <code>-crawl=1</code> for the census,
				<code>-napaggregator=1</code> for attestations,
				<a href="https://epochbtc.github.io/satd/mcp.html"><code>-mcp=1</code></a> for MCP.
			</p>
			<a class="btn" href="https://epochbtc.github.io/satd/installing.html">Install satd</a>
		</section>
	</div>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	/* The gateway says whether the network serves JSON-RPC, and whether it
	   broadcasts; these pick the lines that are true. */
	[data-rpc]:not([data-rpc='yes']) .if-rpc,
	[data-events-reach]:not([data-events-reach='direct'], [data-events-reach='onion'], [data-events-reach='tor'])
		.if-events,
	[data-events-reach='direct'] :is(.if-via-tor, .if-tor-only),
	:is([data-events-reach='onion'], [data-events-reach='tor']) .if-direct,
	[data-events-reach='onion'] .if-tor-only,
	:global(html:not([data-onion='yes'])) :global(:is(#api-rpc-tor, #api-events-tor)),
	[data-wallet]:not([data-wallet='yes']) .if-wallet,
	[data-wallet-electrum]:not([data-wallet-electrum='yes']) .if-wallet-electrum,
	[data-wallet-esplora]:not([data-wallet-esplora='yes']) .if-wallet-esplora,
	[data-broadcast]:not([data-broadcast='yes']) .if-broadcast,
	[data-broadcast='yes'] .if-no-broadcast {
		display: none;
	}
	#rpc h3 {
		font: 600 1rem var(--cond);
		margin: 1rem 0 0.25rem;
	}
	.methods code {
		white-space: normal;
		overflow-wrap: anywhere;
	}
	.try {
		flex: 1 1 22rem;
		max-width: 32rem;
		min-width: 0;
	}
	.pair {
		margin-top: 0;
	}
	tr.group th {
		padding-top: 1.25rem;
		color: var(--ink);
		font: 600 1rem var(--cond);
	}
	tbody:first-of-type tr.group th {
		padding-top: 0.25rem;
	}
	tr.group a {
		font: 400 var(--tiny) var(--sans);
		color: var(--ink-2);
		margin-left: 0.5rem;
	}
	th[scope='row'] code {
		white-space: nowrap;
	}
	th[scope='row'] {
		width: 40%;
	}
	.verb {
		font-size: 0.75rem;
		font-weight: 600;
		color: var(--accent-text);
		margin-right: 0.4em;
	}
	.cli {
		display: block;
		margin-top: 0.25rem;
	}
	.cli code {
		display: block;
		color: var(--ink-3);
		overflow-wrap: anywhere;
	}
	.own {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		padding-top: 12px;
	}
	.own p {
		color: var(--ink-2);
		max-width: 44em;
	}
	.own strong {
		color: var(--ink);
		font-weight: 600;
	}
	/* On a phone the tables are read row by row, each cell on a line of its
	   own. The headings stay for screen readers. */
	@media (max-width: 40rem) {
		.fit table,
		.fit thead,
		.fit tbody,
		.fit tr,
		.fit th,
		.fit td {
			display: block;
		}
		.fit thead {
			position: absolute;
			width: 1px;
			height: 1px;
			overflow: hidden;
			clip-path: inset(50%);
		}
		.fit tr {
			padding: 0.6rem 0;
			border-bottom: 1px solid var(--line);
		}
		.fit th,
		.fit td {
			border-bottom: 0;
			padding: 0.15rem 0;
		}
		.fit td.num {
			text-align: left;
		}
		th[scope='row'] {
			width: auto;
		}
	}
</style>
