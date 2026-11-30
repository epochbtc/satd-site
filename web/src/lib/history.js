// The crawl's history as the network page draws it: the points the
// gateway kept (one per kept keyed export, gateway/src/history.rs), cut to
// a time range, and one row's series out of them.

/**
 * @typedef {object} Point  one kept export's counts
 * @property {number} t  the export's time, Unix seconds
 * @property {import('./crawl.js').Crawl['reachable']} reachable
 * @property {import('./crawl.js').Crawl['transport']} transport
 * @property {import('./crawl.js').Crawl['families']} families
 * @property {number} mismatches
 */

/** The ranges a visitor can pick, longest kept first in the gateway's retention. */
export const RANGES = /** @type {const} */ ([
	{ key: '24h', label: '24 hours', secs: 86_400 },
	{ key: '7d', label: '7 days', secs: 7 * 86_400 },
	{ key: '30d', label: '30 days', secs: 30 * 86_400 },
	{ key: '90d', label: '90 days', secs: 90 * 86_400 }
]);

/**
 * The points within `secs` of the newest one. The range ends at the last
 * export, not at the visitor's clock, so a page left open reads the same.
 * @param {Point[]} points  oldest first
 * @param {number} secs
 */
export function within(points, secs) {
	const last = points.at(-1);
	if (!last) return [];
	return points.filter((p) => last.t - p.t <= secs);
}

/**
 * One table row's values, by the slot name the row is filled under:
 * `reach_ipv4`, `tr_v1_only`, `fam_core`, `mismatches`, ...
 * @param {Point[]} points
 * @param {string} key
 * @returns {number[] | null} null for a key with no series
 */
export function seriesOf(points, key) {
	/** @type {(p: Point) => number} */
	let pick;
	if (key === 'reach_total') pick = (p) => p.reachable.total;
	else if (key === 'mismatches') pick = (p) => p.mismatches;
	else if (key.startsWith('reach_'))
		pick = (p) => p.reachable[/** @type {'ipv4' | 'ipv6' | 'onion'} */ (key.slice(6))];
	else if (key.startsWith('tr_'))
		pick = (p) => p.transport[/** @type {keyof Point['transport']} */ (key.slice(3))];
	else if (key.startsWith('fam_'))
		pick = (p) => p.families[/** @type {keyof Point['families']} */ (key.slice(4))];
	else return null;
	const values = points.map(pick);
	return values.every((v) => typeof v === 'number') ? values : null;
}

/**
 * A y range from a round number at or below the lowest value to one at or
 * above the highest, with ticks on a round step of at least one.
 * @param {number[]} values
 * @returns {{ lo: number, hi: number, ticks: number[] }}
 */
export function scale(values) {
	let lo = Math.min(...values);
	let hi = Math.max(...values);
	if (!Number.isFinite(lo)) return { lo: 0, hi: 1, ticks: [0, 1] };
	if (lo === hi) {
		lo = Math.max(0, lo - 1);
		hi = hi + 1;
	}
	// About three steps, never under one node: these are counts.
	const raw = (hi - lo) / 3;
	const mag = 10 ** Math.floor(Math.log10(raw));
	const step = Math.max(1, [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? 10 * mag);
	const from = Math.floor(lo / step) * step;
	const to = Math.ceil(hi / step) * step;
	const ticks = [];
	for (let v = from; v <= to + step / 2; v += step) ticks.push(v);
	return { lo: from, hi: to, ticks };
}

/**
 * Which networks keep a history, and their points, as the app knows them.
 * Each network has its own entry: one page's flag says nothing of another
 * network the visitor then switches to, and a page served while the
 * gateway was still reading its history learns it is kept from the
 * gateway's next answer.
 *
 * @typedef {object} HistoryStore
 * @property {Record<string, boolean>} kept
 * @property {Record<string, Point[] | null>} points
 */

/**
 * Keep one network's answer from /api/v1/{network}/network/history.
 * @param {HistoryStore} store
 * @param {string} network
 * @param {{ kept: boolean, points: Point[] }} answer
 */
export function keepAnswer(store, network, answer) {
	store.kept[network] = answer.kept === true;
	store.points[network] = answer.kept === true ? answer.points : null;
}

/** Ask again soon while a network's history is not (yet) kept. */
export const HISTORY_SOON_MS = 60_000;
/** A new point comes once an hour; once kept, ask every ten minutes. */
export const HISTORY_POLL_MS = 600_000;

/**
 * When to ask for a network's history next.
 * @param {HistoryStore} store
 * @param {string} network
 */
export function nextAsk(store, network) {
	return store.kept[network] ? HISTORY_POLL_MS : HISTORY_SOON_MS;
}
