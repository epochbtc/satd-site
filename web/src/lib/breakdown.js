// The words the network pages show for the latest kept export's breakdown
// (gateway/src/breakdown.rs). The gateway writes the same words into the
// HTML it serves (gateway/src/page.rs, `breakdown_values`); both are tested
// against breakdown-vectors.json.

import { count, datetime, percent, bar } from './format.js';

/**
 * @typedef {{ high: number, low: number, mismatch: number }} Confidence
 * @typedef {{ name: string, count: number }} Named
 * @typedef {{ claimed: string, observed: string, count: number }} Mismatch
 * @typedef {Record<'v2_and_v1' | 'v2_only' | 'v2_unconfirmed' | 'v1_v2_untried' | 'v1_only' | 'v2_advertised', number>} TransportCounts
 *
 * @typedef {object} Breakdown  what /api/v1/{network}/network/breakdown serves as `breakdown`
 * @property {number} t
 * @property {number} total
 * @property {Record<string, Confidence>} confidence
 * @property {Record<string, number>} claimed
 * @property {Record<string, number>} fake
 * @property {number} closed_early
 * @property {number} unknown
 * @property {Mismatch[]} mismatches
 * @property {number} mismatches_other
 * @property {Named[]} user_agents
 * @property {number} user_agents_other
 * @property {number} user_agents_none
 * @property {number} user_agent_min_count
 * @property {{ ipv4: TransportCounts, ipv6: TransportCounts, onion: TransportCounts }} transport
 * @property {Named[]} asns
 * @property {number} asns_other
 * @property {number} asns_unknown
 * @property {number | null} asn_min_count
 * @property {number | null} learned_i2p
 * @property {number | null} learned_cjdns
 */

/** The implementations named, then `other`, as the gateway lists them. */
export const FAMILY_KEYS = /** @type {const} */ (['core', 'satd', 'rbitcoin', 'btcd', 'bcoin', 'libbitcoin', 'other']);
/** Rows of the user agent and autonomous system lists. */
export const TOP = 15;
/** Rows of the claimed-against-observed list. */
export const TOP_MISMATCHES = 8;
export const TRANSPORT_CLASSES = /** @type {const} */ ([
	'v2_and_v1',
	'v2_only',
	'v2_unconfirmed',
	'v1_v2_untried',
	'v1_only',
	'v2_advertised'
]);
export const NETWORKS = /** @type {const} */ (['ipv4', 'ipv6', 'onion']);

/** An implementation's name as the pages write it. @param {string} key */
export function familyName(key) {
	return key === 'core' ? 'Bitcoin Core' : key === 'other' ? 'Other' : key;
}

/**
 * Every `bd_` slot for one breakdown. A list's rows past its entries are
 * not set: the page hides a row whose count is empty.
 * @param {Breakdown | null | undefined} b
 * @returns {Record<string, string>}
 */
export function breakdownSlots(b) {
	if (!b) return { bd_state: 'none' };
	/** @type {Record<string, string>} */
	const out = {};
	const total = b.total;
	/** @param {string} name @param {number} n */
	const share = (name, n) => {
		out[name] = count(n);
		out[`${name}_pct`] = percent(n, total);
		out[`${name}_bar`] = bar(n, total);
	};
	out.bd_state = 'ready';
	out.bd_fetched = datetime(b.t);
	out.bd_total = count(total);
	out.bd_ua_min = count(b.user_agent_min_count);
	out.bd_as_min = b.asn_min_count == null ? '' : count(b.asn_min_count);
	for (const f of FAMILY_KEYS) {
		const c = b.confidence[f] ?? { high: 0, low: 0, mismatch: 0 };
		share(`bd_conf_${f}`, c.high + c.low + c.mismatch);
		out[`bd_conf_${f}_high`] = count(c.high);
		out[`bd_conf_${f}_low`] = count(c.low);
		out[`bd_conf_${f}_mismatch`] = count(c.mismatch);
		share(`bd_cl_${f}`, b.claimed[f] ?? 0);
		share(`bd_fake_${f}`, b.fake[f] ?? 0);
	}
	// A list's rows past its entries: no count, so the page hides them, and
	// a bar of no length, so the hidden bar is still a valid one.
	/** @param {string} prefix @param {number} from @param {number} to */
	const unused = (prefix, from, to) => {
		for (let i = from + 1; i <= to; i++) out[`bd_${prefix}_${i}_bar`] = '0%';
	};
	unused('mm', Math.min(b.mismatches.length, TOP_MISMATCHES), TOP_MISMATCHES);
	unused('ua', Math.min(b.user_agents.length, TOP), TOP);
	unused('as', Math.min(b.asns.length, TOP), TOP);
	b.mismatches.slice(0, TOP_MISMATCHES).forEach((m, i) => {
		const name = `bd_mm_${i + 1}`;
		share(name, m.count);
		out[`${name}_claimed`] = familyName(m.claimed);
		out[`${name}_observed`] = familyName(m.observed);
	});
	share('bd_mm_other', b.mismatches_other);
	share('bd_closed_early', b.closed_early);
	share('bd_unknown', b.unknown);
	b.user_agents.slice(0, TOP).forEach((u, i) => {
		share(`bd_ua_${i + 1}`, u.count);
		out[`bd_ua_${i + 1}_name`] = u.name;
	});
	share('bd_ua_other', b.user_agents_other);
	share('bd_ua_none', b.user_agents_none);
	b.asns.slice(0, TOP).forEach((a, i) => {
		share(`bd_as_${i + 1}`, a.count);
		out[`bd_as_${i + 1}_name`] = a.name;
	});
	share('bd_as_other', b.asns_other);
	share('bd_as_unknown', b.asns_unknown);
	for (const n of NETWORKS) {
		const tc = b.transport[n];
		// The five classes add up to the network's nodes; v2_advertised
		// overlaps them.
		const netTotal = TRANSPORT_CLASSES.slice(0, 5).reduce((a, c) => a + tc[c], 0);
		out[`bd_tx_total_${n}`] = count(netTotal);
		for (const c of TRANSPORT_CLASSES) {
			out[`bd_tx_${c}_${n}`] = count(tc[c]);
			out[`bd_tx_${c}_${n}_pct`] = percent(tc[c], netTotal);
		}
	}
	/** @param {number | null} n */
	const reported = (n) => (n == null ? 'not reported' : count(n));
	out.bd_learned_i2p = reported(b.learned_i2p);
	out.bd_learned_cjdns = reported(b.learned_cjdns);
	return out;
}
