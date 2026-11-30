<script>
	import Spark from './Spark.svelte';

	/**
	 * One group of counts as a table: a label, the count, its share of the
	 * reachable total, and a bar the length of the share. Every value is
	 * text in the page (the gateway writes it in), so the table reads the
	 * same with script off. The bar repeats the share for the eye and is
	 * hidden from assistive technology.
	 *
	 * A row that needs explaining carries a note: a numbered marker after its
	 * label that links to the note, printed under the table. The label cell
	 * is described by the note (`aria-describedby`) and shows it as a
	 * tooltip (`title`) too. The note is visible text, so it reaches touch
	 * screens, screen readers and readers with script off alike.
	 *
	 * With `trends` (the history, once the app has it), a last column draws
	 * each row's values over the chosen range. It needs script, so a page
	 * served without it has no such column; on a narrow screen it takes the
	 * bar's place, the share staying as a number.
	 *
	 * @typedef {object} Row
	 * @property {string} key
	 * @property {string} label
	 * @property {string} [note]
	 * @property {string} count  as written, `9,000`
	 * @property {string} share  as written, `42.9%`, or `<0.1%`
	 * @property {string} width  the bar's length: the share, never under `0.1%` for a count
	 * @property {string[]} [extra]  the values of `columns`, in order
	 * @property {string} [href]  where the label links: the nodes this row counts
	 *
	 * A table may have more numbers per row than the count (`columns`, each
	 * before Nodes), and a column may carry a note as a row does: its marker
	 * is on the column's heading, its note listed before the rows' notes.
	 *
	 * @typedef {object} Column
	 * @property {string} key
	 * @property {string} label
	 * @property {string} [note]
	 *
	 * A row whose count is empty is not there: a list's rows past its
	 * entries are left empty by the gateway, and are hidden.
	 */

	/**
	 * @type {{
	 *   id: string,
	 *   labelledby: string,
	 *   head: string,
	 *   rows: Row[],
	 *   foot?: Row[],
	 *   columns?: Column[],
	 *   quiet?: boolean,
	 *   hideZero?: boolean,
	 *   trends?: ((key: string) => number[] | null) | null
	 * }}
	 */
	let {
		id,
		labelledby,
		head,
		rows,
		foot = [],
		columns = [],
		quiet = false,
		hideZero = false,
		trends = null
	} = $props();

	/** @typedef {{ key: string, label: string, note?: string, count?: string }} Noted */
	/** Column notes first, then the rows'. @type {Noted[]} */
	const noted = $derived([
		...columns.filter((c) => c.note).map((c) => ({ ...c, key: `col-${c.key}` })),
		...[...rows, ...foot].filter((r) => r.note)
	]);
	/** @param {string} key */
	const mark = (key) => noted.findIndex((n) => n.key === key) + 1;
	/** @param {string} key */
	const noteId = (key) => `${id}-note-${key}`;
</script>

{#snippet line(/** @type {Row} */ row)}
	<tr data-n={row.count}>
		<th scope="row" aria-describedby={row.note ? noteId(row.key) : undefined}>
			{#if row.href}<a class="to" href={row.href} title={row.note}>{row.label}</a>{:else}<span
					title={row.note}>{row.label}</span
				>{/if}{#if row.note}<a
					class="mark"
					href="#{noteId(row.key)}"
					aria-hidden="true"
					tabindex="-1">{mark(row.key)}</a
				>{/if}
		</th>
		{#each columns as column, i (column.key)}
			<td class="num extra">{row.extra?.[i] ?? ''}</td>
		{/each}
		<td class="num">{row.count}</td>
		<td class="share">{row.share}</td>
		<td class="bar" aria-hidden="true">
			<svg width="100%" height="6" focusable="false">
				<rect class="track" x="0" y="2.5" width="100%" height="1" />
				<rect class="fill" x="0" y="0" width={row.width} height="6" rx="3" />
			</svg>
		</td>
		{#if trends}
			{@const values = trends(row.key)}
			<td class="trend" aria-hidden="true">{#if values}<Spark {values} />{/if}</td>
		{/if}
	</tr>
{/snippet}

<div class="fit">
<table
	class="shares"
	class:quiet
	class:hide-zero={hideZero}
	class:with-trend={!!trends}
	class:with-extra={columns.length > 0}
	aria-labelledby={labelledby}
>
	<thead>
		<tr>
			<th scope="col">{head}</th>
			{#each columns as column (column.key)}
				{@const key = `col-${column.key}`}
				<th
					scope="col"
					class="num extra"
					aria-describedby={column.note ? noteId(key) : undefined}
					><span title={column.note}>{column.label}</span>{#if column.note}<a
							class="mark"
							href="#{noteId(key)}"
							aria-hidden="true"
							tabindex="-1">{mark(key)}</a
						>{/if}</th
				>
			{/each}
			<th scope="col" class="num">Nodes</th>
			<th scope="col" class="share">Share</th>
			<td class="bar" aria-hidden="true"></td>
			{#if trends}
				<td class="trend" aria-hidden="true">Trend</td>
			{/if}
		</tr>
	</thead>
	<tbody>
		{#each rows as row (row.key)}
			{@render line(row)}
		{/each}
	</tbody>
	{#if foot.length}
		<tfoot>
			{#each foot as row (row.key)}
				{@render line(row)}
			{/each}
		</tfoot>
	{/if}
</table>
</div>
{#if noted.length}
	<!-- Each note keeps its marker's number, so a note whose row is hidden
	     (no nodes) leaves a gap rather than renumbering the rest. -->
	<ol class="notes" class:hide-zero={hideZero}>
		{#each noted as row (row.key)}
			<li id={noteId(row.key)} value={mark(row.key)} data-n={row.count}>
				<span class="label">{row.label}:</span>
				{row.note}
			</li>
		{/each}
	</ol>
{/if}

<style>
	.shares {
		width: 100%;
		border-collapse: collapse;
		font-variant-numeric: lining-nums tabular-nums;
	}
	th,
	td {
		padding: 0.5rem 0;
		text-align: left;
		vertical-align: baseline;
		border-bottom: 1px solid var(--line);
		font-weight: 400;
	}
	thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	th[scope='row'] {
		padding-right: 0.75rem;
		/* User agents run long, with no space to break at. */
		overflow-wrap: anywhere;
	}
	/* Should a table still not fit, it scrolls within itself, not the page. */
	.fit {
		overflow-x: auto;
	}
	.num {
		text-align: right;
		color: var(--slate);
		white-space: nowrap;
		padding-right: 0.75rem;
	}
	thead .num {
		color: var(--ink-faint);
	}
	.share {
		text-align: right;
		font-size: var(--step--1);
		color: var(--ink-soft);
		white-space: nowrap;
		width: 4.5rem;
		padding-right: 1rem;
	}
	.bar {
		width: 30%;
		vertical-align: middle;
	}
	.bar svg {
		display: block;
		overflow: visible;
	}
	.track {
		fill: var(--line);
	}
	.fill {
		fill: var(--slate);
	}
	.quiet .fill {
		fill: var(--ink-faint);
	}
	.quiet tbody .num {
		color: var(--ink-soft);
	}
	tfoot th,
	tfoot td {
		border-bottom: 0;
		color: var(--ink-soft);
	}
	tfoot .fill {
		fill: var(--ink-faint);
	}
	.hide-zero :is(tr, li)[data-n='0'],
	:is(tr, li)[data-n=''] {
		display: none;
	}
	.extra {
		color: var(--ink-soft);
		padding-left: 0.75rem;
	}
	/* More numbers per row: the bar gives up room to them. */
	.with-extra .bar {
		width: 14%;
	}
	thead .extra {
		color: var(--ink-faint);
		/* A heading may wrap; the numbers under it do not. */
		white-space: normal;
		vertical-align: bottom;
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
	.notes li + li {
		margin-top: 0.25rem;
	}
	.notes li:target {
		color: var(--ink);
	}
	.notes .label {
		color: var(--ink-soft);
	}

	.trend {
		width: 18%;
		padding-left: 1rem;
		vertical-align: middle;
	}
	.with-trend .bar {
		width: 18%;
	}
	thead .trend {
		font-size: var(--step--1);
		color: var(--ink-faint);
		vertical-align: baseline;
	}

	@media (max-width: 30rem) {
		.bar {
			width: 22%;
		}
		/* No room for both: the trend takes the bar's place, and more
		   numbers per row take it too. */
		.with-trend .bar,
		.with-extra .bar {
			display: none;
		}
		.with-extra .extra {
			padding-left: 0.4rem;
		}
		.with-extra .num {
			padding-right: 0.4rem;
		}
		.with-extra .share {
			width: auto;
			padding-right: 0;
		}
		.trend {
			width: 24%;
			padding-left: 0.5rem;
		}
	}
	@media (forced-colors: active) {
		.fill {
			fill: CanvasText;
		}
	}
	/* A label that opens the nodes its row counts. */
	.to {
		color: inherit;
		text-decoration-color: var(--line);
		text-underline-offset: 0.2em;
	}
	.to:hover {
		text-decoration-color: var(--slate);
	}
</style>
