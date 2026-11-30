<script>
	import { page } from '$app/state';
	import { browser } from '$app/env';
	import { slot } from '#lib/slot.js';
	import { site, followCrawl, followHistory } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { networkName, count, datetime } from '#lib/format.js';
	import { RANGES, within, seriesOf } from '#lib/history.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import HistoryChart from '#lib/HistoryChart.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	const method = $derived(`${net === 'main' ? '' : `/${net}`}/network/method`);

	$effect(() => followCrawl(net));
	// Always followed: the gateway's answer says whether this network keeps
	// a history, so a network switched to, or a page served while the
	// gateway was still reading its history, shows it once it is kept.
	$effect(() => followHistory(net));
	const kept = $derived(site.history.kept[net] === true);

	/** The chosen range; a week to start with. */
	let range = $state('7d');
	const points = $derived.by(() => {
		const all = site.history.points[net];
		const secs = RANGES.find((r) => r.key === range)?.secs ?? 0;
		return all ? within(all, secs) : [];
	});
	/** Each row's values over the range, once there are two points to draw. */
	const trends = $derived(points.length >= 2 ? (/** @type {string} */ key) => seriesOf(points, key) : null);

	/** A count, its share and its bar, as the gateway names them. @param {string} key */
	const row = (key) => ({
		key,
		count: slot(key, c[key]),
		share: slot(`${key}_pct`, c[`${key}_pct`]),
		width: slot(`${key}_bar`, c[`${key}_bar`])
	});

	const reach = $derived([
		{ ...row('reach_ipv4'), label: 'IPv4' },
		{ ...row('reach_ipv6'), label: 'IPv6' },
		{ ...row('reach_onion'), label: 'Tor onion' }
	]);

	const transport = $derived([
		{ ...row('tr_v2_and_v1'), label: 'v2 and v1', note: 'Both handshakes worked.' },
		{
			...row('tr_v2_only'),
			label: 'v2 only',
			note: 'A v1 handshake failed. A crawler that dials v1 cannot see these nodes.'
		},
		{ ...row('tr_v2_unconfirmed'), label: 'v2, v1 unchecked', note: 'v1 is checked once a week.' },
		{
			...row('tr_v1_v2_untried'),
			label: 'v1, v2 not offered',
			note: 'The node does not advertise v2, so it was not tried.'
		},
		{ ...row('tr_v1_only'), label: 'v1 only', note: 'The last v2 handshake failed.' }
	]);
	const advertised = $derived([
		{
			...row('tr_v2_advertised'),
			label: 'Advertise v2',
			note: 'Named with the v2 service flag by the nodes that know them. Overlaps the classes above.'
		}
	]);

	const families = $derived([
		{ ...row('fam_core'), label: 'Bitcoin Core', note: 'Knots included: its handshake is Core’s.' },
		{ ...row('fam_satd'), label: 'satd' },
		{ ...row('fam_rbitcoin'), label: 'rbitcoin' },
		{ ...row('fam_btcd'), label: 'btcd' },
		{ ...row('fam_bcoin'), label: 'bcoin' },
		{ ...row('fam_libbitcoin'), label: 'libbitcoin' },
		{ ...row('fam_other'), label: 'Other', note: 'Told apart by the node, not yet named here.' }
	]);
	const mismatches = $derived([
		{
			...row('mismatches'),
			label: 'Claim another',
			note: 'Their user agent names another implementation. They are counted above by behaviour.'
		}
	]);

	const untold = $derived([
		{
			...row('fam_closed_early'),
			label: 'Closed early',
			note: 'Hung up before the handshake settled: mostly Core nodes with full inbound slots. Tried again later.'
		},
		{
			...row('fam_claimed'),
			label: 'Claimed only',
			note: 'The user agent names an implementation; the handshake matched none.'
		},
		{
			...row('fam_fake'),
			label: 'Not what they claim',
			note: 'Say they are Core, then send nothing a Core node sends.'
		},
		{ ...row('fam_unknown'), label: 'Unknown', note: 'Nothing matched, and the user agent names nothing.' }
	]);
</script>

<svelte:head>
	<title>The {name} network, counted</title>
	<meta
		name="description"
		content="How many Bitcoin {name} nodes a satd crawler can reach now, how they connect and what they run. No address is published."
	/>
</svelte:head>

<article
	class="flow"
	data-crawl={slot('crawl', c.crawl)}
	data-crawl-fresh={slot('crawl_fresh', c.crawl_fresh)}
>
	<h1>The {name} network</h1>

	<div class="state" aria-live="polite">
		<p class="if-none">This node has not answered yet. Its counts appear here once it does.</p>
		<p class="if-unsupported">
			This node does not crawl the network: it is not a satd node, or one older than 0.8.
		</p>
		<p class="if-off">This node’s crawler is switched off, so there is nothing to count.</p>
		<p class="if-held">The crawler is waiting to start: {slot('crawl_held', c.crawl_held)}.</p>
		<p class="if-stopped">
			The crawler stopped after an internal error. The node is running; the counts return when its
			operator restarts it.
		</p>
		<p class="if-starting">
			The crawler is running and has not completed a handshake yet. The first counts arrive within
			minutes.
		</p>
		<p class="if-stale">The node did not answer the last request for these counts.</p>

		<div class="if-counting headline">
			<p class="total"><span class="num">{slot('reach_total', c.reach_total)}</span> reachable nodes</p>
			<p class="when">
				Handshake within the last {slot('crawl_window', c.crawl_window)}, as of
				<span class="nowrap">{slot('crawl_fetched', c.crawl_fetched)}</span>. No address is
				published; <a href={method}>how they are counted</a>.
			</p>
		</div>
	</div>

	<section
		class="if-counting history"
		aria-labelledby="history"
		data-history={slot('has_history', kept ? 'yes' : 'no')}
	>
		<h2 id="history">Over time</h2>
		<noscript>
			<p class="context">
				The history is drawn by the page’s script. The tables below are the counts now; every kept
				count is also at <a href="/api/v1/{net}/network/history" rel="external">its JSON address</a>.
			</p>
		</noscript>
		{#if trends}
			<div class="ranges" role="group" aria-label="Time range">
				{#each RANGES as r (r.key)}
					<button type="button" aria-pressed={range === r.key} onclick={() => (range = r.key)}
						>{r.label}</button
					>
				{/each}
			</div>
			<HistoryChart {points} label="Reachable nodes" />
			<details class="numbers">
				<summary>The numbers</summary>
				<table>
					<thead>
						<tr><th scope="col">Time</th><th scope="col" class="n">Reachable</th></tr>
					</thead>
					<tbody>
						{#each points.toReversed() as p (p.t)}
							<tr><td>{datetime(p.t)}</td><td class="n">{count(p.reachable.total)}</td></tr>
						{/each}
					</tbody>
				</table>
			</details>
		{:else if browser}
			<p class="context">The history appears here once two hourly counts have been kept.</p>
		{/if}
	</section>

	<section class="if-counting" aria-labelledby="reach">
		<h2 id="reach">By network</h2>
		<ShareTable id="reach" labelledby="reach" head="Network" rows={reach} {trends} />
	</section>

	<section class="if-counting" aria-labelledby="transport">
		<h2 id="transport">By transport</h2>
		<p class="context">
			BIP 324’s v2 encrypts a connection; each node is in one class
			(<a href="{method}#reached">how each is tried</a>).
		</p>
		<ShareTable
			id="transport"
			labelledby="transport"
			head="Class"
			rows={transport}
			foot={advertised}
			{trends}
		/>
	</section>

	<section class="if-counting" aria-labelledby="software">
		<h2 id="software">By implementation</h2>
		<p class="context">
			Judged by each node’s handshake, not its user agent
			(<a href="{method}#families">how they are told apart</a>).
		</p>
		<ShareTable
			id="software"
			labelledby="software"
			head="Implementation"
			rows={families}
			foot={mismatches}
			hideZero
			{trends}
		/>
	</section>

	<section class="if-counting" aria-labelledby="untold">
		<h2 id="untold">Not told apart</h2>
		<ShareTable id="untold" labelledby="untold" head="Why" rows={untold} quiet hideZero {trends} />
	</section>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getcrawlinfo</code></pre>
		<p>
			Asked once a minute; the last answer is served to everyone. It carries counts only. A satd
			node of your own with <code>-crawl=1</code> answers the same.
		</p>
	</details>
</article>

<style>
	.state p {
		margin: 0;
	}
	.state > p {
		font-size: var(--step-1);
		line-height: 1.35;
	}
	.headline .total {
		font-size: var(--step-3);
		line-height: 1.1;
		letter-spacing: -0.015em;
	}
	.headline .total .num {
		color: var(--copper);
		font-weight: 700;
	}
	.headline .when {
		margin-top: 0.5rem;
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.nowrap {
		white-space: nowrap;
	}
	.if-stale {
		color: var(--warn);
		margin-bottom: 0.75rem;
	}

	/* The gateway sets data-crawl and data-crawl-fresh; every sentence is in
	   the page and these show the one that is true. */
	[data-crawl] :is(
			.if-none,
			.if-unsupported,
			.if-off,
			.if-held,
			.if-stopped,
			.if-starting,
			.if-counting,
			.if-stale
		) {
		display: none;
	}
	[data-crawl='none'] .if-none,
	[data-crawl='unsupported'] .if-unsupported,
	[data-crawl='off'] .if-off,
	[data-crawl='held'] .if-held,
	[data-crawl='stopped'] .if-stopped,
	[data-crawl='starting'] .if-starting,
	[data-crawl='counting'] .if-counting,
	[data-crawl-fresh='stale']:not([data-crawl='none']) .if-stale {
		display: block;
	}
	[data-crawl-fresh='stale'] .headline .num {
		color: var(--ink-faint);
	}

	section {
		margin-top: 3rem;
	}

	/* No history kept: no section for it, with script or without. */
	[data-history='no'].history {
		display: none !important;
	}
	.ranges {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem;
		margin-bottom: 1rem;
	}
	.ranges button {
		font: inherit;
		font-size: var(--step--1);
		padding: 0.25rem 0.65rem;
		border: 1px solid var(--line);
		border-radius: 999px;
		background: none;
		color: var(--ink-soft);
		cursor: pointer;
	}
	.ranges button[aria-pressed='true'] {
		border-color: var(--slate);
		color: var(--ink);
		background: var(--panel);
	}
	.numbers {
		margin-top: 1rem;
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.numbers summary {
		cursor: pointer;
		width: fit-content;
	}
	.numbers table {
		margin-top: 0.5rem;
		border-collapse: collapse;
		font-variant-numeric: tabular-nums;
	}
	.numbers th,
	.numbers td {
		text-align: left;
		font-weight: 400;
		padding: 0.2rem 1.5rem 0.2rem 0;
		border-bottom: 1px solid var(--line);
	}
	.numbers .n {
		text-align: right;
		padding-right: 0;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 1rem;
	}

	.asked {
		margin-top: 3rem;
		font-size: var(--step--1);
		color: var(--ink-faint);
	}
	.asked summary {
		cursor: pointer;
		width: fit-content;
	}
	.asked pre {
		margin: 0.75rem 0;
		padding: 0.75rem 1rem;
		background: var(--panel);
		border-left: 2px solid var(--line);
		color: var(--ink);
	}
</style>
