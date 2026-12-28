import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { agentRestRows, breakdownSlots, familyName, userAgentQuery } from './breakdown.js';

// The gateway is tested against the same cases (gateway/src/page.rs).
const cases = JSON.parse(readFileSync(new URL('./breakdown-vectors.json', import.meta.url), 'utf8'));

for (const c of cases) {
	test(`the breakdown's words match the shared vectors: ${c.name}`, () => {
		assert.deepEqual(breakdownSlots(c.breakdown), c.slots);
	});
	test(`the user agents in other match the shared vectors: ${c.name}`, () => {
		assert.equal(agentRestRows('main', c.breakdown), c.rest_rows);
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

test('the rest rows link each user agent to its nodes, escaped', () => {
	const x = 'x'.repeat(78);
	const b = /** @type {any} */ ({
		user_agents_rest: [
			{ name: `/a&b"<c>'/`, count: 1200 },
			{ name: `/${x}…`, count: 1 }
		],
		user_agents_unlisted: 2
	});
	// The same markup as the gateway's test (gateway/src/breakdown_tests.rs).
	assert.equal(
		agentRestRows('signet', b),
		'<li><a href="/signet/network/nodes?ua=%2Fa%26b%22%3Cc%3E%27%2F">/a&amp;b&quot;&lt;c&gt;&#39;/</a> <span class="n">1,200</span></li>' +
			`<li><a href="/signet/network/nodes?ua=%2F${x}">/${x}…</a> <span class="n">1</span></li>` +
			'<li class="more">2 more, each on fewer nodes</li>'
	);
	assert.equal(agentRestRows('main', null), '');
});

test('a link for a name cut short is a part, never a whole name', () => {
	// The gateway does the same (`user_agent_query`, gateway/src/breakdown.rs).
	assert.equal(userAgentQuery('/Satoshi:29.3.0/'), 'ua=%2FSatoshi%3A29.3.0%2F');
	assert.equal(userAgentQuery('/abc…'), 'ua=%2Fabc');
	assert.equal(userAgentQuery('/abc/…'), 'ua=%2Fabc');
	assert.equal(userAgentQuery('/abc//…'), 'ua=%2Fabc');
});
