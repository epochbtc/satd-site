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
	if [ -n "$container" ]; then docker rm -f "$container" >/dev/null 2>&1 || true; fi
	if [ -n "$gateway_pid" ]; then kill "$gateway_pid" 2>/dev/null || true; fi
	rm -rf "$work" 2>/dev/null || true
}
trap cleanup EXIT

# The stand-in gateway: answers 200 to every GET, as the real gateway does
# at each path check-exposure.sh fetches, with a header that names the
# site's own origin (a bare origin with no path, ending its line).
cat >"$work/gateway.py" <<'PY'
import http.server
import time

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):
        # The MCP endpoint without a token, as the gateway answers it.
        length = int(self.headers.get("Content-Length") or 0)
        self.rfile.read(length)
        body = b'{"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"needs a token","data":{"reason":"no_token"}}}'
        self.send_response(401 if self.path.rstrip("/").endswith("mcp") else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("WWW-Authenticate", 'Bearer realm="satd-site MCP"')
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/mcp/" and "text/event-stream" in self.headers.get("Accept", ""):
            # A stream: one event at once, the next only later. Through
            # Caddy the first must arrive before the second is sent.
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            for i, wait in ((1, 0), (2, 6)):
                time.sleep(wait)
                event = ("data: event %d\n\n" % i).encode()
                self.wfile.write(b"%x\r\n%s\r\n" % (len(event), event))
                self.wfile.flush()
            self.wfile.write(b"0\r\n\r\n")
            return
        body = b"stand-in gateway page\n"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "https://site.test")
        if self.path == "/planted-onion":
            # Another onion service, which no header may name.
            self.send_header("Link", "<http://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.onion/>; rel=alternate")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", 8380), Handler).serve_forever()
PY
python3 -I "$work/gateway.py" &
gateway_pid=$!

# The Caddyfile as deployed, plus Caddy's own CA instead of a public one.
# shellcheck disable=SC2016 # the $ is Caddy's placeholder, matched literally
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

# Skipped: Caddy's admin port, which listens on loopback only and so is
# seen here but not from outside, and the runner's own SSH server, as an
# operator skips theirs.
check=("$here/check-exposure.sh" --cacert "$root"
	--skip "2019 22" --forbid "hidden-app.example")

echo "== the Caddyfile serves the site's names only (HOST given as a name)"
"${check[@]}" localhost site.test www.site.test

echo "== an MCP stream passes through Caddy unbuffered and uncompressed"
# The stand-in sends its second event 6 s after the first: within 4 s only
# the first may, and must, have arrived.
curl -s --max-time 4 --cacert "$root" --resolve site.test:443:127.0.0.1 \
	-H 'accept: text/event-stream' -H 'accept-encoding: gzip, zstd' \
	-D "$work/sse-headers" -o "$work/sse" https://site.test/mcp/ || true
if ! grep -q 'data: event 1' "$work/sse" || grep -q 'data: event 2' "$work/sse"; then
	cat "$work/sse-headers" "$work/sse"
	echo "the stream's first event was held back"
	exit 1
fi
if grep -qi '^content-encoding:' "$work/sse-headers"; then
	cat "$work/sse-headers"
	echo "the stream was compressed"
	exit 1
fi
echo "streamed"

echo "== check-exposure.sh catches a string it must not find"
if "${check[@]}" --forbid "stand-in gateway" 127.0.0.1 site.test www.site.test >"$work/leak.log" 2>&1; then
	cat "$work/leak.log"
	echo "check-exposure.sh missed a forbidden string"
	exit 1
fi
grep 'FAIL.*forbidden string (stand-in gateway)' "$work/leak.log" | head -2

# A string only the HTTP redirect carries (its Location), so the redirect is
# searched too.
if "${check[@]}" --forbid "https://www.site.test/" 127.0.0.1 site.test www.site.test >"$work/leak2.log" 2>&1; then
	cat "$work/leak2.log"
	echo "check-exposure.sh missed a forbidden string in a redirect"
	exit 1
fi
grep 'FAIL.*redirect headers.*forbidden string' "$work/leak2.log"

# A header naming an onion that is not the site's (the site's own is read
# from Caddy's Onion-Location).
if "${check[@]}" --path /planted-onion 127.0.0.1 site.test >"$work/leak3.log" 2>&1; then
	cat "$work/leak3.log"
	echo "check-exposure.sh missed a header naming another onion"
	exit 1
fi
grep 'FAIL.*planted-onion: a header names another onion, bbbb' "$work/leak3.log"
echo "caught"

# --full's nmap command: -6 for an IPv6 address only.
"$here/check-exposure.sh" --show-nmap ::1 site.test | grep -q -- ' -6 '
"$here/check-exposure.sh" --show-nmap "[::1]" site.test | grep -q -- ' -6 '
if "$here/check-exposure.sh" --show-nmap 127.0.0.1 site.test | grep -q -- ' -6 '; then
	echo "nmap got -6 for an IPv4 address"
	exit 1
fi
echo "nmap gets -6 for IPv6 only"
