#!/usr/bin/env bash
# Print the wallet onion's tor configuration: a second onion service, apart
# from the site's, that carries the node's Electrum and Esplora servers for
# wallets, one pair of ports per network (deploy/README.md, "The wallet
# onion"). Install what it prints as /etc/tor/torrc.d/satd-site-wallet.conf:
#
#   WALLET_NETWORKS="main signet" deploy/wallet-torrc.sh |
#     sudo install -D -m 0644 /dev/stdin /etc/tor/torrc.d/satd-site-wallet.conf
#
# With --toml it prints the [wallet_onion] block for satd-site.toml instead,
# with the same ports, for the address tor made (WALLET_ADDRESS).
#
# Settings, from the environment:
#
#   WALLET_NETWORKS     networks to serve, space-separated (default: main;
#                       set but empty is refused)
#   WALLET_HS_DIR       the service's key directory
#                       (default: /var/lib/tor/satd-site-wallet/)
#   WALLET_MAX_STREAMS  streams one circuit may hold open (default: 16)
#   WALLET_ADDRESS      the service's address, for --toml
#   WALLET_CIRCUIT_ID   1 (default) to start each connection with a PROXY
#                       line naming the tor circuit; 0 for a node older than
#                       satd 0.8.1, which cannot read one
#
# and, for each network <net> (main, signet, testnet4, testnet5, regtest):
#
#   ELECTRUM_PORT_<net>    the onion's Electrum port; "none" to serve none
#   ESPLORA_PORT_<net>     the onion's Esplora port; "none" to serve none
#   ELECTRUM_TARGET_<net>  the node's -electrumproxybind (-electrumbind with
#                          WALLET_CIRCUIT_ID=0); default: 127.0.0.1 and the
#                          onion's port
#   ESPLORA_TARGET_<net>   the node's -esploraproxybind (-esplorabind with
#                          WALLET_CIRCUIT_ID=0); default: 127.0.0.1 and the
#                          onion's port
#
# The default ports are the ones wallets expect: Electrum's as electrs uses
# them (50001, 60601 on signet, 40001 on testnet4, 60401 on regtest) and
# Esplora's as Blockstream's server does (3000, 3003 on signet, 3002 on
# regtest; 3004 on testnet4, which has no convention). testnet5 has none:
# give both ports. Each node needs its own target ports: on a host that
# serves more than one network, give each node its own binds.
#
# By default the service sends a PROXY line naming each client's circuit
# (HiddenServiceExportCircuitID haproxy), so the node can hold each circuit
# to its own limits. That needs satd 0.8.1 or later with a PROXY listener at
# each target: -electrumproxybind and -esploraproxybind, and
# -esploraproxyauth=none so wallets need no credentials. Those listeners
# take only connections that start with a PROXY line; the node's other
# listeners, and whatever uses them, stay as they are. A plain listener
# reads the PROXY line as a request and fails the connection, so with
# WALLET_CIRCUIT_ID=0 point the targets at -electrumbind and -esplorabind
# instead. Never put the site's port here, or the site's onion keys here:
# the two are separate services with separate keys.
set -euo pipefail

# Unset is main; set but empty is no network, which is refused below.
networks=${WALLET_NETWORKS-main}
hs_dir=${WALLET_HS_DIR:-/var/lib/tor/satd-site-wallet/}
max_streams=${WALLET_MAX_STREAMS:-16}
circuit_id=${WALLET_CIRCUIT_ID:-1}

# Absolute, and nothing that could end the line and start another
# torrc option.
if ! [[ "$hs_dir" =~ ^/[A-Za-z0-9._/-]*$ ]]; then
	echo "WALLET_HS_DIR: $hs_dir is not an absolute path of letters, digits and ._-/" >&2
	exit 1
fi
if [ "$circuit_id" != 0 ] && [ "$circuit_id" != 1 ]; then
	echo "WALLET_CIRCUIT_ID: $circuit_id is not 0 or 1" >&2
	exit 1
fi
if [ -n "${WALLET_ADDRESS+x}" ] && ! [[ "$WALLET_ADDRESS" =~ ^[a-z2-7]{56}\.onion$ ]]; then
	echo "WALLET_ADDRESS: $WALLET_ADDRESS is not a v3 onion address" >&2
	exit 1
fi
if ! [[ "$max_streams" =~ ^[1-9][0-9]{0,4}$ ]] || [ "$max_streams" -gt 65535 ]; then
	echo "WALLET_MAX_STREAMS: $max_streams is not a number from 1 to 65535" >&2
	exit 1
fi

toml=0
case "${1:-}" in
--toml) toml=1 ;;
"") ;;
*)
	echo "usage: $0 [--toml]" >&2
	exit 2
	;;
esac

default_port() { # <net> <electrum|esplora>
	case "$1:$2" in
	main:electrum) echo 50001 ;;
	main:esplora) echo 3000 ;;
	signet:electrum) echo 60601 ;;
	signet:esplora) echo 3003 ;;
	testnet4:electrum) echo 40001 ;;
	testnet4:esplora) echo 3004 ;;
	regtest:electrum) echo 60401 ;;
	regtest:esplora) echo 3002 ;;
	*) echo "" ;;
	esac
}

# The onion's port for one server of one network: the override, or the
# default; empty for none.
port_of() { # <net> <electrum|esplora>
	local var
	var="$(echo "$2" | tr '[:lower:]' '[:upper:]')_PORT_$1"
	local port
	port=${!var-$(default_port "$1" "$2")}
	if [ "$port" = none ]; then
		echo ""
		return
	fi
	if [ -z "$port" ]; then
		echo "$var: no default port for $1; set it, or set it to none" >&2
		return 1
	fi
	if ! [[ "$port" =~ ^[1-9][0-9]{0,4}$ ]] || [ "$port" -gt 65535 ]; then
		echo "$var: $port is not a port" >&2
		return 1
	fi
	echo "$port"
}

target_of() { # <net> <electrum|esplora> <port>
	local var
	var="$(echo "$2" | tr '[:lower:]' '[:upper:]')_TARGET_$1"
	local target=${!var:-127.0.0.1:$3}
	local port=
	if [[ "$target" =~ ^127\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3}):([0-9]+)$ ]]; then
		local octet
		for octet in "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}"; do
			if [ "$((10#$octet))" -gt 255 ]; then
				port=
				break
			fi
			port=${BASH_REMATCH[4]}
		done
	elif [[ "$target" =~ ^\[::1\]:([0-9]+)$ ]]; then
		port=${BASH_REMATCH[1]}
	fi
	if [ -z "$port" ] || [ "${#port}" -gt 5 ] || [ "$((10#$port))" -lt 1 ] || [ "$((10#$port))" -gt 65535 ]; then
		echo "$var: $target is not 127.x.x.x:<port> or [::1]:<port> with a port from 1 to 65535; the node's servers stay on loopback" >&2
		return 1
	fi
	echo "$target"
}

seen_ports=" "
lines=()
blocks=()
for net in $networks; do
	case "$net" in
	main | signet | testnet4 | testnet5 | regtest) ;;
	*)
		echo "WALLET_NETWORKS: $net is not main, signet, testnet4, testnet5 or regtest" >&2
		exit 1
		;;
	esac
	electrum=$(port_of "$net" electrum)
	esplora=$(port_of "$net" esplora)
	if [ -z "$electrum" ] && [ -z "$esplora" ]; then
		echo "$net: neither Electrum nor Esplora; leave it out of WALLET_NETWORKS" >&2
		exit 1
	fi
	block="[[wallet_onion.network]]"$'\n'"name = \"$net\""
	for kind in electrum esplora; do
		port=${!kind}
		[ -n "$port" ] || continue
		case "$seen_ports" in
		*" $port "*)
			echo "$net: port $port is used twice; each server needs a port of its own" >&2
			exit 1
			;;
		esac
		seen_ports="$seen_ports$port "
		target=$(target_of "$net" "$kind" "$port")
		lines+=("# $net, $kind"$'\n'"HiddenServicePort $port $target")
		block+=$'\n'"${kind}_port = $port"
	done
	blocks+=("$block")
done

if [ "${#lines[@]}" -eq 0 ]; then
	echo "WALLET_NETWORKS: no network given, so no port to serve" >&2
	exit 1
fi

if [ "$toml" = 1 ]; then
	echo "[wallet_onion]"
	echo "address = \"${WALLET_ADDRESS:-<56 characters>.onion}\""
	for b in "${blocks[@]}"; do
		echo
		echo "$b"
	done
	exit 0
fi

cat <<EOF
# The wallet onion: the node's Electrum and Esplora for wallets, generated by
# deploy/wallet-torrc.sh. A service of its own, apart from the site's.
# Include it from /etc/tor/torrc:
#
#   %include /etc/tor/torrc.d/satd-site-wallet.conf
#
# Needs tor 0.4.8 or later for the proof-of-work defence.
#
# Back up hs_ed25519_secret_key offline, as the site's (deploy/README.md):
# it IS the wallet onion address. Never copy it to another online host.

HiddenServiceDir $hs_dir

EOF
for l in "${lines[@]}"; do
	echo "$l"
done
if [ "$circuit_id" = 1 ]; then
	echo "wallet-torrc.sh: this file sends a PROXY line; reload tor with it only after every node it serves runs satd 0.8.1 or later with -electrumproxybind and -esploraproxybind at these targets (WALLET_CIRCUIT_ID=0, with the targets at -electrumbind and -esplorabind, for an older node)" >&2
	cat <<EOF

# Start each connection with a PROXY line naming the client's circuit, so
# the node keys its per-client limits on the circuit (satd 0.8.1 or later,
# with -electrumproxybind and -esploraproxybind at these targets).
HiddenServiceExportCircuitID haproxy
EOF
else
	cat <<EOF

# No HiddenServiceExportCircuitID (WALLET_CIRCUIT_ID=0): every client reaches
# the node from loopback, and the node's per-client limits do not tell one
# from another; these defences and the node's totals are the limits here.
EOF
fi
cat <<EOF

# Rate-limit introductions at the introduction points.
HiddenServiceEnableIntroDoSDefense 1
# Clients solve a proof of work when the service is under load; tor raises
# the difficulty on its own as the queue grows, and drops it when the load
# passes.
HiddenServicePoWDefensesEnabled 1
# Bound streams per circuit, and close a circuit that asks for more. A
# wallet holds one Electrum connection, or a few Esplora requests at once.
HiddenServiceMaxStreams $max_streams
HiddenServiceMaxStreamsCloseCircuit 1
EOF
