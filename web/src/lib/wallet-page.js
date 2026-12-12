// What the pages say about the wallet onion: the onion service, apart from
// the site's, that carries the node's Electrum and Esplora servers for
// wallets. No UI here; the pages draw it.

/**
 * What the gateway says of a network's wallet servers
 * (`/api/v1/<network>/wallet`, and each page's own data).
 * @typedef {object} WalletInfo
 * @property {boolean} offered  the wallet onion serves the network
 * @property {string} address  the wallet onion's address, `<56 characters>.onion`
 * @property {string} electrum  Electrum over plain TCP, `<address>:<port>`, or empty
 * @property {string} esplora  Esplora, `http://<address>:<port>`, or empty
 */

/**
 * `yes` or `no`, as the gateway writes a page's `wallet_offered` (and, for
 * `electrum` or `esplora`, `wallet_has_electrum` and `wallet_has_esplora`);
 * nothing when the page does not know yet.
 * @param {WalletInfo | null | undefined} info
 * @param {'offered' | 'electrum' | 'esplora'} [what]
 */
export function served(info, what = 'offered') {
	if (!info) return undefined;
	const yes = what === 'offered' ? info.offered : info.offered && info[what] !== '';
	return yes ? 'yes' : 'no';
}

const ONION = /^[a-z2-7]{56}\.onion$/;
const PORT = '(6553[0-5]|655[0-2]\\d|65[0-4]\\d{2}|6[0-4]\\d{3}|[1-5]\\d{4}|[1-9]\\d{0,3})';

/**
 * Keep an answer of `/api/v1/<network>/wallet` only when it has the shape
 * the pages read: an onion address, and each server on it, at a port.
 * @param {unknown} v
 * @returns {WalletInfo | null}
 */
export function keepWalletAnswer(v) {
	if (!v || typeof v !== 'object') return null;
	const a = /** @type {Record<string, unknown>} */ (v);
	if (typeof a.offered !== 'boolean') return null;
	if (!a.offered) return { offered: false, address: '', electrum: '', esplora: '' };
	const { address, electrum, esplora } = a;
	if (typeof address !== 'string' || !ONION.test(address)) return null;
	if (typeof electrum !== 'string' || typeof esplora !== 'string') return null;
	if (electrum === '' && esplora === '') return null;
	const at = (/** @type {string} */ prefix) => new RegExp(`^${prefix.replace(/[.]/g, '\\.')}:${PORT}$`);
	if (electrum !== '' && !at(address).test(electrum)) return null;
	if (esplora !== '' && !at(`http://${address}`).test(esplora)) return null;
	return { offered: true, address, electrum, esplora };
}
