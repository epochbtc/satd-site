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
			note: 'Listed by onion address in the snapshot: an operator publishes it to be dialled.'
		}
	]);
	const asns = $derived(
		Array.from({ length: TOP }, (_, i) => ({ ...row(tb, `bd_as_${i + 1}`), label: tb(`bd_as_${i + 1}_name`) }))
	);
	const asnsRest = $derived([
		{
			...row(tb, 'bd_as_other'),
			label: 'Other',
			note: `Systems with fewer than ${tb('bd_as_min')} nodes, folded so that no node is singled out, and those past the first ${TOP}.`
		},
		{
			...row(tb, 'bd_as_unknown'),
			label: 'Unknown',
			note: 'Onion services, and every node when the crawling node has no ASN map.'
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

<article data-crawl={tc('crawl')} data-bd={tb('bd_state')}>
	<header class="pagehead">
		<div>
			<h1>Networks</h1>
			<p class="snap if-counting">
				<span class="net">{name}</span>, <span class="nowrap">{tc('crawl_fetched')}</span>:
				{tc('reach_total')} reachable nodes.
			</p>
		</div>
		<SurveyNav {net} current="networks" />
	</header>

	<p class="notice if-not-counting">
		The crawler is not counting now (<a href={net === 'main' ? '/network' : `/${net}/network`}>why</a>).
	</p>

	<div class="stack">
		<section class="card if-counting" aria-labelledby="reach">
			<h2 id="reach">By network</h2>
			<ShareTable id="reach" labelledby="reach" head="Network" rows={reach} />
		</section>

		<section class="card" aria-labelledby="asns">
			<h2 id="asns">
				By autonomous system <a class="if-ready" href="{method}#published">What is published</a>
			</h2>
			<p class="context if-none">No hourly snapshot is kept for {name} yet.</p>
			<div class="if-ready">
				<ShareTable
					id="asns"
					labelledby="asns"
					head="System"
					rows={asns}
					foot={asnsRest}
					hideZero
					ranked
				/>
				<p class="note">Snapshot of <span class="nowrap">{tb('bd_fetched')}</span>.</p>
			</div>
		</section>

		<section class="card if-ready" aria-labelledby="learned">
			<h2 id="learned">Learned, not dialled</h2>
			<p class="context">I2P and CJDNS addresses are learned from other nodes and never dialled.</p>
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
	</div>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	[data-crawl]:not([data-crawl='counting']) .if-counting,
	[data-crawl='counting'] .if-not-counting,
	[data-bd='none'] .if-ready,
	[data-bd='ready'] .if-none {
		display: none;
	}
	.learned {
		max-width: 24rem;
	}
</style>
