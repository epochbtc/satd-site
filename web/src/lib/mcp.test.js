import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createSolver, decodeChallenge, instantiate } from '../../static/mcp-solver/solver.js';
import { defaultWorkers, estimate, mint, solve } from './mcp.js';

const vectors = JSON.parse(readFileSync(new URL('./mcp-vectors.json', import.meta.url), 'utf8'));
// Built by scripts/build-wasm.js (npm's pretest).
const wasm = readFileSync(new URL('../../static/mcp-solver/solver.wasm', import.meta.url));

/** @param {Uint8Array} u */
const hex = (u) => Array.from(u, (v) => v.toString(16).padStart(2, '0')).join('');

test('the WebAssembly solver hashes and solves as the Rust code does', async () => {
	const solver = createSolver(await instantiate(wasm));
	for (const c of vectors.cases) {
		assert.ok(solver.load(c.challenge), c.network);
		assert.equal(hex(solver.hash(c.counter)), c.hash, c.network);
		assert.equal(solver.search(0, 100000, 1), c.first_solution, c.network);
	}
	assert.equal(solver.load('not a challenge'), false);
	assert.equal(solver.load('A'.repeat(300)), false);
	assert.throws(() => solver.search(0, 1, 1), /no challenge loaded/);
});

test('a challenge reads as the gateway wrote it', () => {
	for (const c of vectors.cases) {
		const d = decodeChallenge(c.challenge);
		assert.ok(d);
		assert.equal(d.network, c.network);
		assert.equal(d.height, c.height);
		assert.equal(d.memoryKib, c.memory_kib);
		assert.equal(d.iterations, c.iterations);
		assert.equal(d.difficulty, c.difficulty);
		assert.match(d.blockHash, /^[0-9a-f]{64}$/);
	}
	assert.equal(decodeChallenge('!!'), null);
	assert.equal(decodeChallenge('AQ'), null);
});

test('the worker solves, reporting progress, and refuses garbage', async () => {
	/** @type {any[]} */
	const posted = [];
	const g = /** @type {any} */ (globalThis);
	g.self = g;
	g.postMessage = (/** @type {any} */ m) => posted.push(m);
	await import('../../static/mcp-solver/worker.js');
	const c = vectors.cases.find((/** @type {any} */ c) => c.first_solution > 2);
	await g.onmessage({ data: { challenge: c.challenge, start: 0, stride: 1, wasm } });
	const found = posted.at(-1);
	assert.deepEqual(found, { type: 'found', counter: c.first_solution, hashes: c.first_solution + 1 });
	assert.deepEqual(
		posted.slice(0, -1).map((m) => m.hashes),
		Array.from({ length: c.first_solution }, (_, i) => i + 1)
	);
	// A second worker's share: odd counters only.
	posted.length = 0;
	await g.onmessage({ data: { challenge: c.challenge, start: 1, stride: 2, wasm } });
	assert.equal(posted.at(-1).type, 'found');
	assert.equal(posted.at(-1).counter % 2, 1);
	posted.length = 0;
	await g.onmessage({ data: { challenge: 'nope', wasm } });
	assert.deepEqual(posted, [{ type: 'error', message: 'not a challenge this solver can work' }]);
});

/** A stand-in for Worker: each finds a solution after `after[i]` hashes, or never. */
function fakeWorkers(/** @type {(number | null)[]} */ after) {
	/** @type {any[]} */
	const made = [];
	class FakeWorker {
		/** @param {string} url @param {any} opts */
		constructor(url, opts) {
			this.url = url;
			this.opts = opts;
			this.terminated = false;
			/** @type {any} */
			this.onmessage = null;
			this.onerror = null;
			made.push(this);
		}
		/** @param {any} m */
		postMessage(m) {
			this.asked = m;
			const i = made.indexOf(this);
			queueMicrotask(() => {
				const n = after[i];
				for (let h = 1; h <= (n ?? 3); h++) {
					if (this.terminated) return;
					if (n !== null && h === n) {
						this.onmessage({ data: { type: 'found', counter: m.start + (h - 1) * m.stride, hashes: h } });
					} else {
						this.onmessage({ data: { type: 'progress', hashes: h } });
					}
				}
			});
		}
		terminate() {
			this.terminated = true;
		}
	}
	return { made, FakeWorker: /** @type {any} */ (FakeWorker) };
}

test('solve splits the counters between workers and stops them all', async () => {
	const { made, FakeWorker } = fakeWorkers([null, 2, null]);
	/** @type {number[]} */
	const progress = [];
	const r = await solve('ch', { workers: 3, Worker: FakeWorker, onProgress: (p) => progress.push(p.hashes) });
	assert.deepEqual(r, { challenge: 'ch', counter: 1 + 3, hashes: 3 + 2 });
	assert.deepEqual(
		made.map((w) => [w.url, w.opts.type, w.asked.start, w.asked.stride]),
		[
			['/mcp-solver/worker.js', 'module', 0, 3],
			['/mcp-solver/worker.js', 'module', 1, 3],
			['/mcp-solver/worker.js', 'module', 2, 3]
		]
	);
	assert.ok(made.every((w) => w.terminated));
	assert.ok(progress.length > 0 && progress.every((p, i) => i === 0 || p >= progress[i - 1]));
});

test('solve can be stopped, and a worker error ends it', async () => {
	const stopper = new AbortController();
	const { made, FakeWorker } = fakeWorkers([null]);
	const p = solve('ch', { workers: 1, Worker: FakeWorker, signal: stopper.signal });
	stopper.abort();
	await assert.rejects(p, { name: 'AbortError' });
	assert.ok(made[0].terminated);

	class Failing {
		constructor() {
			/** @type {any} */
			this.onmessage = null;
		}
		postMessage() {
			queueMicrotask(() => this.onmessage({ data: { type: 'error', message: 'bad' } }));
		}
		terminate() {}
	}
	await assert.rejects(solve('ch', { workers: 1, Worker: /** @type {any} */ (Failing) }), /bad/);
});

test('mint asks, solves and trades, and passes on a refusal', async () => {
	const { FakeWorker } = fakeWorkers([1]);
	/** @type {any[]} */
	const asked = [];
	/** @type {any} */
	const fetch = async (/** @type {string} */ url, /** @type {any} */ init) => {
		asked.push([url, init?.method ?? 'GET', init?.body ?? null]);
		if (url.endsWith('/challenge')) return Response.json({ challenge: 'ch', difficulty: 4 });
		return Response.json({ token: 'satdmcp1_x', expiry_height: 5000 });
	};
	const minted = await mint('signet', { fetch, Worker: FakeWorker, workers: 1 });
	assert.equal(minted.token, 'satdmcp1_x');
	assert.deepEqual(asked, [
		['/api/v1/signet/mcp/challenge', 'GET', null],
		['/api/v1/signet/mcp/token', 'POST', JSON.stringify({ challenge: 'ch', counter: 0 })]
	]);

	/** @type {any} */
	const refusing = async () => Response.json({ error: 'rate limited', reason: null }, { status: 429 });
	await assert.rejects(mint('main', { fetch: refusing, Worker: FakeWorker }), (/** @type {any} */ e) => {
		assert.equal(e.message, 'rate limited');
		assert.equal(e.status, 429);
		return true;
	});
});

test('the worker count and the estimate', () => {
	assert.equal(defaultWorkers(1), 1);
	assert.equal(defaultWorkers(4), 2);
	assert.equal(defaultWorkers(32), 4);
	assert.deepEqual(estimate(600, 0, 0), { rate: 0, expectedSecs: null });
	assert.deepEqual(estimate(600, 10, 5), { rate: 2, expectedSecs: 300 });
});

test('a worker that cannot be made ends the solve and stops the ones already started', async () => {
	/** @type {any[]} */
	const made = [];
	class Limited {
		constructor() {
			if (made.length === 1) throw new Error('no more workers');
			this.terminated = false;
			/** @type {any} */
			this.onmessage = null;
			made.push(this);
		}
		postMessage() {}
		terminate() {
			this.terminated = true;
		}
	}
	await assert.rejects(solve('ch', { workers: 3, Worker: /** @type {any} */ (Limited) }), /no more workers/);
	assert.equal(made.length, 1);
	assert.ok(made[0].terminated, 'the first worker was stopped');
});
