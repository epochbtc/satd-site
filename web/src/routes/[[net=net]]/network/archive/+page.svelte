<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, followArchive } from '#lib/site.svelte.js';
	import { archiveRows, archiveSlots } from '#lib/archive.js';
	import { networkName } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const entries = $derived(site.archive[net]);
	const a = $derived(
		/** @type {Record<string, string | undefined>} */ (archiveSlots(site.history.kept[net], entries))
	);
	// Undefined until the list is known: the rows the gateway wrote stay.
	const rows = $derived(entries ? archiveRows(net, entries) : undefined);
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const list = $derived(`/api/v1/${net}/network/snapshots`);

	$effect(() => followArchive(net));

	/** @param {string} n */
	const t = (n) => slot(n, a[n]);

	/** The columns that need a word, numbered in order. */
	const NOTES = [
		{
			key: 'nodes',
			label: 'Nodes',
			note: 'The reachable nodes the snapshot lists, the same count as the overview’s total at that hour.'
		},
		{
			key: 'height',
			label: 'Height',
			note: 'The highest block a node in the snapshot reported. A dash: kept before the site recorded it.'
		},
		{
			key: 'size',
			label: 'Size',
			note: 'As kept, gzip-compressed. A client that takes gzip downloads about this much; the JSON itself is several times larger.'
		}
	];
	/** @param {string} key */
	const mark = (key) => NOTES.findIndex((n) => n.key === key) + 1;
	/** @param {string} key */
	const noteId = (key) => `archive-note-${key}`;
	/** @param {string} key */
	const noteOf = (key) => NOTES.find((n) => n.key === key)?.note;

	/** The fields of a node in a snapshot, by position, as Bitnodes numbers them. */
	const FIELDS = [
		['0', 'Protocol version', 'as Bitnodes'],
		['1', 'User agent', 'name and version only: a comment in parentheses is dropped'],
		['2', 'Connected since', 'always null'],
		['3', 'Services', 'as Bitnodes'],
		['4', 'Height', 'as Bitnodes'],
		['5–10', 'Hostname, city, country, latitude, longitude, time zone', 'always null: nothing that locates a node'],
		['11', 'Autonomous system', 'AS<n>, or other below the minimum count'],
		['12', 'Organization', 'always null'],
		['13', 'satd’s fields', 'network, port class, transport, v2 advertised, family, fingerprint, confidence, claimed, mismatch, last seen']
	];
</script>

<svelte:head>
	<title>Archive of the {name} network survey</title>
	<meta
		name="description"
		content="Every hourly snapshot of the reachable Bitcoin {name} nodes this site keeps, for download, in the shape Bitnodes publishes."
	/>
</svelte:head>

<article class="flow" data-ar={t('ar_state')}>
	<SurveyNav {net} current="archive" />
	<h1>Archive of the {name} network</h1>
	<p class="context">
		Each hourly snapshot this site keeps, in the shape Bitnodes publishes its own, with each clearnet
		node as an ID, never an address (<a href="{prefix}/network/method#published">why</a>).
	</p>

	<section aria-labelledby="kept">
		<h2 id="kept">Snapshots</h2>
		<p class="if-none context">
			This site does not keep the crawl’s hourly snapshots for {name}, so it has none to offer.
		</p>
		<p class="if-empty context">
			No snapshot is kept yet. The first is taken within the hour the site starts keeping them.
		</p>
		<div class="if-ready">
			<table class="summary" aria-labelledby="kept">
				<tbody>
					<tr><th scope="row">Kept</th><td class="num">{t('ar_count')}</td></tr>
					<tr><th scope="row">Newest</th><td class="num">{t('ar_newest')}</td></tr>
					<tr><th scope="row">Oldest</th><td class="num">{t('ar_oldest')}</td></tr>
				</tbody>
			</table>
			<p class="context">
				The same list as JSON: <a href={list} rel="external"><code>{list}</code></a>.
			</p>
			<div class="fit">
				<table class="archive" aria-labelledby="kept">
					<thead>
						<tr>
							<th scope="col">When</th>
							{#each NOTES as n (n.key)}
								<th scope="col" class="num" aria-describedby={noteId(n.key)}
									><span title={noteOf(n.key)}>{n.label}</span><a
										class="mark"
										href="#{noteId(n.key)}"
										aria-hidden="true"
										tabindex="-1">{mark(n.key)}</a
									></th
								>
							{/each}
							<th scope="col">Download</th>
						</tr>
					</thead>
					<tbody>{@html slot('archive_rows', rows)}</tbody>
				</table>
			</div>
			<ol class="notes">
				{#each NOTES as n (n.key)}
					<li id={noteId(n.key)} value={mark(n.key)}>
						<span class="label">{n.label}:</span>
						{n.note}
					</li>
				{/each}
			</ol>
		</div>
	</section>

	<section aria-labelledby="retention">
		<h2 id="retention">What is kept</h2>
		<p class="context">The node keeps its own snapshots the same way.</p>
		<table class="plain" aria-labelledby="retention">
			<thead>
				<tr><th scope="col">Age</th><th scope="col">Kept</th></tr>
			</thead>
			<tbody>
				<tr><th scope="row">Up to 7 days</th><td>Every snapshot</td></tr>
				<tr><th scope="row">7 to 90 days</th><td>The first of each UTC day</td></tr>
				<tr><th scope="row">Older</th><td>None</td></tr>
			</tbody>
		</table>
	</section>

	<section aria-labelledby="format">
		<h2 id="format">The format</h2>
		<p class="context">
			A snapshot is a JSON object with <code>timestamp</code>, <code>total_nodes</code>,
			<code>latest_height</code>, <code>nodes</code> and a <code>satd</code> summary. Each entry of
			<code>nodes</code> is keyed by a node ID (or an onion address) and holds these fields:
		</p>
		<div class="fit">
			<table class="plain" aria-labelledby="format">
				<thead>
					<tr><th scope="col">Index</th><th scope="col">Field</th><th scope="col">Here</th></tr>
				</thead>
				<tbody>
					{#each FIELDS as [i, field, here] (i)}
						<tr><td class="num">{i}</td><th scope="row">{field}</th><td>{here}</td></tr>
					{/each}
				</tbody>
			</table>
		</div>
		<p class="context">
			Every endpoint and its limits: <a href="{prefix}/network/api">the survey’s API</a>.
		</p>
	</section>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.5rem 0 1rem;
	}
	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.5rem;
	}
	[data-ar]:not([data-ar='none']) .if-none,
	[data-ar]:not([data-ar='empty']) .if-empty,
	[data-ar]:not([data-ar='ready']) .if-ready {
		display: none;
	}
	.fit {
		overflow-x: auto;
	}
	table {
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
	}
	.archive {
		width: 100%;
	}
	table :global(th),
	table :global(td) {
		padding: 0.45rem 1.25rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	table :global(.num) {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
	}
	thead .num {
		color: var(--ink-faint);
	}
	.archive :global(th[scope='row']) {
		white-space: nowrap;
	}
	.summary {
		margin-bottom: 1rem;
	}
	.plain td {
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
	/* On a phone the height and size give up their columns to keep the
	   time, the count and the link in view. */
	@media (max-width: 30rem) {
		.archive :global(td:nth-child(3)),
		.archive :global(td:nth-child(4)),
		.archive thead th:nth-child(3),
		.archive thead th:nth-child(4) {
			display: none;
		}
	}
</style>
