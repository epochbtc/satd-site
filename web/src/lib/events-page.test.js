import { test } from 'node:test';
import assert from 'node:assert/strict';
import { GO_SDK, RUST_SDK, encrypted, goSnippet, keepEventsAnswer, offered, rustSnippet } from './events-page.js';

test('the SDKs link to their registries', () => {
	assert.equal(RUST_SDK, 'https://crates.io/crates/satd-events-client');
	assert.equal(GO_SDK, 'https://pkg.go.dev/github.com/epochbtc/satd/clients/go');
});

test('over HTTPS the snippets use TLS and a bearer token', () => {
	const rust = rustSnippet('https://events.example.org');
	assert.match(rust, /StreamClient::builder\("https:\/\/events\.example\.org"\)/);
	assert.match(rust, /\.tls\(\)\n {4}\.bearer_token\("<token>"\)/);
	assert.doesNotMatch(rust, /insecure/);
	const go = goSnippet('https://events.example.org', 'satdmcp1_abc');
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
});
