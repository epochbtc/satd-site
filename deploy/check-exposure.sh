#!/usr/bin/env bash
# Check from OUTSIDE the host what it shows the world.
#
#   deploy/check-exposure.sh [options] HOST NAME...
#
# HOST is the server's public IP address, or a name that resolves to it
# (resolved once, IPv4 first);
# each NAME is one of the site's names. Run it from another machine after
# every change to the host's firewall, Caddy or listeners.
#
# It checks that:
#   - the expected ports answer, and no other probed port does;
#   - the bare IP gets nothing: no HTTP response on 80, no TLS certificate
#     on 443;
#   - a TLS handshake for any other name fails;
#   - the site's name in SNI with another Host header is refused;
#   - each NAME redirects from HTTP to HTTPS on itself and serves the site
#     over HTTPS, with a certificate that names only the site's NAMEs;
#   - no header points anywhere but the site's NAMEs or its own onion;
#   - the MCP endpoint refuses a call without a token (401), or the site
#     serves none (404), and the refusal names nothing it must not;
#   - no response contains a --forbid string.
#
# Options:
#   --ports "80 443 8333"   ports that must answer (default "80 443")
#   --probe "22 8080 ..."   more ports that must NOT answer, beyond the
#                           built-in list of commonly exposed ports
#   --skip "22"             ports to leave out of the probe (your SSH port)
#   --full                  probe every TCP port with nmap (needs nmap)
#   --show-nmap             print the nmap command --full would run, and exit
#   --onion ADDR            the site's own onion address; by default it is
#                           read from the site's Onion-Location header. A
#                           header naming any other onion fails.
#   --forbid STRING         fail if STRING appears in any response, header
#                           or certificate (repeatable). Pass names of
#                           anything else the host runs here, at run time,
#                           so they never need to be written down.
#   --path /x               another path to fetch and search (repeatable)
#   --cacert FILE           trust this CA for the site's certificate (a
#                           staging CA); by default the system's
#
# Needs bash, curl, openssl and timeout. Exits 1 if any check fails.
set -uo pipefail

ports="80 443"
probe_extra=""
skip=""
full=0
show_nmap=0
onion=""
forbid=()
cacert=()
paths=(/ /about /network /network/method /mcp /api/v1/networks /healthz)

while [ $# -gt 0 ]; do
	case "$1" in
	--ports) ports=$2; shift 2 ;;
	--probe) probe_extra=$2; shift 2 ;;
	--skip) skip=$2; shift 2 ;;
	--full) full=1; shift ;;
	--show-nmap) show_nmap=1; shift ;;
	--onion) onion=$2; shift 2 ;;
	--forbid) forbid+=("$2"); shift 2 ;;
	--path) paths+=("$2"); shift 2 ;;
	--cacert) cacert=(--cacert "$2"); shift 2 ;;
	-h | --help) sed -n '2,44p' "$0"; exit 0 ;;
	--*) echo "unknown option $1" >&2; exit 2 ;;
	*) break ;;
	esac
done

if [ $# -lt 2 ]; then
	echo "usage: $0 [options] HOST NAME..." >&2
	exit 2
fi
host=$1
shift
names=("$@")
# An IPv6 address may come bracketed, as in a URL; keep it bare here.
host=${host#[}
host=${host%]}

for tool in curl openssl timeout; do
	command -v "$tool" >/dev/null || { echo "needs $tool" >&2; exit 2; }
done

# curl's --resolve needs an address: resolve a name once, IPv4 first.
case "$host" in
*:* | *[!0-9.]*)
	case "$host" in
	*:*) ;;
	*)
		addr=""
		if command -v getent >/dev/null; then
			addr=$(getent ahostsv4 "$host" 2>/dev/null | awk 'NR==1 {print $1}')
			[ -n "$addr" ] || addr=$(getent ahosts "$host" 2>/dev/null | awk 'NR==1 {print $1}')
		elif command -v python3 >/dev/null; then
			addr=$(python3 -I -c 'import socket, sys
infos = socket.getaddrinfo(sys.argv[1], None)
infos.sort(key=lambda i: i[0] != socket.AF_INET)
print(infos[0][4][0])' "$host" 2>/dev/null)
		else
			echo "needs getent or python3 to resolve $host; or give its IP address" >&2
			exit 2
		fi
		if [ -z "$addr" ]; then
			echo "cannot resolve $host" >&2
			exit 2
		fi
		echo "$host is $addr"
		host=$addr
		;;
	esac
	;;
esac

failures=0
pass() { printf 'PASS  %s\n' "$*"; }
fail() { printf 'FAIL  %s\n' "$*"; failures=$((failures + 1)); }
note() { printf '      %s\n' "$*"; }

# An IPv6 literal goes in brackets in a URL and in curl's --resolve.
urlhost=$host
case "$host" in *:*) urlhost="[$host]" ;; esac

has_word() { case " $1 " in *" $2 "*) return 0 ;; esac; return 1; }

is_site_name() {
	local n
	for n in "${names[@]}"; do
		[ "$1" = "$n" ] && return 0
	done
	return 1
}

# Fail if any --forbid string is in the file.
search_forbidden() {
	local what=$1 file=$2 s
	for s in "${forbid[@]+"${forbid[@]}"}"; do
		if grep -qiF -- "$s" "$file"; then
			fail "$what contains a forbidden string ($s)"
		fi
	done
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# --- Ports -----------------------------------------------------------------

open_port() {
	timeout 3 bash -c "exec 3<>/dev/tcp/$1/$2" 2>/dev/null
}

# Ports often left listening by mistake: remote shells and admin panels,
# databases and caches, web and app servers, Bitcoin RPC, REST, Electrum,
# gRPC and metrics ports on every network, tor.
common="21 22 23 25 53 110 111 135 139 143 445 993 995 1080 2019 2375 2376
3000 3001 3306 4000 5000 5432 5601 5900 6379 6443 7000 8000 8008 8080 8081
8086 8088 8443 8888 9000 9050 9051 9090 9091 9100 9184 9200 9300 9443 10250 11211
27017 8332 18332 38332 48332 18352 18443 50001 50002 60001 60002 8334 18334 38334
50051 50052 50053 9735 10009"

# nmap needs -6 for an IPv6 address (HOST given as one, or a name that
# resolved to IPv6 only).
nmap_cmd=(nmap -Pn -p- --open -oG -)
case "$host" in *:*) nmap_cmd+=(-6) ;; esac
nmap_cmd+=("$host")
if [ "$show_nmap" = 1 ]; then
	printf '%s\n' "${nmap_cmd[*]}"
	exit 0
fi

if [ "$full" = 1 ]; then
	if ! command -v nmap >/dev/null; then
		echo "--full needs nmap" >&2
		exit 2
	fi
	found=$("${nmap_cmd[@]}" 2>/dev/null |
		grep -o '[0-9]*/open' | cut -d/ -f1 | tr '\n' ' ')
	for p in $found; do
		has_word "$skip" "$p" && continue
		if has_word "$ports" "$p"; then pass "port $p answers"; else fail "port $p answers but is not expected"; fi
	done
	for p in $ports; do
		has_word "$found" "$p" || fail "port $p does not answer"
	done
else
	for p in $ports; do
		if open_port "$host" "$p"; then pass "port $p answers"; else fail "port $p does not answer"; fi
	done
	declare -A seen=()
	for p in $common $probe_extra; do
		[ -n "${seen[$p]:-}" ] && continue
		seen[$p]=1
		has_word "$ports" "$p" && continue
		has_word "$skip" "$p" && continue
		if open_port "$host" "$p"; then
			fail "port $p answers but is not expected"
		fi
	done
	pass "probed ${#seen[@]} other ports (use --full for all of them)"
fi

# --- The bare IP and other names ---------------------------------------------

# HTTP to the bare IP: no response at all.
code=$(curl -s -o "$work/ip80" -w '%{http_code}' --max-time 10 "http://$urlhost/")
if [ "$code" = 000 ]; then
	pass "http://$host/ gets no response"
else
	fail "http://$host/ answers $code"
	search_forbidden "http://$host/" "$work/ip80"
fi

# HTTPS to the bare IP: no certificate.
if timeout 10 openssl s_client -connect "$urlhost:443" </dev/null >"$work/ip443" 2>&1 &&
	grep -q 'BEGIN CERTIFICATE' "$work/ip443"; then
	fail "https://$host/ (no SNI) presents a certificate:"
	note "$(openssl x509 -noout -subject -ext subjectAltName <"$work/ip443" 2>/dev/null | tr '\n' ' ')"
	search_forbidden "the certificate for the bare IP" "$work/ip443"
else
	pass "https://$host/ (no SNI) presents no certificate"
fi

# HTTPS for a name the site does not serve: no certificate.
other="not-this-site-$RANDOM.invalid"
if timeout 10 openssl s_client -connect "$urlhost:443" -servername "$other" </dev/null >"$work/other443" 2>&1 &&
	grep -q 'BEGIN CERTIFICATE' "$work/other443"; then
	fail "a TLS handshake for $other gets a certificate:"
	note "$(openssl x509 -noout -subject -ext subjectAltName <"$work/other443" 2>/dev/null | tr '\n' ' ')"
	search_forbidden "the certificate for another name" "$work/other443"
else
	pass "a TLS handshake for another name gets no certificate"
fi

# HTTP for a name the site does not serve: no response.
code=$(curl -s -o "$work/other80" -w '%{http_code}' --max-time 10 \
	--resolve "$other:80:$host" "http://$other/")
if [ "$code" = 000 ]; then
	pass "http:// for another name gets no response"
else
	fail "http:// for another name answers $code"
	search_forbidden "http:// for another name" "$work/other80"
fi

# The site's name in SNI, another Host header: refused, with nothing of
# anything else in the answer.
first=${names[0]}
code=$(curl -s -o "$work/mismatch" -w '%{http_code}' --max-time 10 "${cacert[@]+"${cacert[@]}"}" \
	--resolve "$first:443:$host" -H "Host: $other" "https://$first/")
case "$code" in
000 | 421) pass "SNI $first with Host $other is refused ($code)" ;;
*) fail "SNI $first with Host $other answers $code" ;;
esac
search_forbidden "SNI $first with another Host" "$work/mismatch"

# --- The site's own names ------------------------------------------------------

# Every host a header may point to: the site's names and onion addresses.
header_hosts_ok() {
	local file=$1 what=$2 line target h
	while IFS= read -r line; do
		target=$(printf '%s' "$line" | grep -oiE '(https?|wss?)://[^/:" ,;>]+' | sed -E 's#^[a-z]+://##I')
		for h in $target; do
			case "$h" in
			*.onion)
				if [ -z "$onion" ]; then
					fail "$what: a header names the onion $h, and the site's own onion is not known (--onion, or an Onion-Location header)"
				elif [ "$h" != "$onion" ]; then
					fail "$what: a header names another onion, $h"
				fi
				;;
			*) is_site_name "$h" || fail "$what: a header points to $h" ;;
			esac
		done
	done < <(tr -d '\r' <"$file" | grep -iE '^(location|link|alt-svc|onion-location|content-location|refresh|access-control-allow-origin):')
}

# The site's own onion: given, or read from the site's Onion-Location.
if [ -z "$onion" ]; then
	onion=$(curl -s -o /dev/null -D - --max-time 20 "${cacert[@]+"${cacert[@]}"}" \
		--resolve "${names[0]}:443:$host" "https://${names[0]}/" | tr -d '\r' |
		grep -i '^onion-location:' | grep -oiE '://[^/:" ]+\.onion' | head -1 | sed 's#^://##')
	if [ -n "$onion" ]; then
		note "the site's onion, from its Onion-Location: $onion"
	else
		note "the site sends no Onion-Location: any onion in a header fails"
	fi
fi

for name in "${names[@]}"; do
	# HTTP redirects to HTTPS on the same name.
	curl -s -o "$work/redirect-body" -D "$work/redirect" --max-time 10 \
		--resolve "$name:80:$host" "http://$name/" >/dev/null
	location=$(tr -d '\r' <"$work/redirect" | grep -i '^location:' | cut -d' ' -f2-)
	case "$location" in
	"https://$name/"*) pass "http://$name/ redirects to HTTPS" ;;
	*) fail "http://$name/ does not redirect to https://$name/ (Location: ${location:-none})" ;;
	esac
	header_hosts_ok "$work/redirect" "http://$name/"
	search_forbidden "http://$name/ (redirect headers)" "$work/redirect"
	search_forbidden "http://$name/ (redirect body)" "$work/redirect-body"

	# The certificate names only the site.
	if timeout 10 openssl s_client -connect "$urlhost:443" -servername "$name" </dev/null >"$work/cert" 2>&1 &&
		grep -q 'BEGIN CERTIFICATE' "$work/cert"; then
		# Every name in the certificate, DNS or IP address alike.
		sans=$(openssl x509 -noout -ext subjectAltName <"$work/cert" 2>/dev/null |
			grep -oE '(DNS|IP Address):[^, ]+' | sed -E 's/^(DNS|IP Address)://')
		bad=""
		for s in $sans; do
			is_site_name "$s" || bad+=" $s"
		done
		if [ -z "$sans" ]; then
			# No names read: an openssl without -ext, or a certificate with
			# no SANs. Either way the check cannot vouch for it.
			fail "could not read the names in the certificate for $name"
		elif [ -z "$bad" ]; then
			pass "the certificate for $name names only the site (${sans//$'\n'/ })"
		else
			fail "the certificate for $name also names:$bad"
		fi
		search_forbidden "the certificate for $name" "$work/cert"
	else
		fail "https://$name/ presents no certificate"
	fi

	# The pages: 2xx, headers pointing only at the site, nothing forbidden.
	for path in "${paths[@]}"; do
		code=$(curl -s -o "$work/body" -D "$work/headers" -w '%{http_code}' --max-time 20 "${cacert[@]+"${cacert[@]}"}" \
			--compressed --resolve "$name:443:$host" "https://$name$path")
		case "$code" in
		2??) pass "https://$name$path answers $code" ;;
		*) fail "https://$name$path answers $code" ;;
		esac
		header_hosts_ok "$work/headers" "https://$name$path"
		search_forbidden "https://$name$path (headers)" "$work/headers"
		search_forbidden "https://$name$path (body)" "$work/body"
		if grep -qi '^server:' "$work/headers"; then
			note "https://$name$path sends a Server header: $(grep -i '^server:' "$work/headers" | tr -d '\r')"
		fi
	done
done

# --- The MCP endpoint ----------------------------------------------------------

# A call without a token: refused, never answered.
code=$(curl -s -o "$work/mcp" -D "$work/mcp-headers" -w '%{http_code}' --max-time 20 "${cacert[@]+"${cacert[@]}"}" \
	--resolve "$first:443:$host" -H 'content-type: application/json' \
	-H 'accept: application/json, text/event-stream' \
	--data '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check-exposure","version":"1"}}}' \
	"https://$first/mcp/")
case "$code" in
401) pass "https://$first/mcp/ refuses a call without a token (401)" ;;
404) pass "https://$first/mcp/ is not served (404)" ;;
*) fail "https://$first/mcp/ answers a call without a token with $code" ;;
esac
header_hosts_ok "$work/mcp-headers" "https://$first/mcp/"
search_forbidden "https://$first/mcp/ (headers)" "$work/mcp-headers"
search_forbidden "https://$first/mcp/ (body)" "$work/mcp"

echo
if [ "$failures" -eq 0 ]; then
	echo "All checks passed."
else
	echo "$failures check(s) failed."
	exit 1
fi
