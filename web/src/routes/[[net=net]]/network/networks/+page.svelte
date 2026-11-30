<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followCrawl, followBreakdown } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { breakdownSlots, TOP } from '#lib/breakdown.js';
	import { networkName } from '#lib/format.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const b = $derived(/** @type {Record<string, string | undefined>} */ (breakdownSlots(site.breakdown[net])));
	const method = $derived(`${net === 'main' ? '' : `/${net}`}/network/method`);

	$effect(() => followCrawl(net));
	$effect(() => followBreakdown(net));

	/** @param {string} name */
	const tc = (name) => slot(name, c[name]);
	/** @param {string} name */
	const tb = (name) => slot(name, b[name]);
	/** @param {(n: string) => string} t @param {string} key */
	const row = (t, key) => ({ key, count: t(key), share: t(`${key}_pct`), width: t(`${key}_bar`) });

	const reach = $derived([
		{ ...row(tc, 'reach_ipv4'), label: 'IPv4' },
		{ ...row(tc, 'reach_ipv6'), label: 'IPv6' },
		{
			...row(tc, 'reach_onion'),
			label: 'Tor onion',
			note: 'Onion services are listed by their address in the export: their operators publish them to be dialled.'
		}
	]);
	const asns = $derived(
		Array.from({ length: TOP }, (_, i) => ({ ...row(tb, `bd_as_${i + 1}`), label: tb(`bd_as_${i + 1}_name`) }))
	);
	const asnsRest = $derived([
		{
			...row(tb, 'bd_as_other'),
			label: 'Other',
			note: `Systems with fewer than ${tb('bd_as_min')} nodes, which the export folds so that a lone node is not singled out, and those past the first ${TOP}.`
		},
		{
			...row(tb, 'bd_as_unknown'),
			label: 'Unknown',
			note: 'No autonomous system for the address: onion services, and every node when the crawling node has no ASN map.'
		}
	]);
</script>

<svelte:head>
	<title>Networks on the {name} network</title>
	<meta
		name="description"
		content="Where the reachable Bitcoin {name} nodes are: IPv4, IPv6 and onion, autonomous systems, and I2P and CJDNS addresses learned."
	/>
</svelte:head>

<article class="flow" data-crawl={tc('crawl')} data-bd={tb('bd_state')}>
	<SurveyNav {net} current="networks" />
	<h1>Networks on the {name} network</h1>

	<section aria-labelledby="reach">
		<h2 id="reach">By network</h2>
		<p class="if-not-counting context">
			This node’s crawler is not counting now (<a href={net === 'main' ? '/network' : `/${net}/network`}
				>why</a
			>).
		</p>
		<div class="if-counting">
			<p class="context">
				{tc('reach_total')} reachable nodes, as of <span class="nowrap">{tc('crawl_fetched')}</span>.
			</p>
			<ShareTable id="reach" labelledby="reach" head="Network" rows={reach} />
		</div>
	</section>

	<section aria-labelledby="asns">
		<h2 id="asns">By autonomous system</h2>
		<p class="if-none context">
			This table comes from the crawl’s hourly export, which this site does not keep for {name}, or
			has not taken yet.
		</p>
		<div class="if-ready">
			<p class="context">
				The networks the nodes’ addresses belong to, from the export of
				<span class="nowrap">{tb('bd_fetched')}</span>. No address, city or coordinate is published
				(<a href="{method}#published">what is</a>).
			</p>
			<ShareTable id="asns" labelledby="asns" head="System" rows={asns} foot={asnsRest} hideZero />
		</div>
	</section>

	<section class="if-ready" aria-labelledby="learned">
		<h2 id="learned">Learned, not dialled</h2>
		<p class="context">
			The crawler learns I2P and CJDNS addresses from other nodes but does not dial them, so they are
			counted, never reached.
		</p>
		<table class="learned" aria-labelledby="learned">
			<thead>
				<tr><th scope="col">Network</th><th scope="col" class="n">Addresses learned</th></tr>
			</thead>
			<tbody>
				<tr><th scope="row">I2P</th><td class="n">{tb('bd_learned_i2p')}</td></tr>
				<tr><th scope="row">CJDNS</th><td class="n">{tb('bd_learned_cjdns')}</td></tr>
			</tbody>
		</table>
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
	[data-crawl]:not([data-crawl='counting']) .if-counting,
	[data-crawl='counting'] .if-not-counting,
	[data-bd='none'] .if-ready,
	[data-bd='ready'] .if-none {
		display: none;
	}
	.learned {
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
	}
	.learned th,
	.learned td {
		padding: 0.5rem 2rem 0.5rem 0;
		text-align: left;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	.learned thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
	}
	.learned .n {
		text-align: right;
		padding-right: 0;
	}
	.learned td.n {
		color: var(--slate);
	}
</style>
