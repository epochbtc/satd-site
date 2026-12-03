// Minting an MCP token in the browser: fetch a challenge, solve it in web
// workers running the WebAssembly solver (static/mcp-solver/), and trade
// the solution for a token. The /mcp page drives this; it has no UI here.
//
// Each worker searches its own counters (worker i of n tries i, i + n, ...)
// and holds the challenge's memory (64 MiB at the default parameters), so a
// few workers finish sooner at the cost of that memory each.

/** Where the worker is served. Same origin: pages load nothing from elsewhere. */
export const WORKER_URL = '/mcp-solver/worker.js';

/** The most workers `defaultWorkers` suggests. */
export const WORKERS_MAX = 4;

/**
 * Half the machine's cores, from 1 to WORKERS_MAX.
 * @param {number} [cores]
 */
export function defaultWorkers(cores = globalThis.navigator?.hardwareConcurrency ?? 1) {
	return Math.max(1, Math.min(WORKERS_MAX, Math.floor(cores / 2)));
}

/**
 * The rate so far and the expected time a whole solve takes at it. A
 * solve's length varies widely: `difficulty` hashes is its average.
 * @param {number} difficulty  the challenge's expected number of hashes
 * @param {number} hashes      hashes done so far
 * @param {number} seconds     time spent so far
 */
export function estimate(difficulty, hashes, seconds) {
	const rate = seconds > 0 ? hashes / seconds : 0;
	return { rate, expectedSecs: rate > 0 ? difficulty / rate : null };
}

/**
 * @typedef {object} SolveOptions
 * @property {number} [workers]
 * @property {(progress: { hashes: number }) => void} [onProgress]
 * @property {AbortSignal} [signal]
 * @property {string} [workerUrl]
 * @property {typeof Worker} [Worker]  for tests
 */

/**
 * Find a counter that solves `challenge`.
 * @param {string} challenge  the challenge's text
 * @param {SolveOptions} [options]
 * @returns {Promise<{ challenge: string, counter: number, hashes: number }>}
 */
export function solve(challenge, options = {}) {
	const n = Math.max(1, Math.floor(options.workers ?? defaultWorkers()));
	const W = options.Worker ?? globalThis.Worker;
	const url = options.workerUrl ?? WORKER_URL;
	return new Promise((resolve, reject) => {
		/** @type {Worker[]} */
		const workers = [];
		const counts = new Array(n).fill(0);
		let done = false;
		const total = () => counts.reduce((a, b) => a + b, 0);
		/** @param {() => void} settle */
		const finish = (settle) => {
			if (done) return;
			done = true;
			for (const w of workers) w.terminate();
			options.signal?.removeEventListener('abort', abort);
			settle();
		};
		const abort = () => finish(() => reject(new DOMException('solving stopped', 'AbortError')));
		if (options.signal?.aborted) return abort();
		options.signal?.addEventListener('abort', abort);
		// A worker that cannot be made (too many, or no memory) ends the
		// solve, and the ones already started with it.
		try {
			for (let i = 0; i < n; i++) {
				const w = new W(url, { type: 'module' });
				w.onmessage = (/** @type {MessageEvent} */ e) => {
					const m = e.data;
					if (done) return;
					if (m.type === 'progress') {
						counts[i] = m.hashes;
						options.onProgress?.({ hashes: total() });
					} else if (m.type === 'found') {
						counts[i] = m.hashes;
						finish(() => resolve({ challenge, counter: m.counter, hashes: total() }));
					} else {
						finish(() => reject(new Error(m.message ?? 'the solver failed')));
					}
				};
				w.onerror = () => finish(() => reject(new Error('the solver could not start')));
				workers.push(w);
				w.postMessage({ challenge, start: i, stride: n });
			}
		} catch (e) {
			finish(() => reject(e));
		}
	});
}

/**
 * @typedef {object} Minted
 * @property {string} network
 * @property {string} token
 * @property {number} issued_height
 * @property {number} expiry_height
 * @property {number} blocks_left
 * @property {number} difficulty
 */

/**
 * The whole mint: a challenge for `network`, solved, traded for a token.
 * A refusal rejects with the site's message and its `reason` code.
 * @param {string} network
 * @param {SolveOptions & { fetch?: typeof fetch, onChallenge?: (c: any) => void }} [options]
 * @returns {Promise<Minted>}
 */
export async function mint(network, options = {}) {
	const f = options.fetch ?? globalThis.fetch;
	const base = `/api/v1/${encodeURIComponent(network)}/mcp`;
	const asked = await f(`${base}/challenge`, { signal: options.signal });
	const challenge = await answer(asked);
	options.onChallenge?.(challenge);
	const solved = await solve(challenge.challenge, options);
	const sent = await f(`${base}/token`, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify({ challenge: solved.challenge, counter: solved.counter }),
		signal: options.signal
	});
	return answer(sent);
}

/** @param {Response} response */
async function answer(response) {
	const body = await response.json().catch(() => ({}));
	if (!response.ok) {
		const error = new Error(body.error ?? `HTTP ${response.status}`);
		Object.assign(error, { reason: body.reason ?? null, status: response.status });
		throw error;
	}
	return body;
}
