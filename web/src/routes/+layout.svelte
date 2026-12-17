<script>
	import '#lib/style.css';
	import { page } from '$app/state';
	import { networkName } from '#lib/format.js';
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';

	let { children } = $props();

	const NETWORKS = ['main', 'signet', 'testnet4', 'testnet5', 'regtest'];
	const net = $derived(page.params.net ?? 'main');
	/** The page within its network: '' for the network's home, '/about' and so on. */
	const within = $derived.by(() => {
		const path = net === 'main' ? page.url.pathname : page.url.pathname.slice(net.length + 1);
		return path === '/' ? '' : path;
	});
	/** @param {string} network @param {string} path */
	const href = (network, path) => (network === 'main' ? '' : `/${network}`) + path || '/';

	/** The site's sections: a path within the network, and its name. */
	const SECTIONS = [
		['', 'Connect'],
		['/network', 'Network census'],
		['/nap', 'Attestations'],
		['/mcp', 'MCP'],
		['/api', 'API']
	];
	/** @param {string} path */
	const on = (path) => (path === '' ? within === '' : within === path || within.startsWith(`${path}/`));
</script>

<div class="page">
	<header class="top">
		<div class="wrap">
			<a class="brand" href={href(net, '')} aria-label="satd public node: home">
				<!-- The satd lockup (mark and wordmark). The orange half keeps the
				     brand colour; the rest follows --brand-ink, light or dark. -->
				<svg viewBox="168 113 944 286" aria-hidden="true" focusable="false">
					<g transform="translate(256 256) scale(.72) translate(-256 -256)">
						<g fill="none" stroke-width="60" stroke-linecap="butt">
							<path d="M334 224 L334 180 A78 78 0 1 0 256 258" stroke="var(--brand-orange)" />
							<path d="M178 288 L178 332 A78 78 0 1 0 256 254" stroke="var(--brand-ink)" />
						</g>
					</g>
					<g fill="var(--brand-ink)">
						<path d="M483.1 365.0Q462.7 365.0 447.4 358.55Q432.1 352.1 423.55 340.70000000000005Q415.0 329.3 415.0 314.0H460.0Q460.0 321.2 466.45 325.54999999999995Q472.9 329.9 483.1 329.9H496.3Q508.6 329.9 515.05 325.4Q521.5 320.9 521.5 312.8Q521.5 305.3 515.8 301.25Q510.1 297.2 498.1 295.7L478.9 293.3Q448.0 289.4 433.9 278.29999999999995Q419.8 267.2 419.8 244.4Q419.8 220.4 436.3 207.2Q452.8 194.0 484.6 194.0H496.0Q526.3 194.0 544.3 207.2Q562.3 220.4 562.3 242.60000000000002H517.3Q517.3 236.60000000000002 511.45 232.85000000000002Q505.6 229.1 496.0 229.1H484.6Q473.5 229.1 468.4 232.85000000000002Q463.3 236.60000000000002 463.3 244.10000000000002Q463.3 251.0 467.95000000000005 254.6Q472.6 258.2 482.8 259.7L503.5 262.4Q534.7 266.3 549.85 278.0Q565.0 289.7 565.0 312.8Q565.0 338.0 547.6 351.5Q530.2 365.0 496.3 365.0Z" />
						<path d="M642.7 365.0Q617.8 365.0 603.25 351.5Q588.7 338.0 588.7 314.9Q588.7 290.0 605.95 276.65Q623.2 263.3 655.6 263.3H689.8V251.0Q689.8 241.4 683.05 235.7Q676.3 230.0 664.9 230.0Q654.4 230.0 647.5 234.8Q640.6 239.60000000000002 639.1 248.0H595.6Q598.3 223.1 617.3499999999999 208.55Q636.4 194.0 666.4 194.0Q697.9 194.0 716.3499999999999 209.45Q734.8 224.9 734.8 251.0V362.0H691.3V335.0H690.4Q687.7 346.4 678.4 353.9Q664.9 365.0 642.7 365.0ZM659.5 332.0Q672.7 332.0 681.25 324.95Q689.8 317.9 689.8 306.5V288.8H656.5Q646.3 288.8 640.0 294.65Q633.7 300.5 633.7 310.1Q633.7 320.3 640.6 326.15Q647.5 332.0 659.5 332.0Z" />
						<path d="M856.0 362.0Q830.8 362.0 816.4 347.6Q802.0 333.2 802.0 308.0V237.5H758.5V197.0H802.0V150.5H847.0V197.0H908.5V237.5H847.0V308.0Q847.0 321.5 860.5 321.5H905.5V362.0Z" />
						<path d="M994.9 365.0Q970.0 365.0 955.0 347.6Q940.0 330.2 940.0 300.5V258.5Q940.0 229.1 955.0 211.55Q970.0 194.0 994.9 194.0Q1015.3 194.0 1027.0 205.70000000000002Q1035.7 214.70000000000002 1037.8 228.5H1038.7L1037.2 188.0V143.0H1082.2V362.0H1038.7V330.5H1037.8Q1035.7 344.3 1027.0 353.0Q1015.3 365.0 994.9 365.0ZM1011.1 326.0Q1023.4 326.0 1030.3 318.95Q1037.2 311.9 1037.2 299.0V260.0Q1037.2 247.10000000000002 1030.3 240.05Q1023.4 233.0 1011.1 233.0Q998.5 233.0 991.75 240.05Q985.0 247.10000000000002 985.0 260.0V299.0Q985.0 311.9 991.75 318.95Q998.5 326.0 1011.1 326.0Z" />
					</g>
				</svg>
				<span>public node</span>
			</a>
			<nav class="nav" aria-label="Site">
				{#each SECTIONS as [path, label] (path)}
					<a href={href(net, path)} aria-current={on(path) ? 'page' : undefined}>{label}</a>
				{/each}
			</nav>
			<div class="end">
				<!-- data-donate on <html> hides the badge where the gateway has no
				     donation address, script on or off. -->
				<a class="donate if-donate" href={href(net, '/donate')}
					aria-current={on('/donate') ? 'page' : undefined}>Donate</a
				>
				<!-- Every network is in the page; the gateway's data-served on <html>
				     shows the ones it serves. -->
				<nav class="nets" aria-label="Network">
				{#each NETWORKS as n (n)}
					<a data-net={n} href={href(n, within)} aria-current={n === net ? 'page' : undefined}
						>{networkName(n)}</a
					>
				{/each}
				</nav>
			</div>
		</div>
	</header>

	<main class="wrap">
		{@render children()}
	</main>

	<footer class="wrap">
		<div>
			<span>Served by a <a href="https://github.com/epochbtc/satd">satd</a> node</span>
			<a href="https://epochbtc.github.io/satd/">Operator Manual</a>
			<a href="https://github.com/epochbtc/satd-site">Source</a>
			<a href={href(net, '/about')}>About and privacy</a>
			<!-- data-donate on <html> hides the link where the gateway has no
			     donation address, script on or off. -->
			<a class="if-donate" href={href(net, '/donate')}>Donate</a>
			<!-- The site's onion, where the gateway has one: data-onion on <html>
			     hides the line without, script on or off. -->
			<span class="if-onion"
				>Also on Tor: <a class="onion" href="http://{slot('site_onion', site.onion ?? undefined)}/"
					>{slot('site_onion', site.onion ?? undefined)}</a
				></span
			>
		</div>
	</footer>
</div>

<style>
	.page {
		min-height: 100vh;
		display: flex;
		flex-direction: column;
	}
	main {
		flex: 1;
		width: 100%;
	}
	.top {
		background: var(--surface);
		border-bottom: 1px solid var(--line);
	}
	.top .wrap {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px 24px;
		padding-block: 12px;
	}
	.brand {
		display: flex;
		align-items: center;
		gap: 8px;
		text-decoration: none;
		font: 600 1.125rem/1 var(--cond);
		color: var(--ink-2);
		letter-spacing: 0.01em;
		white-space: nowrap;
	}
	.brand svg {
		display: block;
		/* The lockup is 944 by 286. */
		height: 1.625rem;
		width: auto;
	}
	.nav {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 18px;
		flex: 1;
	}
	.nav a {
		text-decoration: none;
		color: var(--ink-2);
		font-weight: 500;
		font-size: 0.9375rem;
		padding-block: 4px;
		border-bottom: 2px solid transparent;
		white-space: nowrap;
	}
	.nav a:hover {
		color: var(--ink);
	}
	.nav a[aria-current='page'] {
		color: var(--ink);
		border-color: var(--accent);
	}
	.end {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.donate {
		font: 600 var(--tiny) / 1.3 var(--sans);
		padding: 5px 12px;
		border: 1px solid var(--brand-orange);
		border-radius: 999px;
		color: var(--ink);
		text-decoration: none;
		white-space: nowrap;
	}
	.donate:hover,
	.donate[aria-current='page'] {
		background: color-mix(in srgb, var(--brand-orange) 18%, transparent);
	}
	.nets {
		display: flex;
		border: 1px solid var(--line);
		border-radius: 6px;
		overflow: hidden;
	}
	.nets a {
		display: none;
		font: 500 var(--tiny) / 1.3 var(--sans);
		padding: 5px 10px;
		color: var(--ink-2);
		text-decoration: none;
		text-transform: capitalize;
	}
	.nets a:hover {
		color: var(--ink);
	}
	.nets a[aria-current='page'] {
		background: var(--ink);
		color: var(--bg);
	}
	.nets a:focus-visible {
		outline-offset: -2px;
	}
	:global(html[data-served~='main']) .nets a[data-net='main'],
	:global(html[data-served~='signet']) .nets a[data-net='signet'],
	:global(html[data-served~='testnet4']) .nets a[data-net='testnet4'],
	:global(html[data-served~='testnet5']) .nets a[data-net='testnet5'],
	:global(html[data-served~='regtest']) .nets a[data-net='regtest'] {
		display: block;
	}
	/* One network served: nothing to switch between. */
	:global(html[data-served='main']) .nets,
	:global(html[data-served='signet']) .nets,
	:global(html[data-served='testnet4']) .nets,
	:global(html[data-served='testnet5']) .nets,
	:global(html[data-served='regtest']) .nets {
		display: none;
	}

	footer {
		width: 100%;
	}
	footer div {
		display: flex;
		flex-wrap: wrap;
		gap: 8px 20px;
		padding-block: 24px 40px;
		margin-top: 40px;
		border-top: 1px solid var(--line);
		font-size: var(--small);
		color: var(--ink-3);
	}
	footer a {
		color: var(--ink-2);
	}
	footer .onion {
		font-family: var(--mono);
		overflow-wrap: anywhere;
	}
	:global(html:not([data-onion='yes'])) .if-onion,
	:global(html:not([data-donate='yes'])) .if-donate {
		display: none;
	}

	@media (max-width: 760px) {
		/* The sections on a line of their own, under the name and the networks. */
		.nav {
			order: 3;
			flex: 1 0 100%;
			gap: 2px 16px;
		}
		.end {
			margin-left: auto;
		}
	}
</style>
