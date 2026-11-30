import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
	nodeRows,
	nodeFilters,
	nodePager,
	nodeHistory,
	listSlots,
	nodeSlots,
	parseFilters,
	filtersQuery,
	servicesWords,
	keepNodeAnswer
} from './nodes.js';

const vectors = JSON.parse(readFileSync(new URL('./nodes-vectors.json', import.meta.url), 'utf8'));

test('the node list matches the shared vectors', () => {
	for (const c of vectors.lists) {
		assert.equal(nodeFilters(c.list ? c.list.filters : { page: 1 }), c.filters, c.network);
		if (c.list) {
			assert.equal(nodeRows(c.network, c.list), c.rows, c.network);
			assert.equal(nodePager(c.network, c.list), c.pager, c.network);
		}
		assert.deepEqual(listSlots(c.kept, c.list), c.slots, c.network);
	}
});

test('a node matches the shared vectors', () => {
	for (const c of vectors.nodes) {
		if (c.view) assert.equal(nodeHistory(c.view), c.history, c.view.id);
		assert.deepEqual(nodeSlots(c.kept, c.view), c.slots);
	}
});

test('what a visitor typed is read as the gateway reads it, and never becomes markup', () => {
	const f = parseFilters('?ua=%22%3E%3Cscript%3E&network=mars&asn=as0064496&page=-2&height=tip');
	assert.deepEqual(f, { page: 1, ua: '"><script>', asn: 'AS64496', height: 'tip', network: undefined });
	const html = nodeFilters(f);
	assert.ok(!html.includes('<script>'), html);
	assert.ok(html.includes('value="&quot;&gt;&lt;script&gt;"'), html);
	assert.equal(filtersQuery({ network: 'ipv4', ua: 'a b', page: 3 }, 3), 'network=ipv4&ua=a+b&page=3');
});

test('a service flag past 32 bits is read', () => {
	assert.equal(servicesWords(2 ** 40 + 2048), 'v2');
	assert.equal(servicesWords(null), '—');
});

test('a node answer says whether the history is kept, so an unknown node is not read as none kept', () => {
	const view = vectors.nodes[0].view;
	/** @type {any} */
	const store = { history: { kept: {} }, node: {} };
	// A node page reached with nothing yet known of the network.
	assert.equal(keepNodeAnswer(store, 'signet', view.id, 200, { network: 'signet', kept: true, node: view }), true);
	assert.equal(store.history.kept.signet, true);
	assert.equal(nodeSlots(store.history.kept.signet, store.node[`signet/${view.id}`]).nd_state, 'current');
	// A name no kept export lists: unknown, not "no snapshots kept".
	const id = '0123456789abcdef0123456789abcdef';
	assert.equal(keepNodeAnswer(store, 'testnet4', id, 404, { error: 'no such node', network: 'testnet4', kept: true }), true);
	assert.equal(nodeSlots(store.history.kept.testnet4, store.node[`testnet4/${id}`]).nd_state, 'unknown');
	// A network that keeps nothing.
	keepNodeAnswer(store, 'regtest', id, 404, { error: 'no such node', network: 'regtest', kept: false });
	assert.equal(nodeSlots(store.history.kept.regtest, store.node[`regtest/${id}`]).nd_state, 'none');
	// Anything else is a failure, and changes nothing.
	assert.equal(keepNodeAnswer(store, 'main', id, 500, null), false);
	assert.equal(keepNodeAnswer(store, 'main', id, 404, { error: 'no such node' }), false);
	assert.ok(!('main' in store.history.kept));
});
