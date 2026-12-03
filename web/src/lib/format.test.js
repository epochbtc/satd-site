import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { count, counted, duration, clock, datetime, percent, bar, size, rate } from './format.js';

const vectors = JSON.parse(readFileSync(new URL('./format-vectors.json', import.meta.url), 'utf8'));

/** @type {Record<string, (n: number) => string>} */
const formatters = {
	count,
	peers: (n) => counted(n, 'peer', 'peers'),
	duration,
	clock,
	datetime,
	size
};

test('percent matches the shared vectors', () => {
	for (const [n, total, want, width] of vectors.percent) {
		assert.equal(percent(n, total), want, `percent(${n}, ${total})`);
		assert.equal(bar(n, total), width, `bar(${n}, ${total})`);
	}
});

test('rate matches the shared vectors', () => {
	for (const [perMinute, perHour, burst, want] of vectors.rate) {
		const b = { per_minute: perMinute, per_hour: perHour, burst };
		assert.equal(rate(b), want, `rate(${JSON.stringify(b)})`);
	}
});

for (const [name, cases] of Object.entries(vectors)) {
	if (name === 'percent' || name === 'rate') continue;
	test(`${name} matches the shared vectors`, () => {
		for (const [input, want] of cases) {
			assert.equal(formatters[name](input), want, `${name}(${input})`);
		}
	});
}
