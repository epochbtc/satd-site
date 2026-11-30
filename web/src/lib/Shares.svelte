<script>
	/**
	 * Counts that add up to one whole, one row each: the label, the count, its
	 * share, and a bar the length of the share. Every value is text in the
	 * page (the gateway writes it in), so the list reads the same with script
	 * off and to a screen reader; the bar repeats the share for the eye and is
	 * hidden from assistive technology.
	 *
	 * @typedef {object} Row
	 * @property {string} key
	 * @property {string} label
	 * @property {string} [note]
	 * @property {string} count  as written, `9,000`
	 * @property {string} share  as written, `42.9%`, or `<0.1%`
	 * @property {string} width  the bar's length: the share, never under `0.1%` for a count
	 */

	/** @type {{ rows: Row[], label: string, quiet?: boolean, hideZero?: boolean }} */
	let { rows, label, quiet = false, hideZero = false } = $props();
</script>

<ul class="shares" class:quiet class:hide-zero={hideZero} aria-label={label}>
	{#each rows as row (row.key)}
		<li data-n={row.count}>
			<span class="label">{row.label}</span>
			<span class="count num">{row.count}</span>
			<span class="share">{row.share}</span>
			{#if row.note}<span class="note">{row.note}</span>{/if}
			<svg class="bar" aria-hidden="true" width="100%" height="6" focusable="false">
				<rect class="track" x="0" y="2.5" width="100%" height="1" />
				<rect class="fill" x="0" y="0" width={row.width} height="6" rx="3" />
			</svg>
		</li>
	{/each}
</ul>

<style>
	.shares {
		list-style: none;
		padding: 0;
		margin: 0;
	}
	li {
		display: grid;
		grid-template-columns: 1fr auto 4.25rem;
		column-gap: 0.75rem;
		align-items: baseline;
		padding: 0.6rem 0 0.15rem;
	}
	.hide-zero li[data-n='0'] {
		display: none;
	}
	.label {
		min-width: 0;
	}
	.note {
		grid-column: 1 / -1;
		font-size: var(--step--1);
		line-height: 1.45;
		color: var(--ink-faint);
		margin-top: 0.1rem;
	}
	.count {
		text-align: right;
	}
	.share {
		text-align: right;
		font-size: var(--step--1);
		color: var(--ink-soft);
		font-variant-numeric: lining-nums tabular-nums;
	}
	.bar {
		grid-column: 1 / -1;
		display: block;
		margin-top: 0.4rem;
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
	.quiet .count {
		color: var(--ink-soft);
	}

	@media (forced-colors: active) {
		.fill {
			fill: CanvasText;
		}
	}
</style>
