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
	 * label, and the note in a list folded under the table ("What the rows
	 * mean"). The label cell is described by the note (`aria-describedby`)
	 * and shows it as a tooltip (`title`) too. The list is text in the page,
	 * so it reaches touch screens, screen readers and readers with script
	 * off alike. `ranked` numbers the rows of a list sorted by count.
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
	 *   ranked?: boolean,
	 *   notesLabel?: string,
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
		ranked = false,
		notesLabel = 'What the rows mean',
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
				>{/if}{#if row.note}<span class="mark" aria-hidden="true">{mark(row.key)}</span>{/if}
		</th>
		{#each columns as column, i (column.key)}
			<td class="num extra">{row.extra?.[i] ?? ''}</td>
		{/each}
		<td class="num">{row.count}</td>
		<td class="share">{row.share}</td>
		<td class="bar" aria-hidden="true">
			<svg width="100%" height="6" focusable="false">
				<rect class="track" x="0" y="2.5" width="100%" height="1" />
				<rect class="fill" x="0" y="0" width={row.width || '0%'} height="6" rx="3" />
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
	class:ranked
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
					><span title={column.note}>{column.label}</span>{#if column.note}<span class="mark" aria-hidden="true">{mark(key)}</span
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
	<!-- The notes, folded away: each is its row's description to assistive
	     technology and its tooltip, open or not. Each keeps its marker's
	     number, so a note whose row is hidden (no nodes) leaves a gap
	     rather than renumbering the rest. -->
	<details class="more">
		<summary>{notesLabel}</summary>
		<ol class="notes" class:hide-zero={hideZero}>
			{#each noted as row (row.key)}
				<li id={noteId(row.key)} value={mark(row.key)} data-n={row.count}>
					<span class="label">{row.label}:</span>
					{row.note}
				</li>
			{/each}
		</ol>
	</details>
{/if}

<style>
	th[scope='row'] {
		/* User agents run long, with no space to break at. */
		overflow-wrap: anywhere;
	}
	.hide-zero :is(tr, li)[data-n='0'],
	:is(tr, li)[data-n=''] {
		display: none;
	}
	td.extra {
		color: var(--ink-2);
		font-weight: 400;
	}
	/* More numbers per row: the bar gives up room to them. */
	.with-extra .bar {
		width: 14%;
	}
	thead .extra {
		/* A heading may wrap; the numbers under it do not. */
		white-space: normal;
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
		vertical-align: bottom;
	}

	@media (max-width: 30rem) {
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
	/* A label that opens the nodes its row counts. */
	.to {
		color: inherit;
		text-decoration-color: var(--line);
		text-underline-offset: 0.2em;
	}
	.to:hover {
		text-decoration-color: var(--bar);
	}
</style>
