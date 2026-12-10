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

<article data-nk={t('nk_state')} data-nk-fresh={t('nk_fresh')} data-nk-values={t('nk_values')}>
	<header class="pagehead">
		<div>
			<p class="back"><a href="{prefix}/nap">All keys</a></p>
			<h1><code class="key">{t('nk_key')}</code></h1>
		</div>
		<NapNav {net} current="key" />
	</header>

	<p class="notice if-none">The node has not answered yet.</p>
	<p class="notice if-unsupported">This node makes no attestation report.</p>
	<p class="notice if-off">
		This node does not collect attestations (<a href="{prefix}/nap">why</a>).
	</p>
	<p class="notice if-loading">Loading this key.</p>
	<p class="notice if-failed">This key did not load. Reload the page to try again.</p>
	<p class="notice if-unknown">
		No attestation counts for this key at block {t('nk_height')}. The
		<a href="{prefix}/nap">report</a> lists the keys that do.
	</p>
	<p class="stale-line if-stale">The node did not answer the last request. As of {t('nk_fetched')}:</p>

	<div class="if-ready">
		<dl class="kpis">
			<div><dd>{t('nk_weight')}</dd><dt>BTC states a value</dt></div>
			<div><dd>{t('nk_outpoints')}</dd><dt>coins, at block {t('nk_height')}</dt></div>
			<div><dd>{t('nk_coverage')}</dd><dt>of the UTXO set</dt></div>
			<div><dd>{t('nk_wd_weight')}</dd><dt>BTC withdrawn, in {t('nk_wd_outpoints')} coins</dt></div>
		</dl>
		<p class="note">
			A withdrawal is an empty value: it takes back an earlier one and is in no share. As of
			{t('nk_fetched')}.
		</p>

		<p class="notice if-withdrawn">No coin states a value for this key now: every signer withdrew.</p>

		<div class="stack">
			<section class="card if-values" aria-labelledby="values">
				<h2 id="values">Values <em>heaviest first: {t('nk_shown')} of {t('nk_values')}, exactly as signed</em></h2>
				<div class="fit">
				<table class="values" aria-labelledby="values">
					<thead>
						<tr>
							<th scope="col">Value</th>
							<th scope="col" class="num">BTC</th>
							<th scope="col" class="num">Coins</th>
							{#each [['share', 'Share'], ['coverage', 'Coverage'], ['top', 'Top 10'], ['top', 'Top 100']] as [key, label] (label)}
								<th scope="col" class="share" aria-describedby={noteId(key)}
									><span title={NOTES[mark(key) - 1].note}>{label}</span>{#if label !== 'Top 100'}<span class="mark" aria-hidden="true">{mark(key)}</span>{/if}</th
								>
							{/each}
						</tr>
					</thead>
					<tbody>{@html slot('nap_value_rows', k?.rows)}</tbody>
				</table>
			</div>
				<details class="more">
					<summary>What the columns mean</summary>
					<ol class="notes">
						{#each NOTES as n (n.key)}
							<li id={noteId(n.key)} value={mark(n.key)}><span class="label">{n.label}:</span> {n.note}</li>
						{/each}
					</ol>
				</details>
			</section>

			<section class="if-values" aria-labelledby="breakdowns">
				<h2 id="breakdowns">Who stands behind each value</h2>
				<p class="context">Every bucket, with its share of the value’s weight. Coins, not holders.</p>
				<details class="more">
					<summary>What the ages mean</summary>
					<ul class="notes">
						<li>
							<span class="label">Anchor age:</span> blocks between the block the signature names and
							the tip. 2,016 is about two weeks, 13,104 three months; at 26,208, about six months, an
							attestation goes stale.
						</li>
						<li>
							<span class="label">Coin age:</span> blocks since the coin confirmed. 52,416 is about a
							year, 104,832 two years, 262,080 five.
						</li>
					</ul>
				</details>
				<div class="breakdowns">{@html slot('nap_breakdowns', k?.breakdowns)}</div>
			</section>
		</div>
	</div>

	<details class="asked">
		<summary>What the node was asked</summary>
		<pre><code>{cli} getnapreport</code></pre>
		<p>
			One key of the report, asked on each new block. As JSON:
			<a href={t('nk_json')} rel="external"><code>{t('nk_json')}</code></a>.
		</p>
	</details>
</article>

<style>
	h1 .key {
		font-size: 0.7em;
		font-weight: 500;
		letter-spacing: 0;
		overflow-wrap: anywhere;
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
	.stale-line {
		margin-bottom: 8px;
	}
	.kpis dd {
		font-size: 1.5rem;
	}
	thead th,
	.breakdowns :global(thead th) {
		white-space: nowrap;
	}
	table :global(th[scope='row']) {
		overflow-wrap: anywhere;
	}
	.values :global(.share) {
		width: auto;
	}
	.breakdowns {
		display: grid;
		gap: 16px;
		margin-top: 12px;
	}
	.breakdowns :global(.value) {
		background: var(--surface);
		border: 1px solid var(--line);
		border-radius: var(--radius);
		padding: 18px;
		min-width: 0;
	}
	.breakdowns :global(h3) {
		overflow-wrap: anywhere;
	}
	.breakdowns :global(.sum),
	.breakdowns :global(.more) {
		font-size: var(--small);
		color: var(--ink-2);
		margin: 4px 0 12px;
	}
	.breakdowns :global(.tables) {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(15rem, 1fr));
		gap: 20px 32px;
	}
	.breakdowns :global(.bd .share) {
		width: auto;
	}
	.breakdowns :global(tr.empty th),
	.breakdowns :global(tr.empty td) {
		color: var(--ink-3);
		font-weight: 400;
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
