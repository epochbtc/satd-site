# Deploying satd-site

How to run the site on a server of your own: the gateway behind Caddy, an
onion service through tor, a second onion service for wallets, and a satd
node beside them. Everything here is
an example to adapt. Host-specific values (names, the onion address, ports)
go in files you write on the host from the examples and keep there.

```text
 clearnet 80/443 ── Caddy ── gateway `listen` ─────┐
                                                   ├── satd JSON-RPC (loopback)
 onion 80 ── tor ── gateway `[onion] listen` ──────┘
             (PROXY line: the circuit's ID)
 wallet onion ── tor ──────────────────────────────── satd Electrum, Esplora (loopback)
             (PROXY line: the circuit's ID)
 P2P ports ────────────────────────────────────────── satd
```

| File | Goes to |
|---|---|
| `systemd/satd-site.service` | `/etc/systemd/system/satd-site.service` |
| `systemd/satd-site.sysusers` | `/etc/sysusers.d/satd-site.conf` |
| `Caddyfile` | `/etc/caddy/Caddyfile` |
| `site.env.example` | `/etc/caddy/satd-site.env`, filled in |
| `systemd/caddy-satd-site.conf` | `/etc/systemd/system/caddy.service.d/satd-site.conf` |
| `torrc` | `/etc/tor/torrc.d/satd-site.conf`, included from `/etc/tor/torrc` |
| `wallet-torrc.sh` | prints `/etc/tor/torrc.d/satd-site-wallet.conf`, included from `/etc/tor/torrc` |
| `firewall/firewalld.sh` or `firewall/nftables.conf` | run, or load, once |
| `check-exposure.sh` | run from another machine after every change |

## What the host shows the world

Only the site. That is the rule every file here keeps, and it matters most
on a host that runs anything else:

- **Ports.** Open 80/tcp, 443/tcp, your SSH port and the node's P2P ports,
  nothing more. Every other listener stays closed: the node's RPC,
  Esplora, Electrum, gRPC, metrics and MCP ports; the gateway's own port;
  Caddy's admin port; databases; anything another application runs. Bind
  each to loopback too, so one firewall mistake does not expose it.
  Docker publishes container ports past firewalld and nftables: publish
  them on `127.0.0.1` only.
- **Names.** Caddy answers for the site's names and nothing else. A
  request for the bare IP address, or for any other name, gets no page and
  no certificate (`Caddyfile` explains how). Never add a catch-all site,
  on-demand TLS or a default certificate, and never proxy anything but the
  gateway (and, when it is deployed, the explorer) through it.
- **What the pages say about the node.** The site states only what you
  choose to state about the node: never its command line, its
  configuration file, its authfile, its token names or what else uses it.
  The gateway already passes on only the fields it names from each answer;
  keep `/about`'s text (`[site]` in `satd-site.toml`) to the settings you
  mean to publish.
- **Logs.** No request log: Caddy logs no requests unless a `log`
  directive asks it to, and the gateway logs no client addresses.

Check all of it from outside, from another machine:

```sh
deploy/check-exposure.sh --ports "80 443 8333" --skip "<your SSH port>" \
    --forbid "<anything else this host runs, by name>" \
    <server IP> example.org www.example.org
```

`--forbid` takes strings that must appear in no answer, header or
certificate. Give it the names of anything else the host serves, at run
time, so they are never written down here. With `nmap` installed, `--full`
probes every TCP port.

## 1. The node

Run the **signed release** of satd. The site needs satd 0.8.0 or later for
the crawl's export and node check permissions (`crawl:export`,
`crawl:check`). Until 0.8.0 is released they exist only on satd's
`master`: build from source to try the site, and switch to the signed
release before the site goes public.

Verify the tarball before installing it, against the minisign keys in
satd's [`SECURITY.md`](https://github.com/epochbtc/satd/blob/master/SECURITY.md):

```sh
V=0.8.0; T=satd-$V-x86_64-unknown-linux-musl.tar.zst
gh release download v$V -R epochbtc/satd -p "$T" -p "$T.minisig" -p "$T.sha256" -p SHA256SUMS
minisign -Vm "$T" -P <primary key from SECURITY.md>      # must say "verified"
sha256sum "$T"; cat "$T.sha256"; grep " $T\$" SHA256SUMS  # all three must match
```

The node flags the site uses, on each network it serves:

| Flag | Why |
|---|---|
| `-crawl=1` | The network survey. See satd's manual, "Network Crawl", before turning it on: the crawl dials on the order of 100,000 addresses a round, so run it from a host whose provider tolerates that. |
| `-crawluacomment=<the site's name>` | So operators can tell the crawler in their logs; `/network/method` names it. |
| `-countryfile=<file>.mmdb` | Country totals for `/network/countries`. DB-IP's free IP-to-Country Lite file is CC BY 4.0: set `[site] country_credit` to credit it. |
| `-crawlexportkeyfile` | Leave the default (`crawlexport.key` in the data directory). The key is created on the first export. It is what keeps node IDs from being turned back into addresses: keep it on the host, out of every backup that leaves it. |
| `-authfile=<file>` and `-rpcauthbearer` | The gateway's tokens, below. |
| `-nap=1`, `-napaggregator=1`, `-napmaxattestations=<n>` | NAP: publishing what visitors submit through `/nap/attest`, and the report. The report counts what the node itself publishes from satd 0.8.1 on. `-napmaxattestations` caps the publisher's store, the backstop under the gateway's hourly ceiling (`[limits] nap_submit_hourly`). |
| `-mcp`, `-mcpport=<port>`, `-mcpauth` | The public MCP endpoint (`/mcp/`). Leave `-mcpbind` at its default, loopback: the gateway is the only client. `-mcpauth` makes the node check the gateway's token, so only `mcp:read`'s tools exist for it. |
| `-eventsgrpcbind=127.0.0.1:<port>`, `-eventsgrpcauth` | The event stream for the SDKs. On loopback: the gateway is the only client. `-eventsgrpcauth` makes the node check the gateway's token. Leave `-eventsregion` unset; the gateway strips it all the same. |
| `-rpcbind=127.0.0.1` | RPC on loopback only. |
| `-electrum=1`, `-electrumproxybind=127.0.0.1:<port>`, `-esploraproxybind=127.0.0.1:<port>`, `-esploraproxyauth=none` | The wallet onion, if you serve one (satd 0.8.1 or later): [below](#the-wallet-onion), with the limits to set. The ordinary Esplora listener always opens (default `127.0.0.1:3000`), and the ordinary Electrum one whenever `-electrumbind` is given: with more than one node on the host, set `-esplorabind` (and any `-electrumbind`) on each to ports of its own. Never `-electrumproxyprotocol=1` or `-esploraproxyprotocol=1` for it: those change every listener of the server. |

## 2. The gateway's tokens

The gateway holds up to seven tokens per network, each with one job. Generate
each and its hash:

```sh
TOKEN=$(openssl rand -hex 32)
printf 'sha256:%s\n' "$(printf %s "$TOKEN" | sha256sum | cut -d' ' -f1)"
```

Put the hashes in the node's authfile (mode `0600`, then `SIGHUP` the
node) and the tokens in `/etc/satd-site/` (below):

```toml
version = 1

# Status and counts: the gateway's poll, and the MCP mint's view of the
# chain, which asks for the last 145 block hashes one after another when the
# gateway starts. Below that the start is slower (a refused call waits and
# is tried again) and the status poll is refused now and then. With the
# JSON-RPC endpoint on, visitors' read calls go out under this token too:
# its rate_limit is the node's backstop above the gateway's own limits.
[[token]]
id = "site-read"
hash = "sha256:<hash>"
capabilities = ["rpc:read"]
rate_limit = "200/s"

# The crawl's keyed export, once an hour. Cannot ask for the raw form,
# stop the node, change its peers or read the crawl's addresses.
[[token]]
id = "site-export"
hash = "sha256:<hash>"
capabilities = ["crawl:export"]
rate_limit = "1/s"

# The node check. The node cannot verify the requester the gateway names,
# so whoever holds this can learn the node ID of any address: keep it on
# this host and treat it like the export key.
[[token]]
id = "site-check"
hash = "sha256:<hash>"
capabilities = ["crawl:check"]
rate_limit = "1/s"

# NAP submissions from /nap/attest: adds visitors' attestations to the
# node's store and nothing else. satd 0.8.0 has no nap:submit and needs
# rpc:write here instead; move to nap:submit as soon as the node has it.
[[token]]
id = "site-nap"
hash = "sha256:<hash>"
capabilities = ["nap:submit"]
rate_limit = "2/s"

# The public MCP endpoint: every visitor's call reaches the node under this
# token, so it holds the read-only tools and nothing else. Its rate_limit is
# the node's backstop above the gateway's own limits.
[[token]]
id = "site-mcp"
hash = "sha256:<hash>"
capabilities = ["mcp:read"]
rate_limit = "20/s"

# Only to let the JSON-RPC endpoint broadcast: sendrawtransaction and
# nothing else. Leave it out and the endpoint refuses to broadcast.
[[token]]
id = "site-broadcast"
hash = "sha256:<hash>"
capabilities = ["rpc:submit"]
rate_limit = "1/s"

# The event stream: every visitor's stream reaches the node under this
# token. Never add rpc:read to it: with rpc:read the node would also stream
# its own health. watch_quota is every visitor's watches together: at least
# 2 x [events] max_streams x max_watches (both listeners). rate_limit must
# stay above twice events_opens_global + events_controls_global (both
# listeners; 14/s at the defaults), or one visitor's burst refuses others.
[[token]]
id = "site-events"
hash = "sha256:<hash>"
capabilities = ["stream:subscribe", "stream:watch"]
watch_quota = 12800
rate_limit = "20/s"
```

The `id`s are the node's names for the tokens; the site never shows them.

## 3. The gateway

Build both halves:

```sh
rustup target add wasm32-unknown-unknown   # once: the browser's MCP token solver
(cd web && npm ci && npm run build)
cargo build --release --locked -p satd-site
```

Install them, with the user, the configuration and the tokens:

```sh
sudo install -m 0755 target/release/satd-site /usr/local/bin/satd-site
sudo mkdir -p /usr/local/share/satd-site && sudo rm -rf /usr/local/share/satd-site/web
sudo cp -r web/build /usr/local/share/satd-site/web
sudo install -D -m 0644 deploy/systemd/satd-site.sysusers /etc/sysusers.d/satd-site.conf   # -D: some distributions ship no /etc/sysusers.d
sudo systemd-sysusers
sudo install -d -o root -g satd-site -m 0750 /etc/satd-site
sudo install -o root -g satd-site -m 0640 satd-site.toml /etc/satd-site/satd-site.toml
# and each token file the same way: one token per file, no newline needed
sudo install -m 0644 deploy/systemd/satd-site.service /etc/systemd/system/
sudo systemctl daemon-reload && sudo systemctl enable --now satd-site
```

In `satd-site.toml` (start from `satd-site.example.toml`):

- `listen` on loopback, at a port nothing else on the host uses; the same
  address goes in `GATEWAY_ADDR` for Caddy.
- `static_dir = "/usr/local/share/satd-site/web"` and
  `data_dir = "/var/lib/satd-site"` (the unit's state directory, the only
  place it can write).
- `trusted_proxies = ["127.0.0.1", "::1"]`: Caddy, on loopback, is the only
  proxy. Nothing else may reach the gateway's port. tor must never point
  at `listen`: there, a loopback peer is believed about `X-Forwarded-For`,
  so an onion visitor could name any address.
- `[onion] listen = "127.0.0.1:8381"`, the port tor's `HiddenServicePort`
  forwards to ([below](#4-the-onion-service)). Leave `[onion] address`
  out: behind this Caddyfile, Caddy sends `Onion-Location` (`SITE_ONION`).
- Each network's `rpc_token_file`, `crawl_export_token_file`,
  `crawl_check_token_file` and `nap_submit_token_file` under
  `/etc/satd-site/`.
- `[[mcp.endpoint]]` for each network that serves the MCP endpoint: the
  node's MCP address (`http://127.0.0.1:<-mcpport>/`) and
  `token_file = "/etc/satd-site/<network>-mcp.token"`.
- `[[rpc.endpoint]]` for each network that serves the JSON-RPC endpoint,
  with `broadcast_token_file = "/etc/satd-site/<network>-broadcast.token"`
  only where it should broadcast ([below](#the-json-rpc-endpoint)).
- `[site] crawler_addresses`: the addresses the crawl dials from, shown on
  `/network/method`.
- `[mcp]`, to mint MCP tokens ([below](#mcp-tokens)).
- `[metrics] listen = "127.0.0.1:<port>"`, if you scrape the traffic
  counters: loopback only, at a port of its own. Nothing proxies or opens
  it: Caddy forwards to `GATEWAY_ADDR` alone, and the firewall lets no
  other port in. Scrape it from this host (or over an SSH tunnel).

The unit runs the gateway as its own user with no capabilities, a
read-only view of the system, and network access to loopback only. If the
node's RPC is on another address, add it with `IPAddressAllow=` rather
than lifting the deny.

### MCP tokens

The mint (`[mcp]` in `satd-site.toml`) needs one secret, the HMAC key its
challenges and tokens are made under. Generate it on the host and keep it
there, readable by the gateway alone:

```sh
sudo sh -c 'umask 027; openssl rand -hex 32 > /etc/satd-site/mcp.key'
sudo chgrp satd-site /etc/satd-site/mcp.key
```

and set `key_file = "/etc/satd-site/mcp.key"`. Replacing the key ends every
token and every challenge at once: the way to revoke them all. A key on
another host would accept these tokens too, so never copy it anywhere.

The mint follows each network's chain with `getblockhash`, which the
status poll's read-only token already allows. It keeps the nonces of
challenges already used in `data_dir/mcp-spent`, at most about a day of
mints; nothing in it names a client.

**The work.** Argon2id, 64 MiB and one pass per hash, and a difficulty of
22,000 hashes on average, measured as follows. Memory-hard work is what
keeps a GPU or a rented fleet from minting much faster than a desktop: at
64 MiB a hash is bound by memory bandwidth, and a graphics card holds a
few hundred such hashes at once at most. 64 MiB is also as much as a
browser tab should be asked for, on a phone too.

Measured on one core of a current high-end desktop processor, while the
machine was busy with other work (so a quiet one may be a little faster),
with `satd-mcp-solve calibrate` and the browser solver, 60 s each:

| Argon2id | Native, one core | ms per hash |
|---|---|---|
| 32 MiB, 1 pass | 78 hashes/s | 12.8 |
| **64 MiB, 1 pass** | **33 to 37 hashes/s** (three runs) | **27 to 31** |
| 128 MiB, 1 pass | 17.6 hashes/s | 57 |
| 64 MiB, 2 passes | 17.8 hashes/s | 56 |

| 64 MiB, 1 pass | ms per hash | Against native |
|---|---|---|
| Native (`satd-mcp-solve`) | 27 to 31 | 1 |
| WebAssembly, Chrome 145 (headless), one worker | 58 | 2.0x slower |
| WebAssembly, Node 22 | 56 | 1.9x slower |

So at 22,000 hashes a mint takes about 10 minutes of one core with the
command-line solver, and about 20 minutes in a browser with one worker,
10 with two (`web/src/lib/mcp.js` uses half the cores, up to four).
Checking a solution costs the gateway one hash: about 30 ms and 64 MiB,
at most `verifiers` at once.

Raise `difficulty` to make tokens dearer, in proportion: twice the
difficulty is twice the average time. A challenge keeps the work it was
issued with. To measure another machine, or other parameters:

```sh
cargo build --release -p satd-site-pow
target/release/satd-mcp-solve calibrate --memory-kib 65536 --iterations 1 --seconds 60
```

A solve's length varies, as with any proof of work: the difficulty is the
average number of hashes, and about one solve in twenty takes three times
as long.

### The MCP endpoint

With `[[mcp.endpoint]]` for a network (above), `/mcp/` (or
`/<network>/mcp/`) is the node's MCP server, read-only, for a minted token.
Every call reaches the node under the `site-mcp` token. The limits are in
`satd-site.toml` (`[limits] mcp_calls`, `mcp_requests`, `mcp_global` and
the `[mcp]` endpoint settings); to switch the endpoint off, remove its
`[[mcp.endpoint]]` and restart the gateway: the page then says the site
serves none, and minting goes on.

Answers stream as the node writes them. The Caddyfile passes `/mcp/` paths
through unbuffered and uncompressed, so a stream of server-sent events is
not held back.

Check it from outside with a token you minted:

```sh
curl -s https://example.org/mcp/ -H "Authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"1"}}}'
```

### The JSON-RPC endpoint

With `[[rpc.endpoint]]` for a network, `POST /rpc` (or `/<network>/rpc`)
passes a fixed list of read-only methods on to the node's JSON-RPC, for a
minted token: the same token as the MCP endpoint's. It is off by default.
It needs `[mcp]` and the network's `rpc_token_file`; read calls reach the
node under the `site-read` token, a broadcast under `site-broadcast`. The
node's JSON-RPC needs `rpcauthbearer=1`, as it does for the other tokens.

```toml
[rpc]

[[rpc.endpoint]]
network = "main"
# Only to broadcast:
# broadcast_token_file = "/etc/satd-site/main-broadcast.token"
```

The limits are in `satd-site.toml` (`[limits] rpc_calls`, `rpc_global`,
`rpc_broadcast`, `rpc_broadcast_global` and the `[rpc]` settings). To switch
it off, remove the network's `[[rpc.endpoint]]` and restart the gateway:
the pages stop showing it. The Caddyfile needs nothing for it.

A broadcast leaves the node as any transaction it relays does; a node
started with `privatebroadcast=1` sends it over Tor or I2P only.

Check it from outside with a token you minted:

```sh
curl -s https://example.org/rpc -H "Authorization: Bearer $TOKEN" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}'
```

### The event stream

With `[[events.endpoint]]` for a network, the gateway serves satd's events
gRPC service (`satd.events.v1.NodeEventStream`) for the SDKs, for a minted
token: the same token as the MCP and JSON-RPC endpoints'. Every stream
reaches the node under the `site-events` token. It is off by default.

```toml
[events]
address = "events.example.org"

[[events.endpoint]]
network = "main"
url = "http://127.0.0.1:<the node's events gRPC port>"
token_file = "/etc/satd-site/main-events.token"
```

gRPC needs HTTP/2 from end to end, and lives at fixed paths, so it gets a
name of its own (`address`); the gateway serves it on its usual `listen`
port, as HTTP/2 without TLS (h2c), beside the pages.

- **Caddy.** Uncomment the event stream's block in the `Caddyfile` and set
  `EVENTS_HOST` in `satd-site.env` to the name. Caddy obtains its
  certificate, speaks HTTP/2 to clients, and passes the stream to the
  gateway as h2c, unbuffered. Add the name to `check-exposure.sh`'s names.
- **A CDN or tunnel in front instead.** The name needs gRPC switched on at
  the CDN, and HTTP/2 from the CDN or its tunnel to the origin. If the
  tunnel can only speak HTTP/2 to an HTTPS origin, point it at Caddy (the
  block above) rather than at the gateway. Long streams with nothing to
  send may be cut by the CDN's idle timeout: the heartbeat category keeps
  them busy, and the SDKs' resilient streams reconnect from their cursor.
- **The onion.** Nothing to add: tor already forwards to the gateway's
  onion listener, which speaks h2c too. Clients use `http://<onion>` with
  the SDKs' insecure-token option (tor encrypts the link): Go through a
  SOCKS dialer (`WithGRPCDialOption`), Rust through a local port forwarded
  to the onion over tor.
- **Size.** Each stream holds one at the node: keep the node's
  `-eventsgrpcmaxsubscriptions` (256 by default) above twice
  `[events] max_streams`, and `site-events`'s `watch_quota` at least twice
  `max_streams` times `max_watches`.

The limits are in `satd-site.toml` (`[limits] events_opens`,
`events_opens_global`, `events_controls`, `events_controls_global` and the
`[events]` settings). To
switch it off, remove the network's `[[events.endpoint]]` and restart the
gateway: the pages stop showing it.

Check it from outside with a token you minted, with `grpcurl` and the
events `.proto` from satd's repository:

```sh
grpcurl -proto events.proto -H "authorization: Bearer $TOKEN" \
  -d '{"categories": 2}' events.example.org:443 satd.events.v1.NodeEventStream/Subscribe
```

## 4. The onion service

tor forwards the onion straight to the gateway's onion listener, with
`HiddenServiceExportCircuitID haproxy`: each connection starts with a PROXY
line naming the circuit it came on, and the gateway limits onion visitors
per circuit, in buckets and ceilings apart from clearnet's (the top-level
README, "The onion listener"). The gateway closes a connection that has no
PROXY line, so `torrc` and `[onion]` go together.

### Make the service's key, on the host

The onion address is the service's ed25519 public key; the secret key is
the only thing that can serve it. Let tor make it on the host, before the
gateway has `[onion]`:

```sh
sudo install -D -m 0644 deploy/torrc /etc/tor/torrc.d/satd-site.conf
grep -q 'torrc.d/satd-site.conf' /etc/tor/torrc ||
  echo '%include /etc/tor/torrc.d/satd-site.conf' | sudo tee -a /etc/tor/torrc
sudo -u debian-tor tor --verify-config -f /etc/tor/torrc   # tor's user: debian-tor, tor or _tor
sudo systemctl reload tor
sudo cat /var/lib/tor/satd-site/hostname   # the address: <56 characters>.onion
```

tor writes `hs_ed25519_secret_key`, `hs_ed25519_public_key` and `hostname`
to `/var/lib/tor/satd-site/` (mode `0700`, owned by tor's user). Until the
gateway listens on `[onion] listen`, the onion answers nothing; that is
fine.

To choose an address with a prefix instead, make the key offline with a
vanity generator (`mkp224o`, for one), copy its three files into
`/var/lib/tor/satd-site/` with tor's user as owner and mode `0600`, and
reload tor.

### Back the key up offline

Whoever holds `hs_ed25519_secret_key` can serve the site's onion address,
and losing it loses the address for good: visitors' bookmarks and every
place it was published point at nothing. So:

- Copy it once, from the host, to offline storage: an encrypted USB drive
  kept apart from the host, or paper (`base64` of the file, 96 bytes).
  For example, on a machine that is not the host:

  ```sh
  ssh <host> 'sudo cat /var/lib/tor/satd-site/hs_ed25519_secret_key' |
    age -p > satd-site-onion.key.age   # then move it offline; keep the passphrase apart
  ```

- Never put it in a backup that leaves the host online, a repository or a
  configuration manager, and never on a second online host: two hosts
  serving one onion split its visitors between them unpredictably.
- To restore, put the file back in `HiddenServiceDir` (owned by tor's user,
  mode `0600`, directory `0700`) and reload tor; tor derives the public key
  and `hostname` from it.
- If the key may have leaked, make a new one (stop tor, move the directory
  aside, start tor), publish the new address, and destroy the old key.

### Then the gateway

Set `[onion] listen` to the address `HiddenServicePort` names
(`127.0.0.1:8381` in `torrc`) and restart the gateway. Set `SITE_ONION` in
`satd-site.env` to the `hostname`, so Caddy's clearnet pages carry
`Onion-Location`, and restart Caddy. (`[onion] address` makes the gateway
send that header itself, for a deployment with no proxy that does; here
Caddy is the one place it is set.)

Check it over tor, from another machine:

```sh
curl -s --socks5-hostname 127.0.0.1:9050 http://<address>.onion/api/v1/networks
curl -sI https://example.org/ | grep -i onion-location
```

### Defences

`torrc` turns on tor's introduction-point rate limits, its proof-of-work
defence (tor 0.4.8 or later; clients solve a puzzle only while the service
is under load, and tor sets the difficulty) and a cap of 64 streams per
circuit. A circuit costs a client little to replace, so these, not the
per-circuit buckets alone, bound how fast an onion client can come back.
A NAP submission over the onion carries a proof-of-work stamp of its own
(`[onion] nap_stamp_difficulty`, with `[mcp]` configured). Its default
(800 expected hashes) was set from native measurement; before launch,
time the attest page's solver in Tor Browser (at Standard, with script on)
and set the difficulty so a stamp takes about 20 to 30 seconds there.

Electrum and Esplora for wallets are not on this service. They have an
onion of their own, next, with its own key and limits.

### The wallet onion

A second onion service, with its own key and address, carries the node's
Electrum and Esplora servers for wallets, and nothing else (plan D24).
tor forwards it straight to the servers on loopback, each connection
starting with a PROXY line that names the client's circuit; the gateway is
not in the path. It is open to wallets: no token, no
account and no proof-of-work stamp, broadcast included (a wallet cannot
solve a stamp). Electrum and Esplora are offered there only, never over
clearnet: their ports stay closed in the firewall and bound to loopback.

Each network the node serves gets an Electrum port and an Esplora port of
its own on the one address. `wallet-torrc.sh` uses the ports wallets
expect unless told otherwise:

| Network | Electrum | Esplora |
|---|---|---|
| main | 50001 | 3000 |
| signet | 60601 | 3003 |
| testnet4 | 40001 | 3004 |
| regtest | 60401 | 3002 |
| testnet5 | set `ELECTRUM_PORT_testnet5` | set `ESPLORA_PORT_testnet5` |

Each forwards, by default, to the same port on `127.0.0.1`, where the
node opens a PROXY listener for it: `-electrumproxybind` and
`-esploraproxybind` at those addresses, or point `ELECTRUM_TARGET_<net>`
and `ESPLORA_TARGET_<net>` at what the node binds. A PROXY listener takes
only connections that start with tor's PROXY line, and sits beside the
node's ordinary Electrum and Esplora listeners, which stay as they are for
whatever else uses them. Give each network's node its own ports, for the
PROXY listeners and the ordinary ones: they must not collide. With
`-electrumproxybind` and no `-electrumbind`, the node opens no ordinary
Electrum listener. The script's header lists every setting.

Make the key on the host, as for the site's onion:

```sh
WALLET_NETWORKS="main signet" deploy/wallet-torrc.sh |
  sudo install -D -m 0644 /dev/stdin /etc/tor/torrc.d/satd-site-wallet.conf
grep -q 'torrc.d/satd-site-wallet.conf' /etc/tor/torrc ||
  echo '%include /etc/tor/torrc.d/satd-site-wallet.conf' | sudo tee -a /etc/tor/torrc
sudo -u debian-tor tor --verify-config -f /etc/tor/torrc
sudo systemctl reload tor
sudo cat /var/lib/tor/satd-site-wallet/hostname   # the wallet onion address
```

Back its `hs_ed25519_secret_key` up offline exactly as the site's
([above](#back-the-key-up-offline)), as a separate file: wallets save the
address in their settings, so losing the key strands them. Never copy it
to another online host, and never give the two services one key.

Then list it on the site: put the address and the same ports in
`satd-site.toml` (`[wallet_onion]`; `wallet-torrc.sh --toml` prints the
block, with `WALLET_ADDRESS` set to the address) and restart the gateway.
The home page's Connect section and `/api` then show the wallet onion
address and each network's Electrum and Esplora addresses. Check it over
tor, from another machine:

```sh
curl -s --socks5-hostname 127.0.0.1:9050 http://<wallet address>.onion:3000/blocks/tip/height
```

#### Its limits

The gateway's limits do not reach the wallet onion. What bounds it is tor
and the node. The node needs satd 0.8.1 or later, with a PROXY listener at
each target (`-electrumproxybind`, `-esploraproxybind`): it reads the PROXY
line tor sends and holds each circuit to limits of its own, at the PROXY
defaults below. tor sends the line to every port of the service, so every
target must be one. `-esploraproxyauth=none` serves the Esplora PROXY
listener without credentials, since wallets send none, while the node's
ordinary Esplora listener keeps its `-esploraauth`. Do not use
`-electrumproxyprotocol=1` or `-esploraproxyprotocol=1` for this: they make
every listener of the server want the PROXY line, which cuts off any other
client of the node on the same host. A node older than 0.8.1 has no PROXY
listener: generate the file with `WALLET_CIRCUIT_ID=0`, point the targets
at its ordinary listeners, and the per-client rows below do not apply.

Order matters, because tor and the node must agree on the line. To turn it
on: upgrade each node the wallet onion serves to 0.8.1 or later, restart it
with its PROXY listeners, then generate the file (the default) and reload
tor. Until tor reloads, wallets cannot connect: keep the gap short. To go
back to an older node, generate the file with `WALLET_CIRCUIT_ID=0` and the
targets at its ordinary listeners and reload tor first, then downgrade. The
script reminds you of this on stderr each time it writes a file that sends
the line.

- **tor**, in the generated file: introduction rate limits, the
  proof-of-work defence (as the site's onion), and at most 16 streams a
  circuit (`WALLET_MAX_STREAMS`), closing a circuit that asks for more. A
  wallet holds one Electrum connection, or a few Esplora requests at once.
- **The node's own caps** on its Electrum and Esplora servers, per
  circuit and in total. Each tor circuit is its own client, and a client
  can open new circuits cheaply, so the totals are the real ceiling and
  the per-circuit limits keep one circuit from taking all of them. The
  totals are the server's, shared by its PROXY and ordinary listeners: a
  node whose ordinary listeners serve other clients needs totals that
  leave room for them. Starting values for a public wallet onion, per
  network, to check in the load test:

| Flag | Default | For a public wallet onion |
|---|---|---|
| `-txindex=1`, `-addressindex=1` | | Needed by both servers; the node cannot be pruned. |
| `-electrummaxconns` | 64 | Keep 64: the one Electrum connection cap that holds here. |
| `-electrumproxybind`, `-esploraproxybind` | none | The onion's targets, on loopback: the node keys its per-client limits there on the circuit tor names. |
| `-electrummaxconnsperip` | 12 | 4: Electrum connections per circuit. A wallet holds one. The ordinary listeners count it per address, as before. |
| `-electrumratelimit` | 100/s on a PROXY listener | Keep: requests per circuit, each batch element counted, with a 20 s burst for a first sync. |
| `-electrummaxsubsperclient` | 10000 on a PROXY listener | 2500, as `-electrummaxsubsperconn`. |
| `-electrummaxsubsperconn` | 10000 | 2500. The node's subscriptions for everyone (`-addrindexsubscriptions`, 50000) fill at 5 connections at the default; at 2500, at 20. A wallet with thousands of addresses needs more: raise both together. |
| `-electrummaxbatchrequests`, `-electrummaxreplybytes` | 345, 16 MiB | Keep: wallets need them, and they bound one line's work. |
| `-electrumrequesttimeout`, `-electrumidletimeout` | 30 s, 600 s | Keep. |
| `-esploramaxconns` | 256 | 64: Esplora requests in flight, for everyone. |
| `-esploramaxsockets` | 1024 | 256: open Esplora sockets, idle ones included. |
| `-esplorasseconns` | as `-esploramaxconns` | 16: open SSE streams. |
| `-esploraratelimit`, `-esploramaxinflightperclient`, `-esploramaxsseperclient` | 50/s, 16, 8 on a PROXY listener | Keep: per circuit. |
| `-broadcastratelimit`, `-broadcastratelimittotal` | 30, 300 a minute | Keep: transactions broadcast per circuit and in total, Electrum and Esplora together. Refused and malformed broadcasts count. |
| `-esploraproxyauth` | `inherit` | `none`: wallets send no credentials. The ordinary listener keeps `-esploraauth` and `-esploraauthbearer`. |
| `-esploracors`, `-esploraprefix` | none, `/` | Keep: the pages give Esplora at the root. Both listeners share them. |
| `-privatebroadcast=1` | off | Optional: wallets' transactions leave over short-lived Tor connections instead of from the node's own peers. It applies to every transaction the node is handed (RPC, MCP) too. |

What the limits do not stop: a client that opens many circuits gets each
one's allowance, up to the totals, so a determined client can still crowd
other wallets off the wallet onion; tor's proof-of-work defence and
introduction limits are what make many circuits costly. Broadcast stays on
whenever the servers are and cannot be turned off alone.
The site's own onion and clearnet do not share its slots: they go through
the gateway, to the node's JSON-RPC, MCP and events servers.

## 5. Caddy

Install Caddy 2 from your distribution or caddyserver.com, then:

```sh
sudo install -m 0644 deploy/Caddyfile /etc/caddy/Caddyfile
sudo install -m 0640 -g caddy site.env /etc/caddy/satd-site.env   # filled in from site.env.example
sudo install -D -m 0644 deploy/systemd/caddy-satd-site.conf /etc/systemd/system/caddy.service.d/satd-site.conf
sudo systemctl daemon-reload && sudo systemctl restart caddy
```

Point the site's names at the server (A and AAAA records) before Caddy
starts, so it can obtain the certificates. Caddy sends the security
headers the gateway does not, `Onion-Location` on clearnet pages, and
replaces any `X-Forwarded-For` a client sends with the client's real
address.

## 6. The firewall

With firewalld:

```sh
SSH_PORT=<port> P2P_PORTS="8333 38333" deploy/firewall/firewalld.sh          # shows the commands
SSH_PORT=<port> P2P_PORTS="8333 38333" sudo -E deploy/firewall/firewalld.sh --apply
```

It opens HTTP, HTTPS, SSH and the P2P ports and lists what else the zone
allows, for you to remove: it never removes a rule itself, so it cannot
lock you out. On a host with neither firewalld nor Docker,
`firewall/nftables.conf` is a whole ruleset to the same effect.

Then run `check-exposure.sh` from another machine (above).
