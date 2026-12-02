# Gatekeeper

DNS sinkhole ala Pi-hole / AdGuard Home, ditulis dengan Rust. Memblokir iklan
dan pelacak di level DNS, mendukung **UDP, TCP, DoH, DoT, dan DoQ**, plus
dashboard statistik real-time.

## Fitur

- **Parser daftar fleksibel**: format hosts (`0.0.0.0 ads.example.com`),
  adblock (`||example.com^`, `@@||ok.example.com^`), dan daftar domain polos.
- **Matcher trie label-terbalik**: lookup `O(jumlah label)`, hemat memori,
  cocok untuk daftar berisi jutaan domain. Aturan pengecualian (`@@`) selalu
  menang dan berlaku untuk seluruh subdomain.
- **Cache TTL** untuk jawaban upstream (A/AAAA dan tipe lain), mengurangi
  latensi dan trafik upstream.
- **Fallback TCP** otomatis bila jawaban upstream terpotong (bit TC).
- **Transport**:
  - DNS UDP + DNS TCP
  - DoH (RFC 8484) di `/dns-query`, GET (`?dns=`) & POST
  - DoT (RFC 7858) dengan framing 2 byte
  - DoQ (RFC 9250), ALPN `doq`, satu query per stream
- **Dashboard** gelap tanpa dependensi frontend: total/blocked/allowed/cache,
  top domain diblokir, top klien, distribusi tipe query, 100 query terakhir.
- **Sertifikat otomatis**: TLS self-signed dibuat saat start jika
  `--tls-cert`/`--tls-key` tidak diberikan.
- **Mode blokir**: `nxdomain` (default) atau `null` (A ke `0.0.0.0`,
  AAAA ke `::`).

## Build

```bash
cargo build --release
# binary: target/release/gatekeeper
```

## Menjalankan cepat

```bash
./target/release/gatekeeper \
  --list lists/example.txt \
  --listen 127.0.0.1:5353 \
  --dashboard 127.0.0.1:8080
```

Tes DNS:

```bash
dig @127.0.0.1 -p 5353 ads.example.com
dig @127.0.0.1 -p 5353 example.com
```

Buka dashboard: <http://127.0.0.1:8080/>

### Semua transport sekaligus

```bash
./target/release/gatekeeper \
  --list lists/example.txt \
  --listen 0.0.0.0:53 \
  --tcp 0.0.0.0:53 \
  --dashboard 127.0.0.1:8080 \
  --doh 0.0.0.0:8443 \
  --dot 0.0.0.0:853 \
  --doq 0.0.0.0:853 \
  --upstream 1.1.1.1:53
```

> UDP dan TCP boleh memakai port yang sama (`53`). DoT dan DoQ juga boleh
> berbagi nomor port karena protokolnya berbeda (TCP vs UDP). Jika memakai
> port < 1024 di Linux, jalankan dengan `CAP_NET_BIND_SERVICE` atau `sudo`.
> Mode self-signed cocok untuk uji lokal (mis. `curl -k`); untuk klien yang
> memvalidasi sertifikat, sediakan sertifikat asli lewat `--tls-cert/--tls-key`.

## Opsi CLI

| Opsi | Default | Keterangan |
| --- | --- | --- |
| `--list <file>` | wajib | daftar blokir, boleh diulang |
| `--listen <addr>` | `127.0.0.1:5353` | DNS UDP |
| `--tcp <addr>` | nonaktif | DNS TCP |
| `--dashboard <addr>` | `127.0.0.1:8080` | dashboard + DoH polos |
| `--no-dashboard` | — | matikan HTTP/dashboard |
| `--doh <addr>` | nonaktif | DoH via HTTPS |
| `--dot <addr>` | nonaktif | DNS over TLS |
| `--doq <addr>` | nonaktif | DNS over QUIC (UDP) |
| `--upstream <ip:port>` | `1.1.1.1:53` | resolver upstream |
| `--block-mode <mode>` | `nxdomain` | `nxdomain` atau `null` |
| `--tls-cert <pem>` | self-signed | sertifikat + chain |
| `--tls-key <pem>` | self-signed | private key |

## Menggunakan tiap transport

### DoH (HTTPS)

```bash
# record A untuk example.com lewat DoH GET
dig +https @127.0.0.1 -p 8443 example.com
# atau dengan curl (butuh base64url query DNS)
curl -k 'https://127.0.0.1:8443/dns-query?dns=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB'
```

Di browser/sistem operasi, atur custom DoH ke
`https://<host>:8443/dns-query`. Sertifikat self-signed harus dipercaya lebih
dulu, atau ganti dengan sertifikat asli:

```bash
--tls-cert /path/fullchain.pem --tls-key /path/privkey.pem
```

Server DoH bawaan memakai HTTP/1.1. Untuk klien browser yang mewajibkan
HTTP/2, tempatkan di belakang nginx/Caddy (lihat contoh reverse proxy di
bawah); proxy akan menegosiasikan HTTP/2 ke klien.

### DoT

```bash
kdig -d @127.0.0.1 +tls +tls-ca -p 853 example.com
# sertifikat self-signed: tambahkan +tls-ca=<file> atau gunakan -k
```

### DoQ

```bash
# contoh dengan q (https://github.com/natesales/q)
q @quic://127.0.0.1:853 example.com
# atau dengan dnslookup
dnslookup example.com quic://127.0.0.1:853
```

### DoH polos (untuk reverse proxy)

Dashboard port juga melayani `POST /dns-query` tanpa TLS, berguna di belakang
nginx/Caddy yang menangani TLS. Contoh nginx:

```nginx
location /dns-query {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Content-Type application/dns-message;
}
location / {
    proxy_pass http://127.0.0.1:8080;
}
```

## Format daftar blokir

```text
# hosts
0.0.0.0 ads.example.com tracker.example.net
::1 ipv6.example.org

# adblock
||doubleclick.test^
||analytics.test^$important
@@||ok.analytics.test^

# domain polos
malware.example
```

Aturan yang tidak relevan di level DNS (element hiding `##`, regex, wildcard,
path) otomatis dilewati.

## API statistik

- `GET /` — dashboard
- `GET /api/stats` — JSON snapshot
- `GET /healthz` — health check
- `GET|POST /dns-query` — DoH

Contoh:

```bash
curl -s http://127.0.0.1:8080/api/stats | jq .
```

## Arsitektur

```
crates/
  filter/          # crate tanpa dependensi jaringan
    domain.rs      # normalisasi + iterasi sufiks
    parser.rs      # hosts / adblock / plain
    matcher.rs     # trait DomainMatcher + HashSetMatcher
    trie.rs        # TrieMatcher (dipakai server)
  server/
    dns.rs         # resolver, cache, block response, upstream UDP/TCP
    stats.rs       # counter + top list + ring buffer
    udp.rs         # DNS UDP
    framed.rs      # framing DNS-over-TCP/TLS
    stream.rs      # listener TCP & DoT
    doq.rs         # QUIC listener + framing DoQ
    http.rs        # HTTP/1.1, dashboard, DoH
    tls.rs         # muat/generate sertifikat
    assets/        # dashboard HTML
```

## Tes

```bash
cargo test --all
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
```

## Catatan produksi

- Arahkan perangkat/router ke IP host ini sebagai DNS server.
- Jangan ekspos dashboard ke internet tanpa autentikasi/reverse proxy.
- Gunakan sertifikat valid untuk DoH/DoT/DoQ jika dipakai publik.
- Ukuran daftar besar tetap cepat karena lookup trie tidak mengalokasikan
  memori per query; cache TTL mengurangi beban upstream.
