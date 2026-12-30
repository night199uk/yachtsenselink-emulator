# yachtsenselink-emulator

Small Rust application that emulates enough of a Raymarine YachtSense Link
router for LightHouse 5 chartplotters to select it as the Ethernet
internet/default-route provider.

The emulator advertises a `_http._tcp` mDNS/DNS-SD service with the
YachtSense Link product ID and serves an HTTP endpoint on port 7777. When
LightHouse sees the service and gets a 2xx response from
`http://<advertised-ip>:7777/`, it can select the emulator as the Ethernet
internet/default-route provider.

## What it provides

- mDNS/DNS-SD announcement for `_http._tcp.local`
  - Default TXT records:
    - `id=E70640`
    - `model=YachtSense Link`
    - `version=5.30`
    - `mac=02:59:53:4c:00:01`
  - SRV record on TCP port 7777 (configurable with `--http-port`)
  - A record for the advertised IPv4 address (default `198.18.0.1`)
- HTTP server on TCP 7777
  - `GET /` and all unrecognized paths return `200 OK` JSON
  - JSON endpoints for `/api/status`, `/api/device`, `/api/info`,
    `/api/version`, and `/api/diagnostics`
- Periodic mDNS announcements (every 20 seconds by default)

## Requirements on the router

The router's LAN interface facing the chartplotter must own the advertised
IPv4 address and be in the chartplotter's subnet. For the default setup:

- Router LAN address: `198.18.0.1/21`
- Chartplotter self-assigned range: `198.18.0.32`–`198.18.3.255`

Also allow these inbound on the LAN interface:

- UDP 5353 (mDNS)
- TCP 7777 (YachtSense Link HTTP check)

## Build

Rust 2021 edition is required. No external crates are used.

Build for the host:

```sh
cargo build --release
```

Build a static AArch64 Linux/musl binary for Raymarine Axiom hardware:

```sh
cargo build --release --target aarch64-unknown-linux-musl
# The binary is target/aarch64-unknown-linux-musl/release/yachtsenselink-emulator
```

If your host linker rejects the musl target's legacy Cortex-A53 workaround
flag (`-mfix-cortex-a53-843419`), build with Rust's linker:

```sh
RUSTFLAGS="-C linker=rust-lld" \
  cargo build --release --target aarch64-unknown-linux-musl
```

## Run

Configure the router LAN interface with `198.18.0.1/21`, then run:

```sh
./yachtsenselink-emulator --ip 198.18.0.1
```

The emulator prints its advertised IP, mDNS instance/host, TXT records, and
HTTP bind address at startup.

### Options

```text
--ip <IPv4>          IPv4 advertised in mDNS (default: 198.18.0.1)
--http-port <PORT>   TCP port for HTTP server (default: 7777; keep 7777 for LightHouse)
--http-bind <IPv4>   Local HTTP bind address (default: 0.0.0.0)
--instance <NAME>    mDNS service instance name (default: "YachtSense Link")
--host <LABEL>       mDNS host label without .local (default: yachtsense-link)
--txt <KEY=VALUE>    Add or replace a TXT record (repeatable; replaces default by key)
--announce <SECS>    Periodic mDNS announcement interval (default: 20)
-h, --help           Show help
```

Examples:

```sh
# Change the advertised firmware version shown in LightHouse diagnostics
./yachtsenselink-emulator --ip 198.18.0.1 --txt version=5.30

# Change the service instance name and HTTP bind address
./yachtsenselink-emulator --ip 198.18.0.1 \
  --instance "YachtSense Link" --http-bind 198.18.0.1

# Change the MAC address advertised in mDNS
./yachtsenselink-emulator --ip 198.18.0.1 --txt mac=02:11:22:33:44:55
```

## Verify

From the router:

```sh
curl -i http://198.18.0.1:7777/
```

From the chartplotter (or see LightHouse logs), verify the provider was
selected:

```sh
ip route show table default
# Expected: default via 198.18.0.1 dev eth0
```

If the connection is not detected, confirm the HTTP endpoint is reachable at
`http://198.18.0.1:7777/` and that the default route was installed on the
chartplotter.

## Troubleshooting

- **mDNS works but the connection is reported lost:** confirm the router owns
  `198.18.0.1/21` on the LAN interface, the emulator is listening on TCP 7777
  (`ss -lntup | grep 7777`), and the firewall allows TCP 7777 and UDP 5353
  from the chartplotter subnet.
- **LightHouse shows `Unknown n2k device E70640` / version `-.-`:** make sure
  the default `model` and `version` TXT records are present (or override them
  with `--txt model=...` and `--txt version=...`).
- **HTTP request arrives but times out:** check the emulator process is still
  running and not bound only to loopback, and inspect traffic with
  `tcpdump -ni any 'host 198.18.3.38 and tcp port 7777'` (adjust the
  chartplotter IP).
