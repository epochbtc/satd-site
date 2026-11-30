<script>
	/**
	 * A row's trend: its values over the chosen range as one thin line, the
	 * last value marked. It repeats what the API serves and is hidden from
	 * assistive technology; the row's numbers are the table's.
	 */

	/** @type {{ values: number[] }} */
	let { values } = $props();

	const W = 100;
	const H = 20;
	const PAD = 2.5;
	const path = $derived.by(() => {
		if (values.length < 2) return null;
		const lo = Math.min(...values);
		const hi = Math.max(...values);
		const span = hi - lo || 1;
		const step = W / (values.length - 1);
		// A flat series sits in the middle, not on the floor.
		const y = (/** @type {number} */ v) =>
			hi === lo ? H / 2 : H - PAD - ((v - lo) / span) * (H - 2 * PAD);
		return {
			d: values.map((v, i) => `${i ? 'L' : 'M'}${(i * step).toFixed(2)},${y(v).toFixed(2)}`).join(''),
			end: y(values[values.length - 1])
		};
	});
</script>

{#if path}
	<svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" width="100%" height={H} aria-hidden="true" focusable="false">
		<path d={path.d} />
		<circle cx={W} cy={path.end} r="2" />
	</svg>
{/if}

<style>
	svg {
		display: block;
		overflow: visible;
	}
	path {
		fill: none;
		stroke: var(--slate);
		stroke-width: 1.5;
		vector-effect: non-scaling-stroke;
		stroke-linejoin: round;
	}
	circle {
		fill: var(--slate);
		vector-effect: non-scaling-stroke;
	}
	@media (forced-colors: active) {
		path {
			stroke: CanvasText;
		}
		circle {
			fill: CanvasText;
		}
	}
</style>
