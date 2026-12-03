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

<nav class="nap" aria-label="Node attestations">
	{#each PAGES as [path, label] (path)}
		<a href={path ? `${base}/${path}` : base} aria-current={path === current ? 'page' : undefined}
			>{label}</a
		>
	{/each}
</nav>

<style>
	.nap {
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
		font-size: var(--step--1);
		margin-bottom: 2rem;
	}
	a {
		color: var(--ink-soft);
		text-decoration: none;
	}
	a:hover {
		color: var(--ink);
	}
	a[aria-current='page'] {
		color: var(--ink);
		text-decoration: underline;
		text-decoration-color: var(--slate);
		text-decoration-thickness: 2px;
		text-underline-offset: 0.35em;
	}
</style>
