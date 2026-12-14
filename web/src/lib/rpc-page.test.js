import { test } from 'node:test';
import assert from 'node:assert/strict';
import { curlCall, keepRpcAnswer, rpcPath, torCurlCall, yesNo } from './rpc-page.js';

test('the endpoint is /rpc under each network', () => {
	assert.equal(rpcPath('main'), '/rpc');
	assert.equal(rpcPath('signet'), '/signet/rpc');
	assert.equal(rpcPath('testnet4'), '/testnet4/rpc');
});

test('the curl call sends a bearer token and one JSON-RPC 2.0 call', () => {
	const text = curlCall('https://example.org/signet/rpc');
	assert.equal(
		text,
		'curl -s https://example.org/signet/rpc \\\n  -H "Authorization: Bearer <token>" \\\n  -d \'{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}\''
	);
	const filled = curlCall('https://example.org/rpc', 'getblockhash', [0], 'satdmcp1_abc');
	assert.match(filled, /Bearer satdmcp1_abc"/);
	const body = /-d '(.*)'$/.exec(filled)?.[1] ?? '';
	assert.deepEqual(JSON.parse(body), { jsonrpc: '2.0', id: 1, method: 'getblockhash', params: [0] });
});

test('offered and broadcast are yes, no, or unknown', () => {
	const info = keepRpcAnswer({ offered: true, path: '/rpc', broadcast: false, methods: ['getblock'] });
	assert.equal(yesNo(info, 'offered'), 'yes');
	assert.equal(yesNo(info, 'broadcast'), 'no');
	assert.equal(yesNo(null, 'offered'), undefined);
	assert.equal(yesNo(undefined, 'broadcast'), undefined);
});

test('an answer is kept only in the shape the pages read', () => {
	const good = {
		network: 'signet',
		offered: true,
		path: '/signet/rpc',
		broadcast: true,
		methods: ['getblock', 'sendrawtransaction'],
		max_batch: 10,
		max_request_bytes: 1048576,
		max_answer_bytes: 16777216
	};
	assert.deepEqual(keepRpcAnswer(good), {
		offered: true,
		path: '/signet/rpc',
		broadcast: true,
		methods: ['getblock', 'sendrawtransaction'],
		max_batch: 10,
		max_request_bytes: 1048576,
		max_answer_bytes: 16777216
	});
	for (const bad of [null, 5, 'x', {}, { offered: 'yes', path: '/rpc', methods: [] }, { offered: true, path: '/rpc' }, { offered: true, path: '/rpc', methods: [1] }]) {
		assert.equal(keepRpcAnswer(bad), null);
	}
	// A broadcast flag that is not `true` is no broadcast; a missing cap is 0.
	const bare = keepRpcAnswer({ offered: false, path: '/rpc', methods: [], broadcast: 'yes' });
	assert.equal(bare?.broadcast, false);
	assert.equal(bare?.max_batch, 0);
});

test('over Tor, curl goes through the SOCKS port and resolves the onion there', () => {
	const url = 'http://aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion/signet/rpc';
	const text = torCurlCall(url, 'getblockhash', [0], 'satdmcp1_abc');
	assert.ok(text.startsWith(`curl -s --socks5-hostname 127.0.0.1:9050 ${url} \\\n`));
	assert.ok(text.includes('-H "Authorization: Bearer satdmcp1_abc"'));
	assert.ok(text.includes('"method":"getblockhash"'));
	assert.ok(torCurlCall(url).includes('"method":"getblockcount"'));
	assert.ok(torCurlCall(url).includes('Bearer <token>'));
});
