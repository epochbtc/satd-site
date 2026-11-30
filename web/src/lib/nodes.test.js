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
	servicesWords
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
