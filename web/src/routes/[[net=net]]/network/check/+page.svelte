<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, takeCheck } from '#lib/site.svelte.js';
	import { checkSlots } from '#lib/check.js';
	import { networkName, rate } from '#lib/format.js';
	import SurveyNav from '#lib/SurveyNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);

	// The check the gateway answered the form with: shown on the page it was
	// served with, for that network only, and not on a later visit.
	const served = { net: page.params.net ?? 'main', view: takeCheck() };
	// The field starts with the address checked, and is never written again:
	// a value the page set on each update would wipe what the visitor typed.
	const initialAddress = slot('ck_address', served.view?.address);
	const view = $derived(served.net === net ? served.view : null);
	const offered = $derived(site.checkOffered[net] ?? true);
	const c = $derived(/** @type {Record<string, string | undefined>} */ (checkSlots(offered, view)));
	const limit = $derived(site.limits?.check ? rate(site.limits.check) : undefined);

	/** @param {string} n */
	const t = (n) => slot(n, c[n]);
	const nodeHref = $derived(`${prefix}/network/nodes/${t('ck_id')}`);
</script>

<svelte:head>
	<title>Is my node counted? The {name} network</title>
	<meta
		name="description"
		content="Check whether this site’s crawler reaches your Bitcoin {name} node, and how it counts it."
	/>
</svelte:head>

<article
	data-offered={t('ck_offered')}
	data-ck={t('ck_state')}
	data-reason={t('ck_reason')}
	data-record={t('ck_record')}
	data-id={t('ck_has_id')}
>
	<header class="pagehead">
		<div>
			<h1>Is my node counted?</h1>
			<p class="snap">The crawler dials your node now and shows what it saw.</p>
		</div>
		<SurveyNav {net} current="check" />
	</header>

	<p class="notice if-not-offered">This site does not offer the check for the {name} network.</p>

	<!-- A plain form: nothing on the page changes as it is sent, since an
	     update while the browser reads the form would rewrite the field. -->
	<form class="if-offered card" method="post" action="{prefix}/network/check">
		<label for="address">Your node’s address</label>
		<div class="row">
			<input
				id="address"
				name="address"
				type="text"
				inputmode="url"
				autocomplete="off"
				autocapitalize="off"
				spellcheck="false"
				required
				maxlength="100"
				placeholder="203.0.113.7:8333, or an .onion"
				value={initialAddress}
			/>
			<button type="submit">Check my node</button>
		</div>
		<p class="note">An IP address (with its port if not the default) or an onion. Takes up to a minute.</p>
	</form>

	<section class="if-refused notice" aria-labelledby="refused" aria-live="polite">
		<h2 id="refused">No check this time</h2>
		<p class="r-invalid">
			That is not an address the crawler can dial: give an IP address, <code>ip:port</code>, or an
			onion address.
		</p>
		<p class="r-not_offered">This site does not offer the check for the {name} network.</p>
		<p class="r-cross_site">
			The form was sent from another site. Use the form on this page.
		</p>
		<p class="r-limited">
			This site has had several checks from you in a row: try again in {t('ck_retry')}.
		</p>
		<p class="r-too_soon">
			This address was checked less than ten minutes ago, by you or by someone else: try again in
			{t('ck_retry')}.
		</p>
		<p class="r-busy">The crawler is checking as many addresses as it will at once: try again shortly.</p>
		<p class="r-not_running">
			The crawler is not running now, so it dials nothing (<a href="{prefix}/network">why</a>).
		</p>
		<p class="r-not_dialled">
			The crawler does not dial that address: it is not a public address, it is on a network the
			crawler does not use, its port is one Bitcoin Core never dials, or it is the crawling node’s own.
		</p>
		<p class="r-dial_failed">
			The crawler’s way out to the address failed, so nothing is known of it: try again later.
		</p>
		<p class="r-unavailable">The node did not answer the check: try again later.</p>
	</section>

	<div class="stack if-answer" aria-live="polite">
		<section class="card" aria-labelledby="dial">
			<h2 id="dial">What the dial saw</h2>
			<table class="plain" aria-labelledby="dial">
			<tbody>
				<tr><th scope="row">Address</th><td class="addr">{t('ck_address')}</td></tr>
				<tr><th scope="row">Network</th><td>{t('ck_network')}</td></tr>
				<tr><th scope="row">Reached</th><td>{t('ck_reachable')}</td></tr>
				<tr><th scope="row">Transport</th><td>{t('ck_transport')}</td></tr>
				<tr><th scope="row">Advertises v2</th><td>{t('ck_v2adv')}</td></tr>
				<tr>
					<th scope="row">Implementation</th>
					<td>{t('ck_family')} <span class="faint">{t('ck_confidence')}</span></td>
				</tr>
			</tbody>
		</table>
			<p class="note if-no-record">
				Not the address you are browsing from, or an onion: only the dial is shown.
			</p>
			<p class="note if-missing">
				The crawl has no record of your address yet. It learns addresses from other nodes; a node
				that accepts inbound connections is usually learned within hours.
			</p>
		</section>
		<section class="card if-record" aria-labelledby="record">
			<h2 id="record">Your node in the census</h2>
			<table class="plain" aria-labelledby="record">
				<tbody>
					<tr>
						<th scope="row">ID</th>
						<td class="addr"
							><a class="if-id" href={nodeHref}>{t('ck_id')}</a><span class="if-no-id faint"
								>none: the crawl keeps no files</span
							></td
						>
					</tr>
					<tr><th scope="row">Counted now</th><td>{t('ck_counted')}</td></tr>
					<tr><th scope="row">Last reached</th><td>{t('ck_last_reachable')}</td></tr>
					<tr><th scope="row">Last dialled</th><td>{t('ck_last_dialled')}</td></tr>
					<tr><th scope="row">Transport, as counted</th><td>{t('ck_rec_transport')}</td></tr>
					<tr>
						<th scope="row">Implementation</th>
						<td>{t('ck_rec_family')} <span class="faint">{t('ck_rec_confidence')}</span></td>
					</tr>
					<tr><th scope="row">User agent</th><td>{t('ck_rec_ua')}</td></tr>
					<tr><th scope="row">Height</th><td>{t('ck_rec_height')}</td></tr>
				</tbody>
			</table>
		</section>
	</div>

	<section class="card rules" aria-labelledby="rules">
		<h2 id="rules">How the check works</h2>
		<div class="grid2">
			<table class="plain" aria-labelledby="rules">
				<thead>
					<tr><th scope="col">You check</th><th scope="col">You see</th></tr>
				</thead>
				<tbody>
					<tr>
						<th scope="row">The address you are browsing from</th>
						<td>The dial, the crawl’s record and the node’s ID</td>
					</tr>
					<tr><th scope="row">Any other address, or an onion</th><td>The dial only</td></tr>
				</tbody>
			</table>
			<table class="plain" aria-label="Limits">
				<thead>
					<tr><th scope="col">Limit</th><th scope="col">How many</th></tr>
				</thead>
				<tbody>
					<tr><th scope="row">One address (its IP, any port)</th><td>One check every ten minutes</td></tr>
					<tr><th scope="row">The crawling node</th><td>Four checks at once</td></tr>
					<tr><th scope="row">You, on this site</th><td>{slot('lim_check', limit)}</td></tr>
				</tbody>
			</table>
		</div>
		<p class="note">
			So nobody can look up someone else’s node. A check writes nothing to the crawl and is not
			logged. <a href="{prefix}/network/method">How it is counted</a>.
		</p>
	</section>
</article>

<style>
	[data-offered='no'] .if-offered,
	[data-offered]:not([data-offered='no']) .if-not-offered,
	[data-ck]:not([data-ck='refused']) .if-refused,
	[data-ck]:not([data-ck='answer']) .if-answer,
	[data-record]:not([data-record='none']) .if-no-record,
	[data-record]:not([data-record='missing']) .if-missing,
	[data-record]:not([data-record='present']) .if-record,
	[data-id]:not([data-id='yes']) .if-id,
	[data-id='yes'] .if-no-id,
	[data-reason]:not([data-reason='invalid']) .r-invalid,
	[data-reason]:not([data-reason='not_offered']) .r-not_offered,
	[data-reason]:not([data-reason='cross_site']) .r-cross_site,
	[data-reason]:not([data-reason='limited']) .r-limited,
	[data-reason]:not([data-reason='too_soon']) .r-too_soon,
	[data-reason]:not([data-reason='busy']) .r-busy,
	[data-reason]:not([data-reason='not_running']) .r-not_running,
	[data-reason]:not([data-reason='not_dialled']) .r-not_dialled,
	[data-reason]:not([data-reason='dial_failed']) .r-dial_failed,
	[data-reason]:not([data-reason='unavailable']) .r-unavailable {
		display: none;
	}
	form label {
		display: block;
		margin-bottom: 4px;
	}
	.row {
		display: flex;
		gap: 8px;
		flex-wrap: wrap;
	}
	.row input {
		flex: 1 1 16rem;
		font-family: var(--mono);
	}
	.if-refused h2 {
		font-size: 1.0625rem;
		margin-bottom: 4px;
	}
	.rules {
		margin-top: 16px;
	}
	.rules .grid2 {
		margin-top: 0;
		gap: 16px 32px;
	}
</style>
