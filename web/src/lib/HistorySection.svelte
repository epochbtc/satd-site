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
		The chart needs script. Every kept count is at
		<a href="/api/v1/{net}/network/history" rel="external">its JSON address</a>.
	</p>
</noscript>
{#if points.length >= 2}
	<div class="ranges" role="group" aria-label="Time range">
		{#each RANGES as r (r.key)}
			<button type="button" class="range" aria-pressed={range === r.key} onclick={() => (range = r.key)}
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
	<p class="context">The chart appears once two hourly counts are kept.</p>
{/if}

<style>
	.context {
		margin: 0;
	}
	.ranges {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-bottom: 12px;
	}
	.range {
		font: 500 var(--tiny) / 1.3 var(--sans);
		padding: 4px 10px;
		border: 1px solid var(--line);
		border-radius: 999px;
		background: none;
		color: var(--ink-2);
		cursor: pointer;
	}
	.range:hover {
		border-color: var(--ink-3);
	}
	.range[aria-pressed='true'] {
		border-color: var(--ink);
		background: var(--ink);
		color: var(--bg);
	}
	.numbers {
		margin-top: 8px;
	}
	.numbers table {
		width: auto;
		margin-top: 8px;
	}
	.numbers td {
		padding-right: 1.5rem;
	}
</style>
