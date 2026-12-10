<script>
	/**
	 * The countries table as a shaded map: one colour per country, from its
	 * count, never a dot per node. It repeats the table for the eye and is
	 * drawn only with script: the outlines (Natural Earth's 1:110m
	 * countries, about 18 kB compressed) are fetched from this site when the
	 * page has rows to draw, so no other page carries them.
	 */
	import { countryName } from './countries.js';
	import { count } from './format.js';

	/** @type {{ countries: { code: string, count: number }[] }} */
	let { countries } = $props();

	/** @typedef {{ viewBox: string, shapes: { c: string | null, d: string }[] }} World */
	/** @type {World | null} */
	let world = $state(null);
	let failed = $state(false);

	$effect(() => {
		let live = true;
		fetch('/world-110m.json')
			.then((r) => (r.ok ? r.json() : Promise.reject(new Error(String(r.status)))))
			.then((/** @type {World} */ w) => {
				if (live) world = w;
			})
			.catch(() => {
				if (live) failed = true;
			});
		return () => {
			live = false;
		};
	});

	/** Five steps, each twice the one before, up to the largest count. */
	const STEPS = 5;
	const max = $derived(Math.max(1, ...countries.map((c) => c.count)));
	const byCode = $derived(new Map(countries.map((c) => [c.code, c.count])));
	/** The step a count falls in, 1 to STEPS. @param {number} n */
	function step(n) {
		for (let s = 1; s < STEPS; s++) if (n <= max / 2 ** (STEPS - s)) return s;
		return STEPS;
	}
	/** The smallest count of each step, for the legend. */
	const bounds = $derived(
		Array.from({ length: STEPS }, (_, i) => (i === 0 ? 1 : Math.floor(max / 2 ** (STEPS - i)) + 1))
	);
</script>

{#if world}
	<figure class="map">
		<svg viewBox={world.viewBox} role="img" aria-label="A map shading each country by its count in the table above">
			{#each world.shapes as shape, i (i)}
				{@const n = shape.c ? byCode.get(shape.c) : undefined}
				<path d={shape.d} class={n ? `s${step(n)}` : 'none'}
					>{#if shape.c}<title
							>{countryName(shape.c)}: {n ? `${count(n)} nodes` : 'no row of its own'}</title
						>{/if}</path
				>
			{/each}
		</svg>
		<figcaption>
			<ol class="legend" aria-label="Nodes per country">
				{#each bounds as b, i (i)}
					<li><span class={`key s${i + 1}`}></span>{count(b)}{i === STEPS - 1 ? ' and more' : ''}</li>
				{/each}
				<li><span class="key none"></span>No row of its own</li>
			</ol>
		</figcaption>
	</figure>
{:else if failed}
	<p class="context">The map’s outlines did not load; the table above has every number.</p>
{/if}

<style>
	.map {
		margin: 0;
	}
	svg {
		display: block;
		width: 100%;
		height: auto;
		/* A shape that crosses the antimeridian runs past the edge. */
		overflow: hidden;
	}
	path {
		stroke: var(--surface);
		stroke-width: 0.25;
		stroke-linejoin: round;
	}
	.none {
		fill: var(--bg);
		stroke: var(--line);
	}
	/* One hue, the data marks' blue, from faint to full. */
	.s1 {
		fill: color-mix(in srgb, var(--bar) 20%, var(--surface));
	}
	.s2 {
		fill: color-mix(in srgb, var(--bar) 38%, var(--surface));
	}
	.s3 {
		fill: color-mix(in srgb, var(--bar) 56%, var(--surface));
	}
	.s4 {
		fill: color-mix(in srgb, var(--bar) 78%, var(--surface));
	}
	.s5 {
		fill: var(--bar);
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
		list-style: none;
		padding: 0;
		margin: 0.5rem 0 0;
		font-size: var(--small);
		color: var(--ink-2);
		font-variant-numeric: lining-nums tabular-nums;
	}
	.key {
		display: inline-block;
		width: 0.8rem;
		height: 0.8rem;
		margin-right: 0.35rem;
		vertical-align: -0.1rem;
		border-radius: 2px;
	}
	.key.none {
		border: 1px solid var(--line);
	}
	.key.s1 {
		background: color-mix(in srgb, var(--bar) 20%, var(--surface));
	}
	.key.s2 {
		background: color-mix(in srgb, var(--bar) 38%, var(--surface));
	}
	.key.s3 {
		background: color-mix(in srgb, var(--bar) 56%, var(--surface));
	}
	.key.s4 {
		background: color-mix(in srgb, var(--bar) 78%, var(--surface));
	}
	.key.s5 {
		background: var(--bar);
	}
</style>
