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
			note: 'Every country under the crawling node’s minimum (10 unless its operator set another), together, so no row stands for a handful of nodes.'
		},
		{
			key: 'co_unknown',
			label: 'Unknown',
			note: 'IPv4 and IPv6 nodes the node’s country file has no country for.'
		},
		{
			key: 'co_onion',
			label: 'Tor onion',
			note: 'An onion address does not say where its node is.'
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

<article data-co={t('co_state')} data-credit={ts('has_country_credit')}>
	<header class="pagehead">
		<div>
			<h1>Countries</h1>
			<p class="snap if-ready">
				<span class="net">{name}</span>, <span class="nowrap">{t('co_fetched')}</span>:
				{t('co_total')} reachable nodes, {t('co_listed')} countries listed.
			</p>
		</div>
		<SurveyNav {net} current="countries" />
	</header>

	<p class="notice if-none">The node has not answered yet.</p>
	<p class="notice if-off">
		The crawler is not counting now (<a href="{prefix}/network">why</a>).
	</p>
	<p class="notice if-nofile">
		This node counts no countries: it has no country file (<code>-countryfile</code>).
	</p>

	<div class="stack if-ready">
		<section class="card" aria-labelledby="map">
			<h2 id="map">On a map <em>shaded by count</em></h2>
			<noscript><p class="context">The map needs script; the table has every number.</p></noscript>
			{#if countries.length}
				<WorldMap {countries} />
			{/if}
		</section>

		<section class="card" aria-labelledby="by-country">
			<h2 id="by-country">
				By country <a href="{prefix}/network/method#published">Totals only: why</a>
			</h2>
			<div class="fit">
				<table class="countries ranked" aria-labelledby="by-country">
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
									><span title={f.note}>{f.label}</span><span class="mark" aria-hidden="true"
										>{mark(f.key)}</span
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
			<details class="more">
				<summary>What the last rows mean</summary>
				<ol class="notes">
					{#each FOOT as f (f.key)}
						<li id={noteId(f.key)} value={mark(f.key)}>
							<span class="label">{f.label}:</span>
							{f.note}
						</li>
					{/each}
				</ol>
			</details>
			<p class="note credit">Country data: {ts('country_credit')}.</p>
		</section>
	</div>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	[data-co]:not([data-co='none']) .if-none,
	[data-co]:not([data-co='off']) .if-off,
	[data-co]:not([data-co='nofile']) .if-nofile,
	[data-co]:not([data-co='ready']) .if-ready,
	[data-credit='no'] .credit {
		display: none;
	}
	/* On a phone the bar gives its room to the names. */
	@media (max-width: 30rem) {
		.countries :global(.bar) {
			display: none;
		}
	}
</style>
