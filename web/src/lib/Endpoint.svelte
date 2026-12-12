<script>
	/**
	 * One address or command to copy: a label, the text, and a Copy button.
	 * The button needs script, so it is drawn once the page runs; the text
	 * is on the page either way, to select by hand.
	 */
	import { onMount } from 'svelte';

	/** @type {{ label: string, text: string, wrap?: boolean, id?: string }} */
	let { label, text, wrap = false, id = undefined } = $props();

	let mounted = $state(false);
	let copied = $state(false);
	/** @type {ReturnType<typeof setTimeout> | undefined} */
	let timer;
	/** @type {HTMLPreElement | undefined} */
	let pre = $state();
	onMount(() => {
		mounted = true;
		return () => clearTimeout(timer);
	});

	async function copy() {
		try {
			await navigator.clipboard.writeText(text);
			copied = true;
			clearTimeout(timer);
			timer = setTimeout(() => (copied = false), 1500);
		} catch {
			// No clipboard (an old browser, a refused permission): select the
			// text, to copy by hand.
			if (!pre) return;
			const range = document.createRange();
			range.selectNodeContents(pre);
			const selection = getSelection();
			selection?.removeAllRanges();
			selection?.addRange(range);
		}
	}
</script>

<div class="ep" {id}>
	<div class="ep-top">
		<span>{label}</span>
		{#if mounted}
			<button type="button" class="copy" onclick={copy} aria-label="Copy: {label}"
				><span aria-live="polite">{copied ? 'Copied' : 'Copy'}</span></button
			>
		{/if}
	</div>
	<pre class:wrapped={wrap} bind:this={pre}>{text}</pre>
</div>
