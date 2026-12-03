<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';
	import { networkName, rate } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const api = $derived(`/api/v1/${net}`);

	/** @param {'page' | 'download' | 'download_global' | 'check'} k */
	const limit = (k) => {
		const b = site.limits?.[k];
		return slot(`lim_${k}`, b ? rate(b) : undefined);
	};

	/**
	 * The survey's endpoints. `path` is under `/api/v1/<network>`; `node`
	 * is what to ask your own satd for the same.
	 * @type {{ path: string, gives: string, fields: string[], node: string, note?: string }[]}
	 */
	const ENDPOINTS = [
		{
			path: '/network',
			gives: 'The crawl’s counts now',
			fields: ['network', 'crawl'],
			node: 'sat-cli getcrawlinfo',
			note: '`crawl` is null until the node has answered once; `crawl.stale` says the counts are from `crawl.fetched_at`. `crawl.countries` is the per-country totals, null when the node has no country file.'
		},
		{
			path: '/network/history',
			gives: 'The counts of each kept snapshot, oldest first',
			fields: ['network', 'kept', 'points'],
			node: 'sat-cli dumpcrawlsnapshot (hourly)'
		},
		{
			path: '/network/breakdown',
			gives: 'The newest snapshot’s breakdown: implementations, claims, user agents, transport per network, autonomous systems',
			fields: ['network', 'kept', 'breakdown'],
			node: 'sat-cli dumpcrawlsnapshot'
		},
		{
			path: '/network/snapshots',
			gives: 'The kept snapshots, newest first, as Bitnodes lists its own',
			fields: ['network', 'kept', 'count', 'next', 'previous', 'results'],
			node: 'sat-cli dumpcrawlsnapshot (hourly)',
			note: '`next` and `previous` are always null: the list is one page. Each result’s `url` is a path on this site.'
		},
		{
			path: '/network/snapshots/<timestamp>',
			gives: 'One kept snapshot, in Bitnodes’ shape, gzip-encoded when the client takes it',
			fields: ['timestamp', 'total_nodes', 'latest_height', 'nodes', 'satd'],
			node: 'sat-cli dumpcrawlsnapshot',
			note: 'Charged to the download allowance as well as the request allowance (see the limits below). A `<timestamp>` is one the list gives.'
		},
		{
			path: '/network/nodes',
			gives: 'One page of the newest snapshot’s nodes, by ID, filtered as the node list is',
			fields: ['network', 'kept', 'list'],
			node: 'sat-cli dumpcrawlsnapshot',
			note: 'Takes the node list’s filters as query parameters (`network`, `ua`, `height`, `services`, `transport`, `implementation`, `asn`, `seen`) and `page`; a value it does not know is ignored. 100 nodes a page.'
		},
		{
			path: '/network/nodes/<id>',
			gives: 'One node by its ID, or an onion by its address, and its history across the kept snapshots',
			fields: ['network', 'node'],
			node: 'sat-cli dumpcrawlsnapshot (hourly)',
			note: 'A 404 for anything that is not an ID or onion a kept snapshot lists.'
		},
		{
			path: '/status',
			gives: 'The node’s tip, version, peers and uptime',
			fields: ['network', 'fetched_at', 'stale', 'node'],
			node: 'sat-cli getblockchaininfo; sat-cli getnetworkinfo; sat-cli uptime'
		}
	];
	const noted = ENDPOINTS.filter((e) => e.note);
	/** @param {string} path */
	const mark = (path) => noted.findIndex((e) => e.path === path) + 1;
	/** @param {string} path */
	const noteId = (path) => `api-note-${mark(path)}`;
	/** Text with `code` spans, as plain text for a tooltip. @param {string} s */
	const plain = (s) => s.replaceAll('`', '');
	/** Split text at its backticks: odd parts are code. @param {string} s */
	const parts = (s) => s.split('`');
</script>

<svelte:head>
	<title>The {name} network survey’s API</title>
	<meta
		name="description"
		content="The JSON endpoints behind the {name} network survey, their limits, and how to get the same from your own satd node."
	/>
</svelte:head>

<article class="flow">
	<SurveyNav {net} current="api" />
	<h1>The survey’s API</h1>
	<p class="context">
		Every number on these pages comes from these endpoints, as JSON, for {name}. Each is
		<code>GET</code>, needs no key, and is answered from what the site holds, never by asking the node.
		The node check has no JSON form: it is <a href="{prefix}/network/check">a form</a>, for a visitor
		checking their own node. The rest of the site’s endpoints: <a href="{prefix}/api">the API</a>.
	</p>

	<section aria-labelledby="endpoints">
		<h2 id="endpoints">Endpoints</h2>
		<p class="context">Each path is under <code>{api}</code>.</p>
		<div class="fit">
			<table aria-labelledby="endpoints">
				<thead>
					<tr>
						<th scope="col">Endpoint</th>
						<th scope="col">Gives</th>
						<th scope="col">From your own node</th>
					</tr>
				</thead>
				<tbody>
					{#each ENDPOINTS as e (e.path)}
						<tr>
							<th scope="row" aria-describedby={e.note ? noteId(e.path) : undefined}
								><code title={e.note ? plain(e.note) : undefined}>{e.path}</code
								>{#if e.note}<a
										class="mark"
										href="#{noteId(e.path)}"
										aria-hidden="true"
										tabindex="-1">{mark(e.path)}</a
									>{/if}</th
							>
							<td>
								{e.gives}
								<span class="fields"
									>{#each e.fields as f, i (f)}{#if i > 0}{', '}{/if}<code>{f}</code>{/each}</span
								>
							</td>
							<td class="cli">
								{#each e.node.split('; ') as c (c)}<code>{c}</code>{/each}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		<ol class="notes">
			{#each noted as e (e.path)}
				<li id={noteId(e.path)} value={mark(e.path)}>
					<span class="label"><code>{e.path}</code>:</span>
					{#each parts(e.note ?? '') as p, i (i)}{#if i % 2}<code>{p}</code>{:else}{p}{/if}{/each}
				</li>
			{/each}
		</ol>
		<p class="context">
			<code>/api/v1/networks</code> lists the networks this site serves. The
			<a href="{prefix}/network/archive">archive</a> links each kept snapshot.
		</p>
	</section>

	<section aria-labelledby="limits">
		<h2 id="limits">Limits</h2>
		<p class="context">
			A client is an IPv4 address or an IPv6 /64. Over a limit the answer is <code>429</code> with
			<code>Retry-After</code>.
		</p>
		<table aria-labelledby="limits">
			<thead>
				<tr><th scope="col">Charged to</th><th scope="col">Allowance</th><th scope="col">Counts</th></tr>
			</thead>
			<tbody>
				<tr>
					<th scope="row">Requests</th>
					<td class="num">{limit('page')}</td>
					<td>Each page and each API request, per client</td>
				</tr>
				<tr>
					<th scope="row">Downloads</th>
					<td class="num">{limit('download')}</td>
					<td>Each snapshot, per client, as well as the request</td>
				</tr>
				<tr>
					<th scope="row">Downloads, everyone</th>
					<td class="num">{limit('download_global')}</td>
					<td>Each snapshot, for all clients together</td>
				</tr>
				<tr>
					<th scope="row">Node checks</th>
					<td class="num">{limit('check')}</td>
					<td>
						Each check of the <a href="{prefix}/network/check">check form</a>, per client, as well as
						the request
					</td>
				</tr>
			</tbody>
		</table>
	</section>

	<section aria-labelledby="own">
		<h2 id="own">From your own node</h2>
		<p class="context">
			A satd node of 0.8.0 or later with its crawl on (<code>-crawl=1</code>) answers the same
			questions. <code>dumpcrawlsnapshot</code> with no arguments gives the keyed form, IDs and no
			addresses; a token with only the <code>crawl:export</code> permission can ask for it and nothing
			else. How the counts are made: <a href="{prefix}/network/method">how it is counted</a>.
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
	.fit {
		overflow-x: auto;
	}
	table {
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
		width: 100%;
	}
	th,
	td {
		padding: 0.5rem 1rem 0.5rem 0;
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
	th[scope='row'] code {
		white-space: nowrap;
	}
	.fields {
		display: block;
		margin-top: 0.25rem;
		color: var(--ink-faint);
	}
	td {
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.num {
		white-space: nowrap;
		color: var(--slate);
	}
	.cli code {
		display: block;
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
	/* On a phone the table is read row by row, each cell on a line of its
	   own: the endpoint first, then what it gives. The headings stay for
	   screen readers. */
	@media (max-width: 40rem) {
		.fit table,
		.fit thead,
		.fit tbody,
		.fit tr,
		.fit th,
		.fit td {
			display: block;
		}
		.fit thead {
			position: absolute;
			width: 1px;
			height: 1px;
			overflow: hidden;
			clip-path: inset(50%);
		}
		.fit tr {
			padding: 0.75rem 0;
			border-bottom: 1px solid var(--line);
		}
		.fit th,
		.fit td {
			border-bottom: 0;
			padding: 0.15rem 0;
		}
	}
</style>
