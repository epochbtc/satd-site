<script>
	import { page } from '$app/state';
	import { slot } from '#lib/slot.js';
	import { site, takeNapSubmit } from '#lib/site.svelte.js';
	import { onMount } from 'svelte';
	import { earnStamp, stampCommand, submitSlots, viewOfAnswer } from '#lib/nap-submit.js';
	import { defaultWorkers } from '#lib/mcp.js';
	import { SOLVER_INSTALL } from '#lib/mcp-page.js';
	import { count, networkName, rate } from '#lib/format.js';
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
	const initialStamp = slot('ns_stamp_value', served.view?.stamp);
	/** The answer to a submission sent with script on, and its network. */
	let sent = $state(/** @type {{ net: string, view: import('#lib/nap-submit.js').SubmitView } | null} */ (null));
	let sending = $state(false);
	let mounted = $state(false);
	onMount(() => (mounted = true));
	// The stamp this page earns, with script on.
	let earning = $state(false);
	let hashes = $state(0);
	let difficulty = $state(0);
	/** @type {AbortController | null} */
	let controller = null;
	$effect(() => () => controller?.abort());
	const view = $derived(
		sent?.net === net ? sent.view : served.net === net ? served.view : null
	);
	const offered = $derived(site.napSubmitOffered[net] ?? true);
	// Over the onion a submission carries a proof-of-work stamp. The page
	// was served with a challenge for its own network; with script off the
	// visitor solves it on the command line and pastes the stamp.
	const stampOffer = $derived(site.napStamp[net] ?? { asked: site.napStampAsked });
	const ns = $derived(
		/** @type {Record<string, string | undefined>} */ (submitSlots(offered, view, stampOffer))
	);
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
		// A stamp pasted from the command line goes as it is; with none, and
		// one needed, the page earns it first.
		/** @type {string | { challenge: string, counter: number } | undefined} */
		let stamp = String(data.get('stamp') ?? '').trim() || undefined;
		if (!stamp && site.napStampAsked) {
			controller?.abort();
			controller = new AbortController();
			earning = true;
			hashes = 0;
			difficulty = 0;
			try {
				stamp = await earnStamp(at, {
					workers: defaultWorkers(),
					signal: controller.signal,
					onChallenge: (c) => (difficulty = c.difficulty),
					onProgress: (p) => (hashes = p.hashes)
				});
			} catch {
				earning = false;
				sending = false;
				sent = { net: at, view: { accepted: null, refusal: 'unavailable', retry_after_secs: null } };
				return;
			}
			earning = false;
		}
		try {
			const res = await fetch(`/api/v1/${at}/nap/submit`, {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					message: data.get('message') ?? '',
					signature: data.get('signature') ?? '',
					...(stamp ? { stamp } : {})
				}),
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
		content="Sign a statement with a Bitcoin {name} coin of your own: build the message, sign it in your wallet, and publish it here or from a satd node of your own."
	/>
</svelte:head>

<article
	data-offered={t('ns_offered')}
	data-ns={t('ns_state')}
	data-reason={t('ns_reason')}
	data-replaced={t('ns_replaced')}
	data-stamp={t('ns_stamp')}
>
	<header class="pagehead">
		<div>
			<h1>How to attest</h1>
			<p class="snap">
				Sign a key and a value with the key of one of your coins, then publish it. Nothing is spent or
				locked.
			</p>
		</div>
		<NapNav {net} current="attest" />
	</header>

	<ol class="steps">
		<li><a href="#build">Build the message</a>: five lines naming your coin, a key and a value.</li>
		<li><a href="#sign">Sign it</a> in your wallet, with the coin’s key.</li>
		<li>
			<a href="#publish">Paste both and publish</a><span class="if-offered"
				>: no node of your own needed, and this site’s report counts it by the next block.</span
			><span class="if-not-offered">, from a satd node of your own.</span>
		</li>
	</ol>

	<section aria-labelledby="build">
		<h2 id="build">1. Build the message</h2>
		<p class="context">Five lines. The anchor is a recent block on the best chain: its height and hash.</p>
		<pre><code
				>NAP attestation v1
outpoint: &lt;txid&gt;:&lt;vout&gt;
key: bip_xyz.support
value: yes
anchor: &lt;height&gt; &lt;block hash&gt;</code
			></pre>
		<p class="context">
			A satd node with <code>-nap=1</code> writes it, checks the coin first, and anchors 6 blocks below
			the tip:
		</p>
		<pre><code>{cli} createnapattestation "&lt;txid&gt;:&lt;vout&gt;" "bip_xyz.support" "yes"</code></pre>
		<p class="context">
			It answers with the <code>message</code>, the <code>address</code> to sign with, the signature
			<code>formats</code> the coin’s script takes, the same request as a <code>psbt</code>, and any
			<code>warnings</code>.
		</p>
		<p class="context">
			Without a node, write the five lines yourself: the txid and the block hash in lowercase hex as
			explorers show them, the numbers in decimal, and a block about 6 below the tip as the anchor.
		</p>
		<p class="note">
			The text signed must be exactly this, with no newline after the last line. A wallet that adds one,
			or turns line endings into CRLF, signs different text, and the signature does not verify.
		</p>
	</section>

	<section aria-labelledby="sign">
		<h2 id="sign">2. Sign it</h2>
		<dl class="terms">
			<dt>Sparrow, a single-key coin</dt>
			<dd>
				For a native segwit (P2WPKH) or Taproot key-path coin: Tools, message signing, the coin’s
				address, the message pasted whole, BIP 322 format. The signature starts <code>smp</code>.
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
		<p class="note">
			A Coldcard signs messages of up to 330 characters, so a key and value longer than about 140
			together do not fit; <code>createnapattestation</code> warns.
		</p>
	</section>

	<section class="card" aria-labelledby="before">
		<h2 id="before">Before you publish</h2>
		<dl class="terms three">
			<div>
				<dt>Publishing names your coin</dt>
				<dd>
					An attestation carries its outpoint, so anyone can link your statement to that coin, its
					amount and its history, for good. Sign with a coin you are willing to have identified with
					what you say.
				</dd>
			</div>
			<div>
				<dt>Signing can show a key that was hidden</dt>
				<dd>
					For a coin whose address has never been spent from (P2PKH, P2WPKH or a script), the signature
					publishes its public key or script, which until now only a hash stood for. For long-term
					holdings, weigh that before signing; a Taproot key-path coin already shows its key on chain.
				</dd>
			</div>
			<div>
				<dt>Which coins count</dt>
				<dd>
					At least 10,000 sats, confirmed at least {age} before the anchor; a coinbase coin also waits
					out its 100 blocks. It counts until the coin is spent, or until its anchor is 26,208 blocks
					old, about six months.
				</dd>
			</div>
		</dl>
		<p class="note">A key is 1 to 128 printable ASCII characters, a value 0 to 128. There is no namespace.</p>
	</section>

	<section class="card" aria-labelledby="publish">
		<h2 id="publish">3. Publish it</h2>
		<p class="notice if-not-offered">
			This site does not take attestations on the {name} network: <a href="#own">publish it from your own
			node</a>.
		</p>
		<div class="if-offered">
			<p class="context">
				This site’s node checks every rule, refuses an attestation that would not count, naming the
				rule, and publishes one it takes. <a href="{prefix}/nap">This site’s report</a> counts it by the
				next block.
			</p>
			<p class="notice">
				<b>Attestations are public.</b> What you send here is published: anyone can read its coin, key
				and value, and link your statement to that coin, its amount and its history, for good. This site
				keeps no log of who sent it, and its node keeps nothing of you but the attestation.
			</p>
			<form method="post" action="{prefix}/nap/attest" onsubmit={submit}>
				<label for="message">Message, all five lines</label>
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
				<div class="stamp if-stamp">
					<p class="context">
						Over the onion each attestation carries a small proof of work, a stamp: about
						{t('ns_stamp_difficulty')} hashes, 20 to 30 seconds of one core.
						{#if mounted}This page earns it when you publish: keep the page open until it is sent.{/if}
					</p>
					<div class="if-challenge">
						<p class="context">
							{mounted ? 'Or, without script,' : 'With script off,'} install the solver, run the command,
							and paste the line it prints below. The challenge is good through block
							{t('ns_stamp_through')}.
						</p>
						<pre><code>{SOLVER_INSTALL}
{stampCommand(t('ns_stamp_challenge'))}</code></pre>
					</div>
					<p class="notice if-stamp-wait">
						This page carries no challenge for the command line right now: reload it in a minute for one.
					</p>
					<label for="stamp">Stamp{mounted ? ', or leave it empty for the page to earn one' : ''}</label>
					<textarea
						id="stamp"
						name="stamp"
						rows="2"
						autocomplete="off"
						autocapitalize="off"
						spellcheck="false"
						value={initialStamp}
					></textarea>
				</div>
				<div class="row">
					<button type="submit" disabled={sending}>Publish attestation</button>
					<span class="note">{earning ? 'Earning the stamp…' : sending ? 'Sending…' : ''}</span>
				</div>
				{#if earning}
					<p class="note" aria-live="polite">
						{difficulty === 0
							? 'Asking for a challenge…'
							: `${count(hashes)} hashes of about ${count(difficulty)} expected.`}
					</p>
					<progress max={difficulty || 1} value={Math.min(hashes, difficulty)}></progress>
				{/if}
			</form>
		</div>

		<section class="if-refused notice" aria-labelledby="refused" aria-live="polite">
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
				The node could not read the message or the signature. The message must be the five lines
				exactly, and a PSBT fully signed.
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
			<p class="r-stamp">
				The proof-of-work stamp is missing, or does not solve this site’s challenge. Solve the challenge
				on this page and paste the line the solver prints, whole.
			</p>
			<p class="r-stamp_stale">
				The stamp’s challenge is too old, or its block has left the best chain: solve the new challenge
				on this page.
			</p>
			<p class="r-stamp_spent">That stamp has already been used: solve the new challenge on this page.</p>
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
			<p class="context if-replaced">It replaces the older attestation the node held for this coin and key.</p>
			<p class="context">
				This site’s report counts it by the next block. The node serves it to every aggregator that
				asks, and keeps it while it counts.
			</p>
			<a class="btn" href="{prefix}/nap">See the report</a>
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
	</section>

	<section aria-labelledby="own">
		<h2 id="own">Or publish from your own node</h2>
		<pre><code>{cli} submitnapattestation "$MESSAGE" "smpAkcwRAIg…"
{cli} listnapattestations</code></pre>
		<p class="context">
			A satd node with <code>-nap=1</code> checks the same rules and serves the attestation to every
			peer that asks, from where you choose. Keep it running and reachable: aggregators collect from the
			publishers they can reach, when they connect and once an hour after. Run it over Tor if you do not
			want the coin linked to your IP address.
		</p>
	</section>

	<section aria-labelledby="change">
		<h2 id="change">Changing your mind</h2>
		<p class="context">
			Sign again with a newer anchor and publish where you published before: the newer attestation for
			the same coin and key replaces the older one everywhere it is collected. An empty value withdraws
			the statement. This site cannot remove one. <code>{cli} removenapattestation</code> only stops your
			own node publishing it; copies already collected count until they go stale or the coin is spent.
		</p>
	</section>

	<p class="note">
		All of it in detail: the <a href="https://epochbtc.github.io/satd/nap.html">Operator Manual’s NAP
		chapter</a>.
	</p>
</article>

<style>
	.steps {
		margin: 0 0 8px;
		padding-left: 1.25rem;
		color: var(--ink-2);
		max-width: 52em;
	}
	.steps li + li {
		margin-top: 0.25rem;
	}
	section > pre {
		margin: 0.5rem 0;
	}
	.terms.three {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 8px 24px;
	}
	.terms.three dt {
		margin-top: 0;
	}
	@media (max-width: 760px) {
		.terms.three {
			grid-template-columns: minmax(0, 1fr);
		}
		.terms.three div + div {
			margin-top: 8px;
		}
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
	[data-reason]:not([data-reason='unavailable']) .r-unavailable,
	[data-reason]:not([data-reason='stamp']) .r-stamp,
	[data-reason]:not([data-reason='stamp_stale']) .r-stamp_stale,
	[data-reason]:not([data-reason='stamp_spent']) .r-stamp_spent,
	[data-stamp]:not([data-stamp='yes']):not([data-stamp='wait']) .if-stamp,
	[data-stamp]:not([data-stamp='yes']) .if-challenge,
	[data-stamp]:not([data-stamp='wait']) .if-stamp-wait {
		display: none;
	}
	.if-offered .notice {
		margin-top: 0;
	}
	form {
		margin: 12px 0 0;
	}
	label {
		display: block;
		margin: 12px 0 4px;
	}
	textarea {
		display: block;
		box-sizing: border-box;
		width: 100%;
		font-family: var(--mono);
		resize: vertical;
	}
	.row {
		display: flex;
		gap: 12px;
		align-items: baseline;
		margin-top: 12px;
	}
	.row .note {
		margin: 0;
	}
	.stamp {
		margin-top: 12px;
	}
	.stamp pre {
		margin: 0.5rem 0;
		white-space: pre-wrap;
		word-break: break-all;
	}
	progress {
		display: block;
		width: 100%;
	}
	button:disabled {
		opacity: 0.6;
		cursor: progress;
	}
	.answer {
		margin-top: 16px;
	}
	.if-refused h3 {
		margin-bottom: 4px;
	}
	.limits {
		margin-top: 16px;
	}
</style>
