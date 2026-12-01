<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followCrawl } from '#lib/site.svelte.js';
	import { countrySlots } from '#lib/countries.js';
	import { networkName } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';
	import WorldMap from '#lib/WorldMap.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const crawl = $derived(site.crawl[net]);
	const co = $derived(countrySlots(crawl));
	const s = $derived(/** @type {Record<string, string | undefined>} */ (co.slots));
	// Undefined until the app has the crawl: the rows the gateway wrote stay.
	const rows = $derived(crawl ? co.rows : undefined);
	const countries = $derived(crawl?.countries?.by_country ?? []);

	$effect(() => followCrawl(net));

	/** @param {string} n */
	const t = (n) => slot(n, s[n]);
	/** @param {string} n */
	const ts = (n) => slot(n, n === 'country_credit' ? (site.countryCredit ?? '') : site.countryCredit ? 'yes' : 'no');

	/** The rows under the countries, each with a note, numbered in order. */
	const FOOT = [
		{
			key: 'co_other',
			label: 'Other',
			note: 'Every country with fewer nodes than the crawling node’s minimum (10 unless its operator set another), added together, so that no row stands for a handful of nodes.'
		},
		{
			key: 'co_unknown',
			label: 'Unknown',
			note: 'IPv4 and IPv6 nodes the node’s country file has no country for.'
		},
		{
			key: 'co_onion',
			label: 'Tor onion',
			note: 'An onion address says nothing about where its node is, so onion nodes have no country.'
		}
	];
	/** @param {string} key */
	const mark = (key) => FOOT.findIndex((f) => f.key === key) + 1;
	/** @param {string} key */
	const noteId = (key) => `countries-note-${key}`;
</script>

<svelte:head>
	<title>Countries on the {name} network</title>
	<meta
		name="description"
		content="The reachable Bitcoin {name} nodes by country: totals only, small countries folded together, no node given a country."
	/>
</svelte:head>

<article class="flow" data-co={t('co_state')} data-credit={ts('has_country_credit')}>
	<SurveyNav {net} current="countries" />
	<h1>Countries on the {name} network</h1>
	<p class="context">
		Totals only: no node is given a country anywhere on this site, and a country with only a few nodes is
		counted with the others (<a href="{prefix}/network/method#published">why</a>).
	</p>

	<section aria-labelledby="by-country">
		<h2 id="by-country">By country</h2>
		<p class="if-none context">The node has not answered yet.</p>
		<p class="if-off context">
			This node’s crawler is not counting now (<a href="{prefix}/network">why</a>).
		</p>
		<p class="if-nofile context">
			This node has no country file, so it counts no countries. Its operator can give it one
			(<code>-countryfile</code>); the node reads only the country from it.
		</p>
		<div class="if-ready">
			<p class="context">
				{t('co_total')} reachable nodes, as of <span class="nowrap">{t('co_fetched')}</span>;
				{t('co_listed')} countries have a row of their own.
			</p>
			<div class="fit">
				<table class="countries" aria-labelledby="by-country">
					<thead>
						<tr>
							<th scope="col">Country</th>
							<th scope="col" class="num">Nodes</th>
							<th scope="col" class="share">Share</th>
							<td class="bar" aria-hidden="true"></td>
						</tr>
					</thead>
					<tbody>{@html slot('country_rows', rows)}</tbody>
					<tfoot>
						{#each FOOT as f (f.key)}
							<tr>
								<th scope="row" aria-describedby={noteId(f.key)}
									><span title={f.note}>{f.label}</span><a
										class="mark"
										href="#{noteId(f.key)}"
										aria-hidden="true"
										tabindex="-1">{mark(f.key)}</a
									></th
								>
								<td class="num">{t(f.key)}</td>
								<td class="share">{t(`${f.key}_pct`)}</td>
								<td class="bar" aria-hidden="true"
									><svg width="100%" height="6" focusable="false"
										><rect class="track" x="0" y="2.5" width="100%" height="1"></rect><rect
											class="fill"
											x="0"
											y="0"
											width={t(`${f.key}_bar`) || '0%'}
											height="6"
											rx="3"
										></rect></svg
									></td
								>
							</tr>
						{/each}
					</tfoot>
				</table>
			</div>
			<ol class="notes">
				{#each FOOT as f (f.key)}
					<li id={noteId(f.key)} value={mark(f.key)}>
						<span class="label">{f.label}:</span>
						{f.note}
					</li>
				{/each}
			</ol>
			<p class="context credit">Country data: {ts('country_credit')}.</p>
		</div>
	</section>

	<section class="if-ready" aria-labelledby="map">
		<h2 id="map">On a map</h2>
		<p class="context">
			Each country shaded by its count. Countries counted under Other are left blank, like those with
			no nodes.
		</p>
		<noscript><p class="context">The map needs script; the table above has every number.</p></noscript>
		{#if countries.length}
			<WorldMap {countries} />
		{/if}
	</section>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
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
	[data-co]:not([data-co='none']) .if-none,
	[data-co]:not([data-co='off']) .if-off,
	[data-co]:not([data-co='nofile']) .if-nofile,
	[data-co]:not([data-co='ready']) .if-ready,
	[data-credit='no'] .credit {
		display: none;
	}
	.fit {
		overflow-x: auto;
	}
	.countries {
		width: 100%;
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
	}
	.countries :global(th),
	.countries :global(td) {
		padding: 0.5rem 0;
		text-align: left;
		vertical-align: baseline;
		border-bottom: 1px solid var(--line);
		font-weight: 400;
	}
	.countries thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	.countries :global(th[scope='row']) {
		padding-right: 0.75rem;
	}
	.countries :global(.cc) {
		font-size: var(--step--1);
		color: var(--ink-faint);
		margin-left: 0.25rem;
	}
	.countries :global(.num) {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
		padding-right: 0.75rem;
	}
	.countries thead .num {
		color: var(--ink-faint);
	}
	.countries :global(.share) {
		text-align: right;
		font-size: var(--step--1);
		color: var(--ink-soft);
		white-space: nowrap;
		width: 4.5rem;
		padding-right: 1rem;
	}
	.countries :global(.bar) {
		width: 30%;
		vertical-align: middle;
	}
	.countries :global(.bar svg) {
		display: block;
		overflow: visible;
	}
	.countries :global(.track) {
		fill: var(--line);
	}
	.countries :global(.fill) {
		fill: var(--slate);
	}
	.countries tfoot th,
	.countries tfoot td {
		border-bottom: 0;
		color: var(--ink-soft);
	}
	.countries tfoot .fill {
		fill: var(--ink-faint);
	}
	.mark {
		font-size: 0.7em;
		vertical-align: super;
		line-height: 0;
		margin-left: 0.15em;
		color: var(--ink-faint);
		text-decoration: none;
	}
	.notes {
		margin: 0.75rem 0 0;
		padding-left: 1.25rem;
		font-size: var(--step--1);
		line-height: 1.5;
		color: var(--ink-faint);
	}
	.notes .label {
		color: var(--ink-soft);
	}
	/* On a phone the bar gives its room to the names. */
	@media (max-width: 30rem) {
		.countries :global(.bar) {
			display: none;
		}
	}
</style>
