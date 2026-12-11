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

<article data-nl={t('nl_state')}>
	<header class="pagehead">
		<div>
			<h1>Nodes</h1>
			<p class="snap">
				One row per node in the latest hourly snapshot, by ID, never by address
				(<a href="{prefix}/network/method#published">why</a>).
			</p>
		</div>
		<SurveyNav {net} current="nodes" />
	</header>

	<p class="notice if-none">No hourly snapshot is kept for {name}, so there are no nodes to list.</p>
	<p class="notice if-loading">Loading the list.</p>
	<p class="notice if-failed">The list did not load. Reload the page to try again.</p>
	<p class="notice if-empty">No snapshot is kept yet. The first is taken within the hour.</p>

	<div class="if-list">
		<dl class="kpis three">
			<div><dd>{t('nl_matched')}</dd><dt>matching nodes</dt></div>
			<div><dd>{t('nl_total')}</dd><dt>nodes in the snapshot</dt></div>
			<div><dd class="when">{t('nl_when')}</dd><dt>snapshot taken</dt></div>
		</dl>

		<form method="get" action={listPath(net)} class="filters card" aria-label="Filter the nodes">
			<div class="fields">{@html slot('node_filters', filters)}</div>
			<div class="actions">
				<button type="submit">Show nodes</button>
				<a href={listPath(net)}>Clear filters</a>
			</div>
		</form>

		<p class="notice if-nomatch">No node in the snapshot matches these filters.</p>

		<div class="card if-ready list">
			<div class="fit wide">
				<table class="nodes" aria-label="Nodes">
					<thead>
						<tr>
							{#each COLUMNS as [k, label] (k)}
								{@const note = noteOf(k)}
								<th scope="col" class={NUMERIC.has(k) ? 'num' : undefined} aria-describedby={note ? noteId(k) : undefined}
									>{#if note}<span title={note}>{label}</span><span class="mark" aria-hidden="true">{mark(k)}</span>{:else}{label}{/if}</th
								>
							{/each}
						</tr>
					</thead>
					<tbody>{@html slot('node_rows', rows)}</tbody>
				</table>
			</div>
			<nav class="pager" aria-label="Pages">{@html slot('node_pager', pager)}</nav>
			<details class="more">
				<summary>What the columns mean</summary>
				<ol class="notes">
					{#each NOTES as n (n.key)}
						<li id={noteId(n.key)} value={mark(n.key)}>
							<span class="label">{n.label}:</span>
							{n.note}
						</li>
					{/each}
				</ol>
			</details>
		</div>
		<p class="note">
			This list as JSON: <a href={json} rel="external"><code>{json}</code></a>
		</p>
	</div>
</article>

<style>
	.note code {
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
	.kpis .when {
		font-size: 1.25rem;
		line-height: 1.4;
	}
	.list {
		margin-top: 16px;
	}
	thead th {
		white-space: nowrap;
	}
	.nodes :global(td) {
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
		font-family: var(--mono);
		font-size: 0.95em;
		color: var(--ink);
	}
	.filters {
		margin-top: 16px;
	}
	.fields {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(10.5rem, 1fr));
		gap: 12px 16px;
	}
	.fields :global(.field) {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: 16px;
		margin-top: 16px;
		font-size: var(--small);
	}
	.pager {
		display: flex;
		gap: 1.5rem;
		align-items: baseline;
		margin-top: 12px;
		font-size: var(--small);
		color: var(--ink-2);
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
