<script>
	import { page } from '$app/state';
	import { networkName } from '#lib/format.js';
	import NapNav from '#lib/NapNav.svelte';

	const net = $derived(page.params.net ?? 'main');
	const name = $derived(networkName(net));
	const prefix = $derived(net === 'main' ? '' : `/${net}`);
	const cli = $derived(net === 'main' ? 'sat-cli' : `sat-cli -${net}`);
	// A coin must have confirmed this many blocks before the anchor.
	const age = $derived(net === 'main' ? '4,032 blocks (about four weeks)' : '6 blocks');
</script>

<svelte:head>
	<title>How to attest on {name}</title>
	<meta
		name="description"
		content="Sign a node attestation with a Bitcoin {name} coin of your own: build the message with satd, sign it in Sparrow or on a hardware wallet, and publish it from your own node."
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
		<h2 id="submit">3. Publish it from your node</h2>
		<p class="prose">
			Hand your node the message and the signature, the signed PSBT, or the signed transaction in hex:
		</p>
		<pre><code>{cli} submitnapattestation "$MESSAGE" "smpAkcwRAIg…"
{cli} listnapattestations</code></pre>
		<p class="prose">
			The node checks every rule and refuses an attestation that would not count, naming the rule. One
			it takes it stores, judges again at every block, and serves to any peer that asks, advertising the
			NAP service flag. Keep the node running and reachable: an aggregator collects from the publishers it
			can reach, when it connects and once an hour after.
		</p>
		<p class="prose">
			Once this site’s node has collected it, the statement is in
			<a href="{prefix}/nap">the report</a> from the next block. This site does not take attestations
			itself yet.
		</p>
	</section>

	<section aria-labelledby="change">
		<h2 id="change">Changing your mind</h2>
		<p class="prose">
			Sign again with a newer anchor: the newer attestation for the same coin and key replaces the older
			one everywhere it is collected. An empty value withdraws the statement.
			<code>{cli} removenapattestation</code> only stops your node publishing it; copies already collected
			count until they go stale or the coin is spent.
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
</style>
