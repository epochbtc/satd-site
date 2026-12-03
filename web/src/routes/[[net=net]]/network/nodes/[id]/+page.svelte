<script>
	import { page } from '$app/state';
	import { building } from '$app/env';
	import { slot } from '#lib/slot.js';
	import { site, fetchNode } from '#lib/site.svelte.js';
	import { nodeSlots, nodeHistory, listPath } from '#lib/nodes.js';
	import { networkName } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const id = $derived(building ? '' : (page.params.id ?? ''));
	const key = $derived(`${net}/${id}`);
	const view = $derived(site.node[key]);
	const kept = $derived(site.history.kept[net]);

	$effect(() => {
		if (id && !(key in site.node)) fetchNode(net, id);
	});

	// A node not asked for yet is loading, not unknown.
	const s = $derived(
		/** @type {Record<string, string | undefined>} */ (
			view === undefined && !building
				? { nd_state: site.failed[key] ? 'failed' : 'loading' }
				: nodeSlots(kept, view)
		)
	);
	/** @param {string} n */
	const t = (n) => slot(n, s[n]);
	// Undefined until the node is known: what the gateway wrote stays.
	const history = $derived(view ? nodeHistory(view) : undefined);
	const json = $derived(`/api/v1/${net}/network/nodes/${t('nd_id')}`);

	/** The node's fields, as its row in the snapshot has them. */
	const FIELDS = [
		['nd_network', 'Network'],
		['nd_port', 'Port'],
		['nd_ua', 'User agent', 'Name and version: a comment in parentheses is not kept.'],
		['nd_version', 'Protocol version'],
		['nd_height', 'Height', 'The block height it reported when it was reached.'],
		[
			'nd_services',
			'Services',
			'The service flags it sets that this site names: network, bloom, witness, filters (compact block filters), limited (a pruned node), v2 (BIP 324), NAP (serves node attestations).'
		],
		['nd_transport', 'Transport'],
		['nd_v2adv', 'Advertises v2'],
		[
			'nd_impl',
			'Implementation',
			'Told apart by how it behaves, with how sure the crawl is: high, or low when only the version message matched.'
		],
		['nd_asn', 'Autonomous system', 'Other when fewer nodes than the snapshot’s minimum share it.'],
		['nd_last_seen', 'Last seen', 'How long before the snapshot was taken it last answered.']
	];
	const noted = FIELDS.filter((f) => f[2]);
	/** @param {string} k */
	const mark = (k) => noted.findIndex((f) => f[0] === k) + 1;
	/** @param {string} k */
	const noteId = (k) => `node-note-${k}`;

	const HISTORY_NOTES = [
		{
			key: 'snapshots',
			label: 'Snapshots',
			note: 'The kept snapshots the stretch spans. Older snapshots are kept one a day, so a stretch past a week counts days, not hours.'
		},
		{
			key: 'height',
			label: 'Height',
			note: 'As it reported in the last snapshot of the stretch.'
		}
	];
</script>

<svelte:head>
	<title>Node {t('nd_id')} on {name}</title>
	<meta
		name="description"
		content="One reachable Bitcoin {name} node, by its keyed ID: its fields in the latest snapshot and its history across the kept ones."
	/>
</svelte:head>

<article class="flow" data-nd={t('nd_state')}>
	<SurveyNav {net} current="nodes" />
	<p class="back"><a href={listPath(net)}>All nodes</a></p>
	<h1>Node <span class="id">{t('nd_id')}</span></h1>

	<p class="if-none context">
		This site does not keep the crawl’s hourly snapshots for {name}, so it has no nodes to show.
	</p>
	<p class="if-loading context">Asking for this node.</p>
	<p class="if-failed context">This node could not be had just now. Reload the page to ask again.</p>
	<p class="if-unknown context">
		No snapshot this site keeps lists this node. An ID is a node’s only in this site’s snapshots;
		find one in <a href={listPath(net)}>the list</a>.
	</p>

	<div class="if-known">
		<p class="if-gone context">
			Not in the latest snapshot ({t('nd_when')}). Last listed {t('nd_last_in')}; the fields below are
			from then.
		</p>
		<table class="fields" aria-label="This node">
			<tbody>
				{#each FIELDS as [k, label, note] (k)}
					<tr>
						<th scope="row" aria-describedby={note ? noteId(k) : undefined}
							>{#if note}<span title={note}>{label}</span><a
									class="mark"
									href="#{noteId(k)}"
									aria-hidden="true"
									tabindex="-1">{mark(k)}</a
								>{:else}{label}{/if}</th
						>
						<td>{t(k)}</td>
					</tr>
				{/each}
				<tr><th scope="row">Listed in</th><td>{t('nd_seen_in')} of {t('nd_kept')} kept snapshots</td></tr>
				<tr><th scope="row">First listed</th><td>{t('nd_first')}</td></tr>
			</tbody>
		</table>
		<ol class="notes">
			{#each noted as [k, label, note] (k)}
				<li id={noteId(k)} value={mark(k)}><span class="label">{label}:</span> {note}</li>
			{/each}
		</ol>

		<section aria-labelledby="history">
			<h2 id="history">History</h2>
			<p class="context">
				Newest first: each stretch of kept snapshots it was listed in unchanged, and those it was not.
			</p>
			<div class="fit wide">
				<table class="history" aria-labelledby="history">
					<thead>
						<tr>
							<th scope="col">When</th>
							<th scope="col">In the snapshot</th>
							<th scope="col" class="num" aria-describedby="history-note-snapshots"
								><span title={HISTORY_NOTES[0].note}>Snapshots</span><a
									class="mark"
									href="#history-note-snapshots"
									aria-hidden="true"
									tabindex="-1">1</a
								></th
							>
							<th scope="col">User agent</th>
							<th scope="col" class="num">Protocol</th>
							<th scope="col">Services</th>
							<th scope="col" class="num" aria-describedby="history-note-height"
								><span title={HISTORY_NOTES[1].note}>Height</span><a
									class="mark"
									href="#history-note-height"
									aria-hidden="true"
									tabindex="-1">2</a
								></th
							>
						</tr>
					</thead>
					<tbody>{@html slot('node_history', history)}</tbody>
				</table>
			</div>
			<ol class="notes">
				{#each HISTORY_NOTES as n, i (n.key)}
					<li id="history-note-{n.key}" value={i + 1}><span class="label">{n.label}:</span> {n.note}</li>
				{/each}
			</ol>
		</section>
		<p class="context">
			The same as JSON: <a href={json} rel="external"><code>{json}</code></a>.
		</p>
	</div>
	<p class="context">
		How a node is reached and given an ID: <a href="{prefix}/network/method">how it is counted</a>.
	</p>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
	}
	/* A long path breaks rather than pushing the page sideways on a phone. */
	.context code {
		overflow-wrap: anywhere;
	}
	.back {
		font-size: var(--step--1);
		margin: 0 0 0.5rem;
	}
	h1 .id {
		font-family: var(--mono);
		font-size: 0.6em;
		overflow-wrap: anywhere;
	}
	[data-nd='none'] .if-known,
	[data-nd='unknown'] .if-known,
	[data-nd='loading'] .if-known,
	[data-nd='failed'] .if-known,
	[data-nd]:not([data-nd='loading']) .if-loading,
	[data-nd]:not([data-nd='failed']) .if-failed,
	[data-nd]:not([data-nd='none']) .if-none,
	[data-nd]:not([data-nd='unknown']) .if-unknown,
	[data-nd]:not([data-nd='gone']) .if-gone {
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
	table :global(th),
	table :global(td) {
		padding: 0.45rem 1.25rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	.fields th {
		color: var(--ink-faint);
		white-space: nowrap;
	}
	.fields td {
		overflow-wrap: anywhere;
	}
	thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
		white-space: nowrap;
	}
	table :global(.num) {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
	}
	thead .num {
		color: var(--ink-faint);
	}
	.history {
		width: 100%;
		font-size: var(--step--1);
	}
	.history :global(td),
	.history :global(th[scope='row']) {
		color: var(--ink-soft);
		white-space: nowrap;
	}
	.history :global(tr.missing th),
	.history :global(tr.missing td) {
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
	/* On a phone the protocol and services give up their columns. */
	@media (max-width: 40rem) {
		.history :global(td:nth-child(5)),
		.history :global(td:nth-child(6)),
		.history thead th:nth-child(5),
		.history thead th:nth-child(6) {
			display: none;
		}
	}
</style>
