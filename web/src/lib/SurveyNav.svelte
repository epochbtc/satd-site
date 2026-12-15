<script>
	import { slot } from '#lib/slot.js';
	import { site } from '#lib/site.svelte.js';

	/** The network census's pages, for the network the visitor is on. */

	/** @type {{ net: string, current: '' | 'software' | 'transport' | 'networks' | 'countries' | 'nodes' | 'check' | 'archive' | 'api' | 'method' }} */
	let { net, current } = $props();

	const PAGES = /** @type {const} */ ([
		['', 'Overview'],
		['software', 'Software'],
		['transport', 'Transport'],
		['networks', 'Networks'],
		['countries', 'Countries'],
		['nodes', 'Nodes'],
		['archive', 'Archive'],
		['api', 'API'],
		['method', 'How it is counted'],
		['check', 'Check my node']
	]);
	const base = $derived(`${net === 'main' ? '' : `/${net}`}/network`);
	// Where the site offers no check, the nav leaves its link out.
	const offered = $derived(slot('ck_offered', (site.checkOffered[net] ?? true) ? 'yes' : 'no'));
</script>

<nav class="subnav survey" aria-label="Network census" data-offered={offered}>
	{#each PAGES as [path, label] (path)}
		<a
			class:act={path === 'check'}
			class:check={path === 'check'}
			href={path ? `${base}/${path}` : base}
			aria-current={path === current ? 'page' : undefined}>{label}</a
		>
	{/each}
</nav>

<style>
	[data-offered='no'] .check {
		display: none;
	}
	.survey {
		flex: 1 1 26rem;
		justify-content: flex-end;
		max-width: 38rem;
	}
	@media (max-width: 760px) {
		.survey {
			justify-content: flex-start;
			max-width: none;
		}
	}
</style>
