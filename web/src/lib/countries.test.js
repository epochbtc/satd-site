import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { countryName, countryRows, countrySlots } from './countries.js';

const vectors = JSON.parse(readFileSync(new URL('./countries-vectors.json', import.meta.url), 'utf8'));

test('the countries rows and words match the shared vectors', () => {
	for (const c of vectors.cases) {
		const { slots, rows } = countrySlots(c.crawl);
		assert.equal(rows, c.rows, c.name);
		assert.deepEqual(slots, c.slots, c.name);
	}
});

test('a country has its name, and a code without one shows itself', () => {
	assert.equal(countryName('DE'), 'Germany');
	assert.equal(countryName('QZ'), 'QZ');
});

test('a value in a row cannot become markup', () => {
	const rows = countryRows({ by_country: [{ code: '<b', count: 1 }], other: 0, unknown: 0, onion: 0 }, 1);
	assert.ok(!rows.includes('<b'), rows);
	assert.ok(rows.includes('&lt;b'), rows);
});
