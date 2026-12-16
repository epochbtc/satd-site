# satd-site

The public face of a [satd](https://github.com/epochbtc/satd) node: a small
gateway and a web frontend that show what the node knows, using nothing but
the node's own public surfaces.

- **Network survey**: the reachable Bitcoin network as satd's crawl counts
  it, with the BIP 324 transport split and implementations told apart by
  behaviour. No clearnet address is ever published.
- **Node attestation (NAP)**: what coin holders have signed, weighted by the
  coins behind each statement.
- **MCP**: a read-only MCP endpoint for agents.
- **JSON-RPC**: a fixed list of the node's read-only methods, for the same
  token.
- **Event stream**: satd's gRPC events (blocks, the mempool, watched
  scripts) for its Rust and Go SDKs, for the same token.

It runs beside a stock satd and talks to it over JSON-RPC and Esplora. The
gateway holds the node's credentials, calls a fixed allowlist of methods,
serves pages from a cache, and rate limits everything else. Anyone can run
it against their own node.

**Status:** in use. `deploy/` holds the kit for running it on your own host.

## Run it

```sh
(cd web && npm ci && npm run build)        # the pages, into web/build
cp satd-site.example.toml satd-site.toml   # point it at your node; set static_dir
cargo run -p satd-site -- --config satd-site.toml
```

Then open <http://127.0.0.1:8080/>. `--check` validates the configuration
(and the built pages) and exits. The status poll calls only read-only node
methods, so give it a read-only credential. The crawl's history needs one
more, of its own (below).

The frontend needs Node 22.17 or later (`web/.nvmrc`). The gateway reads
the built pages once, at startup: restart it after every frontend build.

| Route | Answers |
|---|---|
| `GET /healthz` | 200 while the process runs |
| `GET /readyz` | 200 when every network's snapshot is fresh, else 503 |
| `GET /api/v1/networks` | the networks served |
| `GET /api/v1/{network}/status` | the node's tip, version, peers and uptime |
| `GET /api/v1/{network}/network` | the crawl's counts: reachable nodes, transport, implementations |
| `GET /api/v1/{network}/network/history` | the same counts for each kept hourly export, oldest first |
| `GET /api/v1/{network}/network/breakdown` | the latest kept export's breakdown: implementations by confidence, claims, user agents, transport per network, autonomous systems |
| `GET /api/v1/{network}/network/snapshots` | the kept exports, newest first, as Bitnodes lists its snapshots |
| `GET /api/v1/{network}/network/snapshots/{timestamp}` | one kept export, in Bitnodes' snapshot shape; gzip-encoded when the client accepts it |
| `GET /api/v1/{network}/network/nodes` | one page (100) of the newest kept export's nodes, by ID, filtered by `network`, `ua`, `height`, `services`, `transport`, `implementation`, `asn`, `seen`; `page` |
| `GET /api/v1/{network}/network/nodes/{id}` | one node by its ID (an onion by its address), and its history across the kept exports |
| `GET /api/v1/{network}/mcp/challenge` | a proof-of-work challenge for an MCP token ([below](#mcp-tokens)) |
| `POST /api/v1/{network}/mcp/token` | an MCP token, for a challenge and a counter that solves it |
| `GET /api/v1/{network}/nap/stamp` | over the onion: a proof-of-work challenge for a NAP submission's stamp ([below](#nap-submission)) |
| `GET /api/v1/{network}/mcp/tools` | whether the network's MCP endpoint is served, its path, and the tools the node offers it |
| `GET /api/v1/{network}/rpc` | whether the network's JSON-RPC endpoint is served, its path, its methods and its size limits ([below](#the-json-rpc-endpoint)) |
| `GET /api/v1/{network}/events` | whether the network's event stream is served from this listener, its address, its address over the onion (`onion_url`), and its caps ([below](#the-event-stream)) |
| `GET /api/v1/{network}/wallet` | whether the wallet onion serves the network, and its Electrum and Esplora addresses ([below](#the-wallet-onion)) |
| `/satd.events.v1.NodeEventStream/Subscribe`, `/Watch` (gRPC, HTTP/2) | the event stream for the SDKs, for a token, on a name of its own ([below](#the-event-stream)) |
| `/mcp/`, `/signet/mcp/`, ... (`POST`, `GET`, `DELETE`) | the public MCP endpoint, for a token ([below](#the-mcp-endpoint)) |
| `GET /api/v1/{network}/nap` | NAP's report as `/nap` draws it: the heaviest 100 keys with their heaviest 5 values (weight, coins, share, coverage), the rest counted, the counts of attestations, and the reachable nodes serving NAP |
| `GET /api/v1/{network}/nap/keys` | every key kept of the report, heaviest first, with its weights and how many values it has |
| `GET /api/v1/{network}/nap/keys/{key}` | one key of the report, each value broken down by coin value, anchor age, coin age and script type, with its concentration; 404, with the report's state, for a key it does not have |
| `GET /`, `/about`, `/network`, `/network/software`, `/network/transport`, `/network/networks`, `/network/countries`, `/network/nodes`, `/network/nodes/{id}`, `/network/check`, `/network/method`, `/network/archive`, `/network/api`, `/nap`, `/nap/{key}`, `/nap/attest`, `/mcp`, `/api` | mainnet's pages; `/signet`, `/signet/network` and so on for the others |
| `POST /network/check`, `/signet/network/check`, ... | the node check: the check page with the node's answer |

The network pages need a satd node of 0.8 or later running its crawl
(`-crawl=1`); the gateway asks it for `getcrawlinfo` once a minute. A node
without the crawl is shown as such, and the other pages work as before. The
crawl's addresses never reach the gateway: `getcrawlinfo` carries counts
only, and the gateway passes on only the counts it names.

### The crawl's history

With `data_dir` and a network's `crawl_export_token_file` set, the gateway
takes the crawl's keyed export (`dumpcrawlsnapshot`, with no parameters)
once an hour, keeps it under `data_dir/<network>/exports/` and serves the
counts of each kept export, drawn on `/network` as charts beside the
tables. It keeps what the node keeps of its own snapshots: every export of
the last 7 days, then the first of each UTC day, back to 90 days.

- **Keyed only.** A keyed export lists a clearnet node by an HMAC of its
  address under a key only the node holds. The gateway never asks for the
  raw form, and refuses an export whole if it is not marked keyed, if any
  node is listed by anything but a node ID or an onion, or if any node has
  a hostname or location field: a raw export is never kept or served. What
  it keeps is copied field by field.
- **Its own token.** On satd 0.8.0 and later, give the token the
  `crawl:export` permission and nothing else: it takes the keyed export
  only, and cannot stop the node, change its peers, read the crawl's
  addresses or ask for the raw export. Give it a `rate_limit` in the
  node's auth file too (`"1/s"` is far above an hourly gateway's need),
  since each export builds the whole reachable set. A satd before 0.8.0
  gives the export only to `rpc:write`, which could also stop the node.
  Either way the token is a credential of its own, used for that one call
  by a client that can make no other; the status poll keeps its read-only
  one. Keep the token file readable by the gateway alone. When the node
  refuses the token, the gateway's log says what the token lacks.
- **The breakdown.** From the newest kept export the gateway also counts
  what `getcrawlinfo` does not give: each implementation by confidence,
  what nodes claim against what they do, user agents, the transport per
  network and autonomous systems. User agents are given as name and version
  only (a comment in parentheses is dropped), and one on fewer nodes than
  the export's minimum count is folded into "other", as the export folds an
  autonomous system. `/network/software`, `/network/transport` and
  `/network/networks` show it.
- **The archive.** Every kept export can be downloaded, in the shape
  Bitnodes publishes its snapshots in, so a tool that reads those reads
  these: `/network/archive` lists them and `/network/api` lists every
  endpoint. A download is read back and checked again before it is sent,
  so only an export that passes the check is ever served, and it is
  charged to a stricter limit of its own (`[limits] download`), with a
  ceiling for all clients together (`download_global`).
- **The node explorer.** `/network/nodes` lists the newest kept export's
  nodes, one row each by its ID, never an address, with a filter on each
  column; `/network/nodes/{id}` shows one node and its history. The
  history is an index kept as each export is kept (`nodes.json.gz`, built
  again from the kept exports if it is lost), not a scan per request:
  about 30 MB a network for 20,000 nodes and a heavy churn over the 90
  days. A node is looked up only by the name an export lists it under, so
  nothing here turns an address into an ID.
- **Countries.** `/network/countries` shows the reachable nodes per
  country from `getcrawlinfo`, when the node has a country file
  (`-countryfile`): totals only, every country under the node's minimum
  folded into one row, and no node given a country anywhere. With script, a
  map shades each country by its count; its outlines (Natural Earth's
  1:110m countries, public domain, as world-atlas redistributes them) are
  one file under `web/static`, fetched by that page alone. Credit the
  country file's source with `[site] country_credit` if its licence asks.
- **Without it**, `/network` shows the counts now and no history, and the
  detail pages show what `getcrawlinfo` gives and say the rest needs the
  export.

Each `/api/` request and each page is charged to its client: an IPv4
address or an IPv6 /64 (scripts, styles and images are not). Over the limit the answer is 429 with `Retry-After`. Requests are
answered from a snapshot the gateway refreshes on a timer and never reach
the node; when the node is down the last snapshot is served, marked
`stale`.

### Node attestations

`/nap` shows the node's NAP report: what coin holders have signed with the
keys of their coins, each statement weighted by its coin. It needs a satd
node that aggregates (`-napaggregator=1`); the gateway asks it for
`getnapreport` on each new tip, and once a minute in between while
collection changes the set. A node without the report, or without the
aggregator, is shown as such, and an empty report reads as an explanation.

- **The report only.** `getnapreport` carries weights and counts per key
  and value, never an outpoint or a peer address, and the gateway passes
  on only the fields it names. `listnapaggregate`, which lists every
  attestation with the peer it came from, is not called, and no method
  that removes, exports or replays attestations is on the allowlist.
- **Bounded.** The heaviest 1,000 keys of a report are kept, each with its
  heaviest 200 values; the rest are counted. The overview shows the
  heaviest 100 keys with 5 values each, and its JSON is the same summary,
  serialized once per report; each key's page
  (`/nap/{key}`, the key one escaped path segment) all of its values,
  breaking down the heaviest 20.
- **Nodes serving NAP** are counted from the crawl's latest kept export:
  the reachable nodes that set the NAP service flag (bit 30). Without the
  export there is no count. `/network/nodes?services=nap` lists them.
- `/nap/attest` is the form that publishes an attestation through the
  site's node ([below](#nap-submission)), with a guide to building and
  signing one.

### NAP submission

`/nap/attest` takes a signed attestation, the message
`createnapattestation` wrote and its signature, and with a network's
`nap_submit_token_file` set hands it to the node as
`submitnapattestation message signature`. `POST
/api/v1/{network}/nap/submit` takes the same as JSON. Without the token
the page says the site takes none on that network.

- **The token.** Give it `nap:submit` and nothing else, with a
  `rate_limit`; satd 0.8.0, which has no `nap:submit`, needs `rpc:write`.
  The gateway sends it with that one call only. `removenapattestation` is
  never on the allowlist: the site cannot take back what it published.
- **Checked first.** The message must be the five lines in order, printable
  ASCII, at most 1,024 bytes; the signature base64 or hex, at most 32 KiB;
  the body at most 128 KiB. A form's CRLF line breaks are sent as the LF
  the message was signed with. Anything else is refused without a node
  call or a charge to any limit.
- **Limits.** `[limits] nap_submit` per client on every network together
  (2 an hour by default), then per network `nap_submit_global` for what
  reaches the node and `nap_submit_hourly`, a ceiling on new attestations
  the node takes from the site: charged before the call, given back when
  the node refuses one or replaces one it held. Over any, 429 with
  `Retry-After`. The node's `napmaxattestations` and its 32 keys per coin
  are the backstop; `getnapreport` says nothing of the publisher's store,
  so the ceiling is a configured rate.
- **Answers.** The node's refusal is read for its rule (`signature`,
  `coin_missing`, `stale`, `store_full`, ...) and shown as a sentence;
  what it took is projected field by field. Attestations are public, and
  the page says so above the form.
- **A stamp over the onion.** A circuit costs nothing to replace, so on
  the onion listener each submission also carries a proof-of-work stamp
  (plan D22): the mint's challenge format and Argon2id work ([MCP
  tokens](#mcp-tokens)), at the mint's memory and iterations, to `[onion]
  nap_stamp_difficulty` expected hashes (800 by default: about 23 seconds
  of one core natively, at 29 ms a hash). The challenge is under a MAC
  prefix of its own, so it never mints a token, nor a token's challenge
  stamps a submission. It is bound to the tip, good for 144 blocks, and
  spent in the mint's spent table once its work checks, just before the
  node is asked: one submission per stamp. `GET
  /api/v1/{network}/nap/stamp` answers a challenge; the stamp is what
  `satd-mcp-solve` prints for it, `{"challenge": "...", "counter": N}`,
  sent as the API's `stamp` (that object, or the line as a string) or the
  form's `stamp` field. With script on the page earns it in web workers
  and shows progress. With script off (Tor Browser at Safest) the page
  carries a fresh challenge and the one-line command that solves it, and
  the visitor pastes the printed line into the form. A stamp's free checks
  (the MAC, the network, the block, unspent) come before any limit is
  charged; its hash, after the visitor's bucket and `nap_submit_global`
  are charged, at most `[mcp] verifiers` at once. Without `[mcp]` the
  onion side takes no submissions. Clearnet needs no stamp. The difficulty
  must be measured in Tor Browser before launch.
- **Nothing kept.** The gateway logs nothing of a submission at any level.
  The answer is sent `Cache-Control: private, no-store`; a refused form
  comes back filled so the visitor can mend it. The form is a plain
  `POST`, so it works with script off; with script on it goes to the API
  and the answer is shown in place. One sent from another site's page is
  refused, as the node check's is, and the API takes JSON only.
- **The site's own report** counts what the node publishes as well as
  what it collects from other publishers, so an attestation published
  through the site is in `/nap` by the next block. That needs satd 0.8.1
  or later: an older node's report counts only what it collects from
  other publishers.

### The node check

`/network/check` answers "is my node counted?". A visitor gives an
address; with a network's `crawl_check_token_file` set, the gateway asks
the node `checkcrawlnode address requester` and shows the answer. The
requester is the visitor's own address as the gateway sees it: the
socket's peer, or the `X-Forwarded-For` entry a trusted proxy added
(`trusted_proxies`), never a header the visitor can set. The node shows
its crawl record of an address, and its ID, only when the requester is
that address's IP; anyone else, and any onion, gets a live dial and
nothing from the crawl. So nobody can turn someone else's address into an
ID through the form.

- **The token.** Give it the `crawl:check` permission and nothing else
  (satd 0.8.0 and later), with a `rate_limit`. The node cannot verify the
  requester, so whoever holds the token can name any IP as one: it is as
  sensitive as the node's export key and stays on the gateway's host.
- **Limits.** The node allows one check of an IP (or onion) every ten
  minutes, any port, and four at once; the gateway adds `[limits] check`
  per client on top of the request limit.
- **Nothing kept.** The address is shown back in the page that answers
  the form, sent `Cache-Control: private, no-store`, and nowhere else: the
  gateway logs nothing of a check at any level, and the node logs no
  address for one. The form is a plain `POST`, so it works with script
  off; one sent from another site's page is refused (by its
  `Sec-Fetch-Site`, or, from a browser too old to send that, by an
  `Origin` that is not this host).

### MCP tokens

The MCP endpoint ([below](#the-mcp-endpoint)) is open to anyone, read-only, and needs
a token, which takes about ten minutes of one desktop core to mint. The
proof of work is the one limit that works the same over clearnet and
onion, where there is no address to count by.

1. `GET /api/v1/{network}/mcp/challenge` answers a challenge: a random
   nonce, the network's tip height and hash, and the work asked for, under
   the gateway's HMAC key (`[mcp] key_file`), so the gateway keeps nothing
   per challenge. The tip's hash cannot be known in advance, so work cannot
   be done ahead and stockpiled.

   ```json
   {"network": "main", "challenge": "AQRtYWlu...", "height": 925000,
    "block_hash": "00000000...", "algorithm": "argon2id", "memory_kib": 65536,
    "iterations": 1, "difficulty": 22000, "valid_through_height": 925144,
    "token_blocks": 4320}
   ```

2. The client finds a counter whose Argon2id hash over the challenge meets
   the difficulty: `difficulty` is the expected number of hashes. The
   format and the work are specified in `pow/src/lib.rs`; Argon2id is
   memory-hard, so a GPU or a rented fleet gains far less than with a plain
   hash. Two solvers ship here, both built from that code:
   - `satd-mcp-solve` (`cargo build --release -p satd-site-pow`), for an
     agent or a script. It makes no request of its own:

     ```sh
     curl -s https://SITE/api/v1/main/mcp/challenge | satd-mcp-solve \
       | curl -s -H 'content-type: application/json' --data-binary @- \
           https://SITE/api/v1/main/mcp/token
     ```

   - the browser's: `web/static/mcp-solver/` (a web worker running the
     solver's WebAssembly build) and `web/src/lib/mcp.js`, which the `/mcp`
     page drives.

3. `POST /api/v1/{network}/mcp/token` with `{"challenge": "...", "counter":
   N}` answers a token when the challenge was made here for this network,
   its block is still on the best chain and at most 144 blocks (about a
   day) below the tip, it has not been used before, and the counter does
   the work:

   ```json
   {"network": "main", "token": "satdmcp1_...", "issued_height": 925000,
    "expiry_height": 929320, "blocks_left": 4318, "difficulty": 22000}
   ```

   A refusal is `{"error": "<message>", "reason": "<code>"}`, the code one
   of `malformed`, `unknown_challenge`, `other_network`, `stale`,
   `not_best_chain`, `spent`, `no_work`, `cross_site`, `unavailable`,
   `busy`, `minted` (429, with `Retry-After`: this client has had its
   token for the hour) or `not_offered`.

- **A token** is a random ID, its network and its expiry height, under the
  same key: stateless to check, naming no person and no address. It is
  valid for 4,320 blocks (about 30 days) from its challenge's height,
  counted on its own network's chain; no clock is involved. A refusal says
  the expiry height. Replacing the key ends every challenge and every
  token at once.
- **What is kept**: the nonces of challenges already traded for a token,
  until their blocks are too far below the tip to be accepted, in
  `data_dir/mcp-spent`, synced to disk before the token is issued, so a
  restart or a crash does not let a solution be used twice; and each
  network's highest tip, in `data_dir/mcp-highest`, so a restart while a
  reorg holds the tip lower measures from the higher one. `[mcp]`
  therefore needs `data_dir`. Nothing names a client, and no challenge, solution or token is
  logged.
- **Limits**: each endpoint has its own bucket per client and one for
  everyone (`[limits] mcp_challenge`, `mcp_token` and their `_global`),
  charged as well as the API's own: a challenge once the mint can issue
  one, a token request once its free checks pass, so retrying through an
  outage costs nothing. A client mints one token an hour
  (`[limits] mcp_mint`, on every network together): charged only for a
  token issued, and once it is spent the challenge is refused too, so no
  one does the work only to be turned away. Checking a solution costs the gateway
  one Argon2id hash with its memory, so at most `[mcp] verifiers` run at
  once; past that the answer is 503 with `Retry-After`.
- **Difficulty**: `[mcp] memory_kib`, `iterations` and `difficulty`.
  The defaults, and how they were measured, are in
  [`deploy/README.md`](deploy/README.md#mcp-tokens). Raise `difficulty`
  to make tokens dearer; a challenge already issued keeps its own.

### The MCP endpoint

`/mcp/` (mainnet) and `/signet/mcp/` and so on are the node's MCP server,
read-only, for a token: the `/mcp` page beside each explains it, mints a
token in the browser and prints the client configuration. `/mcp` without
the slash reaches the endpoint too for anything but a page view (a `POST`,
or a request with `Authorization`), and a browser following a link to
`/mcp/` is sent to the page.

- **Transport.** satd serves MCP's streamable HTTP, and the endpoint passes
  it on unchanged: `POST` a message and read the answer as it streams
  (JSON or server-sent events), `GET` the session's stream, `DELETE` to end
  the session, with `Mcp-Session-Id`, `MCP-Protocol-Version` and the other
  `Mcp-*` headers both ways. Both the session-based form and the stateless
  one pass.
- **Authorisation.** `Authorization: Bearer <token>`. The token is checked
  (the MAC, the network, the expiry height) and the request forwarded under
  the gateway's own node token (`[[mcp.endpoint]] token_file`), which holds
  `mcp:read` only. The node never sees a visitor's token, address or any
  header but the transport's own (`Content-Type`, `Accept`,
  `Last-Event-ID`, `Mcp-*`). Withheld tools are the node's business: they
  are invisible to `mcp:read`.
- **Refusals** are JSON-RPC errors with an HTTP status: `error.message` for
  people (with the token's expiry height and blocks left where it has
  one), `error.data.reason` for programs, and `Retry-After` where waiting
  helps.

  | Status | `reason` | When |
  |---|---|---|
  | 400 | `malformed`, `batch` | not one JSON-RPC message as JSON; a batch (satd's server takes one message per request) |
  | 401 | `no_token`, `malformed`, `unknown`, `expired` | no token, not this site's, or past its expiry height |
  | 403 | `other_network` | a token minted for another network |
  | 403 | `dropped` | a token that kept going over its limits |
  | 404 | `no_session` | an `Mcp-Session-Id` this token does not hold (ended, idle, or another token's) |
  | 404 | `not_offered` | no endpoint for this network |
  | 409 | `session_open` | a second `initialize` while the token's session is live |
  | 413 | `too_large` | a request over `[mcp] max_request_bytes` |
  | 429 | `rate_limited`, `in_flight` | over the token's own limits |
  | 429 | `busy` | over the limit for every token together |
  | 502, 503 | `unavailable`, `busy` | the node is not answering, or too many streams are open |

- **Limits, per token** (keyed by the token's random ID, in memory):
  `[limits] mcp_calls` for tool calls (30 a minute to start), `mcp_requests`
  for everything else, `[mcp] in_flight` requests at the node at once, and
  one session at a time. A session is live while a request of it is at
  the node (an open stream among them) and for `[mcp] session_idle_secs`
  after the last one; after that the
  gateway ends it at the node and the token may open another. A token
  refused for its limits `[mcp] drop_after` times within an hour is dropped
  until it expires, and must be minted again (a restart forgets drops).
  Above all tokens, `[limits] mcp_global` and `[mcp] max_streams`.
  A refusal of the token's own making (`no_session`, `session_open`,
  `in_flight`, `malformed`, `batch`, `too_large`) keeps the charge of the
  request it refuses, so refusals cost what requests cost and lead to
  `rate_limited` and its strikes; one that is the site's doing (everyone's
  bucket, the stream cap, the table of tokens full, the node unavailable)
  gives it back. A refusal no token's buckets can pay for (no token, not
  one of the site's, a dropped token) costs the client's `[limits] page`
  bucket instead.
- **What is kept.** Per token in use: its counters and its session's ID,
  forgotten an hour after it goes quiet. No token, session ID, message or
  client address is logged.
- **The tool list** on the page comes from the node: the gateway opens a
  session of its own at startup and hourly, asks `tools/list`, and serves
  the names and descriptions at `/api/v1/{network}/mcp/tools`.

`cargo test` runs the endpoint against a stand-in MCP server; with
`SATD_SITE_SATD=/path/to/satd` (0.8.0 or later) it also runs it through a
real regtest node.

### The JSON-RPC endpoint

`POST /rpc` (mainnet) and `/signet/rpc` and so on pass a fixed list of the
node's JSON-RPC methods on to it, for the token the mint issues: one token
opens the MCP endpoint and this one. It is off unless `[rpc]` has an
`[[rpc.endpoint]]` for the network, and it needs `[mcp]` (the mint) and the
network's `rpc_token_file`.

```sh
curl -s https://SITE/signet/rpc -H "Authorization: Bearer $TOKEN" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getblockcount","params":[]}'
```

- **The list** is `METHODS` in `gateway/src/rpc.rs`, pinned by a test, and
  nothing else is ever sent to the node:

  | | |
  |---|---|
  | Chain and blocks | `getbestblockhash`, `getblockchaininfo`, `getblockcount`, `getblockhash`, `getblockheader`, `getblock` (verbosity 0 or 1), `getblockfilter`, `getblockstats`, `getchaintxstats` (a window of at most 4,320 blocks), `getdifficulty` |
  | Transactions and coins | `getrawtransaction` (verbosity 0 or 1), `gettxout`, `gettxoutproof` (at most 25 txids, with their block's hash), `verifytxoutproof`, `gettxspendingprevout` (at most 25 outpoints) |
  | Mempool and fees | `getmempoolinfo`, `getrawmempool`, `getmempoolentry` (one txid), `getmempoolancestors`, `getmempooldescendants` (none of them verbose), `estimatesmartfee` |
  | Decode and validate | `decoderawtransaction`, `decodescript`, `decodepsbt`, `validateaddress`, `verifymessage`, `testmempoolaccept` (one transaction) |
  | Broadcast | `sendrawtransaction` (the transaction alone), only with a `broadcast_token_file` |

  Not on it, and never to be: anything that describes the node's machine,
  its setup or its peers (`getnetworkinfo`, `getpeerinfo`,
  `getnodeaddresses`, `getconnectioncount`, `getmemoryinfo`, `getrpcinfo`,
  `getindexinfo`, `getchaintips`, `uptime`, ...), scans and other dear calls
  (`scantxoutset`, `gettxoutsetinfo`, `getblocktemplate`), anything that
  takes a key, and anything that changes the node. The heavy forms of the
  listed methods are refused rather than priced, so every call costs the
  same. Parameters are positional only, and no more of them than the list
  takes: an option a method grows later is not reachable until it is added
  here.
- **Results** pass through as the node wrote them, numbers untouched, but
  for the fields that describe the node or what was submitted to it:
  `getblockchaininfo` loses `warnings`, `size_on_disk`,
  `automatic_pruning` and `prune_target_size`; `getmempoolinfo` loses
  `unbroadcastcount`; `getmempoolentry` loses `unbroadcast`; and a
  `testmempoolaccept` verdict that names one of the node's policy rules is
  cut to `txn-policy-quarantined`.
- **Errors** from the node keep their code. The message is the node's only
  for the codes that judge the caller's input (-3, -5, -8, -22, -25, -26,
  -27, -32602), and only when it is short and names no file; any other is
  a fixed text. An internal error's text never passes.
- **Authorisation.** `Authorization: Bearer <token>`, checked as the MCP
  endpoint checks it. Calls go to the network's `rpc_url` under its
  `rpc_token_file` (a token with `rpc:read`; a cookie is refused at
  startup, since it is the operator's credential). A broadcast goes under
  `[[rpc.endpoint]] broadcast_token_file`, a token with `rpc:submit` alone;
  without one, `sendrawtransaction` is answered with `no_broadcast` and the
  node is not asked. The node sees the method and its parameters: no
  token, header or address of the visitor's.
- **Shape.** JSON-RPC 2.0, or the older shape (`result` and `error` both)
  for a call without `"jsonrpc": "2.0"`. A batch is an array of up to
  `[rpc] max_batch` calls (10), answered in order. A call's own failure
  (off the list, bad parameters, the node's error) is an error object in a
  `200`; a refusal of the whole request has an HTTP status, with
  `error.data.reason` and `Retry-After` as on the MCP endpoint:

  | Status | `reason` | When |
  |---|---|---|
  | 400 | `malformed`, `batch` | not JSON-RPC as JSON; a batch over `max_batch` |
  | 401 | `no_token`, `malformed`, `unknown`, `expired` | no token, not this site's, or past its expiry height |
  | 403 | `other_network`, `dropped` | a token for another network; a token that kept going over its limits |
  | 404 | `not_offered` | no endpoint for this network |
  | 413 | `too_large` | a request over `[rpc] max_request_bytes` |
  | 429 | `rate_limited`, `in_flight` | over the token's own limits |
  | 429 | `busy` | over the limit for every token together |

  Inside a `200`: `not_allowed` (-32601), `params` (-32602), `no_broadcast`,
  `too_large` (the result would pass `[rpc] max_answer_bytes`, 16 MiB for
  one request's results together), `busy` and `unavailable` (the node's
  doing; the call is given back).
- **Limits.** Per token, apart from its MCP buckets: `[limits] rpc_calls`
  (60 a minute; each call of a batch is one, and a refused call counts),
  `rpc_broadcast` (10 an hour) and `[rpc] in_flight` requests at the node
  at once. Per network, for every token together: `rpc_global` (600 a
  minute), `rpc_broadcast_global` (10 a minute) and `[rpc] max_in_flight`.
  A transaction is at most 800,000 characters of hex, the largest standard
  one. A request over a token's limit is a strike in the same table the MCP
  endpoint keeps: `[mcp] drop_after` strikes within an hour, on either
  endpoint, and the token is dropped for both.
- **What is kept.** The token's counters, with its MCP ones. No token,
  method, parameter, result or client address is logged.

`cargo test` runs the endpoint against a stand-in node; with
`SATD_SITE_SATD=/path/to/satd` (0.8.0 or later) it also runs it through a
real regtest node.

### The event stream

satd's Rust SDK ([`satd-events-client`](https://crates.io/crates/satd-events-client))
and Go SDK ([`satdevents`](https://pkg.go.dev/github.com/epochbtc/satd/clients/go))
are clients of the node's `satd.events.v1` gRPC service. The gateway serves
that service, for the token the mint issues, and opens each visitor's
stream at the node under a token of its own. It is off unless `[events]`
has an `[[events.endpoint]]` for the network, and it needs `[mcp]`.

gRPC lives at fixed paths (`/satd.events.v1.NodeEventStream/Subscribe` and
`/Watch`) and cannot sit under a URL path, so clients reach it at the root
of a name of its own (`[events] address`, `https://events.example.org`) over
HTTP/2, and over the onion at the onion's own address (`http://`). The
token names its network, and its streams go to that network's node.
Both listeners name the onion's address for the stream as `onion_url`, so
the pages offer it over Tor on clearnet too; without `[events] address`
the stream is offered over Tor only.

```rust
let mut client = satd_events_client::StreamClient::builder("https://events.example.org")
    .tls()
    .bearer_token(token)
    .connect()
    .await?;
let mut events = client.subscribe(Default::default()).await?;
```

- **What is streamed** (`gateway/src/events.rs`): the categories
  `mempool` (1), `chain` (2) and `heartbeat` (4); a resume cursor at most
  `[events] max_replay_blocks` (1,008) below the tip; and on `Watch`,
  scripts by scripthash (`AddScripts`, `RemoveScripts`, a `SetWatchSet` of
  scripts only), at most `[events] max_watches` (100) a stream, and
  `SetWatchOptions`.
- **Not streamed**, and refused in the stream the way the node refuses a
  watch, so the SDKs see a rejection: outpoint, transaction, depth-alarm,
  descriptor, prefix and silent-payment watches (`PERMISSION_DENIED`; a
  scan key is never passed on or echoed), historical rescans
  (`RescanRejected NO_SOURCE`), a cursor past the window (`CursorRejected
  NO_SOURCE`; `OUT_OF_RANGE` on `Subscribe`), and a watch-set past the cap
  (`CAP_EXCEEDED`). `Subscribe` refuses the tweak (8) and health (16)
  categories with `INVALID_ARGUMENT`; on `Watch` a category change keeps
  only the three above. A message or event of a kind this code does not
  know is dropped until it is judged here.
- **What comes back.** Events of those kinds, with what describes the
  node's process taken out: the stamp's node ID, region and uptime, the
  wall clock below the second, and a heartbeat's uptime. The node's
  numbers for its own watch quota (every visitor's together) are zeroed.
  Of the node's response headers only `satd-version`, `satd-events-schema`
  and `satd-head-cursor` pass, which the SDKs read. A node error keeps its
  code, its text only when it is about the request.
- **Limits.** Per token: `[limits] events_opens` (2 a minute, 6 at once),
  `[events] token_streams` (2) open at once, and `events_controls` (60 a
  minute) for the messages on its watch streams. For every token together:
  `events_opens_global` per network, `events_controls_global` (300 a
  minute) per network for what the node charges to the gateway's one
  token (watches added, watch-sets, cursors; refused in the stream with
  `RATE_LIMITED` where the protocol has the word), and `[events]
  max_streams` (64) open.
  Each listener has its own. Over a limit is `RESOURCE_EXHAUSTED` with a
  `retry-after` trailer, and a strike in the table the MCP and JSON-RPC
  endpoints share: a token that keeps going over is dropped for all three,
  and its open streams end, as they do when the token expires (checked on
  each event and every `[events] check_secs`, 30).
- **What is kept.** The token's counters, with its others. No token,
  script, cursor or client address is logged.

`cargo test` runs the Rust SDK through the gateway against a stand-in
events node; with `SATD_SITE_SATD=/path/to/satd` (0.8.0 or later) it also
streams blocks and a watched script's payment from a real regtest node.

## The onion listener

With `[onion]` set, the gateway opens a second listener for tor's onion
service, and tor forwards to it directly. Every onion visitor arrives from
tor on loopback, so the socket's address names nobody. tor's
`HiddenServiceExportCircuitID haproxy` starts each connection with a PROXY
protocol line whose source address carries the circuit's ID, and the
gateway keys onion clients by that circuit: one circuit, one bucket.

- **No trusted proxy.** The onion listener reads no `X-Forwarded-For`, and
  closes a connection that does not start with a PROXY line. It must be on
  loopback: whoever can reach it names their own circuit.
- **Budgets apart.** The onion side has its own state: the same `[limits]`
  as clearnet, in buckets, client tables and global ceilings of its own. A
  flood of new circuits fills the onion side's table, not clearnet's, and
  spends the onion side's ceilings only. Together the two sides can reach
  the node up to twice each global ceiling; the node's own token limits
  stay the backstop. An MCP or RPC token is charged on the side it is
  used on, and each side has its own RPC in-flight caps.
- **What differs.** The node check names no requester for an onion visitor,
  so it is always a live dial. A NAP submission over the onion carries a
  proof-of-work stamp ([above](#nap-submission)). The onion side
  compresses its answers itself (on clearnet the TLS proxy does), and both
  sides send the `Permissions-Policy` and `Cross-Origin-Opener-Policy` the
  proxy would.
- **`Onion-Location`.** With `[onion] address` set, every clearnet page
  carries `Onion-Location: http://<address><path>`, so Tor Browser offers
  the onion. Every page, on both sides, also shows the address in its
  footer, and the home page lists it as a way in, for Tor Browser;
  `GET /api/v1/networks` names it as `onion`.

A circuit costs a client little to replace: the per-circuit buckets slow a
casual client, and tor's own defences (proof of work at the introduction
points, intro rate limits, streams per circuit) bound how fast circuits
come. [`deploy/torrc`](deploy/torrc) sets those.

## The wallet onion

Wallets reach the node's Electrum and Esplora servers at an onion address
of their own, apart from the site's onion. tor forwards that service
straight to the node's servers on loopback; the gateway is not in the path
and sees none of its traffic. Electrum and Esplora are offered there and
nowhere else: no clearnet Electrum port, no Esplora over HTTPS.

- **Its own service,** with its own key.
  [`deploy/wallet-torrc.sh`](deploy/wallet-torrc.sh) writes its tor
  configuration: one Electrum port and one Esplora port per network. Like
  the site's onion it starts each connection with a PROXY line naming the
  client's circuit (`HiddenServiceExportCircuitID`), which satd 0.8.1 and
  later read on PROXY listeners of their own (`-electrumproxybind`,
  `-esploraproxybind`), beside the node's ordinary Electrum and Esplora
  listeners.
- **Open to wallets.** No token, no account and no proof-of-work stamp,
  broadcast included (Electrum's `blockchain.transaction.broadcast`,
  Esplora's `POST /tx`): a wallet cannot solve a stamp. The site's onion
  keeps its stamp for NAP submissions.
- **Its limits** are tor's (introduction rate limits, proof of work under
  load, streams per circuit) and the node's: per circuit (connections,
  request rate, subscriptions, transactions broadcast) and in total. What
  to set on the node is in
  [deploy/README.md](deploy/README.md#the-wallet-onion).
- **On the pages.** With `[wallet_onion]` in `satd-site.toml`, the home
  page's Connect section and `/api` list the wallet onion address and the
  Electrum and Esplora addresses for each network it serves, and
  `GET /api/v1/{network}/wallet` says the same as JSON. A network with no
  `[[wallet_onion.network]]` block, or a site without `[wallet_onion]`,
  shows none.

## Traffic counters

With `[metrics]` set, the gateway counts what it serves and offers the
counts in Prometheus' text format at `GET /metrics` on a listener of its
own. That listener must be on loopback (the configuration refuses any other
address, and the port of `listen` or `[onion] listen`), and neither public
listener serves `/metrics`. Without `[metrics]` there is no listener and
nothing is counted.

```toml
[metrics]
listen = "127.0.0.1:9184"
```

**Counters only.** There is no request log. No client address, tor
circuit, token, User-Agent, referrer, query string or path is a label or is
logged. Every label value comes from a set fixed in the code (an MCP tool's
from the site's own node's tool list); anything else is counted as `other`,
so the number of series stays bounded whatever clients send. One registry
counts both listeners, with the listener as the `side` label, so the split
between Tor and clearnet reads straight off each series.

| Series | Labels |
|---|---|
| `satd_site_requests_total` | `side` (`clearnet`, `onion`), `surface` (`page`, `api`, `mcp`, `rpc`, `events`, `nap`, `wallet_info`, `static`, `health`, `other`), `class` (`2xx`, `3xx`, `4xx`, `5xx`) |
| `satd_site_page_views_total` | `side`, `network` (`main`, `signet`, `testnet4`, `testnet5`, `regtest`, `other`): pages served with a 2xx |
| `satd_site_rate_limited_total` | `side`, `surface`: answers of 429 |
| `satd_site_rpc_calls_total` | `side`, `network`, `method` (the allowlist's names, else `other`): each call of a batch |
| `satd_site_mcp_tool_calls_total` | `side`, `network`, `tool` (the node's tool names, else `other`) |
| `satd_site_tokens_minted_total` | `side`, `network` |
| `satd_site_event_streams_opened_total` | `side`, `network`, `kind` (`subscribe`, `watch`) |
| `satd_site_event_streams_open` (gauge) | `side`, `network` |
| `satd_site_nap_submissions_total` | `side`, `network`, `outcome` (`accepted`, `refused`) |
| `satd_site_build_info` (gauge, 1) | `version` |

`surface` is read from the route that served a request: `page` is the
frontend's HTML (its redirects, misses and 429s included), `static` its
files. An event stream refused inside gRPC is answered with HTTP 200, so it
counts as `events`, `2xx`.

## How a page is served

The frontend (`web/`, SvelteKit) is built ahead of time into one HTML file
per page, with each live value written as a marker such as
`__SATD_height__`. The gateway fills the markers from its cache when it
sends a page, so the numbers are in the HTML: a visitor with script off
(Tor Browser's Safest level) reads the same page as one with it on. The
app then takes over and keeps the numbers current from `/api/`.

No page loads anything from another origin: no fonts, scripts, images or
analytics from elsewhere. The build checks this (`web/scripts/check-build.js`)
and every page carries a Content-Security-Policy that enforces it.

## Deploy

[`deploy/`](deploy/README.md) has what a public site needs: a hardened
systemd unit for the gateway, a Caddyfile that answers for the site's names
and nothing else, a tor onion service for the site and one for wallets,
firewall examples, and
`deploy/check-exposure.sh`, which checks from outside that the host shows
the world the site and nothing more.

## Develop

```sh
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo deny check
cd web && npm run check && npm test && npm run build
```

`npm test` and `npm run build` first build the MCP solver's WebAssembly
(`web/scripts/build-wasm.js`), which needs the Rust target:
`rustup target add wasm32-unknown-unknown`.

`npm run dev` serves the frontend with live reload and sends `/api/` to a
gateway on `127.0.0.1:8080` (`SATD_SITE_GATEWAY` to change it). With
`SATD_SITE_WEB_BUILD=web/build`, `cargo test` also fills every page of the
real build.

## Layout

| Path | What |
|---|---|
| `gateway/` | The Rust server: node clients, snapshot cache, rate limits, JSON API, static file serving, the MCP token mint and endpoint, the JSON-RPC endpoint |
| `pow/` | The MCP tokens' proof of work: the challenge format, the Argon2id work, and the command-line solver `satd-mcp-solve` |
| `pow-wasm/` | The same solver built for the browser (`wasm32-unknown-unknown`) |
| `web/` | The SvelteKit frontend, built to static files the gateway serves |
| `deploy/` | Deployment: systemd, Caddy, tor and firewall examples, and an exposure check |

## License

[MIT](LICENSE).
