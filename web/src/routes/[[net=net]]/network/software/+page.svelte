<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followBreakdown } from '#lib/site.svelte.js';
	import { agentRestRows, breakdownSlots, FAMILY_KEYS, TOP, TOP_MISMATCHES, familyName } from '#lib/breakdown.js';
	import { building } from '$app/env';
	import { networkName } from '#lib/format.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const b = $derived(/** @type {Record<string, string | undefined>} */ (breakdownSlots(site.breakdown[net])));
	const method = $derived(`${net === 'main' ? '' : `/${net}`}/network/method`);
	const list = $derived(`${net === 'main' ? '' : `/${net}`}/network/nodes`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);

	$effect(() => followBreakdown(net));

	/** @param {string} name */
	const t = (name) => slot(name, b[name]);
	/** A count, its share and its bar, as the gateway names them. @param {string} key */
	const row = (key) => ({ key, count: t(key), share: t(`${key}_pct`), width: t(`${key}_bar`) });

	const confidence = $derived(
		FAMILY_KEYS.map((f) => ({
			...row(`bd_conf_${f}`),
			label: familyName(f),
			extra: [t(`bd_conf_${f}_high`), t(`bd_conf_${f}_low`), t(`bd_conf_${f}_mismatch`)],
			note: f === 'other' ? 'Told apart by the node, not yet named here.' : undefined
		}))
	);
	const columns = [
		{ key: 'high', label: 'High', note: 'The handshake matched one implementation’s captured releases.' },
		{
			key: 'low',
			label: 'Low',
			note: 'Only the fields of its version message told this implementation from another.'
		},
		{
			key: 'mismatch',
			label: 'Claims another',
			note: 'Its user agent names another implementation; it is counted as what it did.'
		}
	];
	/** The nodes no implementation can be given to, below the implementations. */
	const unjudged = $derived([
		{
			...row('bd_closed_early'),
			label: 'Closed early',
			note: 'Hung up before the handshake settled: mostly Core nodes with full inbound slots. Tried again later.'
		},
		{
			...row('bd_unknown'),
			label: 'Unknown',
			note: 'Nothing matched, and the user agent names nothing.'
		}
	]);
	const claimed = $derived(FAMILY_KEYS.map((f) => ({ ...row(`bd_cl_${f}`), label: familyName(f) })));
	const fake = $derived(FAMILY_KEYS.map((f) => ({ ...row(`bd_fake_${f}`), label: familyName(f) })));
	const mismatches = $derived(
		Array.from({ length: TOP_MISMATCHES }, (_, i) => ({
			...row(`bd_mm_${i + 1}`),
			label: `Says ${t(`bd_mm_${i + 1}_claimed`)}, behaves as ${t(`bd_mm_${i + 1}_observed`)}`
		}))
	);
	const mismatchesOther = $derived([{ ...row('bd_mm_other'), label: 'Other pairs' }]);
	const agents = $derived(
		Array.from({ length: TOP }, (_, i) => ({
			...row(`bd_ua_${i + 1}`),
			label: t(`bd_ua_${i + 1}_name`),
			href: `${list}?${t(`bd_ua_${i + 1}_q`)}`
		}))
	);
	/** The user agents in "Other user agents", each a link to its nodes. */
	const rest = $derived(building ? undefined : agentRestRows(net, site.breakdown[net]));
	const agentsRest = $derived([
		{
			...row('bd_ua_other'),
			label: 'Other user agents',
			note: `Each on fewer than ${t('bd_ua_min')} nodes, or past the first ${TOP}.`
		},
		{ ...row('bd_ua_none'), label: 'None', note: 'No user agent was recorded for the node, or an empty one.' }
	]);
</script>

<svelte:head>
	<title>Software on the {name} network</title>
	<meta
		name="description"
		content="Which implementations the reachable Bitcoin {name} nodes run, judged by behaviour, what they claim, and their user agents."
	/>
</svelte:head>

<article data-bd={t('bd_state')}>
	<header class="pagehead">
		<div>
			<h1>Software</h1>
			<p class="snap if-ready">
				<span class="net">{name}</span>, <span class="nowrap">{t('bd_fetched')}</span>:
				{t('bd_total')} reachable nodes.
			</p>
		</div>
		<SurveyNav {net} current="software" />
	</header>

	<p class="notice if-none">
		No hourly snapshot is kept for {name} yet, so there is nothing to break down.
	</p>

	<div class="stack if-ready">
		<section class="card" aria-labelledby="confidence">
			<h2 id="confidence">By implementation <a href="{method}#families">How it is told apart</a></h2>
			<ShareTable
				id="confidence"
				labelledby="confidence"
				head="Implementation"
				rows={confidence}
				foot={unjudged}
				{columns}
				hideZero
				notesLabel="What the columns and rows mean"
			/>
		</section>

		<div class="grid2 pair">
			<section class="card" aria-labelledby="claimed">
				<h2 id="claimed">Claimed, not matched</h2>
				<p class="context">The user agent names one; the handshake matched none.</p>
				<ShareTable id="claimed" labelledby="claimed" head="Claims to be" rows={claimed} quiet hideZero />
			</section>

			<section class="card" aria-labelledby="fake">
				<h2 id="fake">Not what they claim</h2>
				<p class="context">Name one implementation, send nothing it sends.</p>
				<ShareTable id="fake" labelledby="fake" head="Claims to be" rows={fake} quiet hideZero />
			</section>
		</div>

		<section class="card" aria-labelledby="mismatches">
			<h2 id="mismatches">Says one, behaves as another</h2>
			<ShareTable
				id="mismatches"
				labelledby="mismatches"
				head="Pair"
				rows={mismatches}
				foot={mismatchesOther}
				hideZero
				ranked
			/>
		</section>

		<section class="card" aria-labelledby="agents">
			<h2 id="agents">User agents <em>name and version only</em></h2>
			<ShareTable
				id="agents"
				labelledby="agents"
				head="User agent"
				rows={agents}
				foot={agentsRest}
				hideZero
				ranked
			/>
			<details class="rest">
				<summary>The user agents under Other user agents</summary>
				<ul>{@html slot('bd_ua_rest', rest)}</ul>
			</details>
			<p class="context">
				Each user agent links to its nodes. In the node list, a user agent in slashes
				(<code>/Satoshi:29.1.0/</code>) matches the whole of it; without them, any part.
			</p>
		</section>
	</div>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} dumpcrawlsnapshot</code></pre>
		<p>
			Once an hour, in its keyed form: no address in it. The counts as JSON:
			<a href="/api/v1/{net}/network/breakdown" rel="external"><code>/api/v1/{net}/network/breakdown</code></a>.
		</p>
	</details>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	.pair {
		margin-top: 0;
	}
	.rest:has(ul:empty) {
		display: none;
	}
	.rest ul {
		columns: 18rem;
		column-gap: 2rem;
		padding-left: 0;
		list-style: none;
	}
	.rest :global(li) {
		break-inside: avoid;
		display: flex;
		justify-content: space-between;
		gap: 1rem;
		padding: 0.15rem 0;
	}
	.rest :global(a) {
		overflow-wrap: anywhere;
	}
	.rest :global(.n) {
		font-variant-numeric: tabular-nums;
	}
	[data-bd='none'] .if-ready,
	[data-bd='ready'] .if-none {
		display: none;
	}
</style>
