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
	class="flow"
	data-nap={t('nap_state')}
	data-nap-fresh={t('nap_fresh')}
	data-peers={t('nap_peers_state')}
>
	<NapNav {net} current="" />
	<h1>Node attestations on {name}</h1>
	<p class="context">
		Statements that coin holders signed with the keys of their coins, each weighted by the coin
		behind it. Nothing is locked or spent, and no node acts on them: they are a measurement, and
		they count only while the coin stays unspent.
	</p>

	<div class="state" aria-live="polite">
		<p class="if-none">This node has not answered yet. Its report appears here once it does.</p>
		<p class="if-unsupported">
			This node has no attestation report: it is not a satd node, or one too old to make one.
		</p>
		<p class="if-off">
			This node does not collect attestations, so it has no report to show. A satd node collects
			them with <code>-napaggregator=1</code>.
		</p>
		<p class="if-stale">The node did not answer the last request for its report.</p>

		<div class="if-counted headline">
			<p class="total">
				<span class="num">{t('nap_counting')}</span> attestations count at block
				<span class="num">{t('nap_height')}</span>
			</p>
			<p class="when">
				One per coin and key. The node holds {t('nap_held')}, superseded ones it keeps for a reorg
				included, and {t('nap_invalid')} whose signature fails. As of
				<span class="nowrap">{t('nap_fetched')}</span>.
			</p>
		</div>
	</div>

	<section class="if-empty" aria-labelledby="empty">
		<h2 id="empty">Nothing to count yet</h2>
		<div class="prose flow">
			<p>
				No coin holder’s statement counts on this node at block {t('nap_height')}. That is not an
				error. Attesting is opt-in: a holder signs a statement with the key of a coin and hands it to
				a node of their own, which publishes it to any peer that asks. This node asks the publishers
				it can reach, keeps what verifies, and reports on it here.
			</p>
			<p>
				So the report stays empty until someone publishes, and until this node has reached them. An
				attestation also needs a coin that has been still long enough, and stops counting when the
				coin is spent or its anchor is more than about six months old.
			</p>
			<p><a href="{prefix}/nap/attest">How to attest</a>.</p>
		</div>
	</section>

	<section class="if-ready" aria-labelledby="keys">
		<h2 id="keys">By key</h2>
		<p class="context">
			Heaviest first: {t('nap_shown')} of {t('nap_keys')} keys. A key’s weight is the value of the coins
			stating a value for it; each value’s share is of that weight. The UTXO set holds
			{t('nap_utxo')} BTC, lost coins included, and coverage is the key’s share of it. Each key’s page
			breaks its values down.
		</p>
		<div class="keys">{@html slot('nap_key_rows', rows)}</div>
	</section>

	<section class="if-answered" aria-labelledby="reading">
		<h2 id="reading">Reading it</h2>
		<dl class="prose">
			<dt>Coins, not holders</dt>
			<dd>
				A coin is one outpoint. One holder can sign with many coins, and many holders can share a
				custodian’s coin. Nothing here says who holds a coin, and nothing caps a large one: splitting
				a coin would defeat a cap.
			</dd>
			<dt>Those who took part</dt>
			<dd>
				Coins that signed nothing are in no share. A value with most of a key’s weight may still
				cover a small part of the UTXO set.
			</dd>
			<dt>As signed</dt>
			<dd>
				Keys and values are shown exactly as signed, with no grouping of spellings. There is no
				namespace: anyone can sign any key.
			</dd>
		</dl>
	</section>

	<section aria-labelledby="peers">
		<h2 id="peers">Nodes serving attestations</h2>
		<p class="if-peers-none context">
			Counting them needs the crawl’s hourly snapshots, which this site does not keep for {name}.
		</p>
		<p class="if-peers-ready">
			<span class="num">{t('nap_peers')}</span> of the {t('nap_peers_total')} reachable nodes in
			the latest snapshot ({t('nap_peers_pct')}) advertise the NAP service flag, as of
			<span class="nowrap">{t('nap_peers_when')}</span>: <a href="{prefix}/network/nodes?services=nap"
				>the list</a
			>. These are the publishers an aggregator can collect from.
		</p>
	</section>

	<section aria-labelledby="what">
		<h2 id="what">What NAP is</h2>
		<div class="prose flow">
			<p>
				The Node Attestation Protocol lets a holder publish a signed statement as a key and a value:
				a view on a soft fork’s activation method, on mempool policy, or anything else. The holder
				proves control of a coin by signing with the key or script that locks it, and the statement
				weighs what the coin holds. An empty value withdraws an earlier one.
			</p>
			<p>
				It measures statements authorised by the scripts controlling the coins that took part. It
				does not establish who owns those coins, and says nothing about holders who did not take
				part. An attestation names its coin, so it is public by design.
			</p>
			<p>
				Read the <a href="https://epochbtc.github.io/satd/nap.html">Operator Manual’s chapter</a> or
				the <a href="https://github.com/epochbtc/satd/blob/master/docs/nap/protocol.md">protocol</a>;
				<a href="{prefix}/nap/attest">attest with a coin of your own</a>.
			</p>
		</div>
	</section>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getnapreport</code></pre>
		<p>
			Asked on each new block, and once a minute in between while collection changes the set; the
			last answer is served to everyone. A satd node of your own with
			<code>-napaggregator=1</code> answers the same about what it has collected. The count of nodes
			serving attestations is from the service flags in the crawl’s hourly snapshot
			(<code>{cli} dumpcrawlsnapshot</code>).
		</p>
		<p>
			The same as JSON: <a href="/api/v1/{net}/nap" rel="external"><code>/api/v1/{net}/nap</code></a>.
		</p>
	</details>
</article>

<style>
	.state p {
		margin: 0;
	}
	.state > p {
		font-size: var(--step-1);
		line-height: 1.35;
	}
	.headline .total {
		font-size: var(--step-2);
		line-height: 1.2;
		letter-spacing: -0.01em;
	}
	.headline .total .num:first-child {
		color: var(--copper);
		font-weight: 700;
	}
	.headline .when {
		margin-top: 0.5rem;
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.nowrap {
		white-space: nowrap;
	}
	.if-stale {
		color: var(--warn);
		margin-bottom: 0.75rem;
	}

	/* The gateway sets data-nap; every sentence is in the page and these
	   show the one that is true. */
	[data-nap] :is(.if-none, .if-unsupported, .if-off, .if-counted, .if-empty, .if-ready, .if-answered),
	[data-nap] .if-stale {
		display: none;
	}
	[data-nap='none'] .if-none,
	[data-nap='unsupported'] .if-unsupported,
	[data-nap='off'] .if-off,
	[data-nap='empty'] :is(.if-counted, .if-empty, .if-answered),
	[data-nap='ready'] :is(.if-counted, .if-ready, .if-answered),
	[data-nap-fresh='stale']:not([data-nap='none']) .if-stale {
		display: block;
	}
	[data-nap-fresh='stale'] .headline .num {
		color: var(--ink-faint);
	}
	[data-peers]:not([data-peers='none']) .if-peers-none,
	[data-peers]:not([data-peers='ready']) .if-peers-ready {
		display: none;
	}

	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 1rem;
	}
	dl {
		margin: 0;
	}
	dt {
		font-weight: 600;
		color: var(--ink);
		margin-top: 1rem;
	}
	dd {
		margin: 0.25rem 0 0;
	}

	.keys :global(.key) {
		margin-top: 2rem;
	}
	.keys :global(h3) {
		font-size: var(--step-0);
		font-weight: 600;
		margin: 0;
		overflow-wrap: anywhere;
	}
	.keys :global(.sum),
	.keys :global(.more) {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.25rem 0 0.5rem;
	}
	.keys > :global(.more) {
		margin-top: 2rem;
	}
	.keys :global(table) {
		width: 100%;
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
		table-layout: fixed;
	}
	.keys :global(th),
	.keys :global(td) {
		padding: 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		border-bottom: 1px solid var(--line);
		font-weight: 400;
	}
	.keys :global(thead th) {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	.keys :global(th[scope='row']) {
		padding-right: 0.75rem;
		overflow-wrap: anywhere;
	}
	.keys :global(th[scope='col']:first-child) {
		width: 35%;
	}
	.keys :global(.num) {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
		padding-right: 0.75rem;
	}
	.keys :global(thead .num) {
		color: var(--ink-faint);
	}
	.keys :global(.share) {
		text-align: right;
		font-size: var(--step--1);
		color: var(--ink-soft);
		white-space: nowrap;
		width: 4.5rem;
		padding-right: 1rem;
	}
	.keys :global(.bar) {
		width: 22%;
		vertical-align: middle;
	}
	.keys :global(.bar svg) {
		display: block;
		overflow: visible;
	}
	.keys :global(.track) {
		fill: var(--line);
	}
	.keys :global(.fill) {
		fill: var(--slate);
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
	.asked p + p {
		margin-top: 0.5rem;
	}
	.asked pre {
		margin: 0.75rem 0;
		padding: 0.75rem 1rem;
		background: var(--panel);
		border-left: 2px solid var(--line);
		color: var(--ink);
	}
	.asked code {
		overflow-wrap: anywhere;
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
