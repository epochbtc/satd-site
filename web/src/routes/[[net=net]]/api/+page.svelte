<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';
	import { networkName, rate } from '#lib/format.js';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const api = $derived(`/api/v1/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);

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
			title: 'The network survey',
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
					gives: 'The report as the attestations page draws it: the heaviest 100 keys with their heaviest 5 values, the counts of attestations, and the reachable nodes serving them',
					node: ['getnapreport', 'dumpcrawlsnapshot']
				},
				{
					path: '/nap/keys',
					gives: 'Every key the report keeps, heaviest first, with its weights',
					node: ['getnapreport']
				},
				{
					path: '/nap/keys/<key>',
					gives: 'One key, each value broken down by coin value, anchor age, coin age and script type; a 404 with the report’s state for a key it does not have',
					node: ['getnapreport']
				},
				{
					method: 'POST',
					path: '/nap/submit',
					gives: 'Publish an attestation through this site’s node: JSON with the message and the signature in, the attestation the node took out, or a refusal naming the rule. Attestations are public',
					node: ['submitnapattestation']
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

<article class="flow">
	<h1>The site’s API</h1>
	<p class="lede">
		Every number on this site comes from JSON that anyone can ask for. For {name} it is under
		<code>{api}</code>.
	</p>
	<p class="context">
		Each endpoint is <code>GET</code> unless marked, needs no key, and is answered from what the
		site last heard from its node: no request of yours reaches the node. The exceptions are the
		<a href="{prefix}/mcp">MCP endpoint</a>, which passes your tool calls on, under your token’s
		limits, and an <a href="{prefix}/nap/attest">attestation you publish</a>, under the limits below.
		<code>/api/v1/networks</code> lists the networks this site serves.
	</p>

	<section aria-labelledby="endpoints">
		<h2 id="endpoints">Endpoints</h2>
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
								>{g.title} <a href={g.page}>{g.id === 'survey' ? 'fields and notes' : 'the page'}</a></th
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
		<p class="context">
			The MCP endpoint itself is at <code>{prefix}/mcp/</code>: Streamable HTTP, with a token as
			<code>Authorization: Bearer</code>. How to get a token, by hand or in the browser:
			<a href="{prefix}/mcp">the MCP page</a>. Your own node’s MCP server needs no token: it takes
			your own credentials.
		</p>
	</section>

	<section aria-labelledby="errors">
		<h2 id="errors">Errors</h2>
		<p class="context">
			An error is JSON with an <code>error</code> that says what went wrong: <code>404</code> for a
			network or path this site does not serve, <code>503</code> while the node has not answered yet.
			The token endpoints add a <code>reason</code>, one word a program can act on, and the
			attestation endpoint a <code>refusal</code>, the same for the rule the node or this site refused
			it by (<code>signature</code>, <code>coin_missing</code>, <code>limited</code>, …). The MCP endpoint
			answers as MCP does, with a JSON-RPC error whose <code>data.reason</code> is that word.
		</p>
	</section>

	<section aria-labelledby="limits">
		<h2 id="limits">Limits</h2>
		<p class="context">
			A client is an IPv4 address or an IPv6 /64; an MCP token is counted on its own. Each allowance
			is so many at once, then a steady rate. Some requests are charged to more than one: a snapshot
			download to the requests and the downloads both.
		</p>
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
				</tbody>
			</table>
		</div>
	</section>

	<section aria-labelledby="over">
		<h2 id="over">Over a limit</h2>
		<p class="context">
			The answer is <code>429</code> with <code>Retry-After</code>, in seconds, and the same wait in
			the body:
		</p>
		<pre><code>{'{"error": "rate limited", "retry_after_secs": 12}'}</code></pre>
		<p class="context">
			Wait that long and ask again. A client that has had its token for the hour is told so, with
			<code>"reason": "minted"</code> and when it may mint again. Over a token’s limits, the MCP
			endpoint’s error says which one (<code>rate_limited</code>, <code>in_flight</code>) and
			when the token expires; a token that keeps going over them is dropped and has to be minted
			again. When everyone together reaches a shared allowance, everyone waits a little, with
			<code>"reason": "busy"</code> from the MCP endpoint.
		</p>
	</section>

	<section aria-labelledby="own">
		<h2 id="own">More than this</h2>
		<p class="context">
			There is no way to buy a higher limit. For more,
			<a href="https://epochbtc.github.io/satd/installing.html">run your own satd node</a>: it answers
			every question above with no limit but yours. The survey needs its crawl on
			(<code>-crawl=1</code>), the attestations its aggregator (<code>-napaggregator=1</code>), and
			MCP its server (<code>-mcp=1</code>, see <a href="https://epochbtc.github.io/satd/mcp.html"
				>the manual</a
			>). This site’s own code is <a href="https://github.com/epochbtc/satd-site">satd-site</a>, to run
			beside your node.
		</p>
	</section>
</article>

<style>
	.lede {
		margin: 0.5rem 0 0;
	}
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
	}
	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	.fit {
		overflow-x: auto;
	}
	table {
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
		width: 100%;
	}
	th,
	td {
		padding: 0.5rem 1rem 0.5rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	tr.group th {
		padding-top: 1.5rem;
		color: var(--ink);
		font-weight: 600;
	}
	tr.group a {
		font-weight: 400;
		font-size: var(--step--1);
		margin-left: 0.5rem;
	}
	th[scope='row'] code {
		white-space: nowrap;
	}
	.verb {
		font-size: var(--step--1);
		color: var(--ink-faint);
		margin-right: 0.4em;
	}
	td {
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.num {
		white-space: nowrap;
		color: var(--slate);
	}
	th[scope='row'] {
		width: 40%;
	}
	.cli {
		display: block;
		margin-top: 0.25rem;
	}
	.cli code {
		display: block;
		color: var(--ink-faint);
		overflow-wrap: anywhere;
	}
	pre {
		margin: 0 0 1rem;
		overflow-x: auto;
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
			padding: 0.75rem 0;
			border-bottom: 1px solid var(--line);
		}
		.fit th,
		.fit td {
			border-bottom: 0;
			padding: 0.15rem 0;
		}
		th[scope='row'] {
			width: auto;
		}
	}
</style>
