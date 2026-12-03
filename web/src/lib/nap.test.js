import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
	btc,
	ppm,
	keySegment,
	bucketWords,
	napSlots,
	keySlots,
	keyRows,
	breakdowns,
	keepKeyAnswer,
	TOP_KEYS,
	TOP_VALUES,
	BREAKDOWN_VALUES
} from './nap.js';

const vectors = JSON.parse(readFileSync(new URL('./nap-vectors.json', import.meta.url), 'utf8'));

test('amounts, shares, path segments and bucket labels match the shared vectors', () => {
	for (const [sat, want] of vectors.btc) assert.equal(btc(sat), want, `btc(${sat})`);
	for (const [n, want] of vectors.ppm) assert.equal(ppm(n), want, `ppm(${n})`);
	for (const [key, want] of vectors.segment) assert.equal(keySegment(key), want, key);
	for (const [kind, label, want] of vectors.bucket_words) assert.equal(bucketWords(kind, label), want, label);
});

test('the overview matches the shared vectors', () => {
	for (const c of vectors.overview) {
		const { slots, rows } = napSlots(c.network, c.nap, c.peers);
		assert.equal(rows, c.rows, c.name);
		assert.deepEqual(slots, c.slots, c.name);
	}
});

test('a key’s page matches the shared vectors', () => {
	for (const c of vectors.keys) {
		const { slots, rows, breakdowns } = keySlots(c.network, c.view);
		assert.equal(rows, c.rows, c.name);
		assert.equal(breakdowns, c.breakdowns, c.name);
		assert.deepEqual(slots, c.slots, c.name);
	}
});

test('a path segment reads back as its key, and never as the guide or a path step', () => {
	for (const key of ['a/b', 'attest', '..', '%41', 'x y?#']) {
		const seg = keySegment(key);
		assert.equal(decodeURIComponent(seg), key);
		assert.ok(!seg.includes('/') && seg !== 'attest' && !/^\.*$/.test(seg), seg);
	}
});

/** @param {number} i @param {number} w */
const stated = (i, w) => ({ value: `v${i}`, weight_sat: w, outpoints: 1, share_ppm: 0, coverage_ppm: 0 });
const bucket = { label: 'p2tr', weight_sat: 1, outpoints: 1 };
const full = {
	value_tiers: [bucket],
	anchor_age: [bucket],
	coin_age: [bucket],
	script_types: [bucket],
	concentration: { top10_ppm: 0, top100_ppm: 0 }
};

test('the overview shows the heaviest keys and values, and counts the rest', () => {
	const keys = Array.from({ length: TOP_KEYS + 2 }, (_, i) => ({
		key: `k${i}`,
		weight_sat: 1000 - i,
		outpoints: 1,
		coverage_ppm: 0,
		withdrawn: { weight_sat: 0, outpoints: 0 },
		values: Array.from({ length: TOP_VALUES + 1 }, (_, j) => stated(j, 10 - j)),
		values_left_out: 0
	}));
	const rows = keyRows('main', /** @type {any} */ ({ keys, keys_left_out: 3 }));
	assert.equal(rows.split('<section class="key">').length - 1, TOP_KEYS);
	assert.equal(rows.split('<tr><th scope="row">').length - 1, TOP_KEYS * TOP_VALUES);
	assert.ok(rows.includes('>1 more value</a>'), rows.slice(0, 2000));
	assert.ok(
		rows.endsWith(
			'<p class="more">5 more keys with less weight are not shown here; <a href="/api/v1/main/nap/keys" rel="external">every key</a> is listed in the JSON.</p>'
		)
	);
});

test('a key’s page breaks down its heaviest values, and points at the JSON for the rest', () => {
	const key = {
		key: 'k',
		values: Array.from({ length: BREAKDOWN_VALUES + 2 }, (_, i) => ({ ...stated(i, 100 - i), breakdowns: full })),
		values_left_out: 0
	};
	const html = breakdowns('signet', /** @type {any} */ (key));
	assert.equal(html.split('<section class="value"').length - 1, BREAKDOWN_VALUES);
	assert.ok(html.endsWith('The other 2 values are broken down the same way in <a href="/api/v1/signet/nap/keys/k" rel="external">the JSON</a>.</p>'));
});

test('a key answer is kept found or not, and anything else is a failure', () => {
	/** @type {any} */
	const store = { napKey: {} };
	const view = { name: 'a/b', nap: null, key: null };
	assert.equal(keepKeyAnswer(store, 'main', 'a/b', 404, { network: 'main', view, error: 'no such key' }), true);
	assert.deepEqual(store.napKey['main/a/b'], view);
	assert.equal(keepKeyAnswer(store, 'main', 'c', 404, { error: 'no such key' }), false);
	assert.equal(keepKeyAnswer(store, 'main', 'a/b', 500, { network: 'main', view }), false);
	assert.equal(keepKeyAnswer(store, 'signet', 'a/b', 200, { network: 'main', view }), false);
});
