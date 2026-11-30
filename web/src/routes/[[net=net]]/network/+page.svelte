<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, statusSlots, followCrawl } from '#lib/site.svelte.js';
	import { crawlSlots } from '#lib/crawl.js';
	import { networkName } from '#lib/format.js';
	import Shares from '#lib/Shares.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const s = $derived(/** @type {Record<string, string | undefined>} */ (statusSlots(site.status[net])));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	const home = $derived(net === 'main' ? '' : `/${net}`);

	$effect(() => followCrawl(net));

	/** A count and its share, as the gateway names them. @param {string} key */
	const row = (key) => ({
		count: slot(key, c[key]),
		share: slot(`${key}_pct`, c[`${key}_pct`]),
		width: slot(`${key}_bar`, c[`${key}_bar`])
	});

	const transport = $derived([
		{
			key: 'tr_v2_and_v1',
			label: 'Encrypted v2 and plain v1',
			note: 'Both handshakes worked.',
			...row('tr_v2_and_v1')
		},
		{
			key: 'tr_v2_only',
			label: 'Encrypted v2 only',
			note: 'A plain v1 handshake failed. A crawler that dials v1 cannot see these nodes.',
			...row('tr_v2_only')
		},
		{
			key: 'tr_v2_unconfirmed',
			label: 'Encrypted v2, v1 not checked yet',
			note: 'Checked once a week.',
			...row('tr_v2_unconfirmed')
		},
		{
			key: 'tr_v1_v2_untried',
			label: 'Plain v1, v2 never offered',
			note: 'The node does not advertise v2, so it was not tried.',
			...row('tr_v1_v2_untried')
		},
		{
			key: 'tr_v1_only',
			label: 'Plain v1 only',
			note: 'The last v2 handshake failed.',
			...row('tr_v1_only')
		}
	]);

	const families = $derived([
		{ key: 'fam_core', label: 'Bitcoin Core', note: 'Knots included: its handshake is Core’s.', ...row('fam_core') },
		{ key: 'fam_satd', label: 'satd', ...row('fam_satd') },
		{ key: 'fam_rbitcoin', label: 'rbitcoin', ...row('fam_rbitcoin') },
		{ key: 'fam_btcd', label: 'btcd', ...row('fam_btcd') },
		{ key: 'fam_bcoin', label: 'bcoin', ...row('fam_bcoin') },
		{ key: 'fam_libbitcoin', label: 'libbitcoin', ...row('fam_libbitcoin') },
		{ key: 'fam_other', label: 'Other families', note: 'Told apart by the node, not yet named here.', ...row('fam_other') }
	]);

	const untold = $derived([
		{
			key: 'fam_closed_early',
			label: 'Closed early',
			note: 'Hung up before the handshake settled: mostly Core nodes with full inbound slots, which drop their newest connection.',
			...row('fam_closed_early')
		},
		{
			key: 'fam_claimed',
			label: 'Claimed only',
			note: 'The user agent names a family, but the handshake matched none.',
			...row('fam_claimed')
		},
		{
			key: 'fam_fake',
			label: 'Not what they claim',
			note: 'Say they are Core, then send nothing a Core node sends.',
			...row('fam_fake')
		},
		{
			key: 'fam_unknown',
			label: 'Unknown',
			note: 'Nothing matched, and the user agent names no family.',
			...row('fam_unknown')
		}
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
	data-fresh={slot('fresh', s.fresh)}
>
	<h1>The {name} network</h1>

	<div class="state" aria-live="polite">
		<p class="if-none lede">This node has not answered yet. Its counts appear here once it does.</p>
		<p class="if-unsupported lede">
			This node does not crawl the network: it is not a satd node, or one older than 0.8.
		</p>
		<p class="if-off lede">This node’s crawler is switched off, so there is nothing to count.</p>
		<p class="if-held lede">
			The crawler is waiting to start: {slot('crawl_held', c.crawl_held)}.
		</p>
		<p class="if-stopped lede">
			The crawler stopped after an internal error. The node itself is running; the counts return when
			its operator restarts it.
		</p>
		<p class="if-starting lede">
			The crawler is running and has not completed a handshake yet. The first counts arrive within
			minutes.
		</p>

		<p class="if-stale">
			The node did not answer the last request. These counts are from {slot(
				'crawl_fetched',
				c.crawl_fetched
			)}.
		</p>
		<p class="if-counting lede">
			This node’s crawler reached
			<span class="num total">{slot('reach_total', c.reach_total)}</span>
			{name} nodes in the last {slot('crawl_window', c.crawl_window)}:
			<span class="num">{slot('reach_ipv4', c.reach_ipv4)}</span> over IPv4,
			<span class="num">{slot('reach_ipv6', c.reach_ipv6)}</span> over IPv6 and
			<span class="num">{slot('reach_onion', c.reach_onion)}</span> as Tor onion services.
		</p>
	</div>

	<ul class="differs prose" aria-label="How this count differs">
		<li>No node’s address is published here: a node is a count, never an IP address, a city or a dot on a map.</li>
		<li>Nodes that speak only the encrypted v2 transport are counted. A crawler that dials plain v1 never sees them.</li>
		<li>Software is judged by how each node behaves in its handshake. What its user agent claims is shown beside that, not taken as the answer.</li>
	</ul>

	<section class="if-counting flow" aria-labelledby="transport">
		<h2 id="transport">How they connect</h2>
		<p class="prose">
			BIP 324’s v2 transport encrypts the connection between two nodes. Each reachable node is in one
			of these five classes.
		</p>
		<Shares rows={transport} label="Reachable nodes by transport" />
		<p class="aside prose">
			<span class="num">{slot('tr_v2_advertised', c.tr_v2_advertised)}</span>
			({slot('tr_v2_advertised_pct', c.tr_v2_advertised_pct)}) advertise v2 to the nodes that
			name them, whatever they said of themselves.
		</p>
	</section>

	<section class="if-counting flow" aria-labelledby="software">
		<h2 id="software">What they run</h2>
		<p class="prose">
			Each implementation greets a new connection in its own way. The crawler compares each
			handshake with what it has seen from known releases.
		</p>
		<Shares rows={families} label="Reachable nodes by implementation" hideZero />
		<h3>Not told apart</h3>
		<Shares rows={untold} label="Reachable nodes not given an implementation" quiet hideZero />
		<p class="aside prose">
			<span class="num">{slot('mismatches', c.mismatches)}</span> of the nodes above name one
			implementation in their user agent and behave as another; they are counted by behaviour.
		</p>
	</section>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getcrawlinfo</code></pre>
		<p>
			The site asks once a minute and serves the last answer to everyone. Its counts carry no address
			and no user agent. A satd node of your own with <code>-crawl=1</code> answers the same.
		</p>
	</details>

	<p class="more prose">
		<a href="{home}/network/method">How a node is reached and counted</a>, what the crawler sends,
		and how to keep it from dialling your node.
	</p>
</article>

<style>
	h3 {
		font-size: var(--step-0);
		font-weight: 600;
		margin-top: 2rem;
	}

	.lede {
		font-size: var(--step-2);
		line-height: 1.3;
		letter-spacing: -0.01em;
		text-wrap: pretty;
	}
	.total {
		color: var(--copper);
		font-weight: 700;
	}
	.if-stale {
		color: var(--warn);
		margin-bottom: 0.5rem;
	}

	/* The gateway sets data-crawl and data-fresh; every sentence is in the
	   page and these show the one that is true. */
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
	[data-crawl='starting'] .if-starting {
		display: block;
	}
	[data-crawl='counting'] .if-counting {
		display: block;
	}
	[data-fresh='stale']:not([data-crawl='none']) .if-stale {
		display: block;
	}
	[data-fresh='stale'] .lede .num {
		color: var(--ink-faint);
	}

	.differs {
		margin-top: 2rem;
		padding: 0 0 0 1rem;
		border-left: 2px solid var(--line);
		list-style: none;
		font-size: var(--step--1);
	}
	.differs li + li {
		margin-top: 0.5rem;
	}

	section {
		margin-top: 3.5rem;
	}
	.aside {
		font-size: var(--step--1);
		margin-top: 1.5rem;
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
	.more {
		margin-top: 2rem;
	}
</style>
