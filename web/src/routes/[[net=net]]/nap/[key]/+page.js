// One page is built for every NAP key: the gateway fills it for the key
// asked (gateway/src/http.rs `NAP_KEY_PAGE`), and serves it at the key's
// address, never at its own.
export function entries() {
	return [
		{ key: 'key' },
		{ net: 'signet', key: 'key' },
		{ net: 'testnet4', key: 'key' },
		{ net: 'testnet5', key: 'key' },
		{ net: 'regtest', key: 'key' }
	];
}
