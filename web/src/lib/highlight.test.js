import { test } from 'node:test';
import assert from 'node:assert/strict';
import { tokenize } from './highlight.js';
import { goSnippet, rustSnippet } from './events-page.js';

const join = (/** @type {{ text: string }[]} */ ts) => ts.map((t) => t.text).join('');
/** @param {ReturnType<typeof tokenize>} ts @param {string} kind */
const of = (ts, kind) => ts.filter((t) => t.kind === kind).map((t) => t.text);

const URL = 'https://__SATD_events_url__';
const SNIPPETS = [
	['rust', rustSnippet(URL)],
	['rust', rustSnippet('http://x.onion:80', { tor: true })],
	['go', goSnippet(URL)],
	['go', goSnippet('http://x.onion:80', { tor: true })]
];

test('the tokens put back together are the snippet, character for character', () => {
	for (const [lang, text] of SNIPPETS) {
		assert.equal(join(tokenize(text, /** @type {'rust' | 'go'} */ (lang))), text);
	}
});

test('a gateway marker stays whole inside its string', () => {
	for (const [lang, text] of SNIPPETS.filter(([, t]) => t.includes('__SATD_'))) {
		const strs = of(tokenize(text, /** @type {'rust' | 'go'} */ (lang)), 'str');
		assert.ok(strs.some((s) => s.includes('__SATD_events_url__')), lang);
	}
});

test('Rust: keywords, macros, types, calls, strings, comments', () => {
	const ts = tokenize(rustSnippet(URL, { tor: true }), 'rust');
	for (const k of ['use', 'let', 'mut', 'while', 'await']) assert.ok(of(ts, 'kw').some((t) => t.includes(k)), k);
	assert.ok(of(ts, 'mac').includes('println!'));
	assert.ok(of(ts, 'type').includes('StreamClient'));
	assert.ok(of(ts, 'fn').includes('builder'));
	assert.ok(of(ts, 'str').includes('"{event:?}"'));
	assert.ok(of(ts, 'com')[0].startsWith('// Through Tor'));
});

test('Go: keywords, builtin types, calls, strings, numbers', () => {
	const ts = tokenize(goSnippet(URL, { tor: true }), 'go');
	for (const k of ['func', 'return', 'for', 'if', 'nil']) assert.ok(of(ts, 'kw').some((t) => t.includes(k)), k);
	assert.ok(of(ts, 'type').includes('string'));
	assert.ok(of(ts, 'fn').includes('Dial'));
	assert.ok(of(ts, 'str').includes('"tcp"'));
	assert.deepEqual(tokenize('x := `raw "q"` + 42', 'go').map((t) => t.kind), ['plain', 'str', 'plain', 'num']);
});

test('an unterminated string runs to the line end and keeps every character', () => {
	const ts = tokenize('let s = "open\nnext', 'rust');
	assert.equal(join(ts), 'let s = "open\nnext');
	assert.ok(of(ts, 'str').includes('"open'));
});
