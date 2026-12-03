// A web worker that solves an MCP token challenge (a module worker:
// new Worker('/mcp-solver/worker.js', { type: 'module' })).
//
// In:  { challenge, start, stride, wasm? }  counters start, start + stride,
//      ...; `wasm` is solver.wasm's bytes, fetched beside this file if left
//      out.
// Out: { type: 'progress', hashes }  after each hash, the count so far
//      { type: 'found', counter, hashes }
//      { type: 'error', message }
// The worker runs until it finds a solution; terminate() it to stop.

import { createSolver, instantiate } from './solver.js';

/** @param {MessageEvent} event */
async function solve(event) {
	const { challenge, start = 0, stride = 1, wasm } = event.data ?? {};
	try {
		const bytes = wasm ?? (await (await fetch(new URL('solver.wasm', import.meta.url))).arrayBuffer());
		const solver = createSolver(await instantiate(bytes));
		if (!solver.load(String(challenge ?? ''))) {
			self.postMessage({ type: 'error', message: 'not a challenge this solver can work' });
			return;
		}
		let hashes = 0;
		for (let counter = start; counter <= 0xffffffff; counter += stride) {
			const found = solver.search(counter, 1, stride);
			hashes += 1;
			if (found !== null) {
				self.postMessage({ type: 'found', counter: found, hashes });
				return;
			}
			self.postMessage({ type: 'progress', hashes });
		}
		self.postMessage({ type: 'error', message: 'no solution below 2^32' });
	} catch (e) {
		self.postMessage({ type: 'error', message: String(e) });
	}
}

self.onmessage = solve;
