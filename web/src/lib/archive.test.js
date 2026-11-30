import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { archiveRows, archiveSlots, snapshotPath } from './archive.js';

const vectors = JSON.parse(readFileSync(new URL('./archive-vectors.json', import.meta.url), 'utf8'));

test('the archive rows and words match the shared vectors', () => {
	for (const c of vectors.cases) {
		assert.equal(archiveRows(c.network, c.entries), c.rows, c.network);
		assert.deepEqual(archiveSlots(c.kept, c.entries), c.slots, c.network);
	}
});

test('a value in a row cannot become markup', () => {
	const rows = archiveRows('x"<b>', [
		{ timestamp: 1, total_nodes: 1, latest_height: null, size_bytes: 1 }
	]);
	assert.ok(!rows.includes('<b>'), rows);
	assert.ok(rows.includes('x&quot;&lt;b&gt;'), rows);
});

test('a snapshot is downloaded by its timestamp', () => {
	assert.equal(snapshotPath('main', 1795000000), '/api/v1/main/network/snapshots/1795000000');
});
