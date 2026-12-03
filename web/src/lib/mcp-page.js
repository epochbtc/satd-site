// What the /mcp page says: the tool lists, and the client configuration it
// prints with a token filled in. No UI here; the page draws it.

/**
 * The tools a token gets: satd's read-only profile (`mcp:read`, satd's
 * mcp/src/profile.rs), in the order the page lists them.
 * @type {{ group: string, tools: [string, string][] }[]}
 */
export const READ_TOOLS = [
	{
		group: 'The network and its coin holders',
		tools: [
			['get_crawl_info', 'The network survey: reachable nodes by software, network, transport, AS and country. Counts only, no addresses.'],
			['get_peer_survey', 'The node’s passive survey of the peers that reach it, as totals.'],
			['get_nap_report', 'What coin holders have attested (NAP): each key, each value’s weight in coins, its share and coverage.'],
			['list_nap_aggregate', 'The attestations that count, one per coin and key, without the peer each came from.']
		]
	},
	{
		group: 'Chain and blocks',
		tools: [
			['get_node_status', 'Height, sync progress, a mempool summary, difficulty, uptime.'],
			['get_chain_info', 'Tips, the transaction rate over a window, difficulty.'],
			['get_block', 'A block by hash or height.'],
			['get_block_header', 'A block header by hash or height.'],
			['get_block_stats', 'A block’s fees, sizes and transaction counts.'],
			['search_block_range', 'Headers for a range of up to 100 blocks.'],
			['get_reorg_history', 'Reorganisations the node has seen.'],
			['get_mining_info', 'Difficulty, hash rate estimate, the next block’s height.'],
			['get_opreturn_prune_info', 'Whether the node prunes OP_RETURN data, and how much.']
		]
	},
	{
		group: 'Transactions and coins',
		tools: [
			['get_transaction', 'A transaction by txid, confirmed or in the mempool.'],
			['get_utxo', 'One unspent output.'],
			['decode_raw_transaction', 'Decode a transaction’s hex.'],
			['decode_script', 'Decode a script’s hex: opcodes, type, address.'],
			['validate_address', 'Whether an address is valid, and what it pays to.'],
			['create_transaction', 'Build an unsigned transaction from the inputs and outputs you give.'],
			['psbt_workflow', 'Create, decode, analyse, combine, update, finalise or convert a PSBT. The node holds no keys, so nothing is signed.']
		]
	},
	{
		group: 'Mempool and fees',
		tools: [
			['get_mempool_overview', 'Size, bytes, a fee histogram, policy.'],
			['list_mempool_transactions', 'Up to 100 mempool transactions, sorted by fee rate, time or size.'],
			['get_mempool_entry', 'One mempool transaction, with its ancestors and descendants if asked.'],
			['get_mempool_entries_bulk', 'Several mempool transactions by txid.'],
			['get_mempool_history', 'Snapshots of the mempool over a window.'],
			['subscribe_mempool_snapshot', 'The most recent mempool events.'],
			['get_quarantine_info', 'The node’s policy quarantine: counts.'],
			['list_quarantine', 'Transactions held in quarantine.'],
			['get_quarantine_entry', 'One quarantined transaction.'],
			['estimate_fee', 'Fee rates for several confirmation targets.']
		]
	},
	{
		group: 'The node’s health',
		tools: [
			['get_health', 'Whether the node is up.'],
			['get_readiness', 'Whether the node is ready to answer.']
		]
	}
];

/**
 * The tools withheld from a token, and why, in plain words.
 * @type {[string, string][]}
 */
export const WITHHELD = [
	['send_transaction', 'Broadcasts: a token could use the site’s node to send anything.'],
	['sign_transaction', 'Takes private keys. Never send keys to someone else’s node.'],
	['generate_blocks', 'Mines blocks (regtest only).'],
	['manage_peer', 'Connects, disconnects and bans peers.'],
	['get_peer_info', 'Shows the addresses of the node’s peers: other people’s.'],
	['get_ban_list', 'Shows addresses too.'],
	['get_peer_behavior', 'A row per connected peer: who the node talks to.'],
	['get_config', 'The node’s setup.'],
	['get_policy_info', 'Names a file on the node’s machine.'],
	['get_system_info', 'The machine’s memory and disk.'],
	['get_metrics_snapshot', 'Every metric the node keeps, the machine’s among them.'],
	['get_utxo_set_stats', 'Flushes the node’s coin cache to disk on every call: far dearer for the node than for you.'],
	['get_block_template', 'Builds a block template on every call: dear for the node.']
];

/** The read-only tools' names. */
export const READ_NAMES = READ_TOOLS.flatMap((g) => g.tools.map(([name]) => name));

/**
 * The endpoint's path on this site for `network`.
 * @param {string} network
 */
export function endpointPath(network) {
	return network === 'main' ? '/mcp/' : `/${network}/mcp/`;
}

/**
 * The name a client knows the server by.
 * @param {string} network
 */
export function serverName(network) {
	return network === 'main' ? 'satd' : `satd-${network}`;
}

/** The placeholder printed where a token goes. */
export const TOKEN_PLACEHOLDER = '<token>';

/**
 * Claude Code's command to add the server.
 * @param {string} url  the endpoint's full URL
 * @param {string} network
 * @param {string} [token]
 */
export function claudeCommand(url, network, token = TOKEN_PLACEHOLDER) {
	return `claude mcp add --transport http ${serverName(network)} ${url} \\\n  --header "Authorization: Bearer ${token}"`;
}

/**
 * Codex's server entry for ~/.codex/config.toml: the token from the
 * environment, so it is not written into the file.
 * @param {string} url
 * @param {string} network
 */
export function codexToml(url, network) {
	return `[mcp_servers.${tomlKey(serverName(network))}]\nurl = "${url}"\nbearer_token_env_var = "${envName(network)}"`;
}

/**
 * The shell line that gives Codex the token.
 * @param {string} network
 * @param {string} [token]
 */
export function codexEnv(network, token = TOKEN_PLACEHOLDER) {
	return `export ${envName(network)}='${token}'`;
}

/** @param {string} network */
export function envName(network) {
	return network === 'main' ? 'SATD_MCP_TOKEN' : `SATD_${network.toUpperCase()}_MCP_TOKEN`;
}

/** @param {string} key */
function tomlKey(key) {
	return /^[A-Za-z0-9_-]+$/.test(key) ? key : JSON.stringify(key);
}

/**
 * A client's `.mcp.json` entry (Claude Code, and most clients that read the
 * same shape).
 * @param {string} url
 * @param {string} network
 * @param {string} [token]
 */
export function mcpJson(url, network, token = TOKEN_PLACEHOLDER) {
	return JSON.stringify(
		{
			mcpServers: {
				[serverName(network)]: { type: 'http', url, headers: { Authorization: `Bearer ${token}` } }
			}
		},
		null,
		2
	);
}

/**
 * The command-line mint: a challenge, solved, traded for a token.
 * @param {string} origin  this site's origin, `https://example.org`
 * @param {string} network
 */
export function solverPipe(origin, network) {
	const api = `${origin}/api/v1/${network}/mcp`;
	return `curl -s ${api}/challenge | satd-mcp-solve -j 2 \\\n  | curl -s -H 'content-type: application/json' --data-binary @- \\\n      ${api}/token`;
}

/** How to install the command-line solver. */
export const SOLVER_INSTALL =
	'cargo install --locked --git https://github.com/epochbtc/satd-site satd-site-pow';

/**
 * An example of a session in Claude Code against the signet node. The
 * numbers are illustrative; the page says so.
 */
export const EXAMPLE_SESSION = `> How many signet nodes does the survey reach, and what software do they run?

● satd-signet - get_crawl_info (MCP)
  ⎿  {"state": "running", "reachable": {"total": 214, "ipv4": 158, "ipv6": 43,
      "onion": 13}, "families": {"core": {"count": 171, "share": 0.799},
      "satd": {"count": 19, "share": 0.0888}, "btcd": {"count": 6, ...}, ...}}

● The crawler reaches 214 signet nodes: 158 over IPv4, 43 over IPv6 and 13
  onion services. About 80% run Bitcoin Core (171), 19 run satd and 6 btcd;
  the rest are smaller implementations or unknown.

> Have coin holders said anything through NAP?

● satd-signet - get_nap_report (MCP)
  ⎿  {"height": 289410, "attestations": 41, "invalid": 0, "counting": 37,
      "keys": [{"key": "bip_xyz.support", "weight_sat": 2150000000,
      "outpoints": 23, "values": [{"value": "yes", "share_ppm": 812558, ...},
      {"value": "no", "share_ppm": 187441, ...}]}, ...]}

● At block 289,410 the node counts 37 attestations. On bip_xyz.support,
  coins worth 21.5 signet BTC have spoken: 81% of that weight says "yes",
  19% "no", across 23 coins. Weight is coin value, so one large coin counts
  for as much as many small ones.

> Show me the peers it is connected to.

● satd-signet - get_peer_info (MCP)
  ⎿  Error: tool not found

● That tool isn't available on this server: the public profile leaves out
  anything that shows other people's addresses.`;
