<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';
	import { networkName } from '#lib/format.js';

	const net = $derived(page.params.net ?? 'main');
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const named = $derived(site.operator ? 'yes' : 'no');
	const contact = $derived(site.contact ? 'yes' : 'no');
</script>

<svelte:head>
	<title>About this satd site, and privacy</title>
	<meta name="description" content="Who runs this satd site, what it promises (nothing), what it records and where its numbers come from." />
</svelte:head>

<article>
	<header class="pagehead">
		<div>
			<h1>About and privacy</h1>
			<p class="snap">Who runs this site, what it keeps, and where its numbers come from.</p>
		</div>
	</header>

	<div class="stack">
		<section class="card" data-named={slot('named', named)} data-contact={slot('has_contact', contact)}>
			<h2>Who runs it</h2>
			<p class="if-named">This site is run by {slot('operator', site.operator ?? undefined)}.</p>
			<p class="if-unnamed">Whoever runs this site has not given a name.</p>
			<p class="if-contact">To reach them: {slot('contact', site.contact ?? undefined)}.</p>
			<p class="note if-contact">If this site’s node or crawler is a problem for your node, say so there.</p>
		</section>

		<section class="card">
			<h2>No guarantees</h2>
			<ul class="points">
				<li>
					This site and its nodes are provided as is, free of charge, with no warranty of any
					kind and no promise of availability or service level.
				</li>
				<li>
					They can be slow, wrong or offline at any time, and can change or shut down without
					notice.
				</li>
				<li>
					Access, including any token, can be limited or withdrawn at any time, for any reason.
				</li>
				<li>
					Do not rely on it for anything that matters. Check what it tells you against a node
					of your own. A transaction sent through it is broadcast as given and cannot be
					recalled.
				</li>
				<li>Whoever runs it is not liable for any loss from using it.</li>
			</ul>
		</section>

		<section class="card">
			<h2>What it keeps about you</h2>
			<ul class="points">
				<li>Nothing written down about you. There is no request log.</li>
				<li>
					To share the node fairly, the site counts each visitor’s recent requests in memory, by
					IPv4 address or IPv6 /64, and forgets a visitor who has been quiet for a few minutes.
					Those counts are never written to disk.
				</li>
				<li>
					The site keeps running totals of its traffic: requests per part of the site, page views
					per network, which RPC methods and MCP tools are called, tokens issued and event streams
					opened. The totals hold no address and no token, and are not published.
				</li>
				<li>
					Over the clearnet, requests pass through Cloudflare, which carries this site’s traffic
					and sees your address and what you ask for, as such a provider does. The onion address
					does not go through it.
				</li>
				<li>
					Every font, script and image on these pages is served by this site. No page asks another
					server for anything, and there is no analytics.
				</li>
			</ul>
		</section>

		<section class="card">
			<h2>Where the numbers come from</h2>
			<ul class="points">
				<li>
					The <span class="net">{networkName(net)}</span> pages show what one satd node answers. The
					site holds the node’s credentials and calls only methods from a fixed list:
					<code>{slot('methods', site.methods.join(', '))}</code>.
				</li>
				<li>
					All of them read. The last is the crawl’s snapshot, which the site asks for only in its
					keyed form, with no address in it.
				</li>
				<li>
					It asks on a timer and serves the last answer, so viewing a page never reaches the node.
				</li>
				<li>
					Some things you do are passed on to the node: calls made with a token (JSON-RPC, MCP and
					the event stream, each limited to a fixed list), a transaction you broadcast, a node you
					ask the site to check and an attestation you submit.
				</li>
				<li>
					The same answers are JSON under <code>/api/v1/</code>: <a href="{prefix}/api">the API</a>.
				</li>
			</ul>
		</section>
	</div>
</article>

<style>
	[data-named='yes'] .if-unnamed,
	[data-named='no'] .if-named,
	[data-contact='no'] .if-contact {
		display: none;
	}
	.card > p + p {
		margin-top: 0.5rem;
	}
</style>
