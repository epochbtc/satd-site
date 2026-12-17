<script>
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';
	import Endpoint from '#lib/Endpoint.svelte';

	const address = $derived(slot('donate_address', site.donateAddress ?? undefined));
</script>

<svelte:head>
	<title>Donate to this satd site</title>
	<meta name="description" content="Where to send a donation toward running this satd site, and what one pays for." />
</svelte:head>

<article>
	<header class="pagehead">
		<div>
			<h1>Donate</h1>
			<p class="snap">Toward the cost of running this site.</p>
		</div>
	</header>

	<!-- data-donate on <html> (the gateway's has_donate) shows one of the
	     two, script on or off. -->
	<div class="stack">
		<section class="card if-donate">
			<h2>Address</h2>
			<p>
				A Bitcoin mainnet address, the same whichever network you are looking at. Send mainnet
				bitcoin only.
			</p>
			<div class="give">
				<Endpoint label="Bitcoin address (mainnet)" text={address} wrap />
				<p>
					<!-- rel="external": the link is built from a marker, so the
					     prerender crawl must not follow it. -->
					<a href="bitcoin:{address}" rel="external noopener noreferrer">Open in a wallet</a>
				</p>
			</div>
		</section>

		<section class="card if-donate">
			<h2>What a donation pays for</h2>
			<ul class="points">
				<li>Running this site’s server, its bandwidth, and the nodes behind it.</li>
				<li>
					A donation buys nothing: no higher limits, no listing, no support and no say in what
					the site does.
				</li>
				<li>Donations are not refunded.</li>
			</ul>
		</section>

		<section class="card if-no-donate">
			<p>This site does not take donations.</p>
		</section>
	</div>
</article>

<style>
	:global(html:not([data-donate='yes'])) .if-donate,
	:global(html:not([data-donate='no'])) .if-no-donate {
		display: none;
	}
	.give {
		display: grid;
		gap: 0.75rem;
		margin-top: 0.75rem;
	}
</style>
