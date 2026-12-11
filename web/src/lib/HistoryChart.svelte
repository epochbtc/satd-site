<script>
	/**
	 * One count over the chosen range (the reachable total unless `pick`
	 * says otherwise): one line over its area, the newest point marked, a y axis on round
	 * steps, the first and last times on the x axis. Hovering, or the arrow
	 * keys once the chart has focus, moves a crosshair and reads out that
	 * point. The same numbers are in the table under it. To assistive
	 * technology it is a slider over the points, its value the point read.
	 */
	import { count, datetime } from './format.js';
	import { scale } from './history.js';

	/**
	 * @type {{
	 *   points: import('./history.js').Point[],
	 *   label: string,
	 *   pick?: (p: import('./history.js').Point) => number,
	 *   format?: (v: number) => string,
	 *   unit?: string
	 * }}
	 */
	let { points, label, pick = (p) => p.reachable.total, format = count, unit = 'nodes' } = $props();

	const H = 220;
	const LEFT = 52;
	const RIGHT = 8;
	const TOP = 8;
	const BOTTOM = 24;
	let width = $state(560);
	/** @type {number | null} */
	let at = $state(null);

	const values = $derived(points.map(pick));
	const y = $derived(scale(values));
	const t0 = $derived(points[0]?.t ?? 0);
	const t1 = $derived(points.at(-1)?.t ?? 1);
	/** @param {number} t */
	const xOf = (t) => LEFT + ((t - t0) / (t1 - t0 || 1)) * (width - LEFT - RIGHT);
	/** @param {number} v */
	const yOf = (v) => TOP + (1 - (v - y.lo) / (y.hi - y.lo || 1)) * (H - TOP - BOTTOM);
	const d = $derived(
		points.map((p, i) => `${i ? 'L' : 'M'}${xOf(p.t).toFixed(1)},${yOf(pick(p)).toFixed(1)}`).join('')
	);
	/** The line closed down to the x axis: the area under it. */
	const area = $derived(
		points.length
			? `${d}L${xOf(t1).toFixed(1)},${H - BOTTOM}L${xOf(t0).toFixed(1)},${H - BOTTOM}Z`
			: ''
	);
	const last = $derived(points.at(-1));
	const shown = $derived(at === null ? null : points[at]);
	const valuetext = $derived.by(() => {
		const p = points[at ?? points.length - 1];
		return p ? `${format(pick(p))} ${unit} at ${datetime(p.t)}` : '';
	});
	/** A time on the x axis: the date, or the hour within one day. */
	const short = $derived((/** @type {number} */ t) =>
		t1 - t0 <= 86_400 ? datetime(t).slice(11) : datetime(t).slice(0, 10)
	);

	/** @param {PointerEvent} e */
	function move(e) {
		const box = /** @type {SVGElement} */ (e.currentTarget).getBoundingClientRect();
		const x = e.clientX - box.left;
		let best = 0;
		for (let i = 1; i < points.length; i++) {
			if (Math.abs(xOf(points[i].t) - x) < Math.abs(xOf(points[best].t) - x)) best = i;
		}
		at = best;
	}
	/** @param {KeyboardEvent} e */
	function key(e) {
		const last = points.length - 1;
		const step = { ArrowLeft: -1, ArrowRight: 1, Home: -last, End: last }[e.key];
		if (step === undefined) return;
		e.preventDefault();
		at = Math.min(last, Math.max(0, (at ?? last) + step));
	}
</script>

<figure class="chart" bind:clientWidth={width}>
	<!-- The crosshair walks the points: a slider over them, its value read
	     out as the point's count and time. -->
	<svg
		width="100%"
		height={H}
		role="slider"
		aria-label="{label} over time"
		aria-valuemin={0}
		aria-valuemax={Math.max(0, points.length - 1)}
		aria-valuenow={at ?? points.length - 1}
		aria-valuetext={valuetext}
		tabindex="0"
		onpointermove={move}
		onpointerleave={() => (at = null)}
		onkeydown={key}
		onblur={() => (at = null)}
	>
		{#each y.ticks as tick (tick)}
			<line class="grid" x1={LEFT} x2={width - RIGHT} y1={yOf(tick)} y2={yOf(tick)} />
			<text class="tick" x={LEFT - 8} y={yOf(tick)} dy="0.32em" text-anchor="end">{format(tick)}</text>
		{/each}
		<text class="tick" x={LEFT} y={H - 6}>{short(t0)}</text>
		<text class="tick" x={width - RIGHT} y={H - 6} text-anchor="end">{short(t1)}</text>
		<path class="area" d={area} />
		<path class="line" {d} />
		{#if last && !shown}
			<circle class="now" cx={xOf(last.t)} cy={yOf(pick(last))} r="5" />
		{/if}
		{#if shown}
			<line class="cross" x1={xOf(shown.t)} x2={xOf(shown.t)} y1={TOP} y2={H - BOTTOM} />
			<circle class="dot" cx={xOf(shown.t)} cy={yOf(pick(shown))} r="4" />
		{/if}
	</svg>
	<figcaption class="readout" aria-live="polite">
		{#if shown}
			<span class="num">{format(pick(shown))}</span> {unit} at {datetime(shown.t)}
		{:else}
			Hover or use the arrow keys to read a point.
		{/if}
	</figcaption>
</figure>

<style>
	.chart {
		margin: 0;
	}
	svg {
		display: block;
		overflow: visible;
		touch-action: pan-y;
	}
	svg:focus-visible {
		outline: 2px solid var(--bar);
		outline-offset: 4px;
	}
	.grid {
		stroke: var(--line);
		stroke-width: 1;
	}
	.tick {
		fill: var(--ink-3);
		font-size: 0.75rem;
		font-variant-numeric: tabular-nums;
	}
	.area {
		fill: var(--bar-soft);
	}
	/* The newest point: the one live thing on the chart. */
	.now {
		fill: var(--accent);
	}
	.line {
		fill: none;
		stroke: var(--bar);
		stroke-width: 2.5;
		stroke-linejoin: round;
	}
	.cross {
		stroke: var(--ink-3);
		stroke-width: 1;
	}
	.dot {
		fill: var(--bar);
		stroke: var(--surface);
		stroke-width: 2;
	}
	.readout {
		margin-top: 0.25rem;
		font-size: var(--small);
		color: var(--ink-2);
		min-height: 1.6em;
	}
	@media (forced-colors: active) {
		.line {
			stroke: CanvasText;
		}
		.dot,
		.now {
			fill: CanvasText;
		}
		.area {
			fill: none;
		}
	}
</style>
