import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { breakdownSlots, familyName } from './breakdown.js';

// The gateway is tested against the same cases (gateway/src/page.rs).
const cases = JSON.parse(readFileSync(new URL('./breakdown-vectors.json', import.meta.url), 'utf8'));

for (const c of cases) {
	test(`the breakdown's words match the shared vectors: ${c.name}`, () => {
		assert.deepEqual(breakdownSlots(c.breakdown), c.slots);
	});
}

test('no breakdown is only a state', () => {
	assert.deepEqual(breakdownSlots(null), { bd_state: 'none' });
});

test('list rows past the entries are left empty, for the page to hide', () => {
	const s = breakdownSlots(cases[0].breakdown);
	assert.equal(s.bd_ua_1_name, '/Satoshi:28.1.0/');
	assert.equal(s.bd_ua_2, undefined);
	// Hidden, and still a valid bar.
	assert.equal(s.bd_ua_2_bar, '0%');
	assert.equal(s.bd_mm_2_bar, '0%');
	assert.equal(s.bd_as_2_name, 'AS64497');
	assert.equal(s.bd_as_3, undefined);
	assert.equal(s.bd_mm_1_claimed, 'btcd');
	assert.equal(s.bd_mm_1_observed, 'Bitcoin Core');
});

test('implementation names', () => {
	assert.equal(familyName('core'), 'Bitcoin Core');
	assert.equal(familyName('other'), 'Other');
	assert.equal(familyName('btcd'), 'btcd');
});
