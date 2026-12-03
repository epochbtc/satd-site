<script>
	import { page } from '$app/state';
	import { building } from '$app/env';
	import { slot } from '#lib/slot.js';
	import { site, fetchNodes } from '#lib/site.svelte.js';
	import { listSlots, nodeRows, nodeFilters, nodePager, parseFilters, listPath } from '#lib/nodes.js';
	import { networkName } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	// A built page has no query; the gateway fills it for the one asked.
	const search = $derived(building ? '' : page.url.search);
	const key = $derived(`${net}${search}`);
	// While a new query is asked, the list shown before stays: a page
	// reached with no list yet says it is loading, not that none is kept.
	const asked = $derived(site.nodes[key]);
	// The list shown before, with its network: it stands in only for a
	// list of the same network.
	/** @typedef {{ net: string, list: import('#lib/nodes.js').ListPage | null }} Shown */
	let last = $state(/** @type {Shown | undefined} */ (undefined));
	$effect(() => {
		if (asked !== undefined) last = { net, list: asked };
	});
	const list = $derived(asked !== undefined ? asked : last?.net === net ? last.list : undefined);
	const kept = $derived(site.history.kept[net]);

	$effect(() => {
		if (!(key in site.nodes)) fetchNodes(net, search);
	});

	const s = $derived(
		/** @type {Record<string, string | undefined>} */ (
			list === undefined && !building
				? { nl_state: site.failed[key] ? 'failed' : 'loading' }
				: listSlots(kept, list)
		)
	);
	/** @param {string} n */
	const t = (n) => slot(n, s[n]);
	// Undefined until the list is known: what the gateway wrote stays.
	const rows = $derived(list ? nodeRows(net, list) : undefined);
	const pager = $derived(list ? nodePager(net, list) : undefined);
	const filters = $derived(building ? undefined : nodeFilters(list?.filters ?? parseFilters(search)));
	const json = $derived(`/api/v1/${net}/network/nodes${t('nl_query')}`);

	/** The columns that need a word, numbered in order. */
	const NOTES = [
		{
			key: 'node',
			label: 'Node',
			note: 'Its ID in this site’s snapshots: a keyed hash of its address that only the node can compute. An onion is listed by its address.'
		},
		{
			key: 'height',
			label: 'Height',
			note: 'The block height the node reported when it was reached. At the tip: within 6 blocks of the highest any node reported.'
		},
		{
			key: 'services',
			label: 'Services',
			note: 'The service flags it sets that this list names: network, bloom, witness, filters (compact block filters), limited (a pruned node), v2 (BIP 324), NAP (serves node attestations).'
		},
		{
			key: 'implementation',
			label: 'Implementation',
			note: 'Told apart by how the node behaves, with how sure the crawl is: high, or low when only the version message matched.'
		},
		{
			key: 'asn',
			label: 'AS',
			note: 'Its autonomous system; Other when fewer nodes than the snapshot’s minimum share it.'
		},
		{
			key: 'seen',
			label: 'Last seen',
			note: 'How long before the snapshot was taken the node last answered.'
		}
	];
	const COLUMNS = [
		['node', 'Node'],
		['network', 'Network'],
		['ua', 'User agent'],
		['height', 'Height'],
		['services', 'Services'],
		['transport', 'Transport'],
		['implementation', 'Implementation'],
		['asn', 'AS'],
		['seen', 'Last seen']
	];
	const NUMERIC = new Set(['height', 'seen']);
	/** @param {string} k */
	const mark = (k) => NOTES.findIndex((n) => n.key === k) + 1;
	/** @param {string} k */
	const noteId = (k) => `nodes-note-${k}`;
	/** @param {string} k */
	const noteOf = (k) => NOTES.find((n) => n.key === k)?.note;
</script>

<svelte:head>
	<title>Nodes on the {name} network</title>
	<meta
		name="description"
		content="Every reachable Bitcoin {name} node in the latest hourly snapshot, by its keyed ID, with its user agent, height, services, transport, implementation and autonomous system."
	/>
</svelte:head>

<article class="flow" data-nl={t('nl_state')}>
	<SurveyNav {net} current="nodes" />
	<h1>Nodes on the {name} network</h1>
	<p class="context">
		The latest hourly snapshot, one row per node. A clearnet node is listed by an ID, never its
		address (<a href="{prefix}/network/method#published">why</a>).
	</p>

	<p class="if-none context">
		This site does not keep the crawl’s hourly snapshots for {name}, so it has no nodes to list.
	</p>
	<p class="if-loading context">Asking for the list.</p>
	<p class="if-failed context">The list could not be had just now. Reload the page to ask again.</p>
	<p class="if-empty context">
		No snapshot is kept yet. The first is taken within the hour the site starts keeping them.
	</p>

	<div class="if-list">
		<table class="summary">
			<tbody>
				<tr><th scope="row">Snapshot</th><td class="num">{t('nl_when')}</td></tr>
				<tr><th scope="row">Nodes in it</th><td class="num">{t('nl_total')}</td></tr>
				<tr><th scope="row">Matching</th><td class="num">{t('nl_matched')}</td></tr>
			</tbody>
		</table>

		<form method="get" action={listPath(net)} class="filters" aria-label="Filter the nodes">
			<div class="fields">{@html slot('node_filters', filters)}</div>
			<div class="actions">
				<button type="submit">Show</button>
				<a href={listPath(net)}>Clear</a>
			</div>
		</form>

		<p class="if-nomatch context">No node in the snapshot matches these filters.</p>

		<div class="if-ready">
			<div class="fit wide">
				<table class="nodes" aria-label="Nodes">
					<thead>
						<tr>
							{#each COLUMNS as [k, label] (k)}
								{@const note = noteOf(k)}
								<th scope="col" class={NUMERIC.has(k) ? 'num' : undefined} aria-describedby={note ? noteId(k) : undefined}
									>{#if note}<span title={note}>{label}</span><a
											class="mark"
											href="#{noteId(k)}"
											aria-hidden="true"
											tabindex="-1">{mark(k)}</a
										>{:else}{label}{/if}</th
								>
							{/each}
						</tr>
					</thead>
					<tbody>{@html slot('node_rows', rows)}</tbody>
				</table>
			</div>
			<nav class="pager" aria-label="Pages">{@html slot('node_pager', pager)}</nav>
			<ol class="notes">
				{#each NOTES as n (n.key)}
					<li id={noteId(n.key)} value={mark(n.key)}>
						<span class="label">{n.label}:</span>
						{n.note}
					</li>
				{/each}
			</ol>
		</div>
		<p class="context">
			The same list as JSON, with the same filters: <a href={json} rel="external"><code>{json}</code></a>.
		</p>
	</div>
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
	[data-nl='none'] .if-list,
	[data-nl]:not([data-nl='none']) .if-none,
	[data-nl]:not([data-nl='empty']) .if-empty,
	[data-nl]:not([data-nl='loading']) .if-loading,
	[data-nl]:not([data-nl='failed']) .if-failed,
	[data-nl='loading'] .if-list,
	[data-nl='failed'] .if-list,
	[data-nl='empty'] .if-list,
	[data-nl]:not([data-nl='nomatch']) .if-nomatch,
	[data-nl]:not([data-nl='ready']) .if-ready {
		display: none;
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
		padding: 0.45rem 1rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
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
	.summary {
		margin-bottom: 1.5rem;
	}
	.nodes {
		width: 100%;
		font-size: var(--step--1);
	}
	.nodes :global(td) {
		color: var(--ink-soft);
		white-space: nowrap;
	}
	/* An ID is long: shown cut, whole in the link and when copied. */
	.nodes :global(a.id) {
		display: inline-block;
		max-width: 11ch;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		vertical-align: bottom;
		font-family: var(--mono, ui-monospace, monospace);
		font-size: 0.95em;
	}
	.filters {
		margin: 0 0 1.5rem;
		padding: 1rem 0;
		border-top: 1px solid var(--line);
		border-bottom: 1px solid var(--line);
	}
	.fields {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(11rem, 1fr));
		gap: 0.75rem 1rem;
	}
	.fields :global(.field) {
		display: flex;
		flex-direction: column;
		gap: 0.25rem;
	}
	.fields :global(label) {
		font-size: var(--step--1);
		color: var(--ink-faint);
	}
	.fields :global(select),
	.fields :global(input) {
		font: inherit;
		font-size: var(--step--1);
		padding: 0.3rem 0.4rem;
		color: var(--ink);
		background: var(--paper, transparent);
		border: 1px solid var(--line);
		border-radius: 2px;
		min-width: 0;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: 1rem;
		margin-top: 1rem;
		font-size: var(--step--1);
	}
	button {
		font: inherit;
		padding: 0.35rem 1rem;
		color: var(--paper, #fff);
		background: var(--slate);
		border: 0;
		border-radius: 2px;
		cursor: pointer;
	}
	.pager {
		display: flex;
		gap: 1.5rem;
		align-items: baseline;
		margin-top: 1rem;
		font-size: var(--step--1);
		color: var(--ink-soft);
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
	/* On a phone the services, transport and AS give up their columns; each
	   node's page has them all. */
	@media (max-width: 40rem) {
		.nodes :global(td:nth-child(5)),
		.nodes :global(td:nth-child(6)),
		.nodes :global(td:nth-child(8)),
		.nodes thead th:nth-child(5),
		.nodes thead th:nth-child(6),
		.nodes thead th:nth-child(8) {
			display: none;
		}
	}
</style>
