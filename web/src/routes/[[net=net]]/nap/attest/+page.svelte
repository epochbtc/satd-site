<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, takeNapSubmit } from '#lib/site.svelte.js';
	import { submitSlots, viewOfAnswer } from '#lib/nap-submit.js';
	import { networkName, rate } from '#lib/format.js';
	import NapNav from '#lib/NapNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	// A coin must have confirmed this many blocks before the anchor.
	const age = $derived(net === 'main' ? '4,032 blocks (about four weeks)' : '6 blocks');

	// The submission the gateway answered the form with (script off), shown
	// on the page it was served with, for that network only.
	const served = { net: page.params.net ?? 'main', view: takeNapSubmit() };
	// The fields start with what a refused form sent, and are never written
	// again: a value set on each update would wipe what the visitor typed.
	const initialMessage = slot('ns_message', served.view?.message);
	const initialSignature = slot('ns_signature', served.view?.signature);
	/** The answer to a submission sent with script on, and its network. */
	let sent = $state(/** @type {{ net: string, view: import('#lib/nap-submit.js').SubmitView } | null} */ (null));
	let sending = $state(false);
	const view = $derived(
		sent?.net === net ? sent.view : served.net === net ? served.view : null
	);
	const offered = $derived(site.napSubmitOffered[net] ?? true);
	const ns = $derived(/** @type {Record<string, string | undefined>} */ (submitSlots(offered, view)));
	/** @param {string} n */
	const t = (n) => slot(n, ns[n]);
	/** @param {'nap_submit' | 'nap_submit_global' | 'nap_submit_hourly'} k */
	const limit = (k) => {
		const b = site.limits?.[k];
		return slot(`lim_${k}`, b ? rate(b) : undefined);
	};

	/**
	 * With script on, the form is sent to the JSON API and its answer shown
	 * in place; with script off the browser posts it and the gateway answers
	 * with this page.
	 * @param {SubmitEvent} e
	 */
	async function submit(e) {
		e.preventDefault();
		if (sending) return;
		const form = /** @type {HTMLFormElement} */ (e.currentTarget);
		const data = new FormData(form);
		const at = net;
		sending = true;
		/** @type {import('#lib/nap-submit.js').SubmitView} */
		let answer;
		try {
			const res = await fetch(`/api/v1/${at}/nap/submit`, {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ message: data.get('message') ?? '', signature: data.get('signature') ?? '' }),
				cache: 'no-store'
			});
			answer = viewOfAnswer(res.status, await res.json().catch(() => null));
		} catch {
			answer = viewOfAnswer(0, null);
		}
		sending = false;
		sent = { net: at, view: answer };
	}
</script>

<svelte:head>
	<title>How to attest on {name}</title>
	<meta
		name="description"
		content="Sign a node attestation with a Bitcoin {name} coin of your own: build the message with satd, sign it in Sparrow or on a hardware wallet, and publish it through this site’s node or your own."
	/>
</svelte:head>

<article class="flow">
	<NapNav {net} current="attest" />
	<h1>How to attest</h1>
	<p class="context">
		You sign one statement, a key and a value, with the key of one of your coins, and publish it from a
		satd node of your own. Aggregators, this site’s node among them, collect it from there and count it
		by what the coin holds. Nothing is spent or locked.
	</p>

	<section aria-labelledby="before">
		<h2 id="before">Before you start</h2>
		<div class="prose flow">
			<p>
				<b>Publishing names your coin.</b> An attestation carries its outpoint, so anyone can link your
				statement to that coin, its amount and its history, for good. Sign with a coin you are willing to
				have identified with what you say.
			</p>
			<p>
				<b>Signing can show a key that was hidden.</b> For a coin whose address has never been spent from
				(P2PKH, P2WPKH or a script), the signature publishes its public key or script, which until now only
				a hash stood for. For long-term holdings, weigh that before signing; a Taproot key-path coin
				already shows its key on chain.
			</p>
			<p>
				<b>Your node, reachable over Tor if you like.</b> Your node serves the attestation to every peer
				that asks. Run it over Tor if you do not want the coin linked to your IP address.
			</p>
		</div>
		<ul class="rules prose">
			<li>The coin holds at least 10,000 sats.</li>
			<li>
				It confirmed at least {age} before the anchor; a coinbase coin also waits out its 100 blocks.
			</li>
			<li>It counts until the coin is spent, or until its anchor is 26,208 blocks old, about six months.</li>
			<li>A key is 1 to 128 printable ASCII characters, a value 0 to 128. There is no namespace.</li>
		</ul>
	</section>

	<section aria-labelledby="build">
		<h2 id="build">1. Build the message</h2>
		<p class="prose">
			Run a satd node with <code>-nap=1</code> (or <code>nap=1</code> in its config file), and ask it for
			the message to sign:
		</p>
		<pre><code>{cli} createnapattestation "&lt;txid&gt;:&lt;vout&gt;" "bip_xyz.support" "yes"</code></pre>
		<p class="prose">
			It checks the coin exists, holds enough and is old enough, and answers with the
			<code>message</code>, the <code>address</code> to sign with, the signature <code>formats</code>
			the coin’s script takes, the same request as a <code>psbt</code>, and any <code>warnings</code>.
			The message is five lines and the anchor is a block 6 below the tip:
		</p>
		<pre><code
				>NAP attestation v1
outpoint: &lt;txid&gt;:&lt;vout&gt;
key: bip_xyz.support
value: yes
anchor: &lt;height&gt; &lt;block hash&gt;</code
			></pre>
		<p class="prose">
			Copy it exactly as the node returns it. A wallet that adds a newline at the end, or turns line
			endings into CRLF, signs different text, and the signature does not verify.
		</p>
	</section>

	<section aria-labelledby="sign">
		<h2 id="sign">2. Sign it</h2>
		<dl class="prose">
			<dt>Sparrow, a single-key coin</dt>
			<dd>
				For a native segwit (P2WPKH) or Taproot key-path coin, Sparrow signs the message itself: open its
				message signing from the Tools menu, give it the address from step 1, paste the message whole and
				sign in the BIP 322 format. The signature starts <code>smp</code>.
			</dd>
			<dt>A hardware wallet, through the PSBT</dt>
			<dd>
				Most hardware wallets sign BIP 322 as a PSBT. Pass the coin’s public descriptor as a fourth
				argument to <code>createnapattestation</code> so the PSBT carries the key origins the device
				needs. A Coldcard signs it, shows it as a message, and returns the signed PSBT. Through Sparrow
				(a Ledger, for one) the device sees a transaction with one input, a zero-value
				<code>OP_RETURN</code> and no fee; Sparrow finalizes it and exports the signed transaction in hex.
				It spends nothing: do not broadcast it.
			</dd>
			<dt>Multisig and other scripts</dt>
			<dd>
				The descriptor puts the script in the PSBT. Each cosigner signs it; merge their PSBTs with
				<code>combinepsbt</code>, or use the coordinator’s combined PSBT. The node finalizes
				<code>multi</code>, <code>sortedmulti</code>, <code>multi_a</code> and any other script
				miniscript can satisfy.
			</dd>
			<dt>A legacy P2PKH coin</dt>
			<dd>
				Bitcoin Core’s <code>signmessage</code>, Electrum, Trezor or Jade sign it the old way; the node
				reads that signature as is.
			</dd>
		</dl>
		<pre><code
				>{cli} createnapattestation "&lt;txid&gt;:&lt;vout&gt;" "bip_xyz.support" "yes" \
  "wpkh([a1b2c3d4/84h/0h/0h]xpub6C…/&lt;0;1&gt;/*)"</code
			></pre>
		<p class="prose context">
			A Coldcard signs messages of up to 330 characters, so a key and value longer than about 140
			together do not fit; <code>createnapattestation</code> warns.
		</p>
	</section>

	<section aria-labelledby="submit">
		<h2 id="submit">3. Publish it</h2>
		<p class="prose">
			Hand the message and the signature (or the signed PSBT, or the signed transaction in hex) to a
			satd node that publishes: this site’s, below, or your own. The node checks every rule and refuses
			an attestation that would not count, naming the rule. One it takes it stores, judges again at every
			block, and serves to any peer that asks.
		</p>

		<div
			class="here"
			data-offered={t('ns_offered')}
			data-ns={t('ns_state')}
			data-reason={t('ns_reason')}
			data-replaced={t('ns_replaced')}
		>
			<h3 id="here">Here, through this site’s node</h3>
			<p class="if-not-offered prose">
				This site does not take attestations on the {name} network: publish it from your own node, as
				below.
			</p>
			<div class="if-offered">
				<p class="public prose">
					<b>Attestations are public.</b> What you send here is published: anyone can read its coin, key
					and value, and link your statement to that coin, its amount and its history, for good. This site
					keeps no log of who sent it, and its node keeps nothing of you but the attestation.
				</p>
				<form method="post" action="{prefix}/nap/attest" onsubmit={submit}>
					<label for="message">Message, exactly as <code>createnapattestation</code> returned it</label>
					<textarea
						id="message"
						name="message"
						rows="5"
						autocomplete="off"
						autocapitalize="off"
						spellcheck="false"
						required
						value={initialMessage}
					></textarea>
					<label for="signature">Signature, signed PSBT, or signed transaction in hex</label>
					<textarea
						id="signature"
						name="signature"
						rows="3"
						autocomplete="off"
						autocapitalize="off"
						spellcheck="false"
						required
						value={initialSignature}
					></textarea>
					<div class="row">
						<button type="submit" disabled={sending}>Publish</button>
						<span class="hint">{sending ? 'Sending…' : ''}</span>
					</div>
				</form>
			</div>

			<section class="if-refused answer" aria-labelledby="refused" aria-live="polite">
				<h3 id="refused">Not published</h3>
				<p class="r-invalid">
					That is not a NAP message and a signature. Paste the message whole, five lines from
					<code>NAP attestation v1</code> to the anchor, and the signature, PSBT or transaction whole.
				</p>
				<p class="r-not_offered">This site does not take attestations on the {name} network.</p>
				<p class="r-cross_site">The form was sent from another site. Use the form on this page.</p>
				<p class="r-limited">
					This site takes a few attestations an hour from one visitor: try again in {t('ns_retry')}.
				</p>
				<p class="r-busy">This site is sending as many attestations as it will at once: try again shortly.</p>
				<p class="r-ceiling">
					This site has taken as many new attestations as it will this hour: try again in {t('ns_retry')},
					or publish it from your own node.
				</p>
				<p class="r-malformed">
					The node could not read the message or the signature. The message must be exactly the text
					<code>createnapattestation</code> returned, and a PSBT fully signed.
				</p>
				<p class="r-signature">
					The signature does not verify for this coin, or is in a format the coin’s script does not take.
					The text signed must be the message exactly, signed with the coin’s own key.
				</p>
				<p class="r-coin_missing">
					The coin does not exist at the node’s tip: the outpoint is wrong, or the coin has been spent.
				</p>
				<p class="r-coin_small">The coin holds less than 10,000 sats.</p>
				<p class="r-coin_young">
					The coin confirmed too recently before the anchor: wait, then build and sign the message again.
				</p>
				<p class="r-anchor">
					The anchor block is not on the node’s best chain: build and sign the message again.
				</p>
				<p class="r-stale">The anchor is too old: build and sign the message again.</p>
				<p class="r-not_yet_valid">
					The proof’s timelock is not met yet: send it again once the chain reaches it.
				</p>
				<p class="r-superseded">The node holds a newer attestation for this coin and key.</p>
				<p class="r-key_limit">The node already publishes 32 keys for this coin, the most it takes.</p>
				<p class="r-store_full">
					The node’s attestation store is full: publish it from your own node.
				</p>
				<p class="r-retry">The chain moved while the node checked it: send it again.</p>
				<p class="r-unavailable">The node did not answer: try again later.</p>
			</section>

			<section class="if-accepted answer" aria-labelledby="published" aria-live="polite">
				<h3 id="published">Published</h3>
				<table class="plain" aria-labelledby="published">
					<tbody>
						<tr><th scope="row">Attestation</th><td class="mono">{t('ns_id')}</td></tr>
						<tr><th scope="row">Coin</th><td class="mono">{t('ns_outpoint')}</td></tr>
						<tr><th scope="row">Key</th><td class="mono">{t('ns_key')}</td></tr>
						<tr><th scope="row">Value</th><td class="mono">{t('ns_value')}</td></tr>
						<tr><th scope="row">Anchor</th><td>{t('ns_anchor')}</td></tr>
					</tbody>
				</table>
				<p class="if-replaced prose">It replaces the older attestation the node held for this coin and key.</p>
				<p class="prose">
					This site’s node now serves it to every aggregator that asks, and keeps it while it counts.
				</p>
			</section>

			<table class="plain limits" aria-label="Limits">
				<thead>
					<tr><th scope="col">Limit</th><th scope="col">How many</th></tr>
				</thead>
				<tbody>
					<tr><th scope="row">You, on this site</th><td>{limit('nap_submit')}</td></tr>
					<tr><th scope="row">Everyone, to the node</th><td>{limit('nap_submit_global')}</td></tr>
					<tr><th scope="row">New attestations, everyone</th><td>{limit('nap_submit_hourly')}</td></tr>
				</tbody>
			</table>
		</div>

		<h3 id="own">From your own node</h3>
		<pre><code>{cli} submitnapattestation "$MESSAGE" "smpAkcwRAIg…"
{cli} listnapattestations</code></pre>
		<p class="prose">
			Keep the node running and reachable: an aggregator collects from the publishers it can reach, when
			it connects and once an hour after. Your own node is the one to use if you want the attestation
			served from where you choose, over Tor if you like.
		</p>
		<p class="prose">
			This site’s <a href="{prefix}/nap">report</a> counts what its node collects from other publishers,
			from the next block after it does. An attestation sent through the form above is published by this
			site’s node itself, so other aggregators count it; for this site’s report to count it too, publish
			it from your own node as well.
		</p>
	</section>

	<section aria-labelledby="change">
		<h2 id="change">Changing your mind</h2>
		<p class="prose">
			Sign again with a newer anchor: the newer attestation for the same coin and key replaces the older
			one everywhere it is collected. An empty value withdraws the statement.
			<code>{cli} removenapattestation</code> only stops your node publishing it; copies already collected
			count until they go stale or the coin is spent. For one sent through this site, send the newer
			attestation here too: this site cannot remove one.
		</p>
	</section>

	<p class="context">
		All of it in detail: the <a href="https://epochbtc.github.io/satd/nap.html">Operator Manual’s NAP
		chapter</a>.
	</p>
</article>

<style>
	.context {
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin-bottom: 1rem;
	}
	section {
		margin-top: 3rem;
	}
	h2 {
		margin-bottom: 0.75rem;
	}
	.prose b {
		font-weight: 600;
		color: var(--ink);
	}
	.rules {
		margin: 1.25rem 0 0;
		padding-left: 1.25rem;
	}
	pre {
		margin: 1rem 0;
		padding: 0.75rem 1rem;
		background: var(--panel);
		border-left: 2px solid var(--line);
		font-size: var(--step--1);
	}
	dl {
		margin: 0;
	}
	dt {
		font-weight: 600;
		color: var(--ink);
		margin-top: 1rem;
	}
	dd {
		margin: 0.25rem 0 0;
	}
	h3 {
		margin: 2rem 0 0.5rem;
		font-size: var(--step-0);
	}
	[data-offered='no'] .if-offered,
	[data-offered='no'] .limits,
	[data-offered]:not([data-offered='no']) .if-not-offered,
	[data-ns]:not([data-ns='refused']) .if-refused,
	[data-ns]:not([data-ns='accepted']) .if-accepted,
	[data-replaced]:not([data-replaced='yes']) .if-replaced,
	[data-reason]:not([data-reason='invalid']) .r-invalid,
	[data-reason]:not([data-reason='not_offered']) .r-not_offered,
	[data-reason]:not([data-reason='cross_site']) .r-cross_site,
	[data-reason]:not([data-reason='limited']) .r-limited,
	[data-reason]:not([data-reason='busy']) .r-busy,
	[data-reason]:not([data-reason='ceiling']) .r-ceiling,
	[data-reason]:not([data-reason='malformed']) .r-malformed,
	[data-reason]:not([data-reason='signature']) .r-signature,
	[data-reason]:not([data-reason='coin_missing']) .r-coin_missing,
	[data-reason]:not([data-reason='coin_small']) .r-coin_small,
	[data-reason]:not([data-reason='coin_young']) .r-coin_young,
	[data-reason]:not([data-reason='anchor']) .r-anchor,
	[data-reason]:not([data-reason='stale']) .r-stale,
	[data-reason]:not([data-reason='not_yet_valid']) .r-not_yet_valid,
	[data-reason]:not([data-reason='superseded']) .r-superseded,
	[data-reason]:not([data-reason='key_limit']) .r-key_limit,
	[data-reason]:not([data-reason='store_full']) .r-store_full,
	[data-reason]:not([data-reason='retry']) .r-retry,
	[data-reason]:not([data-reason='unavailable']) .r-unavailable {
		display: none;
	}
	.public {
		padding: 0.75rem 1rem;
		border-left: 2px solid var(--copper);
		background: var(--panel);
	}
	form {
		margin: 1rem 0 0;
	}
	label {
		display: block;
		font-size: var(--step--1);
		color: var(--ink-soft);
		margin: 0.75rem 0 0.25rem;
	}
	textarea {
		display: block;
		box-sizing: border-box;
		width: 100%;
		font: inherit;
		font-family: var(--mono);
		font-size: var(--step--1);
		padding: 0.5rem 0.6rem;
		color: var(--ink);
		background: var(--paper);
		border: 1px solid var(--ink-faint);
		border-radius: 3px;
		resize: vertical;
	}
	.row {
		display: flex;
		gap: 0.75rem;
		align-items: baseline;
		margin-top: 0.75rem;
	}
	button {
		font: inherit;
		padding: 0.45rem 1.1rem;
		color: var(--paper);
		background: var(--slate);
		border: 1px solid var(--slate);
		border-radius: 3px;
		cursor: pointer;
	}
	button:disabled {
		opacity: 0.6;
		cursor: progress;
	}
	textarea:focus-visible,
	button:focus-visible {
		outline: 2px solid var(--copper);
		outline-offset: 2px;
	}
	.hint {
		font-size: var(--step--1);
		color: var(--ink-faint);
	}
	.answer {
		margin-top: 1.5rem;
	}
	.plain {
		border-collapse: collapse;
		width: 100%;
		margin: 1rem 0;
	}
	.plain th,
	.plain td {
		padding: 0.45rem 1.25rem 0.45rem 0;
		text-align: left;
		vertical-align: baseline;
		font-weight: 400;
		border-bottom: 1px solid var(--line);
	}
	.plain thead th {
		font-size: var(--step--1);
		color: var(--ink-faint);
		padding-top: 0;
	}
	.plain tbody th {
		color: var(--ink-soft);
		width: 40%;
	}
	.mono {
		font-family: var(--mono);
		font-size: var(--step--1);
		overflow-wrap: anywhere;
	}
</style>
