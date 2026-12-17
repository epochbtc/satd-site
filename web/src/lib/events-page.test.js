import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
	GO_SDK,
	RUST_SDK,
	encrypted,
	goSnippet,
	keepEventsAnswer,
	offered,
	reach,
	rustSnippet
} from './events-page.js';

test('the SDKs link to their registries', () => {
	assert.equal(RUST_SDK, 'https://crates.io/crates/satd-events-client');
	assert.equal(GO_SDK, 'https://pkg.go.dev/github.com/epochbtc/satd/clients/go');
});

test('over HTTPS the snippets use TLS and a bearer token', () => {
	const rust = rustSnippet('https://events.example.org');
	assert.match(rust, /StreamClient::builder\("https:\/\/events\.example\.org"\)/);
	assert.match(rust, /\.tls\(\)\n {4}\.bearer_token\("<token>"\)/);
	assert.doesNotMatch(rust, /insecure/);
	const go = goSnippet('https://events.example.org', { token: 'satdmcp1_abc' });
	assert.match(go, /satdevents\.Dial\(ctx, "https:\/\/events\.example\.org",/);
	assert.match(go, /satdevents\.WithBearerToken\("satdmcp1_abc"\)/);
	assert.doesNotMatch(go, /Insecure/);
});

test('over the onion, where tor encrypts, the token is named insecure', () => {
	const url = 'http://exampleonionaddressxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx.onion';
	assert.match(rustSnippet(url), /\.insecure_bearer_token\("<token>"\)/);
	assert.doesNotMatch(rustSnippet(url), /\.tls\(\)/);
	assert.match(goSnippet(url), /WithInsecureBearerToken/);
});

test('a built page\'s marker counts as the clearnet address', () => {
	assert.equal(encrypted('__SATD_events_url__'), true);
	assert.equal(encrypted('https://events.example.org'), true);
	assert.equal(encrypted('http://x.onion'), false);
	assert.match(rustSnippet('__SATD_events_url__'), /\.tls\(\)/);
});

test('an answer is kept only in the shape the pages read', () => {
	const good = {
		network: 'main',
		offered: true,
		url: 'https://events.example.org',
		categories: ['mempool', 'chain', 'heartbeat'],
		max_watches: 100,
		token_streams: 2,
		max_streams: 64,
		max_replay_blocks: 1008
	};
	const kept = keepEventsAnswer(good);
	assert.equal(kept?.url, 'https://events.example.org');
	assert.equal(kept?.max_watches, 100);
	assert.equal(offered(kept), 'yes');
	assert.equal(offered(keepEventsAnswer({ ...good, offered: false, url: '' })), 'no');
	assert.equal(offered(null), undefined);
	assert.equal(keepEventsAnswer(null), null);
	assert.equal(keepEventsAnswer({ ...good, url: 3 }), null);
	assert.equal(keepEventsAnswer({ ...good, categories: 'chain' }), null);
	// An address that is not a plain origin is not shown.
	assert.equal(keepEventsAnswer({ ...good, url: 'javascript:alert(1)' }), null);
	assert.equal(keepEventsAnswer({ ...good, url: 'https://a.example/"><x' }), null);
	// The onion's address: kept when it is one, empty from an older gateway.
	assert.equal(kept?.onion_url, '');
	assert.equal(keepEventsAnswer({ ...good, onion_url: ONION_URL })?.onion_url, ONION_URL);
	assert.equal(keepEventsAnswer({ ...good, onion_url: 7 }), null);
	assert.equal(keepEventsAnswer({ ...good, onion_url: 'https://events.example.org' }), null);
	assert.equal(keepEventsAnswer({ ...good, onion_url: `${ONION_URL}/"><x` }), null);
});

const ONION = 'aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion';
const ONION_URL = `http://${ONION}`;

test('through Tor, Rust and Go dial the onion through the SOCKS port', () => {
	const rust = rustSnippet(ONION_URL, { tor: true });
	assert.match(rust, /^\/\/ Through Tor: satd-events-client 0\.8\.1/);
	assert.ok(rust.includes(`StreamClient::builder("${ONION_URL}")\n    .socks5_proxy("127.0.0.1:9050")\n    // Tor encrypts the link and the onion address authenticates the server, so no TLS.\n    .insecure_bearer_token("<token>")`));
	assert.doesNotMatch(rust, /\.tls\(\)/);
	const go = goSnippet(ONION_URL, { tor: true, token: 'satdmcp1_abc' });
	assert.match(go, /proxy\.SOCKS5\("tcp", "127\.0\.0\.1:9050", nil, proxy\.Direct\)/);
	assert.ok(go.includes(`satdevents.Dial(ctx, "passthrough:///${ONION}:80",`));
	assert.ok(go.includes('\t// Tor encrypts the link and the onion address authenticates the server, so no TLS.\n\tsatdevents.WithInsecureBearerToken("satdmcp1_abc"),'));
	assert.match(go, /satdevents\.WithGRPCDialOption\(grpc\.WithContextDialer\(/);
	assert.match(go, /return cd\.DialContext\(ctx, "tcp", addr\)/);
	assert.doesNotMatch(go, /WithBearerToken/);
	// A page built without a gateway: the marker stands for the onion's name.
	assert.ok(rustSnippet('http://__SATD_site_onion__', { tor: true }).includes('builder("http://__SATD_site_onion__")'));
	assert.ok(goSnippet('http://__SATD_site_onion__', { tor: true }).includes('"passthrough:///__SATD_site_onion__:80"'));
});

test('a page offers the stream directly, over its own onion, over Tor only, or not', () => {
	/** @type {(offered: boolean, url: string, onion_url: string) => import('./events-page.js').EventsInfo} */
	const info = (offered, url, onion_url) => ({
		offered,
		url,
		onion_url,
		categories: [],
		max_watches: 0,
		token_streams: 0,
		max_streams: 0,
		max_replay_blocks: 0
	});
	assert.equal(reach(info(true, 'https://events.example.org', ONION_URL)), 'direct');
	assert.equal(reach(info(true, 'https://events.example.org', '')), 'direct');
	assert.equal(reach(info(true, ONION_URL, ONION_URL)), 'onion');
	assert.equal(reach(info(false, '', ONION_URL)), 'tor');
	assert.equal(reach(info(false, '', '')), 'no');
	assert.equal(reach(null), undefined);
});
