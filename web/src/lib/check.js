// The survey's node check: the words its page shows for one check. The
// gateway writes the same words into the page answering the form
// (gateway/src/check.rs); both are checked against check-vectors.json.

import { count, datetime, duration } from './format.js';
import { familyName } from './breakdown.js';

/**
 * @typedef {'invalid' | 'not_offered' | 'cross_site' | 'limited' | 'too_soon' | 'busy' | 'not_running' | 'not_dialled' | 'dial_failed' | 'unavailable'} Refusal
 *
 * @typedef {object} Dial  what one dial saw
 * @property {boolean} reachable
 * @property {'v2' | 'v1' | null} transport
 * @property {boolean} v2_advertised
 * @property {string | null} family  a family the site names, `other`, or null: not told apart
 * @property {'high' | 'low' | null} confidence
 *
 * @typedef {object} CrawlRecord  the crawl book's record of the visitor's own address
 * @property {string | null} id
 * @property {boolean} counted
 * @property {number | null} last_reachable
 * @property {number | null} last_dialled
 * @property {string | null} transport
 * @property {string | null} family
 * @property {'high' | 'low' | null} confidence
 * @property {string | null} user_agent
 * @property {number | null} height
 *
 * @typedef {object} Answer
 * @property {'ipv4' | 'ipv6' | 'onion'} network
 * @property {boolean} own
 * @property {Dial} check
 * @property {CrawlRecord | null} record
 *
 * @typedef {object} CheckView
 * @property {string} address  as the visitor gave it
 * @property {Answer | null} answer
 * @property {Refusal | null} refusal
 * @property {number | null} retry_after_secs
 */

/** @param {boolean} b */
const yesNo = (b) => (b ? 'yes' : 'no');

/** @type {Record<string, string>} */
const TRANSPORT = {
	v2: 'v2 (BIP 324)',
	v1: 'v1',
	v2_and_v1: 'v2 and v1',
	v2_only: 'v2 only',
	v2_unconfirmed: 'v2, not yet confirmed',
	v1_v2_untried: 'v1; v2 not tried',
	v1_only: 'v1 only'
};
/** @param {string | null} t */
const transportWord = (t) => (t && TRANSPORT[t]) || 'none';
/** @param {string | null} f */
const familyWord = (f) => (f == null ? 'Not told apart' : familyName(f));
/** @type {Record<string, string>} */
const NETWORK = { ipv4: 'IPv4', ipv6: 'IPv6', onion: 'Onion' };
/** @param {number | null} t */
const when = (t) => (t == null ? 'never' : datetime(t));

/**
 * The check page's words, under the slot names the gateway fills.
 * @param {boolean} offered  whether the site offers the check for the network
 * @param {CheckView | null | undefined} view
 */
export function checkSlots(offered, view) {
	/** @type {Record<string, string>} */
	const s = { ck_offered: yesNo(offered) };
	if (!view) {
		s.ck_state = 'none';
		return s;
	}
	s.ck_address = view.address;
	if (view.refusal) {
		s.ck_state = 'refused';
		s.ck_reason = view.refusal;
		if (view.retry_after_secs != null) s.ck_retry = duration(Math.max(60, view.retry_after_secs));
		return s;
	}
	const a = view.answer;
	if (!a) {
		s.ck_state = 'none';
		return s;
	}
	s.ck_state = 'answer';
	s.ck_network = NETWORK[a.network] ?? '';
	s.ck_own = yesNo(a.own);
	s.ck_reachable = yesNo(a.check.reachable);
	s.ck_transport = transportWord(a.check.transport);
	s.ck_v2adv = yesNo(a.check.v2_advertised);
	s.ck_family = familyWord(a.check.family);
	s.ck_confidence = a.check.confidence ?? '';
	s.ck_record = !a.own ? 'none' : a.record ? 'present' : 'missing';
	const r = a.record;
	if (r && a.own) {
		s.ck_has_id = yesNo(r.id != null);
		s.ck_id = r.id ?? '';
		s.ck_counted = yesNo(r.counted);
		s.ck_last_reachable = when(r.last_reachable);
		s.ck_last_dialled = when(r.last_dialled);
		s.ck_rec_transport = transportWord(r.transport);
		s.ck_rec_family = familyWord(r.family);
		s.ck_rec_confidence = r.confidence ?? '';
		s.ck_rec_ua = r.user_agent ?? 'none';
		s.ck_rec_height = r.height == null ? 'none' : count(r.height);
	}
	return s;
}
