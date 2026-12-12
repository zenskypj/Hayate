# Connection reuse measurement

`tools/measure_connections.py` serves a bounded, local page with CSS, JavaScript
and PNG subresources and counts **accepted TCP sockets** used by that run. It
uses HTTP/1.1 with explicit Content-Length and disables caching for the fixture.
It does not infer a connection count from the number of requests.

```sh
python3 tools/measure_connections.py --binary target/debug/hayate --assets 24 \
  --runs 3 --output /tmp/hayate-keepalive.json
python3 tools/measure_connections.py --binary target/debug/hayate --assets 24 \
  --runs 3 --close-connections --output /tmp/hayate-closed.json
```

The second command is a negative control: the server closes each response's
connection. Each sample records expected/observed requests, missing assets,
accepted connections, actual HTTP request versions and timing. A missing asset
or client failure makes the tool fail instead of reporting an apparently fast
successful load. Hayate uses private profile behavior so persistent extensions and
settings do not affect the measurement.

`asset_window_ms` measures from the fixture's first response through its final
asset response, using the server's monotonic clock. `process_elapsed_ms` includes
browser startup, font initialization, rendering and shutdown. Neither is a
synthetic browser `load` event time. The default 10 ms per-asset delay simulates
server work; it is not a simulated network round-trip time. TCP_NODELAY avoids an
unintended delayed-ACK/Nagle interaction in the small fixture responses.

## Comparing another browser

An alternate client can use the same fixture through a JSON argument array. The
tool substitutes `{url}`, `{output}` and a new per-run `{profile}` directory and
invokes the process without a shell. For example, with Firefox installed:

```sh
python3 tools/measure_connections.py --label Firefox --assets 24 --runs 3 \
  --client-command-json '["firefox","--headless","--profile","{profile}","--screenshot","{output}","{url}"]' \
  --output /tmp/firefox-keepalive.json
```

Use the same asset count, delay and TLS settings for each client and retain the
JSON reports. The fixture offers HTTP/1.1 only, so this comparison measures
connection reuse/concurrency on HTTP/1.1. It cannot demonstrate an HTTP/2 benefit
or justify replacing the production transport by itself.

## TLS measurements

Without TLS, `tls_handshakes` is explicitly zero. To count actual successful TLS
handshakes and resumed sessions, supply `--cert`, `--key` and `--hostname` for a
certificate that the selected client already trusts. The hostname must resolve
to the fixture's bound address and match the certificate. The default bind
address is loopback; `--bind` permits an explicitly chosen test interface.

```sh
python3 tools/measure_connections.py --binary target/debug/hayate \
  --cert /path/to/trusted-chain.pem --key /path/to/private-key.pem \
  --hostname benchmark.example.org --output /tmp/hayate-tls.json
```

The server negotiates `http/1.1`, counts successful handshakes/resumptions and
records failed handshakes separately. Key contents never appear in reports.
The tool does not disable certificate verification or add a production root.
A certificate Hayate does not trust produces a failed run and missing assets,
rather than a successful TLS benchmark.

The fixture tests verify one reused socket, one socket per response under the
negative control, and independent sockets from concurrent clients. Production HTTP/2 support and a controlled TLS comparison remain open.

## Local HTTP/1.1 follow-up

Four runs used 24 assets with the fixture's 10 ms delay. Both clients fetched the
document and all 24 assets on every run. The fixture accepted 5 sockets on each Hayate run
with keep-alive and 25 on each run when the server closed every connection.
It accepted 6 sockets on each Chrome run. The server-side response window was
359–413 ms for Hayate with keep-alive, 380–404 ms for the Hayate control and 64–86 ms
for headless Chrome. The browser processes performed different startup and
shutdown work, so those timings are excluded from this comparison. The fixture
used plain HTTP and recorded zero TLS handshakes.

## Repeated navigation and the in-memory HTTP cache

The cache integration fixture served the same 80-byte document with
`max-age=600` and `no-store`. Twelve visits to each variant ran in alternating
order in the same browser network instance. The cache variant transferred one
response body (80 bytes), and the control transferred twelve (960 bytes).
Median navigation times in the debug build were 43.8 ms and 48.3 ms,
respectively. The timed section ends after loading and parsing the document
and excludes display rendering. Header bytes were excluded from the transfer
measurement. This local fixture does not establish a production speedup.

```sh
cargo test --locked --offline --test http_cache   repeated_navigation_reduces_body_transfer_against_no_store -- --nocapture
```

TLS 試験サーバーは ALPN で HTTP/1.1 を提示します。JSON の `tls_alpn` は実際に合意したプロトコルごとの接続数、`requests_per_connection` は接続ごとのリクエスト数、`duplicate_asset_requests` は同じ資源への再要求数です。

## Local TLS follow-up

The WPT probe used the Hayate network client with a dedicated local test CA.
Each sample loaded one document and all 24 assets through the same HTTPS
fixture with a 10 ms asset delay. The server certificate was for the loopback
address. The workstation trust store was unchanged.

| TLS fixture, four runs | TCP sockets and TLS handshakes per run | Asset response window |
| --- | ---: | ---: |
| Keep-alive | 4 | 452–632 ms |
| Close after each response | 25 | 775–928 ms |

All requests used HTTP/1.1. The TLS server observed no negotiated ALPN or
resumed handshakes in these runs. The earlier Chrome comparison used plain
HTTP. The results establish connection reuse and the effect of disabling it
on the local TLS fixture. An HTTP/2 transport comparison would require an
HTTP/2 server and an HTTP/2-capable Hayate client.
