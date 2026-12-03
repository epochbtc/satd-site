// The MCP token solver in the browser: the WebAssembly build of the same
// Rust code the command-line solver and the gateway use (pow-wasm), and a
// small reader for a challenge's fields. Loaded by worker.js; nothing here
// touches the page.
//
// The WebAssembly module's interface (pow-wasm/src/lib.rs): input() gives
// a buffer for the challenge's text, load(len) reads it, search(start,
// count, stride) tries counters, hash(counter) and output() give one hash.

/** The challenge format's version this reader knows. */
export const VERSION = 1;

/**
 * Compile and instantiate the solver.
 * @param {BufferSource} bytes  solver.wasm's contents
 */
export async function instantiate(bytes) {
	const { instance } = await WebAssembly.instantiate(bytes, {});
	return instance;
}

/**
 * A solver for one challenge at a time, over an instance of solver.wasm.
 * @param {WebAssembly.Instance} instance
 */
export function createSolver(instance) {
	const x = /** @type {any} */ (instance.exports);
	const memory = /** @type {WebAssembly.Memory} */ (x.memory);
	return {
		/**
		 * Load a challenge's text. False if it is not a challenge.
		 * @param {string} text
		 */
		load(text) {
			const bytes = new TextEncoder().encode(text.trim());
			if (bytes.length > 256) return false;
			new Uint8Array(memory.buffer, x.input(), bytes.length).set(bytes);
			return x.load(bytes.length) === 0;
		},
		/**
		 * Try `count` counters from `start`, `stride` apart: the first that
		 * solves, or null.
		 * @param {number} start @param {number} count @param {number} stride
		 */
		search(start, count, stride) {
			const i = x.search(start >>> 0, count >>> 0, stride >>> 0);
			if (i === -2) throw new Error('no challenge loaded');
			return i < 0 ? null : start + i * stride;
		},
		/**
		 * The hash for one counter.
		 * @param {number} counter
		 */
		hash(counter) {
			if (x.hash(counter >>> 0) !== 0) throw new Error('no challenge loaded');
			return new Uint8Array(memory.buffer, x.output(), 32).slice();
		}
	};
}

/**
 * A challenge's fields (the format is in pow/src/lib.rs), or null.
 * @param {string} text
 */
export function decodeChallenge(text) {
	let bin;
	try {
		bin = atob(text.trim().replace(/-/g, '+').replace(/_/g, '/'));
	} catch {
		return null;
	}
	const b = Uint8Array.from(bin, (c) => c.charCodeAt(0));
	const view = new DataView(b.buffer);
	if (b.length < 2 || b[0] !== VERSION) return null;
	const n = b[1];
	const at = 2 + n;
	if (b.length !== at + 8 + 32 + 16 + 4 + 4 + 8 + 32) return null;
	const hex = (/** @type {Uint8Array} */ u) => Array.from(u, (v) => v.toString(16).padStart(2, '0')).join('');
	return {
		network: new TextDecoder().decode(b.subarray(2, at)),
		height: Number(view.getBigUint64(at)),
		blockHash: hex(b.subarray(at + 8, at + 40)),
		memoryKib: view.getUint32(at + 56),
		iterations: view.getUint32(at + 60),
		difficulty: Number(view.getBigUint64(at + 64))
	};
}
