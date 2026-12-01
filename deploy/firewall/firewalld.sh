#!/usr/bin/env bash
# Open only what the site needs in firewalld's public zone: HTTP, HTTPS,
# the node's P2P ports, and your SSH port. Prints the commands unless run
# with --apply.
#
#   SSH_PORT=22 P2P_PORTS="8333 38333" ./firewalld.sh           # show
#   SSH_PORT=22 P2P_PORTS="8333 38333" sudo -E ./firewalld.sh --apply
#
# EVERY OTHER LISTENER ON THE HOST MUST STAY CLOSED: the node's RPC,
# Esplora, Electrum, gRPC, metrics and MCP ports, the gateway's own port,
# Caddy's admin port, databases, and anything any other application runs.
# This script lists what the zone allows beyond the above and leaves it for
# you to remove: it never removes a rule itself, so it cannot lock you out.
#
# Docker bypasses firewalld for published container ports (it writes its own
# NAT rules). A container port published as "8080:8080" is open to the world
# whatever this zone says: publish container ports on 127.0.0.1 only.
set -euo pipefail

zone=${ZONE:-public}
: "${SSH_PORT:?set SSH_PORT to the port you reach this host on}"
: "${P2P_PORTS:?set P2P_PORTS to the node P2P ports to open, space-separated}"

apply=0
[ "${1:-}" = --apply ] && apply=1

run() {
	if [ "$apply" = 1 ]; then
		"$@"
	else
		printf '%q ' "$@"
		printf '\n'
	fi
}

args=(--permanent --zone="$zone" --add-service=http --add-service=https --add-port="$SSH_PORT/tcp")
for p in $P2P_PORTS; do
	args+=(--add-port="$p/tcp")
done
run firewall-cmd "${args[@]}"
run firewall-cmd --reload

if command -v firewall-cmd >/dev/null; then
	echo
	echo "Also allowed in zone $zone (remove what the site does not need):"
	keep=" http https "
	for s in $(firewall-cmd --permanent --zone="$zone" --list-services); do
		case "$keep" in *" $s "*) ;; *) echo "  service $s   (firewall-cmd --permanent --zone=$zone --remove-service=$s)" ;; esac
	done
	want=" $SSH_PORT/tcp "
	for p in $P2P_PORTS; do want+="$p/tcp "; done
	for p in $(firewall-cmd --permanent --zone="$zone" --list-ports); do
		case "$want" in *" $p "*) ;; *) echo "  port $p   (firewall-cmd --permanent --zone=$zone --remove-port=$p)" ;; esac
	done
fi
