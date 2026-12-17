/**
 * Syntax colours for the SDK snippets: a small tokenizer for the Rust and
 * Go the site prints, not a general highlighter. It runs when the page is
 * built, so the colours are there with script off. Every character of the
 * input is kept, in order, so the text still copies and selects as it is;
 * a gateway marker (`__SATD_name__`) is one identifier or sits inside one
 * string, never split across tokens.
 */

/** @typedef {'plain' | 'kw' | 'str' | 'com' | 'num' | 'type' | 'fn' | 'mac'} Kind */
/** @typedef {{ kind: Kind, text: string }} Token */

const KEYWORDS = {
	rust: new Set(
		'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while'.split(
			' '
		)
	),
	go: new Set(
		'break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var nil true false'.split(
			' '
		)
	)
};

const GO_TYPES = new Set(
	'bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr any'.split(
		' '
	)
);

/**
 * Split `text` into coloured tokens.
 * @param {string} text
 * @param {'rust' | 'go'} lang
 * @returns {Token[]}
 */
export function tokenize(text, lang) {
	const keywords = KEYWORDS[lang];
	/** @type {Token[]} */
	const out = [];
	/** @param {Kind} kind @param {string} t */
	const push = (kind, t) => {
		const last = out[out.length - 1];
		if (last && last.kind === kind) last.text += t;
		else out.push({ kind, text: t });
	};
	let i = 0;
	while (i < text.length) {
		const rest = text.slice(i);
		let m;
		if ((m = /^\/\/[^\n]*/.exec(rest))) {
			push('com', m[0]);
		} else if ((m = /^"(?:[^"\\\n]|\\.)*"?/.exec(rest))) {
			push('str', m[0]);
		} else if (lang === 'go' && (m = /^`[^`]*`?/.exec(rest))) {
			push('str', m[0]);
		} else if ((m = /^[0-9][0-9_]*(?:\.[0-9][0-9_]*)?/.exec(rest))) {
			push('num', m[0]);
		} else if ((m = /^[A-Za-z_][A-Za-z0-9_]*/.exec(rest))) {
			const word = m[0];
			const next = text[i + word.length];
			/** @type {Kind} */
			let kind = 'plain';
			if (keywords.has(word)) kind = 'kw';
			else if (lang === 'rust' && next === '!') kind = 'mac';
			else if (next === '(') kind = 'fn';
			else if (/^[A-Z]/.test(word) && !word.startsWith('__')) kind = 'type';
			else if (lang === 'go' && GO_TYPES.has(word)) kind = 'type';
			push(kind, word);
			if (kind === 'mac') {
				push('mac', '!');
				i += 1;
			}
		} else {
			push('plain', text[i]);
			m = [text[i]];
		}
		i += m[0].length;
	}
	return out;
}
