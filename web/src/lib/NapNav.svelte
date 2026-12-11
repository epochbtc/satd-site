<script>
	/** NAP's pages, for the network the visitor is on. */

	/** @type {{ net: string, current: '' | 'key' | 'attest' }} */
	let { net, current } = $props();

	const PAGES = /** @type {const} */ ([
		['', 'Report'],
		['attest', 'How to attest']
	]);
	const base = $derived(`${net === 'main' ? '' : `/${net}`}/nap`);
</script>

<nav class="subnav nap" aria-label="Node attestations">
	{#each PAGES as [path, label] (path)}
		<a
			class:act={path === 'attest'}
			href={path ? `${base}/${path}` : base}
			aria-current={path === current ? 'page' : undefined}>{label}</a
		>
	{/each}
</nav>

<style>
	.nap {
		margin-bottom: 1rem;
	}
</style>
