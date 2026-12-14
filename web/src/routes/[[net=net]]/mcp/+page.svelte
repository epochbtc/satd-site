<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, askRpc } from '#lib/site.svelte.js';
	import { count, networkName, rate } from '#lib/format.js';
	import { defaultWorkers, estimate, mint, WORKERS_MAX } from '#lib/mcp.js';
	import {
		EXAMPLE_SESSION,
		READ_NAMES,
		READ_TOOLS,
		SOLVER_INSTALL,
		WITHHELD,
		claudeCommand,
		codexEnv,
		codexToml,
		endpointPath,
		mcpJson,
		solverPipe
	} from '#lib/mcp-page.js';
	import { curlCall, rpcPath, torCurlCall, yesNo } from '#lib/rpc-page.js';
	import Endpoint from '#lib/Endpoint.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const path = $derived(endpointPath(net));

	// The site's own address, once the page runs: an onion visitor sees the
	// onion's. Before that, and with script off, the page says "this site".
	let origin = $state('https://SITE');
	let mounted = $state(false);
	let live = $state(
		/** @type {{ offered: boolean, tools: { name: string }[] | null } | null} */ (null)
	);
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
	$effect(() => {
		const n = net;
		live = null;
		fetch(`/api/v1/${n}/mcp/tools`)
			.then((r) => (r.ok ? r.json() : null))
			.then((v) => {
				if (n === net && v) live = v;
			})
			.catch(() => {});
	});
	const url = $derived(origin + path);
	const offered = $derived(live?.offered !== false);
	// The JSON-RPC endpoint takes the same token: where the site serves it,
	// the mint is here whether or not the MCP endpoint is.
	const rpc = $derived(site.rpc[net]);
	$effect(() => askRpc(net));
	const mintable = $derived(offered || rpc?.offered === true);

	const calls = $derived(site.limits?.mcp_calls);
	const callsText = $derived(calls ? rate(calls) : '30 a minute');
	const mintBucket = $derived(site.limits?.mcp_mint);
	const mintText = $derived(
		!mintBucket || (mintBucket.per_hour === 1 && mintBucket.burst === 1)
			? 'One an hour'
			: rate(mintBucket)
	);

	// The mint.
	let workers = $state(defaultWorkers());
	/** @type {'idle' | 'solving' | 'done' | 'failed'} */
	let phase = $state('idle');
	let hashes = $state(0);
	let difficulty = $state(0);
	let started = 0;
	let elapsed = $state(0);
	let minted = $state(/** @type {import('#lib/mcp.js').Minted | null} */ (null));
	let failure = $state('');
	/** @type {AbortController | null} */
	let controller = null;
	/** @type {ReturnType<typeof setInterval> | undefined} */
	let clock;

	async function getToken() {
		controller?.abort();
		controller = new AbortController();
		phase = 'solving';
		hashes = 0;
		difficulty = 0;
		minted = null;
		failure = '';
		started = performance.now();
		elapsed = 0;
		clock = setInterval(() => (elapsed = (performance.now() - started) / 1000), 1000);
		const network = net;
		try {
			minted = await mint(network, {
				workers,
				signal: controller.signal,
				onChallenge: (c) => (difficulty = c.difficulty),
				onProgress: (p) => (hashes = p.hashes)
			});
			phase = 'done';
		} catch (e) {
			const err = /** @type {Error & { name?: string }} */ (e);
			failure = err.name === 'AbortError' ? 'Stopped. Nothing was sent.' : err.message;
			phase = 'failed';
		} finally {
			clearInterval(clock);
		}
	}

	function stop() {
		controller?.abort();
	}

	$effect(() => () => {
		controller?.abort();
		clearInterval(clock);
	});

	const progress = $derived(estimate(difficulty, hashes, elapsed));
	/** @param {number | null} secs */
	const minutes = (secs) =>
		secs === null ? '…' : secs < 90 ? `${Math.round(secs)} s` : `${Math.round(secs / 60)} min`;
	const token = $derived(minted?.token ?? '');
</script>

<svelte:head>
	<title>MCP: give your agent a Bitcoin {name} node</title>
	<meta
		name="description"
		content="This site's satd node as a public, read-only MCP server: get a token for a few minutes of proof of work and connect Claude Code, Codex or any MCP client."
	/>
</svelte:head>

<article>
	<section class="hero">
		<div>
			<h1>Give your agent a Bitcoin node</h1>
			<p class="sub">
				The <span class="net">{name}</span> chain, the mempool, fees, the network census and
				attestations as read-only MCP tools. A token is free and names nobody.
			</p>
			<dl class="facts">
				<div><dd>{live?.tools ? live.tools.length : READ_NAMES.length}</dd><dt>read-only tools</dt></div>
				<div><dd>~10 min</dd><dt>of one core to earn a token</dt></div>
				<div><dd>~30 days</dd><dt>a token lasts</dt></div>
			</dl>
		</div>

		<aside class="card get" id="get" aria-labelledby="get-h" hidden={!mintable}>
			<h2 id="get-h">Get a token</h2>
			{#if mounted}
				<div class="mint">
					<label for="workers">Cores to use</label>
					<div class="row">
						<select id="workers" bind:value={workers} disabled={phase === 'solving'}>
							{#each Array.from({ length: WORKERS_MAX }, (_, i) => i + 1) as n (n)}
								<option value={n}>{n}</option>
							{/each}
						</select>
						{#if phase === 'solving'}
							<button type="button" onclick={stop}>Stop</button>
						{:else}
							<button type="button" class="primary" onclick={getToken}
								>{minted ? 'Get another token' : 'Get a token'}</button
							>
						{/if}
					</div>

					{#if phase === 'solving'}
						<p class="status" aria-live="polite">
							{#if difficulty === 0}
								Asking for a challenge…
							{:else}
								{count(hashes)} hashes of about {count(difficulty)} expected, {minutes(elapsed)} so far{#if progress.rate > 0},
									{progress.rate.toFixed(1)} a second: about {minutes(progress.expectedSecs)} in all, on average{/if}.
							{/if}
						</p>
						<progress max={difficulty || 1} value={Math.min(hashes, difficulty)}></progress>
					{:else if phase === 'failed'}
						<p class="status" role="alert">{failure}</p>
					{/if}
				</div>
			{/if}
			<noscript>
				<p class="context">
					The button needs script. Without it, <a href="#cli">mint on the command line</a>: the same
					work, in about half the time.
				</p>
			</noscript>
			<p class="note">
				Your browser solves a proof of work bound to the latest block. Only the solution is sent.
				Keep the page open until it is done.
			</p>
		</aside>
	</section>

	<p class="notice" hidden={offered}>
		This site does not serve the MCP endpoint for the {name} network at the moment.
	</p>

	<div class="stack">
		{#if minted}
			<section class="card token" aria-labelledby="token-h" aria-live="polite">
				<h2 id="token-h">
					Your token <em>valid through block {count(minted.expiry_height)}, {count(minted.blocks_left)} blocks from now</em>
				</h2>
				<Endpoint label="Token for {name}" text={token} wrap />
				<p class="note">
					Save it now: the site keeps no copy and cannot show it again. Anyone who has it can spend
					its limits.
				</p>
			</section>
		{/if}

		<section
			class="card rpc"
			id="rpc"
			aria-labelledby="rpc-h"
			data-rpc={slot('rpc_offered', yesNo(rpc, 'offered'))}
		>
			<h2 id="rpc-h">The same token opens JSON-RPC <em>for your own code</em></h2>
			<Endpoint
				label="curl"
				text={curlCall(origin + rpcPath(net), 'getblockcount', [], token || undefined)}
				wrap={!!token}
			/>
			{#if showOverTor}
				<Endpoint
					id="rpc-tor"
					label="curl over Tor"
					text={torCurlCall(onionUrl + rpcPath(net), 'getblockcount', [], token || undefined)}
					wrap={!!token}
				/>
			{/if}
			<p class="note">
				One token, two budgets: calls here do not spend its MCP tool calls.
				<a href="{net === 'main' ? '' : `/${net}`}/api#rpc">Methods and limits</a>.
			</p>
			<noscript><p class="note">SITE stands for this site’s address.</p></noscript>
		</section>

		<section class="card" aria-labelledby="connect">
			<h2 id="connect">
				Connect your client
				<em>{token ? 'your token is filled in' : 'put your token where <token> is'}</em>
			</h2>
			<div class="clients">
				<Endpoint label="Claude Code" text={claudeCommand(url, net, token || undefined)} wrap={!!token} />
				<Endpoint
					label="Other clients (.mcp.json)"
					text={mcpJson(url, net, token || undefined)}
					wrap={!!token}
				/>
				<Endpoint label="Codex: ~/.codex/config.toml" text={codexToml(url, net)} />
				<Endpoint
					label="Codex: the token, in its environment"
					text={codexEnv(net, token || undefined)}
					wrap={!!token}
				/>
				{#if showOverTor}
					<Endpoint id="mcp-tor" label="An MCP client that connects through Tor" text={onionUrl + path} />
				{/if}
			</div>
			{#if !mounted}
				<p class="note">SITE stands for this site’s address.</p>
			{/if}
		</section>

		<section class="card" aria-labelledby="tools">
			<h2 id="tools">
				What your agent can ask
				<em
					>read-only: nothing changes the node{#if live?.tools}; {live.tools.length} tools offered now{/if}</em
				>
			</h2>
			<div class="groups">
				{#each READ_TOOLS as group (group.group)}
					<table class="tools">
						<caption>{group.group}</caption>
						<tbody>
							{#each group.tools as [tool, what] (tool)}
								<tr><th scope="row"><code>{tool}</code></th><td>{what}</td></tr>
							{/each}
						</tbody>
					</table>
				{/each}
			</div>
			<details class="more">
				<summary>What it cannot ask</summary>
				<p>To a token these tools do not exist: calling one gets “tool not found”.</p>
				<table class="tools" aria-label="Tools withheld">
					<tbody>
						{#each WITHHELD as [tool, why] (tool)}
							<tr><th scope="row"><code>{tool}</code></th><td>{why}</td></tr>
						{/each}
					</tbody>
				</table>
			</details>
			<details class="more">
				<summary>An example session</summary>
				<p>In Claude Code against the signet node. The numbers are illustrative, not this node’s.</p>
				<pre class="transcript"><code>{EXAMPLE_SESSION}</code></pre>
			</details>
		</section>

		<div class="grid2 pair">
			<section class="card" aria-labelledby="limits">
				<h2 id="limits">The endpoint and its limits</h2>
				<table class="plain" aria-labelledby="limits">
					<tbody>
						<tr><th scope="row">Address</th><td class="mono">{mounted ? url : path}</td></tr>
						<tr>
							<th scope="row">Transport</th>
							<td>Streamable HTTP, token as <code>Authorization: Bearer</code></td>
						</tr>
						<tr><th scope="row">Tool calls</th><td>{callsText} per token</td></tr>
						<tr><th scope="row">Sessions</th><td>One at a time per token</td></tr>
						<tr><th scope="row">Tokens</th><td>{mintText} per address</td></tr>
						<tr><th scope="row">A token lasts</th><td>4,320 blocks, about 30 days</td></tr>
					</tbody>
				</table>
				<p class="note">
					A refusal says why. A token that keeps going over its limits is dropped. No limit can be
					bought: for more, <a href="https://epochbtc.github.io/satd/mcp.html">run your own node</a>.
				</p>
			</section>

			<section class="card" aria-labelledby="kept">
				<h2 id="kept">What the site keeps</h2>
				<ul class="points">
					<li>
						A token is a random number, its network and its expiry height, signed by the site. It
						names no person and no address.
					</li>
					<li>The site keeps no list of tokens.</li>
					<li>
						While a token is in use its calls are counted in memory, and forgotten an hour after it
						goes quiet.
					</li>
					<li>No token, tool call or answer is logged.</li>
					<li>The node never sees your token: calls reach it under the site’s read-only credential.</li>
				</ul>
			</section>
		</div>

		<section class="card" id="cli" aria-labelledby="cli-h" hidden={!mintable}>
			<h2 id="cli-h">Mint on the command line <em>no browser, about twice as fast</em></h2>
			<Endpoint label="Install the solver, then mint" text={`${SOLVER_INSTALL}\n${solverPipe(origin, net)}`} />
			<p class="note">
				The solver makes no request of its own: <code>curl</code> fetches the challenge and sends the
				solution. <code>-j</code> is the cores to use. The answer is JSON; its <code>token</code> goes
				into the client configuration above.
			</p>
		</section>
	</div>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	/* The gateway says whether the network serves JSON-RPC. */
	.rpc:not([data-rpc='yes']) {
		display: none;
	}
	/* Without an onion, the lines over Tor are hidden with script off. */
	:global(html:not([data-onion='yes'])) :global(:is(#rpc-tor, #mcp-tor)) {
		display: none;
	}
	.hero {
		display: grid;
		grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
		gap: 32px;
		padding-block: 40px 28px;
		margin-top: 0;
		align-items: center;
	}
	.hero h1 {
		font-size: clamp(2rem, 4.6vw, 3rem);
		line-height: 1.05;
	}
	.facts {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 12px;
		margin-top: 24px;
		padding-top: 16px;
		border-top: 1px solid var(--line);
	}
	.facts dd {
		margin: 0;
		font: 600 1.625rem/1.1 var(--cond);
	}
	.facts dt {
		font-size: var(--tiny);
		color: var(--ink-2);
	}
	.get h2 {
		font-size: 1.375rem;
	}
	.get[hidden],
	section[hidden],
	.notice[hidden] {
		display: none;
	}
	.mint label {
		display: block;
		margin-bottom: 4px;
	}
	.row {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
		align-items: stretch;
	}
	.row button {
		flex: 1 1 auto;
	}
	.status {
		font-size: var(--small);
		color: var(--ink-2);
		margin: 12px 0 6px;
	}
	.pair {
		margin-top: 0;
	}
	.clients {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 10px;
		align-items: start;
	}
	.token h2 em {
		font-variant-numeric: tabular-nums;
	}
	.groups {
		display: grid;
		grid-template-columns: repeat(2, minmax(0, 1fr));
		gap: 20px 32px;
		align-items: start;
	}
	.tools caption {
		font-size: 0.9375rem;
		padding-bottom: 4px;
	}
	.tools tbody th {
		width: 13.5rem;
		white-space: nowrap;
	}
	.transcript {
		white-space: pre;
	}
	@media (max-width: 760px) {
		.hero {
			grid-template-columns: minmax(0, 1fr);
			padding-block: 28px 20px;
			gap: 24px;
		}
		.clients,
		.groups {
			grid-template-columns: minmax(0, 1fr);
		}
		.tools tbody th {
			width: auto;
			white-space: normal;
			overflow-wrap: anywhere;
		}
		.tools tbody th,
		.tools tbody td {
			display: block;
			padding-right: 0;
		}
		.tools tbody th {
			border-bottom: 0;
			padding-bottom: 0;
		}
		.tools tbody td {
			padding-top: 0.1rem;
		}
	}
</style>
