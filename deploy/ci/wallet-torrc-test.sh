#!/usr/bin/env bash
# Checks deploy/wallet-torrc.sh: what it prints for every network with a
# default, and that it refuses what would make a broken or unsafe torrc.
set -euo pipefail

script="$(dirname "$0")/../wallet-torrc.sh"
out=$(mktemp)
trap 'rm -f "$out"' EXIT
fail=0

ok() { # <description> <env...>
	local what=$1
	shift
	if ! env "$@" "$script" >"$out" 2>&1; then
		echo "FAIL (refused): $what"
		cat "$out"
		fail=1
	fi
}

refused() { # <description> <env...>
	local what=$1
	shift
	if env "$@" "$script" >"$out" 2>&1; then
		echo "FAIL (accepted): $what"
		fail=1
	elif ! grep -q . "$out"; then
		echo "FAIL (no message): $what"
		fail=1
	fi
}

ok "every network with a default" WALLET_NETWORKS="main signet testnet4 regtest"
if [ "$(grep -c '^HiddenServicePort ' "$out")" != 8 ]; then
	echo "FAIL: expected 8 HiddenServicePort lines"
	fail=1
fi
if [ "$(grep -c '^HiddenServiceExportCircuitID haproxy$' "$out")" != 1 ]; then
	echo "FAIL: by default the wallet onion sends one PROXY line setting"
	fail=1
fi
ok "no circuit ID for an older node" WALLET_CIRCUIT_ID=0
if grep -q '^HiddenServiceExportCircuitID' "$out"; then
	echo "FAIL: WALLET_CIRCUIT_ID=0 still sends a PROXY line"
	fail=1
fi
WALLET_NETWORKS="main signet" "$script" --toml >"$out"
grep -q '^\[wallet_onion\]$' "$out" || {
	echo "FAIL: --toml prints no [wallet_onion]"
	fail=1
}

ok "an IPv4 loopback target" ELECTRUM_TARGET_main=127.0.0.2:50011
ok "the IPv6 loopback target" "ELECTRUM_TARGET_main=[::1]:50011"
ok "the highest port" ESPLORA_TARGET_main=127.0.0.1:65535

# Targets: loopback, a dotted address and a port from 1 to 65535 only.
refused "a target off loopback" ELECTRUM_TARGET_main=0.0.0.0:50001
refused "a name starting 127" ELECTRUM_TARGET_main=127.example.org:50001
refused "a target without a port" ELECTRUM_TARGET_main=127.0.0.1
refused "port 0" ELECTRUM_TARGET_main=127.0.0.1:0
refused "a port over 65535" ELECTRUM_TARGET_main=127.0.0.1:65536
refused "a port that is not a number" ELECTRUM_TARGET_main=127.0.0.1:50001x
refused "an octet over 255" ELECTRUM_TARGET_main=127.0.0.256:50001
refused "a key directory with a newline" "WALLET_HS_DIR=/var/lib/tor/x
HiddenServiceExportCircuitID haproxy"
refused "a key directory with a space" "WALLET_HS_DIR=/var/lib/tor/a b"
refused "a 20-digit stream cap" WALLET_MAX_STREAMS=99999999999999999999
refused "a 20-digit port" ELECTRUM_PORT_main=99999999999999999999
refused "an address that is not a v3 onion" WALLET_ADDRESS=example.onion
refused "an address with a quote" "WALLET_ADDRESS=$(printf 'a%.0s' $(seq 56)).onion\""
refused "a short address" ELECTRUM_TARGET_main=127.0.1:50001
refused "another IPv6 address" "ELECTRUM_TARGET_main=[::2]:50001"
refused "a second torrc line in a target" "ELECTRUM_TARGET_main=127.0.0.1:1
HiddenServiceExportCircuitID haproxy"

# Settings that would leave no port, or a broken service.
refused "no network" WALLET_NETWORKS=
refused "a circuit ID setting that is not 0 or 1" WALLET_CIRCUIT_ID=yes
refused "only spaces" "WALLET_NETWORKS=  "
refused "no port for the only network" ELECTRUM_PORT_main=none ESPLORA_PORT_main=none
refused "a network with no default port" WALLET_NETWORKS=testnet5
refused "a port used twice" WALLET_NETWORKS="main signet" ESPLORA_PORT_signet=3000
refused "streams per circuit not a number" WALLET_MAX_STREAMS=lots
refused "zero streams per circuit" WALLET_MAX_STREAMS=0
refused "streams per circuit over 65535" WALLET_MAX_STREAMS=70000
refused "a relative key directory" WALLET_HS_DIR=var/lib/tor/wallet/

if [ "$fail" = 0 ]; then
	echo "wallet-torrc.sh: all checks pass"
fi
exit "$fail"
