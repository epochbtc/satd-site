import { test } from 'node:test';
import assert from 'node:assert/strict';
import { keepWalletAnswer, served } from './wallet-page.js';

const ONION = 'aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion';

const good = {
	network: 'main',
	offered: true,
	address: ONION,
	electrum: `${ONION}:50001`,
	esplora: `http://${ONION}:3000`
};

test('an answer is kept only in the shape the pages read', () => {
	assert.deepEqual(keepWalletAnswer(good), {
		offered: true,
		address: ONION,
		electrum: `${ONION}:50001`,
		esplora: `http://${ONION}:3000`
	});
	// One server of the two.
	assert.deepEqual(keepWalletAnswer({ ...good, esplora: '' })?.electrum, `${ONION}:50001`);
	assert.deepEqual(keepWalletAnswer({ ...good, electrum: '' })?.esplora, `http://${ONION}:3000`);
	// Not served: nothing else is read.
	assert.deepEqual(keepWalletAnswer({ offered: false, address: 'x' }), {
		offered: false,
		address: '',
		electrum: '',
		esplora: ''
	});
	for (const bad of [
		null,
		'yes',
		{},
		{ ...good, offered: 'yes' },
		{ ...good, address: 'example.org' },
		{ ...good, address: ONION.toUpperCase() },
		{ ...good, electrum: '', esplora: '' },
		{ ...good, electrum: 'other.onion:50001' },
		{ ...good, electrum: `${ONION}:0` },
		{ ...good, electrum: `${ONION}:65536` },
		{ ...good, electrum: `${ONION}:50001<script>` },
		{ ...good, esplora: `https://${ONION}:3000` },
		{ ...good, esplora: `http://${ONION}:3000/path` },
		{ ...good, esplora: 3000 }
	]) {
		assert.equal(keepWalletAnswer(bad), null, JSON.stringify(bad));
	}
});

test('served says yes or no, or nothing before the page knows', () => {
	const info = /** @type {import('./wallet-page.js').WalletInfo} */ (keepWalletAnswer({ ...good, esplora: '' }));
	assert.equal(served(info), 'yes');
	assert.equal(served(info, 'electrum'), 'yes');
	assert.equal(served(info, 'esplora'), 'no');
	const none = { offered: false, address: '', electrum: '', esplora: '' };
	assert.equal(served(none), 'no');
	assert.equal(served(none, 'electrum'), 'no');
	assert.equal(served(undefined), undefined);
	assert.equal(served(null, 'esplora'), undefined);
});
