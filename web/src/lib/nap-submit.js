// NAP submission from the attest page: the words its page shows for one
// submission. The gateway writes the same words into the page answering
// the form (gateway/src/nap_submit.rs); both are checked against
// nap-submit-vectors.json.

import { count, duration } from './format.js';
import { solve } from './mcp.js';

/**
 * @typedef {'invalid' | 'not_offered' | 'cross_site' | 'limited' | 'busy' | 'ceiling' | 'malformed' | 'signature' | 'coin_missing' | 'coin_small' | 'coin_young' | 'anchor' | 'stale' | 'not_yet_valid' | 'superseded' | 'key_limit' | 'store_full' | 'retry' | 'unavailable' | 'stamp' | 'stamp_stale' | 'stamp_spent'} Refusal
 *
 * @typedef {object} Accepted  the attestation the node took
 * @property {string} id
 * @property {string} outpoint
 * @property {string} key
 * @property {string} value
 * @property {number} anchor_height
 * @property {boolean} replaced  whether it replaced one the node held for the same coin and key
 *
 * @typedef {object} SubmitView
 * @property {Accepted | null} accepted
 * @property {Refusal | null} refusal
 * @property {number | null} retry_after_secs
 * @property {string} [message]  what the visitor sent, on a refusal the gateway answered
 * @property {string} [signature]
 * @property {string} [stamp]  the stamp a refused form sent, while it is unspent
 *
 * @typedef {object} StampChallenge  a challenge for a submission's proof-of-work stamp
 * @property {string} network
 * @property {string} challenge
 * @property {number} height
 * @property {number} difficulty  the expected number of hashes
 * @property {number} valid_through_height
 *
 * @typedef {object} StampOffer  whether a submission needs a stamp here, and a challenge for one
 * @property {boolean} asked
 * @property {StampChallenge} [challenge]
 */

/** @param {boolean} b */
const yesNo = (b) => (b ? 'yes' : 'no');

/**
 * The attest page's words, under the slot names the gateway fills.
 * @param {boolean} offered  whether the site takes attestations on the network
 * @param {SubmitView | null | undefined} view
 * @param {StampOffer | null | undefined} [stamp]  over the onion: the stamp a submission needs
 */
export function submitSlots(offered, view, stamp) {
	/** @type {Record<string, string>} */
	const s = { ns_offered: yesNo(offered), ns_stamp: 'no' };
	if (stamp?.asked) {
		const c = stamp.challenge;
		if (c) {
			s.ns_stamp = 'yes';
			s.ns_stamp_challenge = c.challenge;
			s.ns_stamp_difficulty = count(c.difficulty);
			s.ns_stamp_through = count(c.valid_through_height);
		} else {
			s.ns_stamp = 'wait';
		}
	}
	if (view?.stamp) s.ns_stamp_value = view.stamp;
	if (!view) {
		s.ns_state = 'none';
		return s;
	}
	if (view.message) s.ns_message = view.message;
	if (view.signature) s.ns_signature = view.signature;
	if (view.refusal) {
		s.ns_state = 'refused';
		s.ns_reason = view.refusal;
		if (view.retry_after_secs != null) s.ns_retry = duration(Math.max(60, view.retry_after_secs));
		return s;
	}
	const a = view.accepted;
	if (!a) {
		s.ns_state = 'none';
		return s;
	}
	s.ns_state = 'accepted';
	s.ns_id = a.id;
	s.ns_outpoint = a.outpoint;
	s.ns_key = a.key;
	s.ns_value = a.value;
	s.ns_anchor = count(a.anchor_height);
	s.ns_replaced = yesNo(a.replaced);
	return s;
}

/**
 * The view for an answer of `POST /api/v1/<network>/nap/submit`, or a
 * refusal for one that is not such an answer (a proxy's error page, a
 * dropped connection).
 * @param {number} status
 * @param {any} answer
 * @returns {SubmitView}
 */
export function viewOfAnswer(status, answer) {
	if (answer && typeof answer === 'object') {
		if (status === 200 && answer.accepted && typeof answer.accepted === 'object') {
			return { accepted: answer.accepted, refusal: null, retry_after_secs: null };
		}
		if (typeof answer.refusal === 'string') {
			return {
				accepted: null,
				refusal: answer.refusal,
				retry_after_secs: typeof answer.retry_after_secs === 'number' ? answer.retry_after_secs : null
			};
		}
		// The page's own limit, charged before a submission is read.
		if (status === 429) {
			return {
				accepted: null,
				refusal: 'limited',
				retry_after_secs: typeof answer.retry_after_secs === 'number' ? answer.retry_after_secs : null
			};
		}
	}
	// Refused before it was read as a submission: too large, or not JSON
	// with both fields. Sending the same again cannot work.
	if (status === 400 || status === 413 || status === 415) {
		return { accepted: null, refusal: 'invalid', retry_after_secs: null };
	}
	// A network this site does not serve.
	if (status === 404) return { accepted: null, refusal: 'not_offered', retry_after_secs: null };
	return { accepted: null, refusal: 'unavailable', retry_after_secs: null };
}

/**
 * The command that solves a stamp's challenge with no browser: it prints
 * the stamp to paste into the form.
 * @param {string} challenge
 */
export function stampCommand(challenge) {
	return `satd-mcp-solve -j 2 ${challenge}`;
}

/**
 * Earn a stamp for a submission on `network`: a challenge from this site,
 * solved in web workers. A refusal rejects with the site's message.
 * @param {string} network
 * @param {import('./mcp.js').SolveOptions & { fetch?: typeof fetch, onChallenge?: (c: StampChallenge) => void }} [options]
 * @returns {Promise<{ challenge: string, counter: number }>}
 */
export async function earnStamp(network, options = {}) {
	const f = options.fetch ?? globalThis.fetch;
	const res = await f(`/api/v1/${encodeURIComponent(network)}/nap/stamp`, {
		cache: 'no-store',
		signal: options.signal
	});
	const body = await res.json().catch(() => ({}));
	if (!res.ok || typeof body.challenge !== 'string') {
		throw new Error(body.error ?? `HTTP ${res.status}`);
	}
	options.onChallenge?.(body);
	const solved = await solve(body.challenge, options);
	return { challenge: solved.challenge, counter: solved.counter };
}
