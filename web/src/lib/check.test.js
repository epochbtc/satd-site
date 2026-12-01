import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { checkSlots } from './check.js';

const vectors = JSON.parse(readFileSync(new URL('./check-vectors.json', import.meta.url), 'utf8'));

test('the check words match the shared vectors', () => {
	for (const c of vectors.cases) {
		assert.deepEqual(checkSlots(c.offered, c.view), c.slots, c.name);
	}
});

test('a record is shown only for the visitor’s own address', () => {
	const own = vectors.cases.find((/** @type {any} */ c) => c.name === 'own address, recorded');
	const other = structuredClone(own.view);
	other.answer.own = false;
	const s = checkSlots(true, other);
	assert.equal(s.ck_record, 'none');
	assert.equal(s.ck_id, undefined);
});
