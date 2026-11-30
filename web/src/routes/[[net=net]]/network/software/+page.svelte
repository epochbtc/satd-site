<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followBreakdown } from '#lib/site.svelte.js';
	import { breakdownSlots, FAMILY_KEYS, TOP, TOP_MISMATCHES, familyName } from '#lib/breakdown.js';
	import { networkName } from '#lib/format.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const b = $derived(/** @type {Record<string, string | undefined>} */ (breakdownSlots(site.breakdown[net])));
	const method = $derived(`${net === 'main' ? '' : `/${net}`}/network/method`);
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
		Array.from({ length: TOP }, (_, i) => ({ ...row(`bd_ua_${i + 1}`), label: t(`bd_ua_${i + 1}_name`) }))
	);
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

<article class="flow" data-bd={t('bd_state')}>
	<SurveyNav {net} current="software" />
	<h1>Software on the {name} network</h1>

	<p class="if-none lede">
		These tables come from the crawl’s hourly export, which this site does not keep for {name}, or
		has not taken yet.
	</p>
	<p class="if-ready context">
		From the export of <span class="nowrap">{t('bd_fetched')}</span>: {t('bd_total')} reachable
		nodes. Each is judged by its handshake (<a href="{method}#families">how</a>) and is in one of
		the first three tables.
	</p>

	<section class="if-ready" aria-labelledby="confidence">
		<h2 id="confidence">By implementation</h2>
		<ShareTable
			id="confidence"
			labelledby="confidence"
			head="Implementation"
			rows={confidence}
			foot={unjudged}
			{columns}
			hideZero
		/>
	</section>

	<section class="if-ready" aria-labelledby="claimed">
		<h2 id="claimed">Claimed, not matched</h2>
		<p class="context">
			The user agent names an implementation and no capture matched the handshake: counted apart from
			every implementation.
		</p>
		<ShareTable id="claimed" labelledby="claimed" head="Claims to be" rows={claimed} quiet hideZero />
	</section>

	<section class="if-ready" aria-labelledby="fake">
		<h2 id="fake">Not what they claim</h2>
		<p class="context">
			Say they are one implementation, then send nothing that implementation sends.
		</p>
		<ShareTable id="fake" labelledby="fake" head="Claims to be" rows={fake} quiet hideZero />
	</section>

	<section class="if-ready" aria-labelledby="mismatches">
		<h2 id="mismatches">Says one, behaves as another</h2>
		<ShareTable
			id="mismatches"
			labelledby="mismatches"
			head="Pair"
			rows={mismatches}
			foot={mismatchesOther}
			hideZero
		/>
	</section>

	<section class="if-ready" aria-labelledby="agents">
		<h2 id="agents">User agents</h2>
		<p class="context">
			Name and version only: comments in parentheses, where an operator’s own text goes, are left out.
		</p>
		<ShareTable id="agents" labelledby="agents" head="User agent" rows={agents} foot={agentsRest} hideZero />
	</section>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} dumpcrawlsnapshot</code></pre>
		<p>
			Its keyed form, once an hour: every reachable node by a key only the node holds, never by its
			address. The site keeps it and counts it; the counts are at
			<a href="/api/v1/{net}/network/breakdown" rel="external">its JSON address</a>.
		</p>
	</details>
</article>

<style>
	.lede {
		font-size: var(--step-1);
		line-height: 1.35;
	}
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 1rem;
	}
	.nowrap {
		white-space: nowrap;
	}
	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	[data-bd='none'] .if-ready,
	[data-bd='ready'] .if-none {
		display: none;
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
