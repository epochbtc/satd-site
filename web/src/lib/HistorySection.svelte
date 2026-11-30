<script>
	/**
	 * The history of one count, for the network pages: the range control,
	 * the chart, the numbers behind it, and a noscript line for a visitor
	 * with script off. The points of the chosen range are bound out, so the
	 * page's tables can draw their trends over the same range.
	 */
	import { browser } from '$app/env';
	import { site } from './site.svelte.js';
	import { count, datetime } from './format.js';
	import { RANGES, within } from './history.js';
	import HistoryChart from './HistoryChart.svelte';

	/**
	 * @type {{
	 *   net: string,
	 *   label: string,
	 *   column: string,
	 *   pick?: (p: import('./history.js').Point) => number,
	 *   format?: (v: number) => string,
	 *   unit?: string,
	 *   points?: import('./history.js').Point[]
	 * }}
	 */
	let {
		net,
		label,
		column,
		pick = (p) => p.reachable.total,
		format = count,
		unit = 'nodes',
		points = $bindable([])
	} = $props();

	/** The chosen range; a week to start with. */
	let range = $state('7d');
	$effect(() => {
		const all = site.history.points[net];
		const secs = RANGES.find((r) => r.key === range)?.secs ?? 0;
		points = all ? within(all, secs) : [];
	});
</script>

<noscript>
	<p class="context">
		The history is drawn by the page’s script. The tables below are the counts now; every kept count
		is also at <a href="/api/v1/{net}/network/history" rel="external">its JSON address</a>.
	</p>
</noscript>
{#if points.length >= 2}
	<div class="ranges" role="group" aria-label="Time range">
		{#each RANGES as r (r.key)}
			<button type="button" aria-pressed={range === r.key} onclick={() => (range = r.key)}
				>{r.label}</button
			>
		{/each}
	</div>
	<HistoryChart {points} {label} {pick} {format} {unit} />
	<details class="numbers">
		<summary>The numbers</summary>
		<table>
			<thead>
				<tr><th scope="col">Time</th><th scope="col" class="n">{column}</th></tr>
			</thead>
			<tbody>
				{#each points.toReversed() as p (p.t)}
					<tr><td>{datetime(p.t)}</td><td class="n">{format(pick(p))}</td></tr>
				{/each}
			</tbody>
		</table>
	</details>
{:else if browser}
	<p class="context">The history appears here once two hourly counts have been kept.</p>
{/if}

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 1rem;
	}
	.ranges {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem;
		margin-bottom: 1rem;
	}
	.ranges button {
		font: inherit;
		font-size: var(--step--1);
		padding: 0.25rem 0.65rem;
		border: 1px solid var(--line);
		border-radius: 999px;
		background: none;
		color: var(--ink-soft);
		cursor: pointer;
	}
	.ranges button[aria-pressed='true'] {
		border-color: var(--slate);
		color: var(--ink);
		background: var(--panel);
	}
	.numbers {
		margin-top: 1rem;
		font-size: var(--step--1);
		color: var(--ink-soft);
	}
	.numbers summary {
		cursor: pointer;
		width: fit-content;
	}
	.numbers table {
		margin-top: 0.5rem;
		border-collapse: collapse;
		font-variant-numeric: tabular-nums;
	}
	.numbers th,
	.numbers td {
		text-align: left;
		font-weight: 400;
		padding: 0.2rem 1.5rem 0.2rem 0;
		border-bottom: 1px solid var(--line);
	}
	.numbers .n {
		text-align: right;
		padding-right: 0;
	}
</style>
