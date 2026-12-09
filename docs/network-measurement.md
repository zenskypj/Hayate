# Connection reuse measurement

`tools/measure_connections.py` serves a bounded, local page with CSS, JavaScript
and PNG subresources and counts **accepted TCP sockets** used by that run. It
uses HTTP/1.1 with explicit Content-Length and disables caching for the fixture.
It does not infer a connection count from the number of requests.

```sh
python3 tools/measure_connections.py --binary target/debug/kaze --assets 24 \
  --runs 3 --output /tmp/kaze-keepalive.json
python3 tools/measure_connections.py --binary target/debug/kaze --assets 24 \
  --runs 3 --close-connections --output /tmp/kaze-closed.json
```

The second command is a negative control: the server closes each response's
connection. Each sample records expected/observed requests, missing assets,
accepted connections, actual HTTP request versions and timing. A missing asset
or client failure makes the tool fail instead of reporting an apparently fast
successful load. Kaze uses private profile behavior so persistent extensions and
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
python3 tools/measure_connections.py --binary target/debug/kaze \
  --cert /path/to/trusted-chain.pem --key /path/to/private-key.pem \
  --hostname benchmark.example.org --output /tmp/kaze-tls.json
```

The server negotiates `http/1.1`, counts successful handshakes/resumptions and
records failed handshakes separately. Key contents never appear in reports.
The tool does not disable certificate verification or add a production root.
A certificate Kaze does not trust produces a failed run and missing assets,
rather than a successful TLS benchmark.

The fixture tests verify one reused socket, one socket per response under the
negative control, and independent sockets from concurrent clients. Production
HTTP/2 support and controlled TLS/Chrome/Firefox comparisons remain separate
work until measured evidence is available.
