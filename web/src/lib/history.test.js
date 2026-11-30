import { test } from 'node:test';
import assert from 'node:assert/strict';
import { within, seriesOf, scale, keepAnswer, nextAsk, HISTORY_SOON_MS, HISTORY_POLL_MS } from './history.js';

/** @param {number} t @param {number} n */
const point = (t, n) => ({
	t,
	reachable: { total: n, ipv4: n - 2, ipv6: 1, onion: 1 },
	transport: { v2_and_v1: 1, v2_only: 0, v2_unconfirmed: 0, v1_v2_untried: n - 1, v1_only: 0, v2_advertised: 1 },
	families: { core: n, satd: 0, rbitcoin: 0, btcd: 0, bcoin: 0, libbitcoin: 0, other: 0, unknown: 0, claimed: 0, fake: 0, closed_early: 0 },
	mismatches: 2
});

test('a range ends at the newest point', () => {
	const points = [point(0, 5), point(3600, 6), point(90_000, 7)];
	assert.deepEqual(within(points, 86_400).map((p) => p.t), [3600, 90_000]);
	assert.deepEqual(within([], 86_400), []);
});

test("a row's series is read by the name it is filled under", () => {
	const points = [point(0, 5), point(3600, 6)];
	assert.deepEqual(seriesOf(points, 'reach_total'), [5, 6]);
	assert.deepEqual(seriesOf(points, 'reach_ipv4'), [3, 4]);
	assert.deepEqual(seriesOf(points, 'tr_v1_v2_untried'), [4, 5]);
	assert.deepEqual(seriesOf(points, 'tr_v2_advertised'), [1, 1]);
	assert.deepEqual(seriesOf(points, 'fam_core'), [5, 6]);
	assert.deepEqual(seriesOf(points, 'mismatches'), [2, 2]);
	assert.equal(seriesOf(points, 'fam_nothing'), null);
	assert.equal(seriesOf(points, 'crawl'), null);
});

test('the scale brackets the values on round steps', () => {
	assert.deepEqual(scale([21_000, 21_437]), { lo: 21_000, hi: 21_600, ticks: [21_000, 21_200, 21_400, 21_600] });
	assert.deepEqual(scale([5, 5]), { lo: 4, hi: 6, ticks: [4, 5, 6] });
	// Counts: never a fractional step.
	assert.deepEqual(scale([0, 0]), { lo: 0, hi: 1, ticks: [0, 1] });
	assert.deepEqual(scale([0, 3]), { lo: 0, hi: 3, ticks: [0, 1, 2, 3] });
	assert.deepEqual(scale([100, 100_000]), { lo: 0, hi: 100_000, ticks: [0, 50_000, 100_000] });
});

test('each network keeps its own history state', () => {
	// The first page was mainnet's, served with history kept.
	/** @type {import('./history.js').HistoryStore} */
	const store = { kept: { main: true }, points: {} };
	keepAnswer(store, 'main', { kept: true, points: [point(0, 5)] });
	// The visitor switches to signet, which keeps none.
	keepAnswer(store, 'signet', { kept: false, points: [] });
	assert.equal(store.kept.signet, false);
	assert.equal(store.points.signet, null);
	assert.equal(store.kept.main, true);
	assert.equal(store.points.main?.length, 1);
	assert.equal(nextAsk(store, 'signet'), HISTORY_SOON_MS);
	assert.equal(nextAsk(store, 'main'), HISTORY_POLL_MS);
});

test('a page served while the history was being read learns it is kept', () => {
	/** @type {import('./history.js').HistoryStore} */
	const store = { kept: { main: false }, points: {} };
	assert.equal(nextAsk(store, 'main'), HISTORY_SOON_MS);
	keepAnswer(store, 'main', { kept: true, points: [point(0, 5), point(3600, 6)] });
	assert.equal(store.kept.main, true);
	assert.equal(store.points.main?.length, 2);
	assert.equal(nextAsk(store, 'main'), HISTORY_POLL_MS);
});
