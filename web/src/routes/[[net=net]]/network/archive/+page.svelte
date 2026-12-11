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
			note: 'The reachable nodes the snapshot lists.'
		},
		{
			key: 'height',
			label: 'Height',
			note: 'The highest block a node in the snapshot reported. A dash: kept before the site recorded it.'
		},
		{
			key: 'size',
			label: 'Size',
			note: 'As kept, gzip-compressed. The JSON itself is several times larger.'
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

<article data-ar={t('ar_state')}>
	<header class="pagehead">
		<div>
			<h1>Archive</h1>
			<p class="snap">
				Every hourly snapshot this site keeps, in the shape Bitnodes publishes, each node by ID
				(<a href="{prefix}/network/method#published">why</a>).
			</p>
		</div>
		<SurveyNav {net} current="archive" />
	</header>

	<p class="notice if-none">No hourly snapshot is kept for {name}, so there is none to download.</p>
	<p class="notice if-empty">No snapshot is kept yet. The first is taken within the hour.</p>

	<div class="if-ready">
		<dl class="kpis three">
			<div><dd>{t('ar_count')}</dd><dt>snapshots kept</dt></div>
			<div><dd class="when">{t('ar_newest')}</dd><dt>newest</dt></div>
			<div><dd class="when">{t('ar_oldest')}</dd><dt>oldest</dt></div>
		</dl>
		<section class="card list" aria-labelledby="kept">
			<h2 id="kept">Snapshots <a href={list} rel="external">This list as JSON</a></h2>
			<div class="fit">
				<table class="archive" aria-labelledby="kept">
					<thead>
						<tr>
							<th scope="col">When</th>
							{#each NOTES as n (n.key)}
								<th scope="col" class="num" aria-describedby={noteId(n.key)}
									><span title={noteOf(n.key)}>{n.label}</span><span class="mark" aria-hidden="true">{mark(n.key)}</span></th
								>
							{/each}
							<th scope="col">Download</th>
						</tr>
					</thead>
					<tbody>{@html slot('archive_rows', rows)}</tbody>
				</table>
			</div>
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
		</section>
	</div>

	<div class="grid2">
		<section class="card" aria-labelledby="retention">
			<h2 id="retention">What is kept</h2>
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

		<section class="card" aria-labelledby="format">
			<h2 id="format">The format <a href="{prefix}/network/api">Endpoints and limits</a></h2>
			<p class="context">
				JSON with <code>timestamp</code>, <code>total_nodes</code>, <code>latest_height</code>,
				<code>nodes</code> and a <code>satd</code> summary. Each node, keyed by its ID, holds:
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
		</section>
	</div>
</article>

<style>
	[data-ar]:not([data-ar='none']) .if-none,
	[data-ar]:not([data-ar='empty']) .if-empty,
	[data-ar]:not([data-ar='ready']) .if-ready {
		display: none;
	}
	.kpis .when {
		font-size: 1.25rem;
		line-height: 1.4;
	}
	.list {
		margin-top: 16px;
	}
	.archive :global(th[scope='row']) {
		white-space: nowrap;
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
