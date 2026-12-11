<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followNap } from '#lib/site.svelte.js';
	import { napSlots } from '#lib/nap.js';
	import { networkName } from '#lib/format.js';
	import NapNav from '#lib/NapNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	const nap = $derived(site.nap[net]);
	const r = $derived(napSlots(net, nap, site.napPeers[net]));
	const s = $derived(/** @type {Record<string, string | undefined>} */ (r.slots));
	// Undefined until the app has the report: the keys the gateway wrote stay.
	const rows = $derived(nap ? r.rows : undefined);

	$effect(() => followNap(net));

	/** @param {string} n */
	const t = (n) => slot(n, s[n]);
</script>

<svelte:head>
	<title>Node attestations on {name}</title>
	<meta
		name="description"
		content="What Bitcoin {name} coin holders have signed with the keys of their coins, weighted by the coins behind each statement, as a satd node counts it."
	/>
</svelte:head>

<article
	data-nap={t('nap_state')}
	data-nap-fresh={t('nap_fresh')}
	data-peers={t('nap_peers_state')}
>
	<header class="pagehead">
		<div aria-live="polite">
			<h1 class="visually-hidden">Node attestations on {name}</h1>
			<div class="if-counted">
				<p class="count">{t('nap_counting')}</p>
				<p class="count-label">
					attestations count at block <span class="num">{t('nap_height')}</span>
					<span class="pill if-live">Live</span><span class="pill warn if-stale">Not updating</span>
				</p>
				<p class="snap">
					<span class="net">{name}</span>, <span class="nowrap">{t('nap_fetched')}</span>. One per coin
					and key. The node holds {t('nap_held')}, superseded ones included, and {t('nap_invalid')}
					with a bad signature.
				</p>
			</div>
			<div class="if-none">
				<p class="count word">No answer yet</p>
				<p class="count-label">The report appears once the node answers.</p>
			</div>
			<div class="if-unsupported">
				<p class="count word">No report here</p>
				<p class="count-label">This node makes no attestation report.</p>
			</div>
			<div class="if-off">
				<p class="count word">Not collecting</p>
				<p class="count-label">
					This node does not collect attestations (<code>-napaggregator=1</code> turns it on).
				</p>
			</div>
		</div>
		<NapNav {net} current="" />
	</header>

	<p class="lead">
		Coin holders sign statements with the keys of their coins. Each counts by the coin behind it, while
		the coin stays unspent. Nothing is locked or spent.
	</p>

	<section class="card if-empty" aria-labelledby="empty">
		<h2 id="empty">Nothing to count yet</h2>
		<p class="context">
			No statement counts on this node at block {t('nap_height')}. Attesting is opt-in: a holder signs
			with a coin’s key and publishes from a node of their own, and this node collects from the
			publishers it can reach.
		</p>
		<a class="btn primary" href="{prefix}/nap/attest">Attest with your coin</a>
	</section>

	<section class="if-ready" aria-labelledby="keys">
		<h2 id="keys">By key</h2>
		<p class="context">
			Heaviest first: {t('nap_shown')} of {t('nap_keys')} keys. Coverage is the key’s share of the
			{t('nap_utxo')} BTC in the UTXO set.
		</p>
		<div class="keys">{@html slot('nap_key_rows', rows)}</div>
	</section>

	<div class="grid2">
		<section class="card" aria-labelledby="peers">
			<h2 id="peers">
				Nodes serving attestations
				<a class="if-peers-ready" href="{prefix}/network/nodes?services=nap">List them</a>
			</h2>
			<p class="context if-peers-none">Needs the census’s hourly snapshots, which are not kept for {name}.</p>
			<div class="if-peers-ready">
				<p class="big">{t('nap_peers')}</p>
				<p class="context">
					of {t('nap_peers_total')} reachable nodes ({t('nap_peers_pct')}) advertise the NAP service
					flag, as of <span class="nowrap">{t('nap_peers_when')}</span>.
				</p>
			</div>
		</section>

		<section class="card" aria-labelledby="what">
			<h2 id="what">What NAP is</h2>
			<p class="context">
				The Node Attestation Protocol: a holder publishes a signed key and value (a view on a soft
				fork, on mempool policy, anything) and proves control of a coin by signing with its key. An
				empty value withdraws. An attestation names its coin, so it is public by design.
			</p>
			<p class="context">
				<a href="https://epochbtc.github.io/satd/nap.html">Operator Manual</a>,
				<a href="https://github.com/epochbtc/satd/blob/master/docs/nap/protocol.md">protocol</a>,
				<a href="{prefix}/nap/attest">how to attest</a>.
			</p>
		</section>

		<section class="card full if-answered" aria-labelledby="reading">
			<h2 id="reading">Reading it</h2>
			<dl class="terms three">
				<div>
					<dt>Coins, not holders</dt>
					<dd>
						One holder can sign with many coins, and many can share a custodian’s coin. Nothing says
						who holds a coin, and nothing caps a large one.
					</dd>
				</div>
				<div>
					<dt>Only those who took part</dt>
					<dd>
						Coins that signed nothing are in no share. Most of a key’s weight may still be a small
						part of the UTXO set.
					</dd>
				</div>
				<div>
					<dt>As signed</dt>
					<dd>Keys and values are shown exactly as signed. There is no namespace: anyone can sign any key.</dd>
				</div>
			</dl>
		</section>
	</div>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getnapreport</code></pre>
		<p>
			Asked on each new block. A satd node of your own with <code>-napaggregator=1</code> answers the
			same. As JSON: <a href="/api/v1/{net}/nap" rel="external"><code>/api/v1/{net}/nap</code></a>.
		</p>
	</details>
</article>

<style>
	.net {
		text-transform: capitalize;
	}
	.lead {
		color: var(--ink-2);
		max-width: 44em;
		margin-bottom: 16px;
	}
	/* The gateway sets data-nap; every variant is in the page and these show
	   the one that is true. */
	[data-nap] :is(.if-none, .if-unsupported, .if-off, .if-counted, .if-empty, .if-ready, .if-answered) {
		display: none;
	}
	[data-nap='none'] .if-none,
	[data-nap='unsupported'] .if-unsupported,
	[data-nap='off'] .if-off,
	[data-nap='empty'] :is(.if-counted, .if-empty, .if-answered),
	[data-nap='ready'] :is(.if-counted, .if-ready, .if-answered) {
		display: block;
	}
	[data-nap-fresh='stale'] .if-live,
	[data-nap-fresh]:not([data-nap-fresh='stale']) .if-stale {
		display: none;
	}
	[data-nap-fresh='stale'] .count {
		color: var(--ink-3);
	}
	[data-peers]:not([data-peers='none']) .if-peers-none,
	[data-peers]:not([data-peers='ready']) .if-peers-ready {
		display: none;
	}
	.if-empty .btn {
		margin-top: 4px;
	}
	.big {
		font: 600 2.75rem/1 var(--cond);
		font-variant-numeric: lining-nums tabular-nums;
	}
	.terms.three {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 8px 24px;
	}
	.terms.three dt {
		margin-top: 0;
	}

	/* The keys, written by the gateway: each a card. */
	.keys {
		display: grid;
		gap: 16px;
	}
	.keys :global(.key) {
		background: var(--surface);
		border: 1px solid var(--line);
		border-radius: var(--radius);
		padding: 18px;
		min-width: 0;
	}
	.keys :global(h3) {
		overflow-wrap: anywhere;
	}
	.keys :global(.sum),
	.keys :global(.more) {
		font-size: var(--small);
		color: var(--ink-2);
		margin: 4px 0 10px;
	}
	.keys :global(.more:last-child) {
		margin-bottom: 0;
	}
	.keys :global(table) {
		table-layout: fixed;
	}
	.keys :global(th[scope='row']) {
		overflow-wrap: anywhere;
	}
	.keys :global(th[scope='col']:first-child) {
		width: 35%;
	}
	.keys :global(.bar) {
		width: 22%;
	}
	@media (max-width: 760px) {
		.terms.three {
			grid-template-columns: minmax(0, 1fr);
		}
		.terms.three div + div {
			margin-top: 8px;
		}
	}
	/* On a phone the bar gives its room to the values. */
	@media (max-width: 30rem) {
		.keys :global(.bar) {
			display: none;
		}
		.keys :global(th[scope='col']:first-child) {
			width: auto;
		}
	}
</style>
