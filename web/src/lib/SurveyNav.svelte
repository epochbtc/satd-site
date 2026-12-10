<script>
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
</script>

<nav class="subnav survey" aria-label="Network census">
	{#each PAGES as [path, label] (path)}
		<a
			class:act={path === 'check'}
			href={path ? `${base}/${path}` : base}
			aria-current={path === current ? 'page' : undefined}>{label}</a
		>
	{/each}
</nav>

<style>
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
