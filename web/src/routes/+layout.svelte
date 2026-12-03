<script>
	import '#lib/style.css';
	import { page } from '$app/state';
	import { networkName } from '#lib/format.js';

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
</script>

<div class="page">
	<header class="masthead">
		<div class="sections">
			<a class="wordmark" href={href(net, '')} aria-label="satd">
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
			</a>
			<nav aria-label="Sections">
				<a
					href={href(net, '/network')}
					aria-current={within.startsWith('/network') ? 'page' : undefined}>Network</a
				>
				<a href={href(net, '/nap')} aria-current={within.startsWith('/nap') ? 'page' : undefined}
					>Attestations</a
				>
				<a href={href(net, '/mcp')} aria-current={within.startsWith('/mcp') ? 'page' : undefined}
					>MCP</a
				>
			</nav>
		</div>
		<!-- Every network is in the page; the gateway's data-served on <html>
		     shows the ones it serves. -->
		<nav class="networks" aria-label="Network">
			{#each NETWORKS as n (n)}
				<a data-net={n} href={href(n, within)} aria-current={n === net ? 'page' : undefined}
					>{networkName(n)}</a
				>
			{/each}
		</nav>
	</header>

	<main>
		{@render children()}
	</main>

	<footer class="colophon">
		<p>
			Served by a <a href="https://github.com/epochbtc/satd">satd</a> node through
			<a href="https://github.com/epochbtc/satd-site">satd-site</a>, whose code anyone can run beside
			their own node.
		</p>
		<ul>
			<li><a href="https://epochbtc.github.io/satd/">Operator Manual</a></li>
			<li><a href="https://github.com/epochbtc/satd/releases">Releases</a></li>
			<li><a href={href(net, '/api')}>API</a></li>
			<li><a href={href(net, '/about')}>About this site</a></li>
		</ul>
	</footer>
</div>

<style>
	.masthead {
		display: flex;
		align-items: center;
		justify-content: space-between;
		flex-wrap: wrap;
		gap: 0.5rem 1rem;
		padding: 1.5rem 0 3rem;
	}
	.sections {
		display: flex;
		align-items: center;
		gap: 1.25rem;
	}
	.sections nav {
		display: flex;
		gap: 1rem;
	}
	.sections nav a {
		color: var(--ink-soft);
		text-decoration: none;
	}
	.sections nav a[aria-current='page'] {
		color: var(--ink);
		text-decoration: underline;
		text-decoration-color: var(--copper);
		text-decoration-thickness: 2px;
		text-underline-offset: 0.35em;
	}
	.wordmark {
		display: block;
		align-self: center;
		text-decoration: none;
	}
	.wordmark svg {
		display: block;
		/* The lockup is 944 by 286: about 33.5 by 2rem. */
		height: 2rem;
		width: auto;
	}
	.networks {
		display: flex;
		gap: 1rem;
		font-size: var(--step--1);
	}
	.networks a {
		display: none;
		color: var(--ink-faint);
		text-decoration: none;
	}
	.networks a[aria-current='page'] {
		color: var(--ink);
		text-decoration: underline;
		text-decoration-color: var(--copper);
		text-decoration-thickness: 2px;
		text-underline-offset: 0.35em;
	}
	:global(html[data-served~='main']) .networks a[data-net='main'],
	:global(html[data-served~='signet']) .networks a[data-net='signet'],
	:global(html[data-served~='testnet4']) .networks a[data-net='testnet4'],
	:global(html[data-served~='testnet5']) .networks a[data-net='testnet5'],
	:global(html[data-served~='regtest']) .networks a[data-net='regtest'] {
		display: inline;
	}
	/* One network served: nothing to switch between. */
	:global(html[data-served='main']) .networks,
	:global(html[data-served='signet']) .networks,
	:global(html[data-served='testnet4']) .networks,
	:global(html[data-served='testnet5']) .networks,
	:global(html[data-served='regtest']) .networks {
		display: none;
	}

	.colophon {
		margin-top: 5rem;
		padding: 1.5rem 0 2.5rem;
		border-top: 1px solid var(--line);
		font-size: var(--step--1);
		color: var(--ink-faint);
	}
	.colophon ul {
		list-style: none;
		padding: 0;
		margin: 0.75rem 0 0;
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1.25rem;
	}
</style>
