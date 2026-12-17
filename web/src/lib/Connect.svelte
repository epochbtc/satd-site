<script module>
	/**
	 * The ways to connect to this node, drawn from a list: each a title, a
	 * line on what it is for, the addresses to copy, and an action. A new
	 * way in is a new entry in the list a page passes.
	 *
	 * One or two entries are shown whole, one under the other. From three,
	 * they become tabs once the page runs; with script off every entry is
	 * shown, so nothing is out of reach.
	 *
	 * @typedef {object} Method
	 * @property {string} id
	 * @property {string} tab  the entry's name on its tab: "AI agent"
	 * @property {string} [hint]  a few words under the tab's name
	 * @property {string} title
	 * @property {string} pitch  one line
	 * @property {(string | { text: string, id: string })[]} [points]  short list items, if any; an `id` lets a page hide one with script off
	 * @property {{ label: string, text: string, id?: string, lang?: string }[]} endpoints  an `id` lets a page hide one with script off; `lang` (rust, go) colours code
	 * @property {{ label: string, href: string, primary?: boolean, external?: boolean }[]} [actions]
	 */
	export {};
</script>

<script>
	import { onMount } from 'svelte';
	import Endpoint from './Endpoint.svelte';

	/** @type {{ methods: Method[], label?: string }} */
	let { methods, label = 'Ways to connect' } = $props();

	let mounted = $state(false);
	onMount(() => {
		mounted = true;
	});
	const tabbed = $derived(mounted && methods.length > 2);
	let chosen = $state(/** @type {string | null} */ (null));
	const current = $derived(methods.find((m) => m.id === chosen)?.id ?? methods[0]?.id);

	/** @param {KeyboardEvent} e */
	function key(e) {
		const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
		const at = methods.findIndex((m) => m.id === current);
		const to =
			e.key === 'Home'
				? 0
				: e.key === 'End'
					? methods.length - 1
					: step === undefined
						? -1
						: (at + step + methods.length) % methods.length;
		if (to < 0) return;
		e.preventDefault();
		chosen = methods[to].id;
		document.getElementById(`connect-tab-${chosen}`)?.focus();
	}
</script>

<div class="connect" class:tabbed>
	{#if tabbed}
		<div class="tabs" role="tablist" aria-label={label}>
			{#each methods as m (m.id)}
				<button
					type="button"
					class="tab"
					role="tab"
					id="connect-tab-{m.id}"
					aria-selected={m.id === current}
					aria-controls="connect-{m.id}"
					tabindex={m.id === current ? 0 : -1}
					onclick={() => (chosen = m.id)}
					onkeydown={key}>{m.tab}{#if m.hint}<small>{m.hint}</small>{/if}</button
				>
			{/each}
		</div>
	{/if}
	{#each methods as m (m.id)}
		<section
			class="panel"
			id="connect-{m.id}"
			role={tabbed ? 'tabpanel' : undefined}
			aria-labelledby={tabbed ? `connect-tab-${m.id}` : `connect-title-${m.id}`}
			hidden={tabbed && m.id !== current}
		>
			<div class="what">
				{#if !tabbed}<p class="kind">{m.tab}</p>{/if}
				<h3 id="connect-title-{m.id}">{m.title}</h3>
				<p>{m.pitch}</p>
				{#if m.points?.length}
					<ul>
						{#each m.points as point (typeof point === 'string' ? point : point.id)}{#if typeof point === 'string'}<li>{point}</li>{:else}<li id={point.id}>{point.text}</li>{/if}{/each}
					</ul>
				{/if}
				{#if m.actions?.length}
					<div class="cta">
						{#each m.actions as a (a.href)}
							<a class="btn" class:primary={a.primary} href={a.href} rel={a.external ? 'external' : undefined}
								>{a.label}</a
							>
						{/each}
					</div>
				{/if}
			</div>
			<div class="endpoints">
				{#each m.endpoints as e (e.label)}
					<Endpoint label={e.label} text={e.text} id={e.id} lang={e.lang} />
				{/each}
			</div>
		</section>
	{/each}
</div>

<style>
	.connect {
		background: var(--surface);
		border: 1px solid var(--line);
		border-radius: var(--radius);
		overflow: hidden;
	}
	.tabs {
		display: flex;
		flex-wrap: wrap;
		border-bottom: 1px solid var(--line);
	}
	.tab {
		flex: 1 1 140px;
		text-align: left;
		padding: 14px 16px;
		background: transparent;
		border: 0;
		border-right: 1px solid var(--line);
		border-bottom: 3px solid transparent;
		cursor: pointer;
		color: var(--ink-2);
		font: 500 0.9375rem var(--sans);
	}
	.tab:last-child {
		border-right: 0;
	}
	.tab small {
		display: block;
		font-size: 0.75rem;
		color: var(--ink-3);
		font-weight: 400;
	}
	.tab[aria-selected='true'] {
		color: var(--ink);
		border-bottom-color: var(--accent);
		background: var(--bg);
	}
	.tab:focus-visible {
		outline-offset: -2px;
	}
	.panel {
		padding: 20px;
		display: grid;
		grid-template-columns: minmax(0, 1fr) minmax(0, 1.3fr);
		gap: 24px;
	}
	.panel[hidden] {
		display: none;
	}
	.panel + .panel {
		border-top: 1px solid var(--line);
	}
	.kind {
		font: 600 0.75rem/1.2 var(--sans);
		letter-spacing: 0.06em;
		text-transform: uppercase;
		color: var(--accent-text);
		margin: 0 0 6px;
	}
	h3 {
		font-size: 1.1875rem;
		margin: 0 0 6px;
	}
	.what p:not(.kind),
	.what ul {
		margin: 0 0 10px;
		color: var(--ink-2);
		font-size: 0.9375rem;
	}
	.what ul {
		padding-left: 18px;
	}
	.what .cta {
		margin-top: 14px;
	}
	.endpoints {
		display: grid;
		gap: 10px;
		min-width: 0;
		align-content: start;
	}
	@media (max-width: 760px) {
		.panel {
			grid-template-columns: minmax(0, 1fr);
			padding: 16px;
		}
		.tab {
			border-right: 0;
		}
	}
</style>
