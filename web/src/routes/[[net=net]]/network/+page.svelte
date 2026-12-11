<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followCrawl, followHistory } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { networkName } from '#lib/format.js';
	import { countrySlots } from '#lib/countries.js';
	import ShareTable from '#lib/ShareTable.svelte';
	import HistorySection from '#lib/HistorySection.svelte';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	const base = $derived(`${net === 'main' ? '' : `/${net}`}/network`);
	const method = $derived(`${base}/method`);
	/** The node list, filtered to what one row counts. @param {string} query */
	const nodes = (query) => `${base}/nodes?${query}`;

	$effect(() => followCrawl(net));
	// Always followed: the gateway's answer says whether this network keeps
	// a history, so a network switched to, or a page served while the
	// gateway was still reading its history, shows it once it is kept.
	$effect(() => followHistory(net));
	const kept = $derived(site.history.kept[net] === true);

	const crawl = $derived(site.crawl[net]);
	const co = $derived(countrySlots(crawl));
	const cs = $derived(/** @type {Record<string, string | undefined>} */ (co.slots));
	// Undefined until the app has the crawl: the rows the gateway wrote stay.
	const countryRows = $derived(crawl ? co.rows : undefined);
	/** The rows under the countries: the nodes with no country of their own. */
	const COUNTRY_FOOT = [
		['co_onion', 'Tor onion (no country)'],
		['co_other', 'Other countries'],
		['co_unknown', 'Unknown']
	];

	/**
	 * The node list's filter for the nodes a row counts, when there is one.
	 * @param {string} key
	 */
	const filterOf = (key) =>
		key.startsWith('reach_')
			? `network=${key.slice(6)}`
			: key.startsWith('tr_') && key !== 'tr_v2_advertised'
				? `transport=${key.slice(3)}`
				: key.startsWith('fam_')
					? `implementation=${key.slice(4)}`
					: null;

	/** A count, its share and its bar, as the gateway names them. @param {string} key */
	const row = (key) => ({
		key,
		href: filterOf(key) ? nodes(/** @type {string} */ (filterOf(key))) : undefined,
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
	<title>The {name} network census</title>
	<meta
		name="description"
		content="How many Bitcoin {name} nodes a satd crawler can reach now, where they are, how they connect and what they run. No address is published."
	/>
</svelte:head>

<article data-crawl={slot('crawl', c.crawl)} data-crawl-fresh={slot('crawl_fresh', c.crawl_fresh)}>
	<header class="pagehead">
		<div aria-live="polite">
			<h1 class="visually-hidden">The {name} network census</h1>
			<div class="if-counting">
				<p class="count">{slot('reach_total', c.reach_total)}</p>
				<p class="count-label">
					reachable Bitcoin nodes
					<span class="pill if-live">Live</span><span class="pill warn if-stale">Not updating</span>
				</p>
				<p class="snap">
					<span class="net">{name}</span>, <span class="nowrap">{slot('crawl_fetched', c.crawl_fetched)}</span>.
					Reached in the last {slot('crawl_window', c.crawl_window)}.
				</p>
			</div>
			<div class="if-none">
				<p class="count word">No answer yet</p>
				<p class="count-label">The counts appear once the node answers.</p>
			</div>
			<div class="if-unsupported">
				<p class="count word">No census here</p>
				<p class="count-label">This node does not crawl: it is not satd 0.8 or later.</p>
			</div>
			<div class="if-off">
				<p class="count word">Crawler off</p>
				<p class="count-label">This node’s crawler is switched off.</p>
			</div>
			<div class="if-held">
				<p class="count word">Waiting to start</p>
				<p class="count-label">The crawler is held: {slot('crawl_held', c.crawl_held)}.</p>
			</div>
			<div class="if-stopped">
				<p class="count word">Crawler stopped</p>
				<p class="count-label">An internal error. The counts return when its operator restarts it.</p>
			</div>
			<div class="if-starting">
				<p class="count word">Starting</p>
				<p class="count-label">No handshake yet. The first counts arrive within minutes.</p>
			</div>
		</div>
		<SurveyNav {net} current="" />
	</header>

	<dl class="kpis if-counting">
		<div><dd>{slot('tr_v2_any_pct', c.tr_v2_any_pct)}</dd><dt>encrypted (v2)</dt></div>
		<div><dd>{slot('reach_onion_pct', c.reach_onion_pct)}</dd><dt>on Tor</dt></div>
		<div><dd>{slot('fam_core_pct', c.fam_core_pct)}</dd><dt>verified Bitcoin Core</dt></div>
		<div><dd>{slot('fam_fake', c.fam_fake)}</dd><dt>not what they claim</dt></div>
	</dl>

	<div class="grid2 if-counting">
		<section
			class="card full history"
			aria-labelledby="history"
			data-history={slot('has_history', kept ? 'yes' : 'no')}
		>
			<h2 id="history">Reachable nodes over time</h2>
			<HistorySection {net} label="Reachable nodes" column="Reachable" />
		</section>

		<section class="card" aria-labelledby="countries" data-co={slot('co_state', cs.co_state)}>
			<h2 id="countries">By country <a href="{base}/countries">All countries and map</a></h2>
			<p class="context if-nofile">This node counts no countries: it has no country file.</p>
			<div class="fit if-ready">
				<table class="ranked top" aria-labelledby="countries">
					<thead>
						<tr>
							<th scope="col">Country</th>
							<th scope="col" class="num">Nodes</th>
							<th scope="col" class="share">Share</th>
							<td class="bar" aria-hidden="true"></td>
						</tr>
					</thead>
					<tbody>{@html slot('country_rows', countryRows)}</tbody>
					<tfoot>
						{#each COUNTRY_FOOT as [key, label] (key)}
							<tr data-n={slot(key, cs[key])}>
								<th scope="row">{label}</th>
								<td class="num">{slot(key, cs[key])}</td>
								<td class="share">{slot(`${key}_pct`, cs[`${key}_pct`])}</td>
								<td class="bar" aria-hidden="true"
									><svg width="100%" height="6" focusable="false"
										><rect class="track" x="0" y="2.5" width="100%" height="1"></rect><rect
											class="fill"
											x="0"
											y="0"
											width={slot(`${key}_bar`, cs[`${key}_bar`]) || '0%'}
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
			<p class="note if-ready">The eight countries with the most nodes. No node is given a country.</p>
		</section>

		<section class="card" aria-labelledby="software">
			<h2 id="software">By software <a href="{base}/software">Claims and user agents</a></h2>
			<ShareTable
				id="software"
				labelledby="software"
				head="Implementation"
				rows={families}
				foot={untold}
				hideZero
			/>
			<p class="note">
				Judged by how each node behaves, not the name it gives (<a href="{method}#families">how</a>).
			</p>
		</section>

		<section class="card" aria-labelledby="reach">
			<h2 id="reach">By network <a href="{base}/networks">Autonomous systems</a></h2>
			<ShareTable id="reach" labelledby="reach" head="Network" rows={reach} />
		</section>

		<section class="card" aria-labelledby="transport">
			<h2 id="transport">By transport <a href="{base}/transport">Per network</a></h2>
			<ShareTable
				id="transport"
				labelledby="transport"
				head="Class"
				rows={transport}
				foot={advertised}
			/>
		</section>
	</div>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getcrawlinfo</code></pre>
		<p>
			Asked once a minute; counts only. A satd node of your own with <code>-crawl=1</code> answers the
			same. <a href={method}>How it is counted</a>.
		</p>
	</details>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	.kpis {
		margin-top: 4px;
	}
	/* The gateway sets data-crawl and data-crawl-fresh; every variant is in
	   the page and these show the one that is true. */
	[data-crawl] :is(
			.if-none,
			.if-unsupported,
			.if-off,
			.if-held,
			.if-stopped,
			.if-starting,
			.if-counting
		) {
		display: none;
	}
	[data-crawl='none'] .if-none,
	[data-crawl='unsupported'] .if-unsupported,
	[data-crawl='off'] .if-off,
	[data-crawl='held'] .if-held,
	[data-crawl='stopped'] .if-stopped,
	[data-crawl='starting'] .if-starting,
	[data-crawl='counting'] div.if-counting {
		display: block;
	}
	[data-crawl='counting'] :is(.kpis, .grid2).if-counting {
		display: grid;
	}
	[data-crawl-fresh='stale'] .if-live,
	[data-crawl-fresh]:not([data-crawl-fresh='stale']) .if-stale {
		display: none;
	}
	[data-crawl-fresh='stale'] .count {
		color: var(--ink-3);
	}

	/* No history kept: no card for it, with script or without. */
	[data-history='no'].history {
		display: none;
	}
	/* The countries: the first eight here, all of them on their own page. */
	[data-co]:not([data-co='ready']) .if-ready,
	[data-co]:not([data-co='nofile']) .if-nofile,
	.top :global(tbody tr:nth-child(n + 9)),
	.top tfoot tr:is([data-n='0'], [data-n='']) {
		display: none;
	}
</style>
