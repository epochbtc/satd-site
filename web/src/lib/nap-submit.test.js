import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { submitSlots, viewOfAnswer } from './nap-submit.js';

const vectors = JSON.parse(readFileSync(new URL('./nap-submit-vectors.json', import.meta.url), 'utf8'));

test('the submission words match the shared vectors', () => {
	for (const c of vectors.cases) {
		assert.deepEqual(submitSlots(c.offered, c.view), c.slots, c.name);
	}
});

test('an API answer becomes the view the page shows', () => {
	const accepted = { id: 'ab'.repeat(32), outpoint: 'x:0', key: 'k', value: 'v', anchor_height: 1, replaced: false };
	assert.deepEqual(viewOfAnswer(200, { accepted, refusal: null, retry_after_secs: null }), {
		accepted,
		refusal: null,
		retry_after_secs: null
	});
	assert.deepEqual(viewOfAnswer(422, { accepted: null, refusal: 'signature', retry_after_secs: null }), {
		accepted: null,
		refusal: 'signature',
		retry_after_secs: null
	});
	// The page's own limit answers before the submission is read.
	assert.deepEqual(viewOfAnswer(429, { error: 'rate limited', retry_after_secs: 7 }), {
		accepted: null,
		refusal: 'limited',
		retry_after_secs: 7
	});
	assert.equal(viewOfAnswer(502, null).refusal, 'unavailable');
	// Too large, or not a submission at all: not something to try again.
	assert.equal(viewOfAnswer(413, { error: 'the request is too large' }).refusal, 'invalid');
	assert.equal(viewOfAnswer(413, null).refusal, 'invalid');
	assert.equal(viewOfAnswer(415, { error: 'x' }).refusal, 'invalid');
	assert.equal(viewOfAnswer(404, { error: 'no such network' }).refusal, 'not_offered');
	assert.equal(viewOfAnswer(200, { accepted: 'odd' }).refusal, 'unavailable');
});
