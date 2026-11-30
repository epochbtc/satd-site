// The survey's archive: the kept exports, listed as table rows. The
// gateway writes the same rows into the page it serves
// (gateway/src/page.rs `archive_rows`); both are checked against
// archive-vectors.json, so the table reads the same before and after the
// page's script runs.

import { count, datetime, size } from './format.js';

/**
 * One kept export, as `/api/v1/{network}/network/snapshots` lists it.
 * @typedef {object} ArchiveEntry
 * @property {number} timestamp  Unix seconds: its name in the archive
 * @property {number} total_nodes
 * @property {number | null} latest_height
 * @property {number} size_bytes  the kept file, gzip-compressed
 */

/** The path a kept export is downloaded at. @param {string} network @param {number} t */
export function snapshotPath(network, t) {
	return `/api/v1/${network}/network/snapshots/${t}`;
}

/** @type {Record<string, string>} */
const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** @param {string} s */
function esc(s) {
	return s.replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

/**
 * The archive table's rows, newest first: when, nodes, height, size and a
 * link to the export.
 * @param {string} network
 * @param {ArchiveEntry[]} entries
 */
export function archiveRows(network, entries) {
	return entries
		.map((e) => {
			const when = datetime(e.timestamp);
			const iso = `${when.slice(0, 10)}T${when.slice(11, 16)}Z`;
			const height = e.latest_height == null ? '—' : count(e.latest_height);
			return (
				`<tr><th scope="row"><time datetime="${esc(iso)}">${esc(when)}</time></th>` +
				`<td class="num">${esc(count(e.total_nodes))}</td>` +
				`<td class="num">${esc(height)}</td>` +
				`<td class="num">${esc(size(e.size_bytes))}</td>` +
				`<td><a href="${esc(snapshotPath(network, e.timestamp))}" download="${esc(`${network}-${e.timestamp}.json`)}" rel="external">JSON</a></td></tr>`
			);
		})
		.join('');
}

/**
 * The words the archive page shows, under the slot names the gateway
 * fills.
 * @param {boolean | undefined} kept  whether the gateway keeps the history
 * @param {ArchiveEntry[] | undefined} entries
 */
export function archiveSlots(kept, entries) {
	const list = entries ?? [];
	/** @type {Record<string, string>} */
	const out = {
		ar_state: !kept ? 'none' : list.length === 0 ? 'empty' : 'ready',
		ar_count: count(list.length)
	};
	if (list.length > 0) {
		out.ar_newest = datetime(list[0].timestamp);
		out.ar_oldest = datetime(list[list.length - 1].timestamp);
	}
	return out;
}
