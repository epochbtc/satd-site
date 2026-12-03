// Build the MCP token solver for the browser (pow-wasm, a Rust crate in this
// repository) and put it beside its worker: static/mcp-solver/solver.wasm.
// Run before every test and build (npm's pretest and prebuild); it needs
// cargo and the wasm32-unknown-unknown target:
//
//   rustup target add wasm32-unknown-unknown
//
// CARGO names the cargo to run (default: cargo).

import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../..', import.meta.url));
const cargo = process.env.CARGO ?? 'cargo';
const target = 'wasm32-unknown-unknown';

/** @param {string[]} args */
function run(args) {
	return execFileSync(cargo, args, { cwd: root, stdio: ['ignore', 'pipe', 'inherit'], encoding: 'utf8' });
}

try {
	run(['build', '--release', '--locked', '-p', 'satd-site-pow-wasm', '--target', target]);
} catch {
	console.error(`build-wasm: cargo could not build the solver; is the target installed?\n  rustup target add ${target}`);
	process.exit(1);
}
const metadata = JSON.parse(run(['metadata', '--format-version', '1', '--no-deps']));
const built = join(metadata.target_directory, target, 'release', 'satd_site_pow_wasm.wasm');
const out = fileURLToPath(new URL('../static/mcp-solver/solver.wasm', import.meta.url));
mkdirSync(fileURLToPath(new URL('../static/mcp-solver/', import.meta.url)), { recursive: true });
copyFileSync(built, out);
console.log(`build-wasm: ${out}`);
