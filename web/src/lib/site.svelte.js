import { browser } from '$app/env';
import { count, counted, duration, clock } from './format.js';
import { keepAnswer, nextAsk } from './history.js';
import { keepNodeAnswer } from './nodes.js';
import { keepKeyAnswer, keyJson } from './nap.js';
import { keepRpcAnswer } from './rpc-page.js';
import { keepEventsAnswer } from './events-page.js';
import { keepWalletAnswer } from './wallet-page.js';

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
 * @property {{ operator: string | null, contact: string | null, crawler_addresses: string[], country_credit?: string | null, donate_address?: string | null }} site
 * @property {string[]} methods  the node methods the gateway may call
 * @property {Snapshot | null} status
 * @property {import('./crawl.js').Crawl | null} crawl
 * @property {boolean} history  whether the gateway keeps the crawl's history
 * @property {import('./breakdown.js').Breakdown | null} breakdown  the latest kept export's
 * @property {import('./archive.js').ArchiveEntry[]} [archive]  the kept exports, on the archive page only
 * @property {Limits | null} [limits]  the request limits in force
 * @property {import('./nodes.js').ListPage} [nodes]  one page of the node explorer's list, on its page only
 * @property {import('./nodes.js').NodeView} [node]  one node and its history, on its page only
 * @property {boolean} [check_offered]  whether the site offers the node check for the network
 * @property {import('./check.js').CheckView} [check]  the check the visitor just asked for, on the page answering their form
 * @property {import('./rpc-page.js').RpcInfo} [rpc]  the network's JSON-RPC endpoint: whether it is served, and what it takes
 * @property {import('./events-page.js').EventsInfo} [events]  the network's event stream for the SDKs: whether it is served from here, where, and its caps
 * @property {import('./wallet-page.js').WalletInfo} [wallet]  the wallet onion's Electrum and Esplora for the network, where it serves them
 * @property {string | null} [onion]  the site's own onion address, `<56 characters>.onion`, or null without one
 * @property {boolean} [nap_submit_offered]  whether the site takes NAP attestations on the network
 * @property {import('./nap-submit.js').SubmitView} [nap_submit]  the submission the visitor just sent, on the page answering their form
 * @property {import('./nap-submit.js').StampOffer} [nap_stamp]  on the attest page: whether a submission needs a stamp, and a challenge for one
 * @property {boolean} [nap_stamp_asked]  whether NAP submissions from this listener need a proof-of-work stamp (the onion's)
 * @property {import('./nap.js').Nap} [nap]  NAP's report, summarized, on its overview only
 * @property {import('./nap.js').NapPeers} [nap_peers]  the reachable nodes serving NAP, on the overview only
 * @property {import('./nap.js').KeyView} [nap_key]  one NAP key and the report's state, on its page only
 *
 * @typedef {{ per_minute?: number, per_hour?: number, burst: number }} Bucket
 * @typedef {object} Limits
 * @property {Bucket} page
 * @property {Bucket} download
 * @property {Bucket} download_global
 * @property {Bucket} [check]
 * @property {Bucket} [mcp_challenge]
 * @property {Bucket} [mcp_challenge_global]
 * @property {Bucket} [mcp_token]
 * @property {Bucket} [mcp_token_global]
 * @property {Bucket} [mcp_mint]
 * @property {Bucket} [mcp_calls]
 * @property {Bucket} [mcp_requests]
 * @property {Bucket} [mcp_global]
 * @property {Bucket} [rpc_calls]
 * @property {Bucket} [rpc_global]
 * @property {Bucket} [rpc_broadcast]
 * @property {Bucket} [rpc_broadcast_global]
 * @property {Bucket} [events_opens]
 * @property {Bucket} [events_opens_global]
 * @property {Bucket} [events_controls]
 * @property {Bucket} [events_controls_global]
 * @property {Bucket} [nap_submit]
 * @property {Bucket} [nap_submit_global]
 * @property {Bucket} [nap_submit_hourly]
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
	return ['signet', 'testnet4', 'testnet5', 'regtest'].includes(first) ? first : 'main';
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
	/** @type {string | null} */
	countryCredit: embedded?.site.country_credit ?? null,
	/**
	 * A mainnet address to donate to, the same under every network. Null
	 * without one.
	 * @type {string | null}
	 */
	donateAddress: embedded?.site.donate_address ?? null,
	/**
	 * The site's own onion address, for Tor Browser: the same on clearnet
	 * and over the onion. Null without one.
	 * @type {string | null}
	 */
	onion: embedded?.onion ?? null,
	/** @type {Record<string, Snapshot | null>} */
	status: embedded ? { [embedded.network]: embedded.status } : {},
	/** @type {Record<string, import('./crawl.js').Crawl | null>} */
	crawl: embedded ? { [embedded.network]: embedded.crawl } : {},
	/**
	 * Which networks keep a history and their points, per network: seeded
	 * from the page the gateway served, then from each history answer.
	 * @type {import('./history.js').HistoryStore}
	 */
	history: {
		kept: embedded ? { [embedded.network]: embedded.history } : {},
		points: {}
	},
	/**
	 * The latest kept export's breakdown, per network.
	 * @type {Record<string, import('./breakdown.js').Breakdown | null>}
	 */
	breakdown: embedded ? { [embedded.network]: embedded.breakdown } : {},
	/**
	 * The kept exports, newest first, per network: on the archive page,
	 * seeded from the page the gateway served.
	 * @type {Record<string, import('./archive.js').ArchiveEntry[]>}
	 */
	archive: embedded?.archive ? { [embedded.network]: embedded.archive } : {},
	/** @type {Limits | null} */
	limits: embedded?.limits ?? null,
	/**
	 * Whether the site offers the node check, per network: seeded from the
	 * page the gateway served. A network not seen yet is unknown.
	 * @type {Record<string, boolean>}
	 */
	checkOffered: embedded ? { [embedded.network]: embedded.check_offered ?? false } : {},
	/**
	 * Whether the site takes NAP attestations, per network: seeded from the
	 * page the gateway served. A network not seen yet is unknown.
	 * @type {Record<string, boolean>}
	 */
	napSubmitOffered: embedded ? { [embedded.network]: embedded.nap_submit_offered ?? false } : {},
	/**
	 * Whether a NAP submission from this address needs a proof-of-work
	 * stamp: the onion's do. The same on every network.
	 */
	napStampAsked: embedded?.nap_stamp_asked ?? false,
	/**
	 * The stamp challenge the attest page was served with, per network.
	 * @type {Record<string, import('./nap-submit.js').StampOffer>}
	 */
	napStamp: embedded?.nap_stamp ? { [embedded.network]: embedded.nap_stamp } : {},
	/**
	 * The JSON-RPC endpoint, per network: seeded from the page the gateway
	 * served, then asked for (`askRpc`). A network not seen yet is unknown.
	 * @type {Record<string, import('./rpc-page.js').RpcInfo>}
	 */
	rpc: embedded?.rpc ? { [embedded.network]: embedded.rpc } : {},
	/**
	 * The event stream for the SDKs, per network: seeded from the page the
	 * gateway served, then asked for (`askEvents`).
	 * @type {Record<string, import('./events-page.js').EventsInfo>}
	 */
	events: embedded?.events ? { [embedded.network]: embedded.events } : {},
	/**
	 * The wallet onion's servers, per network: seeded from the page the
	 * gateway served, then asked for (`askWallet`).
	 * @type {Record<string, import('./wallet-page.js').WalletInfo>}
	 */
	wallet: embedded?.wallet ? { [embedded.network]: embedded.wallet } : {},
	/**
	 * Pages of the node explorer's list, by network and query string
	 * (`main?network=ipv4`): seeded from the page the gateway served.
	 * @type {Record<string, import('./nodes.js').ListPage | null>}
	 */
	nodes: embedded?.nodes ? { [`${embedded.network}${location.search}`]: embedded.nodes } : {},
	/**
	 * Nodes and their histories, by network and ID (`main/<id>`); null for
	 * one no kept export lists.
	 * @type {Record<string, import('./nodes.js').NodeView | null>}
	 */
	node: embedded?.node ? { [`${embedded.network}/${embedded.node.id}`]: embedded.node } : {},
	/**
	 * NAP's report, summarized, per network: seeded from the overview the
	 * gateway served, then from each answer.
	 * @type {Record<string, import('./nap.js').Nap | null>}
	 */
	nap: embedded?.nap ? { [embedded.network]: embedded.nap } : {},
	/**
	 * The reachable nodes serving NAP, per network; null without the
	 * crawl's kept export.
	 * @type {Record<string, import('./nap.js').NapPeers | null>}
	 */
	napPeers: embedded?.nap_peers ? { [embedded.network]: embedded.nap_peers } : {},
	/**
	 * NAP keys and the report's state, by network and key (`main/<key>`).
	 * @type {Record<string, import('./nap.js').KeyView>}
	 */
	napKey: embedded?.nap_key ? { [`${embedded.network}/${embedded.nap_key.name}`]: embedded.nap_key } : {},
	/**
	 * The explorer's asks that failed, by the same keys: the page says so
	 * rather than that it is still asking.
	 * @type {Record<string, true>}
	 */
	failed: {}
});

/**
 * Ask whether `network` serves the JSON-RPC endpoint, once, when the page
 * the gateway served did not say.
 * @param {string} network
 */
export function askRpc(network) {
	if (site.rpc[network]) return;
	fetch(`/api/v1/${network}/rpc`)
		.then((r) => (r.ok ? r.json() : null))
		.then((v) => {
			const info = keepRpcAnswer(v);
			if (info) site.rpc[network] = info;
		})
		.catch(() => {});
}

/**
 * Ask the gateway about a network's event stream, once.
 * @param {string} network
 */
export function askEvents(network) {
	if (site.events[network]) return;
	fetch(`/api/v1/${network}/events`)
		.then((r) => (r.ok ? r.json() : null))
		.then((v) => {
			const info = keepEventsAnswer(v);
			if (info) site.events[network] = info;
		})
		.catch(() => {});
}

/**
 * Ask the gateway where the wallet onion serves a network, once.
 * @param {string} network
 */
export function askWallet(network) {
	if (site.wallet[network]) return;
	fetch(`/api/v1/${network}/wallet`)
		.then((r) => (r.ok ? r.json() : null))
		.then((v) => {
			const info = keepWalletAnswer(v);
			if (info) site.wallet[network] = info;
		})
		.catch(() => {});
}

/**
 * The check the gateway answered a form with, for the check page to show
 * once: the page served with it shows it, and a later visit to the page
 * within the app does not.
 * @type {import('./check.js').CheckView | null}
 */
let pendingCheck = embedded?.check ?? null;

/** Take the check this page was served with, if any. */
export function takeCheck() {
	const c = pendingCheck;
	pendingCheck = null;
	return c;
}

/**
 * The NAP submission the gateway answered a form with, for the attest page
 * to show once, as the check is.
 * @type {import('./nap-submit.js').SubmitView | null}
 */
let pendingSubmit = embedded?.nap_submit ?? null;

/** Take the NAP submission this page was served with, if any. */
export function takeNapSubmit() {
	const v = pendingSubmit;
	pendingSubmit = null;
	return v;
}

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
 * Ask `url` every `every` while the page is visible, the first time when
 * what the page holds (from `fetchedAt`, Unix seconds) is due to be
 * replaced. Returns a function that stops it.
 * @param {string} url
 * @param {number | (() => number)} every  milliseconds, or a function giving them before each wait
 * @param {number | undefined} fetchedAt
 * @param {(answer: any) => void} keep
 */
function poller(url, every, fetchedAt, keep) {
	const everyMs = () => (typeof every === 'function' ? every() : every);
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
		if (!stopped) timer = setTimeout(poll, everyMs());
	}
	// A visitor's clock that runs ahead or behind the gateway's cannot push
	// the first poll past one interval.
	const ageMs = fetchedAt !== undefined ? Date.now() - fetchedAt * 1000 : Infinity;
	timer = setTimeout(poll, Math.min(everyMs(), Math.max(0, everyMs() - ageMs)));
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

/**
 * Keep one network's crawl history current while the page is visible, the
 * first time at once: every ten minutes once the gateway says it is kept,
 * every minute until then (a network that keeps none, or a gateway still
 * reading what it kept). Returns a function that stops it.
 * @param {string} network
 */
export function followHistory(network) {
	return poller(
		`/api/v1/${network}/network/history`,
		() => nextAsk(site.history, network),
		undefined,
		(answer) => keepAnswer(site.history, network, answer)
	);
}

/**
 * Keep one network's breakdown current while the page is visible, the
 * first time at once, on the history's schedule: it changes with each
 * kept export. Returns a function that stops it.
 * @param {string} network
 */
export function followBreakdown(network) {
	return poller(
		`/api/v1/${network}/network/breakdown`,
		() => nextAsk(site.history, network),
		undefined,
		(answer) => {
			site.history.kept[network] = answer.kept === true;
			site.breakdown[network] = answer.breakdown ?? null;
		}
	);
}

/**
 * Keep one network's list of kept exports current while the page is
 * visible, the first time at once, on the history's schedule: it gains an
 * export each hour. Returns a function that stops it.
 * @param {string} network
 */
export function followArchive(network) {
	return poller(
		`/api/v1/${network}/network/snapshots`,
		() => nextAsk(site.history, network),
		undefined,
		(answer) => {
			site.history.kept[network] = answer.kept === true;
			site.archive[network] = Array.isArray(answer.results) ? answer.results : [];
		}
	);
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

/**
 * Ask once for one page of the node explorer's list: the query string as
 * the page's address has it (`?network=ipv4`), or empty.
 * @param {string} network
 * @param {string} search
 */
export async function fetchNodes(network, search) {
	try {
		const res = await fetch(`/api/v1/${network}/network/nodes${search}`);
		if (!res.ok) throw new Error(String(res.status));
		const answer = await res.json();
		site.history.kept[network] = answer.kept === true;
		site.nodes[`${network}${search}`] = answer.list ?? null;
	} catch {
		site.failed[`${network}${search}`] = true;
	}
}

/**
 * Ask once for one node and its history.
 * @param {string} network
 * @param {string} id
 */
export async function fetchNode(network, id) {
	try {
		const res = await fetch(`/api/v1/${network}/network/nodes/${encodeURIComponent(id)}`);
		const answer = await res.json().catch(() => null);
		if (!keepNodeAnswer(site, network, id, res.status, answer)) {
			throw new Error(String(res.status));
		}
	} catch {
		site.failed[`${network}/${id}`] = true;
	}
}

/** NAP's report changes with each block, about every ten minutes. */
const NAP_POLL_MS = 30_000;

/**
 * Keep one network's NAP report current while the page is visible.
 * Returns a function that stops it.
 * @param {string} network
 */
export function followNap(network) {
	return poller(
		`/api/v1/${network}/nap`,
		NAP_POLL_MS,
		site.nap[network]?.fetched_at,
		(answer) => {
			site.nap[network] = answer.nap ?? null;
			site.napPeers[network] = answer.peers ?? null;
		}
	);
}

/**
 * Keep one NAP key current while the page is visible, the first time at
 * once when the page was not served with it. A key the report does not
 * have is an answer too (404, with the report's state). Returns a function
 * that stops it.
 * @param {string} network
 * @param {string} name
 */
export function followNapKey(network, name) {
	const key = `${network}/${name}`;
	// Apart from the explorer's failures: a key may read like a node's ID.
	const failed = `nap:${key}`;
	let stopped = false;
	/** @type {ReturnType<typeof setTimeout> | undefined} */
	let timer;
	async function poll() {
		if (stopped) return;
		if (document.visibilityState === 'visible') {
			try {
				const res = await fetch(keyJson(network, name), { cache: 'no-store' });
				const answer = await res.json().catch(() => null);
				if (keepKeyAnswer(site, network, name, res.status, answer)) {
					delete site.failed[failed];
				} else if (!(key in site.napKey)) {
					site.failed[failed] = true;
				}
			} catch {
				if (!(key in site.napKey)) site.failed[failed] = true;
			}
		}
		if (!stopped) timer = setTimeout(poll, NAP_POLL_MS);
	}
	timer = setTimeout(poll, key in site.napKey ? NAP_POLL_MS : 0);
	return () => {
		stopped = true;
		clearTimeout(timer);
	};
}
