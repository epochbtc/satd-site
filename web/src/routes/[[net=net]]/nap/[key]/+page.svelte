<script>
	import { page } from '$app/state';
	import { building } from '$app/env';
	import { slot } from '#lib/slot.js';
	import { site, followNapKey } from '#lib/site.svelte.js';
	import { keySlots } from '#lib/nap.js';
	import { networkName } from '#lib/format.js';
	import NapNav from '#lib/NapNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	const keyName = $derived(building ? '' : (page.params.key ?? ''));
	const id = $derived(`${net}/${keyName}`);
	const view = $derived(site.napKey[id]);

	$effect(() => {
		if (keyName) return followNapKey(net, keyName);
	});

	const k = $derived(view ? keySlots(net, view) : undefined);
	// A key not asked for yet is loading, not unknown.
	const s = $derived(
		/** @type {Record<string, string | undefined>} */ (
			k
				? k.slots
				: building
					? {}
					: { nk_state: site.failed[`nap:${id}`] ? 'failed' : 'loading', nk_key: keyName }
		)
	);
	/** @param {string} n */
	const t = (n) => slot(n, s[n]);

	/** The values table's columns that carry a note. */
	const NOTES = [
		{ key: 'share', label: 'Share', note: 'Of the key’s weight: the coins stating any value for it.' },
		{
			key: 'coverage',
			label: 'Coverage',
			note: 'Of the UTXO set’s value at the tip, lost coins included.'
		},
		{
			key: 'top',
			label: 'Top 10, top 100',
			note: 'The share of the value’s weight in its 10 and 100 largest coins.'
		}
	];
	/** @param {string} key */
	const noteId = (key) => `key-note-${key}`;
	/** @param {string} key */
	const mark = (key) => NOTES.findIndex((n) => n.key === key) + 1;
</script>

<svelte:head>
	<title>{t('nk_key')}: node attestations on {name}</title>
	<meta
		name="description"
		content="One node-attestation key on Bitcoin {name}: each value’s weight and share, and who stands behind it by coin value, anchor age, coin age and script type."
	/>
</svelte:head>

<article
	class="flow"
	data-nk={t('nk_state')}
	data-nk-fresh={t('nk_fresh')}
	data-nk-values={t('nk_values')}
>
	<NapNav {net} current="key" />
	<p class="back"><a href="{prefix}/nap">All keys</a></p>
	<h1><code class="key">{t('nk_key')}</code></h1>

	<p class="if-none context">This node has not answered yet. The key appears here once it does.</p>
	<p class="if-unsupported context">
		This node has no attestation report: it is not a satd node, or one too old to make one.
	</p>
	<p class="if-off context">
		This node does not collect attestations, so it has no report (<a href="{prefix}/nap">why</a>).
	</p>
	<p class="if-loading context">Asking for this key.</p>
	<p class="if-failed context">This key could not be had just now. Reload the page to ask again.</p>
	<p class="if-unknown context">
		No attestation counts for this key on this node at block {t('nk_height')}. A key is listed once a
		coin holder’s statement for it counts; the <a href="{prefix}/nap">report</a> lists those that do.
	</p>
	<p class="if-stale context stale">
		The node did not answer the last request for its report. As of {t('nk_fetched')}:
	</p>

	<div class="if-ready flow">
		<p class="lede">
			<span class="num">{t('nk_weight')}</span> BTC in {t('nk_outpoints')} coins states a value for this
			key at block {t('nk_height')}: <span class="num">{t('nk_coverage')}</span> of the UTXO set.
		</p>
		<p class="context">
			Withdrawn: {t('nk_wd_weight')} BTC in {t('nk_wd_outpoints')} coins signed an empty value, which
			takes back an earlier one and is in no share. As of {t('nk_fetched')}.
		</p>

		<p class="if-withdrawn context">
			No coin states a value for this key now: every one that signed for it withdrew.
		</p>

		<section class="if-values" aria-labelledby="values">
			<h2 id="values">Values</h2>
			<p class="context">
				Heaviest first: {t('nk_shown')} of {t('nk_values')}. Keys and values are shown exactly as
				signed.
			</p>
			<div class="fit">
				<table class="values" aria-labelledby="values">
					<thead>
						<tr>
							<th scope="col">Value</th>
							<th scope="col" class="num">BTC</th>
							<th scope="col" class="num">Coins</th>
							{#each [['share', 'Share'], ['coverage', 'Coverage'], ['top', 'Top 10'], ['top', 'Top 100']] as [key, label] (label)}
								<th scope="col" class="share" aria-describedby={noteId(key)}
									><span title={NOTES[mark(key) - 1].note}>{label}</span>{#if label !== 'Top 100'}<a
											class="mark"
											href="#{noteId(key)}"
											aria-hidden="true"
											tabindex="-1">{mark(key)}</a
										>{/if}</th
								>
							{/each}
						</tr>
					</thead>
					<tbody>{@html slot('nap_value_rows', k?.rows)}</tbody>
				</table>
			</div>
			<ol class="notes">
				{#each NOTES as n (n.key)}
					<li id={noteId(n.key)} value={mark(n.key)}><span class="label">{n.label}:</span> {n.note}</li>
				{/each}
			</ol>
		</section>

		<section class="if-values" aria-labelledby="breakdowns">
			<h2 id="breakdowns">Who stands behind each value</h2>
			<div class="prose flow notes-prose">
				<p>
					Each breakdown lists every bucket, empty ones included, with its share of the value’s weight.
					They describe coins, not holders: one holder can spread across tiers, and many can share a
					custodian’s coin.
				</p>
				<ul>
					<li>
						<b>Anchor age</b>: blocks between the block the signature names and the tip. 2,016 blocks is
						about two weeks, 13,104 three months; at 26,208, about six months, an attestation goes stale.
					</li>
					<li>
						<b>Coin age</b>: blocks since the coin confirmed. 52,416 is about a year, 104,832 two years,
						262,080 five.
					</li>
				</ul>
			</div>
			<div class="breakdowns">{@html slot('nap_breakdowns', k?.breakdowns)}</div>
		</section>
	</div>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getnapreport</code></pre>
		<p>
			This page is one key of the report: the key’s entry under <code>keys</code>. Asked on each new
			block; the last answer is served to everyone.
		</p>
		<p>
			The same as JSON: <a href={t('nk_json')} rel="external"><code>{t('nk_json')}</code></a>.
		</p>
	</details>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
	}
	.stale {
		color: var(--warn);
	}
	.back {
		font-size: var(--step--1);
		margin: 0 0 0.5rem;
	}
	h1 .key {
		font-size: 0.75em;
		overflow-wrap: anywhere;
	}
	.lede {
		font-size: var(--step-1);
		line-height: 1.35;
	}
	.lede .num:first-child {
		color: var(--copper);
		font-weight: 700;
	}
	[data-nk] :is(
			.if-none,
			.if-unsupported,
			.if-off,
			.if-loading,
			.if-failed,
			.if-unknown,
			.if-ready,
			.if-stale
		) {
		display: none;
	}
	[data-nk='none'] .if-none,
	[data-nk='unsupported'] .if-unsupported,
	[data-nk='off'] .if-off,
	[data-nk='loading'] .if-loading,
	[data-nk='failed'] .if-failed,
	[data-nk='unknown'] .if-unknown,
	[data-nk='ready'] .if-ready,
	[data-nk-fresh='stale']:is([data-nk='ready'], [data-nk='unknown']) .if-stale {
		display: block;
	}
	[data-nk-values='0'] .if-values,
	[data-nk-values]:not([data-nk-values='0']) .if-withdrawn {
		display: none;
	}
	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	.fit {
		overflow-x: auto;
	}
	table {
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
	}
	.values {
		width: 100%;
	}
	table :global(th),
	table :global(td) {
		padding: 0.45rem 0.75rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	thead th,
	.breakdowns :global(thead th) {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
		white-space: nowrap;
	}
	table :global(th[scope='row']) {
		overflow-wrap: anywhere;
	}
	table :global(.num) {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
	}
	table :global(.share) {
		text-align: right;
		font-size: var(--step--1);
		color: var(--ink-soft);
		white-space: nowrap;
	}
	thead .num,
	thead .share,
	.breakdowns :global(thead .num),
	.breakdowns :global(thead .share) {
		color: var(--ink-faint);
	}
	.mark {
		font-size: 0.7em;
		vertical-align: super;
		line-height: 0;
		margin-left: 0.15em;
		color: var(--ink-faint);
		text-decoration: none;
	}
	.notes {
		margin: 0.75rem 0 0;
		padding-left: 1.25rem;
		font-size: var(--step--1);
		line-height: 1.5;
		color: var(--ink-faint);
	}
	.notes .label {
		color: var(--ink-soft);
	}
	.notes-prose {
		font-size: var(--step--1);
	}
	.notes-prose ul {
		margin: 0;
		padding-left: 1.25rem;
	}
	.notes-prose b {
		font-weight: 600;
		color: var(--ink);
	}
	.breakdowns :global(.value) {
		margin-top: 2rem;
	}
	.breakdowns :global(h3) {
		font-size: var(--step-0);
		font-weight: 600;
		margin: 0;
		overflow-wrap: anywhere;
	}
	.breakdowns :global(.sum),
	.breakdowns :global(.more) {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.25rem 0 0.75rem;
	}
	.breakdowns > :global(.more) {
		margin-top: 2rem;
	}
	.breakdowns :global(.tables) {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(15rem, 1fr));
		gap: 1.25rem 2rem;
	}
	.breakdowns :global(.bd) {
		width: 100%;
		font-size: var(--step--1);
	}
	.breakdowns :global(tr.empty th),
	.breakdowns :global(tr.empty td) {
		color: var(--ink-faint);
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
	/* On a phone the concentration gives up its columns. */
	@media (max-width: 40rem) {
		.values :global(td:nth-child(6)),
		.values :global(td:nth-child(7)),
		.values thead th:nth-child(6),
		.values thead th:nth-child(7) {
			display: none;
		}
	}
</style>
