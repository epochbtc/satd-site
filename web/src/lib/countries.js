// The survey's countries page: the crawl's per-country totals as table
// rows. The gateway writes the same rows and words into the page it serves
// (gateway/src/countries.rs); both are checked against
// countries-vectors.json, so the page reads the same before and after its
// script runs.

import { bar, count, datetime, percent } from './format.js';
import NAMES from './countries.json' with { type: 'json' };

/**
 * The reachable nodes per country, as `/api/v1/{network}/network` serves
 * them under `crawl.countries`: totals only, adding up to the reachable
 * total.
 * @typedef {object} Countries
 * @property {{ code: string, count: number }[]} by_country  most nodes first
 * @property {number} other  countries under the node's minimum, together
 * @property {number} unknown  clearnet nodes the country file does not place
 * @property {number} onion  onion nodes, which have no country
 */

/** @type {Record<string, string>} */
const names = NAMES;

/** A country's English name, or its code when there is none. @param {string} code */
export function countryName(code) {
	return names[code] ?? code;
}

/** @type {Record<string, string>} */
const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** @param {string} s */
function esc(s) {
	return s.replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/**
 * The table's rows, most nodes first: name and code, count, share, bar.
 * @param {Countries} countries
 * @param {number} total  the reachable total
 */
export function countryRows(countries, total) {
	return countries.by_country
		.map(
			(c) =>
				`<tr><th scope="row">${esc(countryName(c.code))} <span class="cc">${esc(c.code)}</span></th>` +
				`<td class="num">${esc(count(c.count))}</td>` +
				`<td class="share">${esc(percent(c.count, total))}</td>` +
				`<td class="bar" aria-hidden="true"><svg width="100%" height="6" focusable="false">` +
				`<rect class="track" x="0" y="2.5" width="100%" height="1"></rect>` +
				`<rect class="fill" x="0" y="0" width="${esc(bar(c.count, total))}" height="6" rx="3"></rect>` +
				`</svg></td></tr>`
		)
		.join('');
}

/**
 * The page's words under the slot names the gateway fills, and its rows.
 * @param {import('./crawl.js').Crawl | null | undefined} crawl
 * @returns {{ slots: Record<string, string>, rows: string }}
 */
export function countrySlots(crawl) {
	/** @type {Record<string, string>} */
	const slots = {};
	if (!crawl) {
		slots.co_state = 'none';
		return { slots, rows: '' };
	}
	slots.co_fetched = datetime(crawl.fetched_at);
	if (crawl.state === 'unsupported' || crawl.state === 'off') {
		slots.co_state = 'off';
		return { slots, rows: '' };
	}
	const c = crawl.countries;
	if (!c) {
		slots.co_state = 'nofile';
		return { slots, rows: '' };
	}
	slots.co_state = 'ready';
	const total = crawl.reachable.total;
	slots.co_total = count(total);
	slots.co_listed = count(c.by_country.length);
	for (const [name, n] of /** @type {const} */ ([
		['co_other', c.other],
		['co_unknown', c.unknown],
		['co_onion', c.onion]
	])) {
		slots[name] = count(n);
		slots[`${name}_pct`] = percent(n, total);
		slots[`${name}_bar`] = bar(n, total);
	}
	return { slots, rows: countryRows(c, total) };
}
