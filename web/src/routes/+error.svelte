<script>
	import { page } from '$app/state';
</script>

<svelte:head>
	<title>Not found</title>
</svelte:head>

<article>
	<header class="pagehead">
		<div>
			<h1>{page.status === 404 ? 'Nothing here' : 'Something went wrong'}</h1>
			<p class="snap">
				{#if page.status === 404}
					This site has no page at that address.
				{:else}
					The page could not be shown. Try again in a moment.
				{/if}
			</p>
		</div>
	</header>
	<a class="btn primary" href="/">Go to the home page</a>
</article>
