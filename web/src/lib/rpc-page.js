// What the pages say about the JSON-RPC endpoint: its address and a call to
// copy. No UI here; the pages draw it.

/**
 * What the gateway says of a network's endpoint (`/api/v1/<network>/rpc`,
 * and each page's own data).
 * @typedef {object} RpcInfo
 * @property {boolean} offered
 * @property {string} path
 * @property {boolean} broadcast  whether `sendrawtransaction` is taken
 * @property {string[]} methods
 * @property {number} max_batch
 * @property {number} max_request_bytes
 * @property {number} max_answer_bytes
 */

/**
 * The endpoint's path on this site for `network`.
 * @param {string} network
 */
export function rpcPath(network) {
	return network === 'main' ? '/rpc' : `/${network}/rpc`;
}

/** The placeholder printed where a token goes. */
export const TOKEN_PLACEHOLDER = '<token>';

/**
 * One call with curl: the token as a bearer, the call as JSON-RPC 2.0 with
 * positional parameters.
 * @param {string} url  the endpoint's full URL
 * @param {string} [method]
 * @param {unknown[]} [params]
 * @param {string} [token]
 */
export function curlCall(url, method = 'getblockcount', params = [], token = TOKEN_PLACEHOLDER) {
	const call = JSON.stringify({ jsonrpc: '2.0', id: 1, method, params });
	return `curl -s ${url} \\\n  -H "Authorization: Bearer ${token}" \\\n  -d '${call}'`;
}

/** Tor's SOCKS port, where a Tor client listens by default. */
export const TOR_SOCKS = '127.0.0.1:9050';

/**
 * The same call as `curlCall`, through Tor's SOCKS port: for the site's
 * onion address.
 * @param {string} url  the endpoint's full URL on the onion
 * @param {string} [method]
 * @param {unknown[]} [params]
 * @param {string} [token]
 */
export function torCurlCall(url, method, params, token) {
	return curlCall(url, method, params, token).replace(/^curl -s /, `curl -s --socks5-hostname ${TOR_SOCKS} `);
}

/**
 * `yes` or `no`, as the gateway writes a page's `rpc_offered` and
 * `rpc_broadcast`; nothing when the page does not know yet.
 * @param {RpcInfo | null | undefined} info
 * @param {'offered' | 'broadcast'} what
 */
export function yesNo(info, what) {
	if (!info) return undefined;
	return info[what] ? 'yes' : 'no';
}

/**
 * Keep an answer of `/api/v1/<network>/rpc` only when it has the shape the
 * pages read.
 * @param {unknown} v
 * @returns {RpcInfo | null}
 */
export function keepRpcAnswer(v) {
	if (!v || typeof v !== 'object') return null;
	const a = /** @type {Record<string, unknown>} */ (v);
	if (typeof a.offered !== 'boolean' || typeof a.path !== 'string') return null;
	if (!Array.isArray(a.methods) || !a.methods.every((m) => typeof m === 'string')) return null;
	const n = (/** @type {unknown} */ x) => (typeof x === 'number' && Number.isFinite(x) ? x : 0);
	return {
		offered: a.offered,
		path: a.path,
		broadcast: a.broadcast === true,
		methods: a.methods,
		max_batch: n(a.max_batch),
		max_request_bytes: n(a.max_request_bytes),
		max_answer_bytes: n(a.max_answer_bytes)
	};
}
