import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { crawlSlots, crawlerUserAgent } from './crawl.js';

// The gateway is tested against the same cases (gateway/src/page.rs).
const cases = JSON.parse(readFileSync(new URL('./crawl-vectors.json', import.meta.url), 'utf8'));

for (const c of cases) {
	test(`the crawl's words match the shared vectors: ${c.name}`, () => {
		assert.deepEqual(crawlSlots(c.crawl), c.slots);
	});
}

test('before the node answers there is only a state', () => {
	assert.deepEqual(crawlSlots(null), { crawl: 'none' });
});

test("the crawler's user agent comes from the node's", () => {
	assert.equal(crawlerUserAgent('/satd:0.8.0/'), '/satd:0.8.0(crawler)/');
	assert.equal(crawlerUserAgent('/satd:0.8.0(home)/'), '/satd:0.8.0(crawler)/');
	assert.equal(crawlerUserAgent('/Satoshi:28.1.0/'), '/satd:<version>(crawler)/');
	assert.equal(crawlerUserAgent(undefined), '/satd:<version>(crawler)/');
});
