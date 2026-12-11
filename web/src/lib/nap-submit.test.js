import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { earnStamp, stampCommand, submitSlots, viewOfAnswer } from './nap-submit.js';

const vectors = JSON.parse(readFileSync(new URL('./nap-submit-vectors.json', import.meta.url), 'utf8'));

test('the submission words match the shared vectors', () => {
	for (const c of vectors.cases) {
		assert.deepEqual(submitSlots(c.offered, c.view, c.stamp), c.slots, c.name);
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

test('the command-line stamp is the existing solver on the challenge', () => {
	assert.equal(stampCommand('AQRtYWlu-_x'), 'satd-mcp-solve -j 2 AQRtYWlu-_x');
});

test('a stamp is earned from this site\'s challenge, or refused with its message', async () => {
	/** @type {string[]} */
	const asked = [];
	/** @type {any} */
	const fetchOk = async (/** @type {string} */ url) => {
		asked.push(url);
		return new Response(JSON.stringify({ challenge: 'ch', difficulty: 2, height: 1, valid_through_height: 145 }), {
			status: 200
		});
	};
	class OneWorker {
		/** @type {((e: any) => void) | null} */
		onmessage = null;
		onerror = null;
		postMessage(/** @type {any} */ m) {
			queueMicrotask(() => this.onmessage?.({ data: { type: 'found', counter: m.start + 40, hashes: 3 } }));
		}
		terminate() {}
	}
	let challenge = null;
	const stamp = await earnStamp('signet', {
		fetch: fetchOk,
		workers: 1,
		Worker: /** @type {any} */ (OneWorker),
		onChallenge: (c) => (challenge = c.challenge)
	});
	assert.deepEqual(stamp, { challenge: 'ch', counter: 40 });
	assert.equal(challenge, 'ch');
	assert.deepEqual(asked, ['/api/v1/signet/nap/stamp']);
	/** @type {any} */
	const fetchNo = async () =>
		new Response(JSON.stringify({ error: 'a NAP submission at this address needs no stamp', reason: 'not_needed' }), {
			status: 404
		});
	await assert.rejects(earnStamp('main', { fetch: fetchNo }), /needs no stamp/);
});
