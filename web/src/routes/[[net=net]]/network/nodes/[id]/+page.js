// One page is built for every node: the gateway fills it for the node
// asked (gateway/src/http.rs `NODE_PAGE`), and serves it at the node's
// address, never at its own.
export function entries() {
	return [
		{ id: 'node' },
		{ net: 'signet', id: 'node' },
		{ net: 'testnet4', id: 'node' },
		{ net: 'testnet5', id: 'node' },
		{ net: 'regtest', id: 'node' }
	];
}
