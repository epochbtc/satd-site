<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';
	import { crawlSlots, crawlerUserAgent } from '#lib/crawl.js';
	import { networkName } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const c = $derived(/** @type {Record<string, string | undefined>} */ (crawlSlots(site.crawl[net])));
	const ua = $derived(crawlerUserAgent(site.status[net]?.node.user_agent));
	const addresses = $derived(site.crawlerAddresses.length ? 'yes' : 'no');
	const contact = $derived(site.contact ? 'yes' : 'no');
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
</script>

<svelte:head>
	<title>How the {name} network is counted</title>
	<meta
		name="description"
		content="How a satd crawler reaches and counts Bitcoin nodes, tells their software apart, and what it publishes."
	/>
</svelte:head>

<article class="flow">
	<SurveyNav {net} current="method" />
	<h1>How the network is counted</h1>
	<p class="prose">
		The counts on these pages come from one satd node’s crawler. It walks the reachable network the
		way public node counters do, and keeps what it learns on the node. This page says what it does,
		what it publishes, and how to ask it to leave your node alone.
	</p>

	<section class="flow" aria-labelledby="reached">
		<h2 id="reached">How a node is reached</h2>
		<p class="prose">
			The crawler starts from the DNS and fixed seeds and the node’s own address book. Once a day it
			asks each node it reaches for the addresses that node knows, and dials those in turn. Between
			those visits it checks each reachable node with a short handshake every few hours.
		</p>
		<p class="prose">
			A node counts as reachable if its last completed handshake is within the last <span
				class="num">{slot('crawl_window', c.crawl_window)}</span
			>. Dials over Tor reach onion services; I2P and CJDNS addresses are learned but not dialled.
		</p>
		<p class="prose">
			The encrypted v2 transport is offered only to a node that advertises it, as Bitcoin Core does
			for its own connections. A node that did v2 is dialled once a week over plain v1 as well, which
			is how v2-only nodes are found.
		</p>
	</section>

	<section class="flow" aria-labelledby="families">
		<h2 id="families">How software is told apart</h2>
		<p class="prose">
			Each implementation sends its first messages in its own order: which features it negotiates
			before <code>verack</code>, what it sends straight after, how it answers an unknown request.
			The crawler compares each handshake with captures of known releases of Bitcoin Core, satd,
			rbitcoin, btcd, bcoin and libbitcoin.
		</p>
		<p class="prose">
			A user agent is text a node chooses, so it is never the answer by itself. When it names one
			implementation and the handshake shows another, the node counts as what it did. When no capture
			matches, the node counts as <em>claimed only</em>, apart from every implementation. A node that
			says it is Core but sends nothing a Core node sends counts as not what it claims, and one that
			hangs up before its handshake settles counts as closed early and is tried again later.
		</p>
	</section>

	<section class="flow" aria-labelledby="published">
		<h2 id="published">What is published, and what is not</h2>
		<p class="prose">
			Counts, and an hourly snapshot that lists each reachable node by an ID, never by its address.
			The crawler’s list of addresses stays on its node, behind the node’s authentication; this site
			is never given it. No page or API here shows a node’s IP address, city or coordinates, and
			there is no map of nodes.
		</p>
		<p class="prose">
			The site asks its node for <code>getcrawlinfo</code>, which carries counts only, and passes on
			only the counts it names. Each hour it also takes the node’s keyed export, in which a clearnet
			node is the first 16 bytes of an HMAC of its address under a key only the node holds, so the ID
			cannot be turned back into the address, and an onion service is listed by its onion address,
			which its operator publishes to be dialled. An export that lists anything else is refused
			whole. Each kept export is in the <a href="{prefix}/network/archive">archive</a>.
		</p>
		<p class="prose">
			Countries are totals the node counts itself, from a country file, with every country under its
			minimum folded into one row: no node is given a country, so a country cannot single one out
			(<a href="{prefix}/network/countries">countries</a>). The
			<a href="{prefix}/network/check">check form</a> shows the crawl’s record of an address, and its
			ID, only to a visitor browsing from that address’s own IP; anyone else sees a live dial of it
			and nothing from the crawl.
		</p>
	</section>

	<section
		class="flow"
		aria-labelledby="identity"
		data-addresses={slot('has_crawler_addresses', addresses)}
	>
		<h2 id="identity">How the crawler identifies itself</h2>
		<p class="prose">
			Every connection says it is a crawler. Its user agent is
			<code>{slot('crawler_ua', ua)}</code>, with a comment from the operator after
			<code>crawler</code> if they set one. It offers no services, asks not to be sent transactions,
			sends one <code>getaddr</code> on the daily visit, and never announces addresses of its own.
		</p>
		<p class="if-addresses prose">
			It dials from <span class="num">{slot('crawler_addresses', site.crawlerAddresses.join(', '))}</span>,
			and over Tor for onion services.
		</p>
		<p class="if-no-addresses prose">
			The operator has not listed the addresses it dials from. It dials onion services over Tor.
		</p>
	</section>

	<section class="flow" aria-labelledby="leave" data-contact={slot('has_contact', contact)}>
		<h2 id="leave">Keeping it from dialling your node</h2>
		<p class="prose">
			Your node can refuse it: drop connections from the user agent above, or from its addresses.
			A node that refuses it is not counted, which changes the totals by one.
		</p>
		<p class="if-contact prose">
			Or write to whoever runs this site: {slot('contact', site.contact ?? undefined)}.
		</p>
		<p class="prose">
			A satd node of your own counts the same way with <code>-crawl=1</code>; the
			<a href="https://epochbtc.github.io/satd/crawl.html">Operator Manual</a> has the details.
		</p>
	</section>
</article>

<style>
	section {
		margin-top: 3rem;
	}
	[data-addresses='yes'] .if-no-addresses,
	[data-addresses='no'] .if-addresses,
	[data-contact='no'] .if-contact {
		display: none;
	}
	.num {
		white-space: normal;
	}
</style>
