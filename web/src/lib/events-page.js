// What the pages say about the event stream for satd's SDKs: where it is,
// and how each SDK connects to it. No UI here; the pages draw it.

import { TOR_SOCKS } from './rpc-page.js';

/**
 * What the gateway says of a network's stream (`/api/v1/<network>/events`,
 * and each page's own data).
 * @typedef {object} EventsInfo
 * @property {boolean} offered  served for the network, at an address this listener can name
 * @property {string} url  `https://<name>` over clearnet, `http://<onion>` over the onion
 * @property {string} onion_url  `http://<onion>` on both sides where the site has an onion and the network's stream is served, else empty
 * @property {string[]} categories
 * @property {number} max_watches  scripts one stream may watch
 * @property {number} token_streams  streams one token may have open
 * @property {number} max_streams  streams open for everyone together
 * @property {number} max_replay_blocks  how far below the tip a cursor may be
 */

/** The SDKs, where their pages are. */
export const RUST_SDK = 'https://crates.io/crates/satd-events-client';
export const GO_SDK = 'https://pkg.go.dev/github.com/epochbtc/satd/clients/go';

/** The placeholder printed where a token goes. */
export const TOKEN_PLACEHOLDER = '<token>';

/**
 * Whether a stream address is over TLS: `https://`. A page built without a
 * gateway holds a marker in its place, filled in on clearnet as the
 * clearnet address, so it counts as TLS.
 * @param {string} url
 */
export function encrypted(url) {
	return !url.startsWith('http://');
}

/** The local port the Rust example forwards to the onion through Tor. */
export const TOR_FORWARD = '127.0.0.1:50080';

/**
 * The onion's name in a stream address: `http://<onion>` without its
 * scheme.
 * @param {string} url
 */
export function onionHost(url) {
	return url.replace(/^http:\/\//, '');
}

/**
 * A local port forwarded to the onion's stream through Tor's SOCKS port,
 * for the Rust SDK, which has no Tor option of its own.
 * @param {string} url  the onion's stream address, `http://<onion>`
 */
export function torForward(url) {
	const [host, port] = TOR_FORWARD.split(':');
	const [socksHost, socksPort] = TOR_SOCKS.split(':');
	return `socat TCP-LISTEN:${port},bind=${host},fork,reuseaddr SOCKS4A:${socksHost}:${onionHost(url)}:80,socksport=${socksPort}`;
}

/**
 * @typedef {object} SnippetOptions
 * @property {string} [token]  what goes where the token does
 * @property {boolean} [tor]  `url` is the onion's, reached through Tor
 */

/**
 * Connect with the Rust SDK and read blocks. Over Tor, where Tor encrypts
 * the link, the token is sent as the SDK's `insecure_bearer_token`, to a
 * local port forwarded to the onion (`torForward`): the SDK cannot dial
 * through a SOCKS proxy itself.
 * @param {string} url  the stream's address
 * @param {SnippetOptions} [options]
 */
export function rustSnippet(url, { token = TOKEN_PLACEHOLDER, tor = false } = {}) {
	const auth =
		!tor && encrypted(url)
			? `    .tls()\n    .bearer_token("${token}")`
			: `    .insecure_bearer_token("${token}")`;
	return [
		...(tor ? ['// The Rust SDK has no Tor option: connect to the local forward to the onion.'] : []),
		'use satd_events_client::{StreamClient, SubscribeOptions};',
		'',
		`let mut client = StreamClient::builder("${tor ? `http://${TOR_FORWARD}` : url}")`,
		auth,
		'    .connect()',
		'    .await?;',
		'let mut events = client.subscribe(SubscribeOptions::default()).await?;',
		'while let Some(event) = events.message().await? {',
		'    println!("{event:?}");',
		'}'
	].join('\n');
}

/**
 * Connect with the Go SDK and read blocks. Over Tor the SDK dials the
 * onion through Tor's SOCKS port (`golang.org/x/net/proxy`), with gRPC's
 * `passthrough` resolver, since the default one cannot resolve an onion.
 * @param {string} url  the stream's address
 * @param {SnippetOptions} [options]
 */
export function goSnippet(url, { token = TOKEN_PLACEHOLDER, tor = false } = {}) {
	const dial = tor
		? [
				'// Through Tor: golang.org/x/net/proxy and google.golang.org/grpc.',
				`d, err := proxy.SOCKS5("tcp", "${TOR_SOCKS}", nil, proxy.Direct)`,
				'if err != nil {',
				'\treturn err',
				'}',
				'cd := d.(proxy.ContextDialer)',
				`client, err := satdevents.Dial(ctx, "passthrough:///${onionHost(url)}:80",`,
				`\tsatdevents.WithInsecureBearerToken("${token}"),`,
				'\tsatdevents.WithGRPCDialOption(grpc.WithContextDialer(',
				'\t\tfunc(ctx context.Context, addr string) (net.Conn, error) {',
				'\t\t\treturn cd.DialContext(ctx, "tcp", addr)',
				'\t\t})))'
			]
		: [
				`client, err := satdevents.Dial(ctx, "${url}",`,
				`\t${encrypted(url) ? `satdevents.WithBearerToken("${token}")` : `satdevents.WithInsecureBearerToken("${token}")`})`
			];
	return [
		...dial,
		'if err != nil {',
		'\treturn err',
		'}',
		'stream, err := client.Subscribe(ctx, satdevents.SubscribeOptions{})',
		'if err != nil {',
		'\treturn err',
		'}',
		'for {',
		'\tevent, err := stream.Recv()',
		'\tif err != nil {',
		'\t\treturn err',
		'\t}',
		'\tfmt.Println(event)',
		'}'
	].join('\n');
}

/**
 * How a page offers a network's stream, as the gateway writes a page's
 * `events_reach`: `direct` where this side serves it at a name of its own,
 * `onion` where this side is the onion and serves it, `tor` where only the
 * onion serves it, `no` where neither does. Nothing when the page does not
 * know yet.
 * @param {EventsInfo | null | undefined} info
 * @returns {'direct' | 'onion' | 'tor' | 'no' | undefined}
 */
export function reach(info) {
	if (!info) return undefined;
	if (info.offered) return info.url === info.onion_url ? 'onion' : 'direct';
	return info.onion_url ? 'tor' : 'no';
}

/**
 * `yes` or `no`, as the gateway writes a page's `events_offered`; nothing
 * when the page does not know yet.
 * @param {EventsInfo | null | undefined} info
 */
export function offered(info) {
	if (!info) return undefined;
	return info.offered ? 'yes' : 'no';
}

/**
 * Keep an answer of `/api/v1/<network>/events` only when it has the shape
 * the pages read.
 * @param {unknown} v
 * @returns {EventsInfo | null}
 */
export function keepEventsAnswer(v) {
	if (!v || typeof v !== 'object') return null;
	const a = /** @type {Record<string, unknown>} */ (v);
	if (typeof a.offered !== 'boolean' || typeof a.url !== 'string') return null;
	if (a.offered && !/^https?:\/\/[A-Za-z0-9.:-]+$/.test(a.url)) return null;
	// Older gateways do not say: no onion, then.
	const onion = a.onion_url === undefined ? '' : a.onion_url;
	if (typeof onion !== 'string') return null;
	if (onion !== '' && !/^http:\/\/[a-z2-7]{56}\.onion$/.test(onion)) return null;
	if (!Array.isArray(a.categories) || !a.categories.every((c) => typeof c === 'string')) return null;
	const n = (/** @type {unknown} */ x) => (typeof x === 'number' && Number.isFinite(x) ? x : 0);
	return {
		offered: a.offered,
		url: a.url,
		onion_url: onion,
		categories: a.categories,
		max_watches: n(a.max_watches),
		token_streams: n(a.token_streams),
		max_streams: n(a.max_streams),
		max_replay_blocks: n(a.max_replay_blocks)
	};
}
