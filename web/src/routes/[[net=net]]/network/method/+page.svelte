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

<article>
	<header class="pagehead">
		<div>
			<h1>How it is counted</h1>
			<p class="snap">One satd node’s crawler, and what it publishes.</p>
		</div>
		<SurveyNav {net} current="method" />
	</header>

	<div class="stack">
		<section class="card" aria-labelledby="reached">
			<h2 id="reached">How a node is reached</h2>
			<ul class="points">
				<li>The crawler starts from the DNS seeds, the fixed seeds and the node’s address book.</li>
				<li>Once a day it asks each node it reaches for the addresses that node knows, and dials them.</li>
				<li>Every few hours it checks each reachable node with a short handshake.</li>
				<li>
					A node is reachable if it completed a handshake in the last
					<span class="num">{slot('crawl_window', c.crawl_window)}</span>.
				</li>
				<li>Onion services are dialled over Tor. I2P and CJDNS addresses are learned, not dialled.</li>
				<li>
					v2 is offered only to a node that advertises it. A node that did v2 is dialled over v1 once
					a week, which is how v2-only nodes are found.
				</li>
			</ul>
		</section>

		<section class="card" aria-labelledby="families">
			<h2 id="families">How software is told apart</h2>
			<ul class="points">
				<li>
					By behaviour: what a node negotiates before <code>verack</code>, what it sends after, how it
					answers an unknown request. Each handshake is compared with captures of Bitcoin Core, satd,
					rbitcoin, btcd, bcoin and libbitcoin.
				</li>
				<li>A user agent is text a node chooses, so it never decides by itself.</li>
				<li>It names one implementation and the handshake shows another: counted as what it did.</li>
				<li>No capture matches: counted as <em>claimed only</em>, apart from every implementation.</li>
				<li>It says Core and sends nothing Core sends: counted as <em>not what it claims</em>.</li>
				<li>It hangs up before the handshake settles: <em>closed early</em>, and tried again later.</li>
			</ul>
		</section>

		<section class="card" aria-labelledby="published">
			<h2 id="published">What is published, and what is not</h2>
			<ul class="points">
				<li>
					Published: counts, and an hourly snapshot that lists each reachable node by an ID
					(<a href="{prefix}/network/archive">archive</a>).
				</li>
				<li>
					Never published: a node’s IP address, city or coordinates. The crawler’s address list stays
					on its node; this site is never given it.
				</li>
				<li>
					An ID is the first 16 bytes of an HMAC of the address under a key only the node holds, so
					it cannot be turned back into the address. An onion service is listed by its onion
					address, which its operator publishes to be dialled.
				</li>
				<li>A snapshot that lists anything else is refused whole.</li>
				<li>
					<a href="{prefix}/network/countries">Countries</a> are totals, with small countries folded
					into one row: no node is given a country.
				</li>
				<li>
					The <a href="{prefix}/network/check">check</a> shows the crawl’s record of an address only
					to a visitor browsing from that address. Anyone else sees a live dial and nothing more.
				</li>
			</ul>
		</section>

		<section
			class="card"
			aria-labelledby="identity"
			data-addresses={slot('has_crawler_addresses', addresses)}
		>
			<h2 id="identity">How the crawler identifies itself</h2>
			<table class="plain" aria-labelledby="identity">
				<tbody>
					<tr>
						<th scope="row">User agent</th>
						<td><code>{slot('crawler_ua', ua)}</code>, with the operator’s comment after <code>crawler</code> if set</td>
					</tr>
					<tr>
						<th scope="row">Dials from</th>
						<td>
							<span class="if-addresses"
								>{slot('crawler_addresses', site.crawlerAddresses.join(', '))}, and Tor for onion
								services</span
							>
							<span class="if-no-addresses">Not listed by the operator; Tor for onion services</span>
						</td>
					</tr>
					<tr>
						<th scope="row">Behaviour</th>
						<td>
							Offers no services, asks for no transactions, sends one <code>getaddr</code> a day,
							announces no addresses
						</td>
					</tr>
				</tbody>
			</table>
		</section>

		<section class="card" aria-labelledby="leave" data-contact={slot('has_contact', contact)}>
			<h2 id="leave">Keeping it from dialling your node</h2>
			<ul class="points">
				<li>
					Drop connections from the user agent above, or from its addresses. A node that refuses it
					is not counted.
				</li>
				<li class="if-contact">
					Or
					<a href={slot('contact', site.contact ?? undefined)} rel="external noopener noreferrer"
						>contact whoever runs this site</a
					>.
				</li>
				<li>
					Your own satd node counts the same way with <code>-crawl=1</code>:
					<a href="https://epochbtc.github.io/satd/crawl.html">Operator Manual</a>.
				</li>
			</ul>
		</section>
	</div>
</article>

<style>
	[data-addresses='yes'] .if-no-addresses,
	[data-addresses='no'] .if-addresses,
	[data-contact='no'] .if-contact {
		display: none;
	}
	.num {
		white-space: normal;
	}
</style>
