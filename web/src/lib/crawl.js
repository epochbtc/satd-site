// The words the network pages show for one crawl. The gateway writes the
// same words into the HTML it serves (gateway/src/page.rs, `crawl_values`);
// crawl-vectors.json holds cases both are tested against, so a page reads
// the same before and after its script runs.

import { count, duration, datetime, percent, bar } from './format.js';

/**
 * @typedef {'unsupported' | 'off' | 'held' | 'stopped' | 'running'} CrawlState
 * @typedef {'initial_block_download' | 'connect' | 'network_inactive'} HeldBy
 *
 * @typedef {object} Crawl  what /api/v1/{network}/network serves as `crawl`
 * @property {number} fetched_at
 * @property {boolean} stale  the counts are from `fetched_at`: the node did not answer since
 * @property {CrawlState} state
 * @property {HeldBy[]} held_by
 * @property {number} liveness_secs
 * @property {{ total: number, ipv4: number, ipv6: number, onion: number }} reachable
 * @property {Record<'v2_and_v1' | 'v2_only' | 'v2_unconfirmed' | 'v1_v2_untried' | 'v1_only' | 'v2_advertised', number>} transport
 * @property {Record<'core' | 'satd' | 'rbitcoin' | 'btcd' | 'bcoin' | 'libbitcoin' | 'other' | 'unknown' | 'claimed' | 'fake' | 'closed_early', number>} families
 * @property {number} mismatches
 * @property {import('./countries.js').Countries | null} [countries]  per country, with a country file
 */

/** @type {Record<HeldBy, string>} */
const HELD = {
	initial_block_download: 'the node is still syncing the chain',
	connect: 'the node connects only to the peers it was given',
	network_inactive: "the node's networking is switched off"
};

/** Why the crawl is held, as a clause. @param {HeldBy[]} reasons */
export function heldBy(reasons) {
	const words = reasons.map((r) => HELD[r]).filter(Boolean);
	return words.length ? words.join(', and ') : 'the node is holding it';
}

/**
 * The user agent the node's crawl declares, from the node's own:
 * `/satd:0.8.0/` crawls as `/satd:0.8.0(crawler)/`.
 * @param {string | undefined} node
 */
export function crawlerUserAgent(node) {
	const version = node?.startsWith('/satd:') ? node.slice(6).split(/[(/]/)[0] : '';
	return `/satd:${version || '<version>'}(crawler)/`;
}

/** The transport classes, in the order drawn. They add up to the reachable total. */
export const TRANSPORT = /** @type {const} */ ([
	'v2_and_v1',
	'v2_only',
	'v2_unconfirmed',
	'v1_v2_untried',
	'v1_only'
]);

/** The families told apart by behaviour, in the order drawn. */
export const FAMILIES = /** @type {const} */ ([
	'core',
	'satd',
	'rbitcoin',
	'btcd',
	'bcoin',
	'libbitcoin',
	'other'
]);

/** The reachable nodes no family could be given to. */
export const UNTOLD = /** @type {const} */ (['claimed', 'fake', 'closed_early', 'unknown']);

/**
 * Every slot the network pages fill, by the gateway's names.
 * @param {Crawl | null | undefined} c
 * @returns {Record<string, string>}
 */
export function crawlSlots(c) {
	if (!c) return { crawl: 'none' };
	/** @type {Record<string, string>} */
	const out = {};
	const total = c.reachable.total;
	out.crawl =
		c.state === 'running' ? (total === 0 ? 'starting' : 'counting') : c.state;
	out.crawl_fresh = c.stale ? 'stale' : 'live';
	out.crawl_held = heldBy(c.held_by);
	out.crawl_fetched = datetime(c.fetched_at);
	out.crawl_window = duration(c.liveness_secs);
	out.reach_total = count(total);
	/** @param {string} name @param {number} n */
	const both = (name, n) => {
		out[name] = count(n);
		out[`${name}_pct`] = percent(n, total);
		out[`${name}_bar`] = bar(n, total);
	};
	both('reach_ipv4', c.reachable.ipv4);
	both('reach_ipv6', c.reachable.ipv6);
	both('reach_onion', c.reachable.onion);
	for (const t of [...TRANSPORT, 'v2_advertised']) {
		both(`tr_${t}`, c.transport[/** @type {keyof Crawl['transport']} */ (t)]);
	}
	for (const f of [...FAMILIES, ...UNTOLD]) both(`fam_${f}`, c.families[f]);
	both('mismatches', c.mismatches);
	const t = c.transport;
	both('tr_v2_any', t.v2_and_v1 + t.v2_only + t.v2_unconfirmed);
	return out;
}
