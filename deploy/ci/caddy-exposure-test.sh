#!/usr/bin/env bash
# CI: run deploy/Caddyfile in Caddy's container in front of a stand-in
# gateway, then run deploy/check-exposure.sh against it. Proves that the
# Caddyfile answers for the site's names only, and that check-exposure.sh
# catches a leak (a --forbid string the stand-in serves).
#
# Needs Docker, curl, openssl and python3. Binds ports 80 and 443 on the
# machine it runs on: for CI runners, not for a host that serves anything.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
image=${CADDY_IMAGE:-caddy:2.11.9}
work=$(mktemp -d)
gateway_pid=""
container=""

cleanup() {
	[ -n "$container" ] && docker rm -f "$container" >/dev/null 2>&1 || true
	[ -n "$gateway_pid" ] && kill "$gateway_pid" 2>/dev/null || true
	rm -rf "$work" 2>/dev/null || true
}
trap cleanup EXIT

# The stand-in gateway: a static server with a file at each path
# check-exposure.sh fetches.
mkdir -p "$work/site/network/method" "$work/site/api/v1" "$work/site/about"
for f in index.html about/index.html network/index.html network/method/index.html healthz; do
	printf 'stand-in gateway page\n' >"$work/site/$f"
done
printf '["main"]\n' >"$work/site/api/v1/networks"
python3 -m http.server 8380 --bind 127.0.0.1 --directory "$work/site" >"$work/gateway.log" 2>&1 &
gateway_pid=$!

# The Caddyfile as deployed, plus Caddy's own CA instead of a public one.
sed 's/^\temail {\$ACME_EMAIL}$/\temail {$ACME_EMAIL}\n\tlocal_certs/' "$here/Caddyfile" >"$work/Caddyfile"
grep -q local_certs "$work/Caddyfile"
cat >"$work/site.env" <<'EOF'
SITE_HOSTS=site.test, www.site.test
SITE_DOMAIN=site.test
SITE_ONION=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion
ONION_PORT=8381
GATEWAY_ADDR=127.0.0.1:8380
ACME_EMAIL=ci@site.test
EOF

mkdir -p "$work/data"
container=$(docker run -d --network host --env-file "$work/site.env" \
	-v "$work/Caddyfile:/etc/caddy/Caddyfile:ro" -v "$work/data:/data" "$image")

# Wait for Caddy to issue the certificates and listen. Its CA's root is
# read through the container: the data directory is root's.
root="$work/root.crt"
for _ in $(seq 60); do
	if docker exec "$container" cat /data/caddy/pki/authorities/local/root.crt >"$root" 2>/dev/null &&
		curl -s -o /dev/null --max-time 2 --cacert "$root" \
			--resolve site.test:443:127.0.0.1 https://site.test/; then
		break
	fi
	sleep 1
done
docker logs "$container" 2>&1 | tail -5

check=("$here/check-exposure.sh" --cacert "$root"
	--skip "2019" --forbid "hidden-app.example")

echo "== the Caddyfile serves the site's names only"
"${check[@]}" 127.0.0.1 site.test www.site.test

echo "== check-exposure.sh catches a string it must not find"
if "${check[@]}" --forbid "stand-in gateway" 127.0.0.1 site.test www.site.test >"$work/leak.log" 2>&1; then
	cat "$work/leak.log"
	echo "check-exposure.sh missed a forbidden string"
	exit 1
fi
grep 'FAIL.*forbidden string (stand-in gateway)' "$work/leak.log" | head -2
echo "caught"
