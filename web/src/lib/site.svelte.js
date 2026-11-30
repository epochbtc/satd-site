import { browser } from '$app/env';
import { count, counted, duration, clock } from './format.js';

/**
 * @typedef {object} NodeStatus
 * @property {string} chain
 * @property {number} height
 * @property {number} headers
 * @property {string} best_block_hash
 * @property {boolean} initial_block_download
 * @property {string} user_agent
 * @property {number} protocol_version
 * @property {number} connections
 * @property {number} connections_in
 * @property {number} connections_out
 * @property {number} uptime_secs
 *
 * @typedef {object} Snapshot
 * @property {string} network
 * @property {number} fetched_at
 * @property {boolean} stale
 * @property {NodeStatus} node
 *
 * @typedef {object} SiteData
 * @property {string} network      the network this page is for
 * @property {string[]} networks   every network the gateway serves
 * @property {{ operator: string | null, contact: string | null, crawler_addresses: string[] }} site
 * @property {string[]} methods  the node methods the gateway may call
 * @property {Snapshot | null} status
 * @property {import('./crawl.js').Crawl | null} crawl
 * @property {boolean} history  whether the gateway keeps the crawl's history
 */

/**
 * What the gateway wrote into the page, or nothing when the page was not
 * served by a gateway (`npm run dev`, or a plain file server).
 * @returns {SiteData | null}
 */
function readEmbedded() {
	const el = document.getElementById('satd-data');
	const text = el?.textContent ?? '';
	if (text.startsWith('__SATD_')) return null;
	try {
		return JSON.parse(text);
	} catch {
		return null;
	}
}

/** The network a path is for: its first segment, or mainnet. @param {string} path */
export function networkOfPath(path) {
	const first = path.split('/')[1];
	return first === 'signet' || first === 'testnet4' || first === 'regtest' ? first : 'main';
}

const embedded = browser ? readEmbedded() : null;

export const site = $state({
	/** @type {string[]} */
	networks: embedded?.networks ?? [],
	operator: embedded?.site.operator ?? null,
	contact: embedded?.site.contact ?? null,
	/** @type {string[]} */
	methods: embedded?.methods ?? [],
	/** @type {string[]} */
	crawlerAddresses: embedded?.site.crawler_addresses ?? [],
	/** @type {Record<string, Snapshot | null>} */
	status: embedded ? { [embedded.network]: embedded.status } : {},
	/** @type {Record<string, import('./crawl.js').Crawl | null>} */
	crawl: embedded ? { [embedded.network]: embedded.crawl } : {},
	/** Whether the page's network has a kept history, as the gateway said. */
	hasHistory: embedded?.history ?? false,
	/** @type {Record<string, import('./history.js').Point[] | null>} */
	history: {}
});

/**
 * The words a page shows for one network's snapshot, under the slot names
 * the gateway fills (gateway/src/page.rs).
 * @param {Snapshot | null | undefined} s
 */
export function statusSlots(s) {
	if (!s) {
		return { fresh: 'none', sync: 'synced' };
	}
	const n = s.node;
	return {
		fresh: s.stale ? 'stale' : 'live',
		sync: n.initial_block_download ? 'syncing' : 'synced',
		height: count(n.height),
		headers: count(n.headers),
		peers: counted(n.connections, 'peer', 'peers'),
		peers_out: count(n.connections_out),
		peers_in: count(n.connections_in),
		uptime: duration(n.uptime_secs),
		user_agent: n.user_agent,
		fetched: clock(s.fetched_at)
	};
}

const POLL_MS = 15_000;
/** The gateway asks the node for the crawl once a minute. */
const CRAWL_POLL_MS = 60_000;

/**
 * Ask `url` every `everyMs` while the page is visible, the first time when
 * what the page holds (from `fetchedAt`, Unix seconds) is due to be
 * replaced. Returns a function that stops it.
 * @param {string} url
 * @param {number} everyMs
 * @param {number | undefined} fetchedAt
 * @param {(answer: any) => void} keep
 */
function poller(url, everyMs, fetchedAt, keep) {
	let stopped = false;
	/** @type {ReturnType<typeof setTimeout> | undefined} */
	let timer;
	async function poll() {
		if (stopped) return;
		if (document.visibilityState === 'visible') {
			try {
				const res = await fetch(url, { cache: 'no-store' });
				if (res.ok) keep(await res.json());
			} catch {
				// Keep what is shown; the next poll tries again.
			}
		}
		if (!stopped) timer = setTimeout(poll, everyMs);
	}
	// A visitor's clock that runs ahead or behind the gateway's cannot push
	// the first poll past one interval.
	const ageMs = fetchedAt !== undefined ? Date.now() - fetchedAt * 1000 : Infinity;
	timer = setTimeout(poll, Math.min(everyMs, Math.max(0, everyMs - ageMs)));
	return () => {
		stopped = true;
		clearTimeout(timer);
	};
}

/**
 * Keep one network's snapshot current while the page is visible.
 * Returns a function that stops it.
 * @param {string} network
 */
export function follow(network) {
	return poller(
		`/api/v1/${network}/status`,
		POLL_MS,
		site.status[network]?.fetched_at,
		(answer) => (site.status[network] = answer)
	);
}

/** A new history point comes once an hour; ask every ten minutes. */
const HISTORY_POLL_MS = 600_000;

/**
 * Keep one network's crawl history current while the page is visible, the
 * first time at once. Returns a function that stops it.
 * @param {string} network
 */
export function followHistory(network) {
	return poller(`/api/v1/${network}/network/history`, HISTORY_POLL_MS, undefined, (answer) => {
		site.history[network] = answer.kept ? answer.points : null;
	});
}

/**
 * Keep one network's crawl counts current while the page is visible. They
 * carry their own `stale`. Returns a function that stops it.
 * @param {string} network
 */
export function followCrawl(network) {
	return poller(
		`/api/v1/${network}/network`,
		CRAWL_POLL_MS,
		site.crawl[network]?.fetched_at,
		(answer) => (site.crawl[network] = answer.crawl)
	);
}
