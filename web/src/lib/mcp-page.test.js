import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
	READ_NAMES,
	WITHHELD,
	claudeCommand,
	codexEnv,
	codexToml,
	endpointPath,
	mcpJson,
	solverPipe
} from './mcp-page.js';

// satd's mcp/src/profile.rs, READ_TOOLS and FULL_ONLY_TOOLS: every tool the
// server registers is in exactly one. A change there must be made here.
const SATD_READ = [
	'get_node_status', 'get_opreturn_prune_info', 'get_block', 'get_block_header', 'get_block_stats',
	'get_chain_info', 'search_block_range', 'get_transaction', 'decode_raw_transaction', 'decode_script',
	'get_mempool_overview', 'list_mempool_transactions', 'get_mempool_entry', 'get_quarantine_info',
	'list_quarantine', 'get_quarantine_entry', 'estimate_fee', 'create_transaction', 'psbt_workflow',
	'get_mining_info', 'get_utxo', 'validate_address', 'get_mempool_entries_bulk', 'get_mempool_history',
	'subscribe_mempool_snapshot', 'get_reorg_history', 'get_health', 'get_readiness', 'get_nap_report',
	'list_nap_aggregate', 'get_crawl_info', 'get_peer_survey'
];
const SATD_FULL_ONLY = [
	'sign_transaction', 'send_transaction', 'generate_blocks', 'manage_peer', 'get_peer_info',
	'get_ban_list', 'get_config', 'get_policy_info', 'get_system_info', 'get_metrics_snapshot',
	'get_utxo_set_stats', 'get_block_template', 'get_peer_behavior'
];

test('the page lists satd’s read-only profile and every withheld tool, once each', () => {
	assert.deepEqual([...READ_NAMES].sort(), [...SATD_READ].sort());
	assert.deepEqual(WITHHELD.map(([n]) => n).sort(), [...SATD_FULL_ONLY].sort());
	assert.equal(new Set(READ_NAMES).size, READ_NAMES.length);
});

test('the endpoint sits under each network’s prefix', () => {
	assert.equal(endpointPath('main'), '/mcp/');
	assert.equal(endpointPath('signet'), '/signet/mcp/');
});

test('client configuration carries the URL and the token', () => {
	const url = 'https://example.org/signet/mcp/';
	const token = 'satdmcp1_abc';
	assert.equal(
		claudeCommand(url, 'signet', token),
		'claude mcp add --transport http satd-signet https://example.org/signet/mcp/ \\\n  --header "Authorization: Bearer satdmcp1_abc"'
	);
	assert.equal(
		codexToml(url, 'signet'),
		'[mcp_servers.satd-signet]\nurl = "https://example.org/signet/mcp/"\nbearer_token_env_var = "SATD_SIGNET_MCP_TOKEN"'
	);
	assert.equal(codexEnv('main', token), "export SATD_MCP_TOKEN='satdmcp1_abc'");
	const json = JSON.parse(mcpJson(url, 'main', token));
	assert.deepEqual(json.mcpServers.satd, {
		type: 'http',
		url,
		headers: { Authorization: 'Bearer satdmcp1_abc' }
	});
	assert.match(solverPipe('https://example.org', 'main'), /\/api\/v1\/main\/mcp\/challenge \| satd-mcp-solve/);
	assert.match(solverPipe('https://example.org', 'main'), /--data-binary @- \\\n {6}https:\/\/example.org\/api\/v1\/main\/mcp\/token$/);
});
