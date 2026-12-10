<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followCrawl, followHistory, followBreakdown } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { breakdownSlots, NETWORKS, TRANSPORT_CLASSES } from '#lib/breakdown.js';
	import { networkName } from '#lib/format.js';
	import { seriesOf } from '#lib/history.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import HistorySection from '#lib/HistorySection.svelte';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const b = $derived(/** @type {Record<string, string | undefined>} */ (breakdownSlots(site.breakdown[net])));
	const method = $derived(`${net === 'main' ? '' : `/${net}`}/network/method`);

	$effect(() => followCrawl(net));
	$effect(() => followHistory(net));
	$effect(() => followBreakdown(net));
	const kept = $derived(site.history.kept[net] === true);

	/** @type {import('#lib/history.js').Point[]} */
	let points = $state([]);
	const trends = $derived(points.length >= 2 ? (/** @type {string} */ key) => seriesOf(points, key) : null);

	/** @param {string} name */
	const tc = (name) => slot(name, c[name]);
	/** @param {string} name */
	const tb = (name) => slot(name, b[name]);
	/** @param {string} key */
	const row = (key) => ({ key, count: tc(key), share: tc(`${key}_pct`), width: tc(`${key}_bar`) });

	/** @type {Record<string, { label: string, note: string }>} */
	const CLASS = {
		v2_and_v1: { label: 'v2 and v1', note: 'Both handshakes worked.' },
		v2_only: {
			label: 'v2 only',
			note: 'v2 worked and v1 failed. A crawler that dials v1 cannot see these nodes.'
		},
		v2_unconfirmed: { label: 'v2, v1 unchecked', note: 'v2 worked; v1 is checked once a week.' },
		v1_v2_untried: {
			label: 'v1, v2 not offered',
			note: 'The node does not advertise v2, so it was not tried.'
		},
		v1_only: { label: 'v1 only', note: 'v1 worked and the last v2 handshake failed.' },
		v2_advertised: {
			label: 'Advertise v2',
			note: 'Named with the v2 service flag by the nodes that know them. Overlaps the classes above.'
		}
	};
	const classes = $derived(
		TRANSPORT_CLASSES.slice(0, 5).map((k) => ({ ...row(`tr_${k}`), ...CLASS[k] }))
	);
	const advertised = $derived([{ ...row('tr_v2_advertised'), ...CLASS.v2_advertised }]);

	/** The share of nodes speaking v2, in percent, for the chart. */
	const v2Share = (/** @type {import('#lib/history.js').Point} */ p) =>
		p.reachable.total
			? ((p.transport.v2_and_v1 + p.transport.v2_only + p.transport.v2_unconfirmed) * 100) /
				p.reachable.total
			: 0;
	const pct = (/** @type {number} */ v) => `${v.toFixed(1)}%`;
	const NET_LABEL = { ipv4: 'IPv4', ipv6: 'IPv6', onion: 'Tor onion' };
</script>

<svelte:head>
	<title>Transport on the {name} network</title>
	<meta
		name="description"
		content="How the reachable Bitcoin {name} nodes connect: BIP 324 v2 and v1, v2 only, per network, over time."
	/>
</svelte:head>

<article data-crawl={tc('crawl')} data-bd={tb('bd_state')}>
	<header class="pagehead">
		<div>
			<h1 class="visually-hidden">Transport on the {name} network</h1>
			<div class="if-counting">
				<p class="count">{tc('tr_v2_any_pct')}</p>
				<p class="count-label">of reachable nodes speak encrypted v2</p>
				<p class="snap">
					<span class="net">{name}</span>, <span class="nowrap">{tc('crawl_fetched')}</span>:
					{tc('tr_v2_any')} of {tc('reach_total')} nodes.
				</p>
			</div>
			<p class="count word if-not-counting">Transport</p>
		</div>
		<SurveyNav {net} current="transport" />
	</header>

	<p class="notice if-not-counting">
		The crawler is not counting now (<a href={net === 'main' ? '/network' : `/${net}/network`}>why</a>).
	</p>

	<div class="stack">
		<section
			class="card if-counting history"
			aria-labelledby="history"
			data-history={slot('has_history', kept ? 'yes' : 'no')}
		>
			<h2 id="history">Share speaking v2 over time</h2>
			<HistorySection
				{net}
				label="Share speaking v2"
				column="Speak v2"
				pick={v2Share}
				format={pct}
				unit="of nodes"
				bind:points
			/>
		</section>

		<section class="card if-counting" aria-labelledby="classes">
			<h2 id="classes">By class <a href="{method}#reached">How each node is tried</a></h2>
			<ShareTable
				id="classes"
				labelledby="classes"
				head="Class"
				rows={classes}
				foot={advertised}
				notesLabel="What the classes mean"
				{trends}
			/>
		</section>

		<section class="card" aria-labelledby="per-network">
			<h2 id="per-network">By network <em class="if-ready">share of each column</em></h2>
			<p class="context if-none">No hourly snapshot is kept for {name} yet.</p>
			<div class="if-ready">
				<div class="scroll">
			<table class="cross" aria-labelledby="per-network">
				<thead>
					<tr>
						<th scope="col">Class</th>
						{#each NETWORKS as n (n)}
							<th scope="col" class="n">{NET_LABEL[n]}</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each TRANSPORT_CLASSES.slice(0, 5) as k (k)}
						<tr>
							<th scope="row" aria-describedby="classes-note-tr_{k}"
								><span title={CLASS[k].note}>{CLASS[k].label}</span></th
							>
							{#each NETWORKS as n (n)}
								<td class="n"
									><span class="v">{tb(`bd_tx_${k}_${n}`)}</span>
									<span class="pct">{tb(`bd_tx_${k}_${n}_pct`)}</span></td
								>
							{/each}
						</tr>
					{/each}
				</tbody>
				<tfoot>
					<tr>
						<th scope="row">All</th>
						{#each NETWORKS as n (n)}
							<td class="n"><span class="v">{tb(`bd_tx_total_${n}`)}</span></td>
						{/each}
					</tr>
					<tr class="soft">
						<th scope="row" aria-describedby="classes-note-tr_v2_advertised"
							><span title={CLASS.v2_advertised.note}>Advertise v2</span></th
						>
						{#each NETWORKS as n (n)}
							<td class="n"
								><span class="v">{tb(`bd_tx_v2_advertised_${n}`)}</span>
								<span class="pct">{tb(`bd_tx_v2_advertised_${n}_pct`)}</span></td
							>
						{/each}
					</tr>
				</tfoot>
			</table>
		</div>
				<p class="note">Snapshot of <span class="nowrap">{tb('bd_fetched')}</span>.</p>
			</div>
		</section>
	</div>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	/* The crawl's state, from the gateway: the counting cards only while it
	   counts; the snapshot's table only once there is a breakdown. */
	[data-crawl]:not([data-crawl='counting']) .if-counting,
	[data-crawl='counting'] .if-not-counting,
	[data-bd='none'] .if-ready,
	[data-bd='ready'] .if-none {
		display: none;
	}
	[data-history='no'].history {
		display: none;
	}
	.cross .v {
		color: var(--ink);
		font-weight: 500;
	}
	.cross .pct {
		display: block;
		font-size: 0.75rem;
		color: var(--ink-3);
		font-weight: 400;
	}
	.cross .soft .v {
		color: var(--ink-2);
		font-weight: 400;
	}
</style>
