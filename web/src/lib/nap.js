// Node attestations (NAP): the node's report as words and markup. The
// gateway writes the same into the page it serves (gateway/src/nap.rs);
// both are checked against nap-vectors.json, so a page reads the same before
// and after its script runs. Keys and values are text from outside: every
// one is escaped.

import { bar, count, datetime, percent } from './format.js';

/**
 * @typedef {{ weight_sat: number, outpoints: number }} Sum
 * @typedef {{ label: string, weight_sat: number, outpoints: number }} Bucket
 * @typedef {object} Breakdowns
 * @property {Bucket[]} value_tiers
 * @property {Bucket[]} anchor_age
 * @property {Bucket[]} coin_age
 * @property {Bucket[]} script_types
 * @property {{ top10_ppm: number, top100_ppm: number }} concentration
 * @typedef {object} Stated
 * @property {string} value
 * @property {number} weight_sat
 * @property {number} outpoints
 * @property {number} share_ppm
 * @property {number} coverage_ppm
 * @property {Breakdowns} [breakdowns]
 * @typedef {object} Key
 * @property {string} key
 * @property {number} weight_sat
 * @property {number} outpoints
 * @property {number} coverage_ppm
 * @property {Sum} withdrawn
 * @property {Stated[]} values  heaviest first
 * @property {number} values_left_out
 * @typedef {object} Report
 * @property {number} height
 * @property {string} hash
 * @property {number} utxo_total_sat
 * @property {string} digest
 * @property {number} attestations
 * @property {number} invalid
 * @property {number} counting
 * @property {Key[]} keys  heaviest first
 * @property {number} keys_left_out
 * @typedef {object} Nap
 * @property {number} fetched_at
 * @property {boolean} stale
 * @property {'unsupported' | 'off' | 'ready'} state
 * @property {Report | null} report
 * @typedef {{ t: number, total: number, serving: number }} NapPeers
 * @typedef {{ fetched_at: number, stale: boolean, state: 'unsupported' | 'off' | 'ready', height: number | null, utxo_total_sat: number | null }} KeyHead
 * @typedef {{ name: string, nap: KeyHead | null, key: Key | null }} KeyView
 */

/** The overview's keys, and values per key; a key page's breakdowns. */
export const TOP_KEYS = 100;
export const TOP_VALUES = 5;
export const BREAKDOWN_VALUES = 20;

/** @type {Record<string, string>} */
const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** @param {string} s */
function esc(s) {
	return s.replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/**
 * Satoshis as bitcoin: whole coins grouped by thousands, then the fraction
 * to the satoshi without trailing zeros. `0.5`, `21,000,000`.
 * @param {number} sat
 */
export function btc(sat) {
	const whole = count(Math.floor(sat / 1e8));
	const frac = sat % 1e8;
	if (frac === 0) return whole;
	return `${whole}.${String(frac).padStart(8, '0').replace(/0+$/, '')}`;
}

/**
 * Parts per million as an exact percentage, to four places without
 * trailing zeros: `0.0001%`, `25%`.
 * @param {number} n
 */
export function ppm(n) {
	const whole = count(Math.floor(n / 1e4));
	const frac = n % 1e4;
	if (frac === 0) return `${whole}%`;
	return `${whole}.${String(frac).padStart(4, '0').replace(/0+$/, '')}%`;
}

/** Parts per million to a tenth of a percent. @param {number} n */
export function share(n) {
	return percent(n, 1e6);
}

/**
 * A key as one path segment: `encodeURIComponent`, and every byte escaped
 * for `attest` (the guide's own path) and a key of dots only.
 * @param {string} key
 */
export function keySegment(key) {
	if (key === 'attest' || /^\.*$/.test(key)) {
		return [...new TextEncoder().encode(key)]
			.map((b) => `%${b.toString(16).toUpperCase().padStart(2, '0')}`)
			.join('');
	}
	return encodeURIComponent(key);
}

/** @param {string} network */
function prefix(network) {
	return network === 'main' ? '' : `/${network}`;
}

/** @param {string} network @param {string} key */
export function keyPath(network, key) {
	return `${prefix(network)}/nap/${keySegment(key)}`;
}

/** @param {string} network @param {string} key */
export function keyJson(network, key) {
	return `/api/v1/${network}/nap/keys/${keySegment(key)}`;
}

/** @param {number} n @param {string} one @param {string} many */
function plural(n, one, many) {
	return `${count(n)} ${n === 1 ? one : many}`;
}

/** @param {string} width */
function barSvg(width) {
	return (
		`<td class="bar" aria-hidden="true"><svg width="100%" height="6" focusable="false">` +
		`<rect class="track" x="0" y="2.5" width="100%" height="1"></rect>` +
		`<rect class="fill" x="0" y="0" width="${esc(width)}" height="6" rx="3"></rect></svg></td>`
	);
}

/** @param {Key} k */
function valuesTotal(k) {
	return k.values.length + k.values_left_out;
}

/**
 * The overview's keys, each with its heaviest values.
 * @param {string} network
 * @param {Report} report
 */
export function keyRows(network, report) {
	let out = '';
	for (const k of report.keys.slice(0, TOP_KEYS)) {
		const path = esc(keyPath(network, k.key));
		const reload = k.key === 'attest' ? ' data-sveltekit-reload' : '';
		out +=
			`<section class="key"><h3><a href="${path}"${reload}><code>${esc(k.key)}</code></a></h3>` +
			`<p class="sum"><span class="num">${esc(btc(k.weight_sat))}</span> BTC in ${esc(plural(k.outpoints, 'coin', 'coins'))}, ` +
			`<span class="num">${esc(ppm(k.coverage_ppm))}</span> of the UTXO set.</p>`;
		if (k.values.length === 0) {
			out += '<p class="more">Every coin here withdrew: each signed an empty value.</p>';
		} else {
			out +=
				`<table class="values" aria-label="Values of ${esc(k.key)}"><thead><tr>` +
				`<th scope="col">Value</th><th scope="col" class="num">BTC</th>` +
				`<th scope="col" class="num">Coins</th><th scope="col" class="share">Share</th>` +
				`<td class="bar" aria-hidden="true"></td></tr></thead><tbody>`;
			for (const v of k.values.slice(0, TOP_VALUES)) {
				out +=
					`<tr><th scope="row"><code>${esc(v.value)}</code></th><td class="num">${esc(btc(v.weight_sat))}</td>` +
					`<td class="num">${esc(count(v.outpoints))}</td><td class="share">${esc(share(v.share_ppm))}</td>` +
					`${barSvg(bar(v.share_ppm, 1e6))}</tr>`;
			}
			out += '</tbody></table>';
			const more = valuesTotal(k) - Math.min(k.values.length, TOP_VALUES);
			if (more > 0) {
				out += `<p class="more"><a href="${path}"${reload}>${esc(plural(more, 'more value', 'more values'))}</a></p>`;
			}
		}
		out += '</section>';
	}
	const more = report.keys.length + report.keys_left_out - Math.min(report.keys.length, TOP_KEYS);
	if (more > 0) {
		out +=
			`<p class="more">${esc(plural(more, 'more key', 'more keys'))} with less weight are not shown here; ` +
			`<a href="/api/v1/${esc(network)}/nap/keys" rel="external">every key</a> is listed in the JSON.</p>`;
	}
	return out;
}

/**
 * The overview's words under the slot names the gateway fills, and its keys.
 * @param {string} network
 * @param {Nap | null | undefined} nap
 * @param {NapPeers | null | undefined} peers
 * @returns {{ slots: Record<string, string>, rows: string }}
 */
export function napSlots(network, nap, peers) {
	/** @type {Record<string, string>} */
	const slots = {};
	if (!peers) {
		slots.nap_peers_state = 'none';
	} else {
		slots.nap_peers_state = 'ready';
		slots.nap_peers = count(peers.serving);
		slots.nap_peers_total = count(peers.total);
		slots.nap_peers_pct = percent(peers.serving, peers.total);
		slots.nap_peers_when = datetime(peers.t);
	}
	if (!nap) {
		slots.nap_state = 'none';
		return { slots, rows: '' };
	}
	slots.nap_fresh = nap.stale ? 'stale' : 'live';
	slots.nap_fetched = datetime(nap.fetched_at);
	const r = nap.report;
	if (nap.state === 'unsupported') {
		slots.nap_state = 'unsupported';
		return { slots, rows: '' };
	}
	if (nap.state !== 'ready' || !r) {
		slots.nap_state = 'off';
		return { slots, rows: '' };
	}
	const keys = r.keys.length + r.keys_left_out;
	slots.nap_state = keys === 0 ? 'empty' : 'ready';
	slots.nap_height = count(r.height);
	slots.nap_held = count(r.attestations);
	slots.nap_counting = count(r.counting);
	slots.nap_invalid = count(r.invalid);
	slots.nap_keys = count(keys);
	slots.nap_shown = count(Math.min(r.keys.length, TOP_KEYS));
	slots.nap_utxo = btc(r.utxo_total_sat);
	return { slots, rows: keyRows(network, r) };
}

/**
 * A breakdown's label in words: `<0.01` BTC is `Under 0.01 BTC`, `<2016`
 * blocks `Under 2,016 blocks`, `p2wpkh` `P2WPKH`.
 * @param {'tier' | 'blocks' | 'type'} kind
 * @param {string} label
 */
export function bucketWords(kind, label) {
	if (kind === 'type') {
		if (['p2pkh', 'p2sh', 'p2wpkh', 'p2wsh', 'p2tr'].includes(label)) return label.toUpperCase();
		return label === 'other' ? 'Other' : label;
	}
	/** @param {string} s */
	const number = (s) =>
		kind === 'blocks'
			? /^\d+$/.test(s) && s.length <= 15
				? count(Number(s))
				: null
			: /^[\d.]+$/.test(s)
				? s
				: null;
	const unit = kind === 'blocks' ? 'blocks' : 'BTC';
	let n;
	if (label.startsWith('>=') && (n = number(label.slice(2))) !== null) return `${n} ${unit} or more`;
	if (label.startsWith('<') && (n = number(label.slice(1))) !== null) return `Under ${n} ${unit}`;
	const dash = label.indexOf('-');
	if (dash >= 0) {
		const a = number(label.slice(0, dash));
		const b = number(label.slice(dash + 1));
		if (a !== null && b !== null) return `${a} to ${b} ${unit}`;
	}
	return label;
}

/**
 * @param {string} head
 * @param {'tier' | 'blocks' | 'type'} kind
 * @param {Bucket[]} buckets
 * @param {number} total
 */
function breakdownTable(head, kind, buckets, total) {
	let out =
		`<table class="bd"><thead><tr><th scope="col">${esc(head)}</th>` +
		`<th scope="col" class="num">BTC</th><th scope="col" class="num">Coins</th>` +
		`<th scope="col" class="share">Share</th></tr></thead><tbody>`;
	for (const b of buckets) {
		const empty = b.outpoints === 0 ? ' class="empty"' : '';
		out +=
			`<tr${empty}><th scope="row">${esc(bucketWords(kind, b.label))}</th><td class="num">${esc(btc(b.weight_sat))}</td>` +
			`<td class="num">${esc(count(b.outpoints))}</td><td class="share">${esc(percent(b.weight_sat, total))}</td></tr>`;
	}
	return out + '</tbody></table>';
}

/** A key's values, each linking its breakdowns when the page has them. @param {Key} key */
export function valueRows(key) {
	return key.values
		.map((v, i) => {
			let name = `<code>${esc(v.value)}</code>`;
			if (i < BREAKDOWN_VALUES && v.breakdowns) name = `<a href="#value-${i + 1}">${name}</a>`;
			const c = v.breakdowns?.concentration;
			const top10 = c ? share(c.top10_ppm) : '—';
			const top100 = c ? share(c.top100_ppm) : '—';
			return (
				`<tr><th scope="row">${name}</th><td class="num">${esc(btc(v.weight_sat))}</td><td class="num">${esc(count(v.outpoints))}</td>` +
				`<td class="share">${esc(share(v.share_ppm))}</td><td class="share">${esc(ppm(v.coverage_ppm))}</td><td class="share">${esc(top10)}</td>` +
				`<td class="share">${esc(top100)}</td></tr>`
			);
		})
		.join('');
}

/** Each of a key's heaviest values broken down. @param {string} network @param {Key} key */
export function breakdowns(network, key) {
	let out = '';
	let shown = 0;
	key.values.slice(0, BREAKDOWN_VALUES).forEach((v, i) => {
		const b = v.breakdowns;
		if (!b) return;
		shown += 1;
		const n = i + 1;
		out +=
			`<section class="value" id="value-${n}" aria-labelledby="value-${n}-h">` +
			`<h3 id="value-${n}-h"><code>${esc(v.value)}</code></h3><p class="sum">` +
			`<span class="num">${esc(btc(v.weight_sat))}</span> BTC in ${esc(plural(v.outpoints, 'coin', 'coins'))}.</p><div class="tables">` +
			breakdownTable('Coin value', 'tier', b.value_tiers, v.weight_sat) +
			breakdownTable('Anchor age', 'blocks', b.anchor_age, v.weight_sat) +
			breakdownTable('Coin age', 'blocks', b.coin_age, v.weight_sat) +
			breakdownTable('Script type', 'type', b.script_types, v.weight_sat) +
			'</div></section>';
	});
	const rest = key.values.length - shown;
	if (rest > 0) {
		const what = rest === 1 ? 'The other value is' : `The other ${count(rest)} values are`;
		out +=
			`<p class="more">${esc(what)} broken down the same way in ` +
			`<a href="${esc(keyJson(network, key.key))}" rel="external">the JSON</a>.</p>`;
	}
	return out;
}

/**
 * A key's page's words under the slot names the gateway fills, and its markup.
 * @param {string} network
 * @param {KeyView} view
 * @returns {{ slots: Record<string, string>, rows: string, breakdowns: string }}
 */
export function keySlots(network, view) {
	/** @type {Record<string, string>} */
	const slots = { nk_key: view.name, nk_json: keyJson(network, view.name) };
	const none = { slots, rows: '', breakdowns: '' };
	const head = view.nap;
	if (!head) {
		slots.nk_state = 'none';
		return none;
	}
	slots.nk_fresh = head.stale ? 'stale' : 'live';
	slots.nk_fetched = datetime(head.fetched_at);
	if (head.height != null) slots.nk_height = count(head.height);
	if (head.state === 'unsupported' || head.state === 'off') {
		slots.nk_state = head.state;
		return none;
	}
	const k = view.key;
	if (!k) {
		slots.nk_state = 'unknown';
		return none;
	}
	slots.nk_state = 'ready';
	slots.nk_weight = btc(k.weight_sat);
	slots.nk_outpoints = count(k.outpoints);
	slots.nk_coverage = ppm(k.coverage_ppm);
	slots.nk_wd_weight = btc(k.withdrawn.weight_sat);
	slots.nk_wd_outpoints = count(k.withdrawn.outpoints);
	slots.nk_values = count(valuesTotal(k));
	slots.nk_shown = count(k.values.length);
	return { slots, rows: valueRows(k), breakdowns: breakdowns(network, k) };
}

/**
 * Keep an answer of `/api/v1/{network}/nap/keys/{key}`: 200 with the key,
 * or 404 with the report's state and no key. Anything else is a failure.
 * @param {{ napKey: Record<string, KeyView> }} store
 * @param {string} network
 * @param {string} name
 * @param {number} status
 * @param {any} answer
 */
export function keepKeyAnswer(store, network, name, status, answer) {
	const ok = (status === 200 || status === 404) && answer?.network === network && answer.view?.name === name;
	if (!ok) return false;
	store.napKey[`${network}/${name}`] = answer.view;
	return true;
}
