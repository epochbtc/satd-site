// The node explorer in words and markup: the list's rows, its filter form
// and pager, and one node's fields and history. The gateway writes the
// same into the page it serves (gateway/src/explorer.rs); both are checked
// against nodes-vectors.json, so a page reads the same before and after
// its script runs. Every value is escaped: a user agent and a filter a
// visitor typed are text from outside.

import { count, datetime, duration } from './format.js';
import { familyName } from './breakdown.js';

/**
 * One node of the latest kept export, as `/api/v1/{network}/network/nodes` lists it.
 * @typedef {object} NodeRow
 * @property {string} id  its keyed ID, or its onion address
 * @property {string} network
 * @property {string} port  `default` or `other`
 * @property {number | null} protocol_version
 * @property {string | null} user_agent
 * @property {number | null} height
 * @property {number | null} services
 * @property {string | null} transport
 * @property {boolean | null} v2_advertised
 * @property {string} implementation
 * @property {string | null} confidence
 * @property {string | null} asn
 * @property {number | null} last_seen
 *
 * @typedef {object} Filters
 * @property {string} [network]
 * @property {string} [ua]
 * @property {string} [height]
 * @property {string} [services]
 * @property {string} [transport]
 * @property {string} [implementation]
 * @property {string} [asn]
 * @property {string} [seen]
 * @property {number} page
 *
 * @typedef {object} ListPage
 * @property {number | null} t
 * @property {number | null} latest_height
 * @property {number} total
 * @property {number} matched
 * @property {number} page
 * @property {number} pages
 * @property {number} per_page
 * @property {Filters} filters
 * @property {NodeRow[]} nodes
 *
 * @typedef {object} Entry
 * @property {boolean} seen
 * @property {number} from
 * @property {number} to
 * @property {number} snapshots
 * @property {string | null} [user_agent]
 * @property {number | null} [protocol_version]
 * @property {number | null} [services]
 * @property {number | null} [height]
 *
 * @typedef {object} NodeView
 * @property {string} id
 * @property {number | null} t
 * @property {number} kept
 * @property {number} seen_in
 * @property {number | null} first_seen
 * @property {number | null} last_seen_in
 * @property {NodeRow | null} current
 * @property {Entry[]} history
 */

const DASH = '—';
export const UA_FILTER_MAX = 80;
export const NETWORKS = /** @type {const} */ (['ipv4', 'ipv6', 'onion']);
export const TRANSPORTS = /** @type {const} */ ([
	'v2_and_v1',
	'v2_only',
	'v2_unconfirmed',
	'v1_v2_untried',
	'v1_only'
]);
export const IMPLEMENTATIONS = /** @type {const} */ ([
	'core',
	'satd',
	'rbitcoin',
	'btcd',
	'bcoin',
	'libbitcoin',
	'other',
	'claimed',
	'fake',
	'closed_early',
	'unknown'
]);
/** @type {[string, number][]} */
export const SERVICES = [
	['network', 1],
	['bloom', 4],
	['witness', 8],
	['compact_filters', 64],
	['network_limited', 1024],
	['p2p_v2', 2048],
	// satd's node attestations: a node that serves them.
	['nap', 2 ** 30]
];
const HEIGHTS = ['tip', 'behind', 'unknown'];
const SEEN = ['1h', '6h', '24h'];

/** @type {Record<string, string>} */
const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** @param {string} s */
function esc(s) {
	return s.replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/** @param {string} network */
export function prefix(network) {
	return network === 'main' ? '' : `/${network}`;
}

/** @param {string} network */
export function listPath(network) {
	return `${prefix(network)}/network/nodes`;
}

/** @param {string} network @param {string} id */
export function nodePath(network, id) {
	return `${prefix(network)}/network/nodes/${id}`;
}

/** @param {string} n */
export function networkLabel(n) {
	return n === 'ipv4' ? 'IPv4' : n === 'ipv6' ? 'IPv6' : n === 'onion' ? 'Tor onion' : n;
}

/** @type {Record<string, string>} */
const TRANSPORT_LABELS = {
	v2_and_v1: 'v2 and v1',
	v2_only: 'v2 only',
	v2_unconfirmed: 'v2, v1 unchecked',
	v1_v2_untried: 'v1, v2 not offered',
	v1_only: 'v1 only'
};

/** @param {string | null | undefined} t */
export function transportLabel(t) {
	return t == null ? DASH : (TRANSPORT_LABELS[t] ?? t);
}

/** @type {Record<string, string>} */
const UNTOLD_LABELS = {
	claimed: 'Claimed only',
	fake: 'Not what they claim',
	closed_early: 'Closed early',
	unknown: 'Unknown'
};

/** @param {string} key */
export function implementationLabel(key) {
	return UNTOLD_LABELS[key] ?? familyName(key);
}

/** @param {string} key @param {string | null | undefined} confidence */
export function implementationWords(key, confidence) {
	return confidence ? `${implementationLabel(key)} (${confidence})` : implementationLabel(key);
}

/** @type {Record<string, string>} */
const SERVICE_LABELS = {
	network: 'network',
	bloom: 'bloom',
	witness: 'witness',
	compact_filters: 'filters',
	network_limited: 'limited',
	p2p_v2: 'v2',
	nap: 'NAP'
};

/** @param {string} name */
export function serviceLabel(name) {
	return SERVICE_LABELS[name] ?? '';
}

/** Whether `bit` (a power of two) is set in `bits`, past 32 bits too. @param {number} bits @param {number} bit */
function has(bits, bit) {
	return Math.floor(bits / bit) % 2 === 1;
}

/** @param {number | null | undefined} bits */
export function servicesWords(bits) {
	if (bits == null) return DASH;
	const names = SERVICES.filter(([, bit]) => has(bits, bit)).map(([name]) => serviceLabel(name));
	return names.length ? names.join(', ') : 'none';
}

/** @param {string | null | undefined} asn */
export function asnWords(asn) {
	return asn == null ? DASH : asn === 'other' ? 'Other' : asn;
}

/** @param {number | null | undefined} h */
function heightWords(h) {
	return h == null ? DASH : count(h);
}

/** @param {number | null | undefined} t @param {number | null | undefined} lastSeen */
export function seenWords(t, lastSeen) {
	return t == null || lastSeen == null ? DASH : duration(Math.max(0, t - lastSeen));
}

/** @param {string} cls @param {string} text */
function td(cls, text) {
	return `<td${cls}>${esc(text)}</td>`;
}

const NUM = ' class="num"';

/** The list's rows. @param {string} network @param {ListPage} list */
export function nodeRows(network, list) {
	return list.nodes
		.map(
			(r) =>
				`<tr><th scope="row"><a class="id" href="${esc(nodePath(network, r.id))}">${esc(r.id)}</a></th>` +
				td('', networkLabel(r.network)) +
				td('', r.user_agent ?? DASH) +
				td(NUM, heightWords(r.height)) +
				td('', servicesWords(r.services)) +
				td('', transportLabel(r.transport)) +
				td('', implementationWords(r.implementation, r.confidence)) +
				td('', asnWords(r.asn)) +
				td(NUM, seenWords(list.t, r.last_seen)) +
				'</tr>'
		)
		.join('');
}

/**
 * @param {string} name @param {string} label @param {string | undefined} chosen
 * @param {[string, string][]} options
 */
function select(name, label, chosen, options) {
	return (
		`<div class="field"><label for="nf-${name}">${label}</label><select id="nf-${name}" name="${name}"><option value="">Any</option>` +
		options
			.map(
				([value, words]) =>
					`<option value="${esc(value)}"${chosen === value ? ' selected' : ''}>${esc(words)}</option>`
			)
			.join('') +
		'</select></div>'
	);
}

/**
 * @param {string} name @param {string} label @param {string | undefined} value
 * @param {number} max @param {string} hint
 */
function textInput(name, label, value, max, hint) {
	return `<div class="field"><label for="nf-${name}">${label}</label><input id="nf-${name}" name="${name}" type="search" maxlength="${max}" placeholder="${hint}" value="${esc(value ?? '')}"></div>`;
}

/** The filter form's controls. @param {Filters} f */
export function nodeFilters(f) {
	return (
		select('network', 'Network', f.network, NETWORKS.map((k) => [k, networkLabel(k)])) +
		textInput('ua', 'User agent', f.ua, UA_FILTER_MAX, 'Satoshi:29') +
		select('height', 'Height', f.height, [
			['tip', 'At the tip'],
			['behind', 'Behind'],
			['unknown', 'Not reported']
		]) +
		select('services', 'Service', f.services, SERVICES.map(([n]) => [n, serviceLabel(n)])) +
		select('transport', 'Transport', f.transport, TRANSPORTS.map((k) => [k, transportLabel(k)])) +
		select(
			'implementation',
			'Implementation',
			f.implementation,
			IMPLEMENTATIONS.map((k) => [k, implementationLabel(k)])
		) +
		textInput('asn', 'Autonomous system', f.asn, 12, 'AS64496') +
		select('seen', 'Last seen', f.seen, [
			['1h', 'Within an hour'],
			['6h', 'Within 6 hours'],
			['24h', 'Within a day']
		])
	);
}

const QUERY_KEYS = /** @type {const} */ ([
	'network',
	'ua',
	'height',
	'services',
	'transport',
	'implementation',
	'asn',
	'seen'
]);

/** The query string for `f` at `page`; page 1 is left out. @param {Filters} f @param {number} page */
export function filtersQuery(f, page) {
	const q = new URLSearchParams();
	for (const k of QUERY_KEYS) {
		const v = f[k];
		if (v != null) q.append(k, v);
	}
	if (page > 1) q.append('page', String(page));
	return q.toString();
}

/**
 * The filters a query string asks for, as the gateway reads them; the list
 * it answers with carries its own reading, which is the one shown once it
 * comes.
 * @param {string} search
 * @returns {Filters}
 */
export function parseFilters(search) {
	/** @type {Filters} */
	const f = { page: 1 };
	for (const [key, value] of new URLSearchParams(search)) {
		if (!value) continue;
		/** @param {readonly string[]} allowed */
		const oneOf = (allowed) => (allowed.includes(value) ? value : undefined);
		if (key === 'network') f.network = oneOf(NETWORKS);
		else if (key === 'ua') {
			const ua = [...value.replace(/\p{Cc}/gu, '')].slice(0, UA_FILTER_MAX).join('').trim();
			f.ua = ua || undefined;
		} else if (key === 'height') f.height = oneOf(HEIGHTS);
		else if (key === 'services') f.services = oneOf(SERVICES.map(([n]) => n));
		else if (key === 'transport') f.transport = oneOf(TRANSPORTS);
		else if (key === 'implementation') f.implementation = oneOf(IMPLEMENTATIONS);
		else if (key === 'asn') {
			const v = value.trim();
			if (v === 'other' || v === 'none') f.asn = v;
			else {
				const digits = v.toUpperCase().replace(/^AS/, '');
				f.asn =
					/^\d{1,10}$/.test(digits) ? `AS${digits.replace(/^0+/, '') || '0'}` : undefined;
			}
		} else if (key === 'seen') f.seen = oneOf(SEEN);
		else if (key === 'page') {
			const p = Number(value);
			f.page = Number.isInteger(p) && p >= 1 ? p : 1;
		}
	}
	return f;
}

/**
 * Keep one answer of `/api/v1/{network}/network/nodes/{id}`: whether the
 * network's history is kept, and the node, or null for one no kept export
 * lists (a 404 that says `kept`). Any other answer is a failure, and is
 * false.
 * @param {{ history: { kept: Record<string, boolean> }, node: Record<string, NodeView | null> }} store
 * @param {string} network @param {string} id
 * @param {number} status @param {any} answer
 */
export function keepNodeAnswer(store, network, id, status, answer) {
	const known = status === 200 && answer?.node;
	if (!known && !(status === 404 && typeof answer?.kept === 'boolean')) return false;
	store.history.kept[network] = answer.kept === true;
	store.node[`${network}/${id}`] = known ? answer.node : null;
	return true;
}

/** The pager. @param {string} network @param {ListPage} list */
export function nodePager(network, list) {
	const base = listPath(network);
	/** @param {number} page */
	const href = (page) => {
		const q = filtersQuery(list.filters, page);
		return q ? `${base}?${q}` : base;
	};
	let out = '';
	if (list.page > 1) out += `<a rel="prev" href="${esc(href(list.page - 1))}">Previous page</a>`;
	out += `<span>Page ${esc(count(list.page))} of ${esc(count(list.pages))}</span>`;
	if (list.page < list.pages) out += `<a rel="next" href="${esc(href(list.page + 1))}">Next page</a>`;
	return out;
}

/**
 * A stretch of kept exports: one time, or the first and last, the date
 * once when both are on one UTC day: `2026-11-30 18:00 to 22:00 UTC`.
 * @param {number} from @param {number} to
 */
export function spanWords(from, to) {
	const start = datetime(from);
	const end = datetime(to);
	if (from === to) return start;
	return start.slice(0, 10) === end.slice(0, 10)
		? `${start.slice(0, 16)} to ${end.slice(11)}`
		: `${start.slice(0, 16)} to ${end}`;
}

/** One node's history, newest first. @param {NodeView} view */
export function nodeHistory(view) {
	return view.history
		.map((e) => {
			const cells = e.seen
				? td('', 'Listed') +
					td(NUM, count(e.snapshots)) +
					td('', e.user_agent ?? DASH) +
					td(NUM, e.protocol_version == null ? DASH : String(e.protocol_version)) +
					td('', servicesWords(e.services)) +
					td(NUM, heightWords(e.height))
				: td('', 'Not listed') + td(NUM, count(e.snapshots)) + td('', '') + td(NUM, '') + td('', '') + td(NUM, '');
			return `<tr${e.seen ? '' : ' class="missing"'}><th scope="row">${esc(spanWords(e.from, e.to))}</th>${cells}</tr>`;
		})
		.join('');
}

/**
 * The list page's words.
 * @param {boolean | undefined} kept
 * @param {ListPage | null | undefined} list
 * @returns {Record<string, string>}
 */
export function listSlots(kept, list) {
	/** @type {Record<string, string>} */
	const out = {
		nl_state: !kept
			? 'none'
			: !list || list.t == null
				? 'empty'
				: list.matched === 0
					? 'nomatch'
					: 'ready'
	};
	if (list) {
		// The list's own query, for links to the same list elsewhere.
		const q = filtersQuery(list.filters, list.page);
		out.nl_query = q ? `?${q}` : '';
		out.nl_total = count(list.total);
		out.nl_matched = count(list.matched);
		out.nl_page = count(list.page);
		out.nl_pages = count(list.pages);
		if (list.t != null) out.nl_when = datetime(list.t);
	}
	return out;
}

/**
 * A node's page words: from its row in the latest export, or, for a node
 * no longer in it, from the newest stretch it was listed in.
 * @param {boolean | undefined} kept
 * @param {NodeView | null | undefined} view
 * @returns {Record<string, string>}
 */
export function nodeSlots(kept, view) {
	/** @type {Record<string, string>} */
	const out = {
		nd_state: !kept ? 'none' : !view ? 'unknown' : view.current ? 'current' : 'gone'
	};
	if (!view) return out;
	out.nd_id = view.id;
	out.nd_seen_in = count(view.seen_in);
	out.nd_kept = count(view.kept);
	if (view.first_seen != null) out.nd_first = datetime(view.first_seen);
	if (view.last_seen_in != null) out.nd_last_in = datetime(view.last_seen_in);
	if (view.t != null) out.nd_when = datetime(view.t);
	const e = view.history.find((x) => x.seen);
	/** @type {NodeRow} */
	const r = view.current ?? {
		id: view.id,
		network: '',
		port: '',
		protocol_version: e?.protocol_version ?? null,
		user_agent: e?.user_agent ?? null,
		height: e?.height ?? null,
		services: e?.services ?? null,
		transport: null,
		v2_advertised: null,
		implementation: '',
		confidence: null,
		asn: null,
		last_seen: null
	};
	/** @param {string} s */
	const orDash = (s) => s || DASH;
	out.nd_network = orDash(networkLabel(r.network));
	out.nd_port = r.port === 'default' ? 'The network’s default' : r.port === 'other' ? 'Another' : DASH;
	out.nd_ua = r.user_agent ?? DASH;
	out.nd_version = r.protocol_version == null ? DASH : String(r.protocol_version);
	out.nd_height = heightWords(r.height);
	out.nd_services = servicesWords(r.services);
	out.nd_transport = transportLabel(r.transport);
	out.nd_v2adv = r.v2_advertised === true ? 'Yes' : r.v2_advertised === false ? 'No' : DASH;
	out.nd_impl = r.implementation ? implementationWords(r.implementation, r.confidence) : DASH;
	out.nd_asn = asnWords(r.asn);
	out.nd_last_seen = seenWords(view.t, r.last_seen);
	return out;
}
