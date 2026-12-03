<script>
	import { onMount } from 'svelte';
	import { page } from '$app/state';
	import { site } from '#lib/site.svelte.js';
	import { count, networkName, rate } from '#lib/format.js';
	import { defaultWorkers, estimate, mint, WORKERS_MAX } from '#lib/mcp.js';
	import {
		EXAMPLE_SESSION,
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
	onMount(() => {
		origin = location.origin;
		mounted = true;
	});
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

	/** @param {string} text */
	async function copy(text) {
		try {
			await navigator.clipboard.writeText(text);
		} catch {
			// The text stays on the page to select by hand.
		}
	}
</script>

<svelte:head>
	<title>MCP: ask the {name} node from an AI agent</title>
	<meta
		name="description"
		content="This site's satd node as a public, read-only MCP server: get a token for a few minutes of proof of work and connect Claude Code, Codex or any MCP client."
	/>
</svelte:head>

<article class="flow">
	<h1>Ask the node from an agent</h1>
	<p class="prose">
		satd has an MCP server: the node's questions (the chain, the mempool, fees, the network survey,
		what coin holders attest) as tools an AI agent can call. This site serves its read-only profile
		for the {name} node, to anyone with a token. A token costs a few minutes of your computer's work,
		names nobody, and lasts about 30 days.
	</p>

	<p class="notice" hidden={offered}>
		This site does not serve the MCP endpoint for the {name} network at the moment.
	</p>

	<section aria-labelledby="connect">
		<h2 id="connect">The endpoint</h2>
		<table class="plain" aria-labelledby="connect">
			<tbody>
				<tr><th scope="row">Address</th><td class="mono">{mounted ? url : path}</td></tr>
				<tr><th scope="row">Transport</th><td>Streamable HTTP, with the token as <code>Authorization: Bearer</code></td></tr>
				<tr><th scope="row">Tool calls</th><td>{callsText} per token</td></tr>
				<tr><th scope="row">Sessions</th><td>One at a time per token</td></tr>
				<tr><th scope="row">Tokens</th><td>{mintText} per address</td></tr>
				<tr><th scope="row">A token lasts</th><td>4,320 blocks of the {name} chain, about 30 days</td></tr>
			</tbody>
		</table>
		<p class="context">
			A refusal says why, and when the token expires. A token that keeps going over its limits is
			dropped and has to be minted again; and when everyone together asks too much, everyone waits a
			little. There is no way to buy more: for more, <a href="https://epochbtc.github.io/satd/mcp.html"
				>run your own node</a
			>, whose MCP server has no limit but yours.
		</p>
	</section>

	<section aria-labelledby="get" hidden={!offered}>
		<h2 id="get">Get a token</h2>
		<p class="context">
			Your browser solves a proof of work bound to the {name} chain's latest block: memory-hard
			Argon2id, about ten minutes of one core, fewer with more. It stays on this page; nothing but the
			solution is sent. Keep the page open until it is done.
		</p>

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
						<button type="button" class="secondary" onclick={stop}>Stop</button>
					{:else}
						<button type="button" onclick={getToken}>Get a token</button>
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
				The button needs script. With it off, mint on the command line instead (below): the same
				work, done natively, in about half the time.
			</p>
		</noscript>

		{#if minted}
			<div class="minted" aria-live="polite">
				<p>
					Your token, for {name}, valid through block <span class="num">{count(minted.expiry_height)}</span>
					({count(minted.blocks_left)} blocks from now). Save it: the site keeps no copy, and cannot show
					it again. Anyone who has it can spend its limits.
				</p>
				<div class="snippet">
					<pre><code>{token}</code></pre>
					<button type="button" class="copy" onclick={() => copy(token)}>Copy</button>
				</div>

				<h3>Claude Code</h3>
				<div class="snippet">
					<pre><code>{claudeCommand(url, net, token)}</code></pre>
					<button type="button" class="copy" onclick={() => copy(claudeCommand(url, net, token))}>Copy</button>
				</div>

				<h3>Codex</h3>
				<p class="context">In <code>~/.codex/config.toml</code>, and the token in Codex's environment:</p>
				<div class="snippet">
					<pre><code>{codexToml(url, net)}</code></pre>
					<button type="button" class="copy" onclick={() => copy(codexToml(url, net))}>Copy</button>
				</div>
				<div class="snippet">
					<pre><code>{codexEnv(net, token)}</code></pre>
					<button type="button" class="copy" onclick={() => copy(codexEnv(net, token))}>Copy</button>
				</div>

				<h3>Other clients</h3>
				<p class="context">The shape most clients read (<code>.mcp.json</code>):</p>
				<div class="snippet">
					<pre><code>{mcpJson(url, net, token)}</code></pre>
					<button type="button" class="copy" onclick={() => copy(mcpJson(url, net, token))}>Copy</button>
				</div>
			</div>
		{/if}
	</section>

	<section aria-labelledby="cli" hidden={!offered}>
		<h2 id="cli">On the command line</h2>
		<p class="context">
			For an agent or a script with no browser, or to mint faster: the same solver, built natively.
			It makes no request of its own; <code>curl</code> fetches the challenge and sends the solution.
			<code>-j</code> is the cores to use.
		</p>
		{#if !mounted}
			<p class="context">SITE stands for this site's address.</p>
		{/if}
		<pre class="block"><code>{SOLVER_INSTALL}
{solverPipe(origin, net)}</code></pre>
		<p class="context">
			The answer is JSON; its <code>token</code> goes where <code>&lt;token&gt;</code> is below.
		</p>
		<pre class="block"><code># Claude Code
{claudeCommand(origin + path, net)}

# Codex: ~/.codex/config.toml, and the token in the environment
{codexToml(origin + path, net)}
{codexEnv(net)}</code></pre>
	</section>

	<section aria-labelledby="tools">
		<h2 id="tools">What a token can ask</h2>
		<p class="context">
			The read-only profile: tools that answer questions and change nothing.
			{#if live?.tools}
				The node offers {live.tools.length} of them to this site now.
			{/if}
		</p>
		{#each READ_TOOLS as group (group.group)}
			<table class="plain tools">
				<caption>{group.group}</caption>
				<tbody>
					{#each group.tools as [tool, what] (tool)}
						<tr><th scope="row"><code>{tool}</code></th><td>{what}</td></tr>
					{/each}
				</tbody>
			</table>
		{/each}

		<h3>What it cannot</h3>
		<p class="context">
			These are left out. To a token they do not exist: the tool list omits them, and calling one
			gets the same "tool not found" as a name no tool has.
		</p>
		<table class="plain tools" aria-label="Tools withheld">
			<tbody>
				{#each WITHHELD as [tool, why] (tool)}
					<tr><th scope="row"><code>{tool}</code></th><td>{why}</td></tr>
				{/each}
			</tbody>
		</table>
	</section>

	<section aria-labelledby="example">
		<h2 id="example">An example session</h2>
		<p class="context">
			An example of the kind of exchange to expect, in Claude Code against the signet node: the
			numbers are illustrative, not this node's.
		</p>
		<pre class="block transcript"><code>{EXAMPLE_SESSION}</code></pre>
	</section>

	<section aria-labelledby="kept">
		<h2 id="kept">What the site keeps</h2>
		<p class="prose">
			A token is a random number, its network and its expiry height, signed by the site: it names no
			person and no address, and the site keeps no list of the tokens it has made. While a token is in
			use the site counts its calls in memory, under that random number, and forgets it an hour after it
			goes quiet. No token, tool call or answer is logged. The node behind the site never sees your
			token: every call reaches it under the site's own read-only credential.
		</p>
	</section>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
	}
	.notice {
		color: var(--ink-soft);
		border-left: 3px solid var(--copper);
		padding-left: 0.75rem;
	}
	section {
		margin-top: 3rem;
	}
	section[hidden],
	.notice[hidden] {
		display: none;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	h3 {
		font-size: var(--step-0);
		font-weight: 600;
		margin: 1.75rem 0 0.25rem;
	}
	label {
		display: block;
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 0.25rem;
	}
	.row {
		display: flex;
		gap: 0.5rem;
		flex-wrap: wrap;
		align-items: center;
	}
	select {
		font: inherit;
		font-size: var(--step--1);
		padding: 0.45rem 0.5rem;
		color: var(--ink);
		background: var(--paper);
		border: 1px solid var(--ink-faint);
		border-radius: 3px;
	}
	button {
		font: inherit;
		padding: 0.45rem 1.1rem;
		color: var(--paper);
		background: var(--slate);
		border: 1px solid var(--slate);
		border-radius: 3px;
		cursor: pointer;
	}
	button.secondary,
	button.copy {
		color: var(--ink);
		background: transparent;
		border-color: var(--ink-faint);
	}
	button.copy {
		font-size: var(--step--1);
		padding: 0.2rem 0.6rem;
		align-self: flex-start;
	}
	button:focus-visible,
	select:focus-visible {
		outline: 2px solid var(--copper);
		outline-offset: 2px;
	}
	.status {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.75rem 0 0.4rem;
	}
	progress {
		width: 100%;
		height: 0.4rem;
		accent-color: var(--copper);
	}
	.minted {
		margin-top: 1.5rem;
	}
	.snippet {
		display: flex;
		gap: 0.5rem;
		margin-top: 0.5rem;
	}
	.snippet pre,
	pre.block {
		flex: 1;
		min-width: 0;
		padding: 0.75rem 0.9rem;
		border: 1px solid var(--line);
		border-radius: 3px;
		white-space: pre;
		overflow-x: auto;
	}
	.snippet pre {
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.transcript {
		font-size: 0.8rem;
		line-height: 1.5;
	}
	.mono {
		font-family: var(--mono);
		font-size: var(--step--1);
		overflow-wrap: anywhere;
	}
	.num {
		color: var(--slate);
	}
	.plain {
		border-collapse: collapse;
		width: 100%;
		margin-bottom: 1rem;
	}
	.plain caption {
		text-align: left;
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding: 1rem 0 0.25rem;
	}
	.plain th,
	.plain td {
		padding: 0.45rem 1.25rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	.plain tbody th {
		color: var(--ink-soft);
		width: 40%;
	}
	.tools tbody th {
		width: 16rem;
		white-space: nowrap;
	}
	.tools td {
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	@media (max-width: 40rem) {
		.tools tbody th {
			width: auto;
			white-space: normal;
			overflow-wrap: anywhere;
		}
	}
</style>
