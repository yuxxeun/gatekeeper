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
- **Cache TTL** untuk jawaban upstream: TTL dikurangi umur entri saat dipakai
  ulang, maksimal 1 jam, jawaban negatif di-cache sesuai SOA (RFC 2308).
- **Fallback TCP** otomatis bila jawaban upstream terpotong (bit TC).
- **Transport**:
  - DNS UDP + DNS TCP
  - DoH (RFC 8484) di `/dns-query`, GET (`?dns=`) & POST
  - DoT (RFC 7858) dengan framing 2 byte
  - DoQ (RFC 9250), ALPN `doq`, satu query per stream
- **Dashboard ReScript**: statistik langsung, grafik per menit, log query
  dengan filter dan pencarian, cek domain, blokir/izinkan domain dengan satu
  klik, panel daftar, dan uji aturan. Semua logika tetap di Rust; UI hanya
  menampilkan. Tanpa build web, dashboard HTML bawaan dipakai otomatis.
- **Aturan kustom** dari dashboard atau API, berlaku seketika tanpa restart,
  opsional disimpan ke file (`--custom`).
- **Muat ulang daftar** tanpa restart (`POST /api/reload`).
- **Sertifikat otomatis**: TLS self-signed dibuat saat start jika
  `--tls-cert`/`--tls-key` tidak diberikan.
- **Mode blokir**: `nxdomain` (default) atau `null` (A ke `0.0.0.0`,
  AAAA ke `::`).

## Build

```bash
cd web && npm ci && npm run build && cd ..   # opsional: dashboard ReScript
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
| `--web <dir>` | `web/dist` | build dashboard ReScript; kalau tidak ada, dashboard bawaan |
| `--custom <file>` | — | simpan aturan kustom; tanpa ini hanya di memori |
| `--cache-size <n>` | `10000` | jumlah jawaban di cache, `0` mematikan cache |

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

## API

| Rute | Isi |
| --- | --- |
| `GET /` | dashboard |
| `GET /healthz` | health check |
| `GET\|POST /dns-query` | DoH |
| `GET /api/stats` | snapshot ringkas (dipakai dashboard bawaan) |
| `GET /api/summary` | penghitung, daftar, cache, konfigurasi |
| `GET /api/queries?limit=&outcome=&q=` | log query; `outcome`: `blocked`, `allowed`, `exception`, `failed` |
| `GET /api/timeline` | query per menit, 60 menit terakhir |
| `GET /api/top?n=` | domain ditolak, domain lolos, klien teraktif |
| `GET /api/check?domain=` | putusan filter dan aturan pemicunya |
| `POST /api/reload` | baca ulang semua daftar dari disk |
| `GET /api/rules` | aturan kustom |
| `POST /api/rules` | `{"domain": "...", "action": "block" \| "allow"}` |
| `DELETE /api/rules?domain=` | hapus aturan kustom |
| `POST /api/test` | `{"rules": "...", "domains": [...]}`; uji aturan tanpa mengubah filter |
| `POST /api/cache/clear` | kosongkan cache |

Request yang mengubah data (`POST`/`DELETE` di `/api`) wajib memakai
`Content-Type: application/json`. CORS hanya dibuka untuk `/dns-query` dan
`/api/stats`, jadi situs lain tidak bisa mengubah filter lewat browser.

```bash
curl -s http://127.0.0.1:8080/api/summary | jq .
curl -s -X POST -H 'content-type: application/json' \
  -d '{"domain":"tracker.example","action":"block"}' http://127.0.0.1:8080/api/rules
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
    dns.rs         # resolver, block response, upstream UDP/TCP
    cache.rs       # cache TTL jawaban upstream
    lists.rs       # muat daftar + aturan kustom
    stats.rs       # counter, log, timeline, peringkat
    api.rs         # JSON API dashboard
    udp.rs         # DNS UDP
    framed.rs      # framing DNS-over-TCP/TLS
    stream.rs      # listener TCP & DoT
    doq.rs         # QUIC listener + framing DoQ
    http.rs        # HTTP/1.1, dashboard, DoH
    tls.rs         # muat/generate sertifikat
    assets/        # dashboard HTML bawaan
web/               # dashboard ReScript + React + Tailwind (UI saja)
```

## Tes dan pengembangan

```bash
cargo test --all            # termasuk test integrasi DNS dengan upstream palsu
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
cd web && npm run res:dev   # kompilasi ReScript terus-menerus
cd web && npm run dev       # Vite di :5173, /api diproksikan ke :8080
```

> Windows dan macOS memakai port 5353 untuk mDNS. Kalau bind gagal saat
> mencoba lokal, pakai `--listen 127.0.0.1:5354`.

## Deployment

Target: satu mesin Linux di jaringan rumah atau kantor (server, mini PC, Raspberry Pi). Gatekeeper jadi DNS untuk semua perangkat di jaringan itu.

### 1. Build

Di mesin build (butuh Rust stabil dan Node.js 20+):

```sh
cd web && npm ci && npm run build && cd ..
cargo build --release
```

Hasilnya: binary `target/release/gatekeeper` dan folder `web/dist`. Untuk Raspberry Pi, build langsung di Pi atau pakai `cross build --release --target aarch64-unknown-linux-gnu`.

### 2. Pasang

```sh
sudo useradd --system --no-create-home --shell /usr/sbin/nologin gatekeeper
sudo install -Dm755 target/release/gatekeeper /opt/gatekeeper/gatekeeper
sudo mkdir -p /opt/gatekeeper/lists /var/lib/gatekeeper
sudo cp -r web/dist /opt/gatekeeper/web
sudo cp lists/*.txt /opt/gatekeeper/lists/
sudo chown gatekeeper: /var/lib/gatekeeper
```

Ganti `lists/example.txt` dengan daftar sungguhan, misalnya hosts dari StevenBlack atau daftar adblock pilihanmu. Unduh ke `/opt/gatekeeper/lists/`.

### 3. Bebaskan port 53

Di Ubuntu/Debian, `systemd-resolved` memakai port 53 di 127.0.0.53. Jangan bind ke `0.0.0.0:53`; bind ke IP LAN mesin, contoh `192.168.1.10:53`. Kalau tetap ingin semua alamat:

```sh
sudo sed -i 's/^#\?DNSStubListener=.*/DNSStubListener=no/' /etc/systemd/resolved.conf
sudo systemctl restart systemd-resolved
```

### 4. Service systemd

`/etc/systemd/system/gatekeeper.service`:

```ini
[Unit]
Description=Gatekeeper DNS sinkhole
After=network-online.target
Wants=network-online.target

[Service]
User=gatekeeper
ExecStart=/opt/gatekeeper/gatekeeper \
  --listen 192.168.1.10:53 \
  --tcp 192.168.1.10:53 \
  --upstream 1.1.1.1:53 \
  --list /opt/gatekeeper/lists/example.txt \
  --custom /var/lib/gatekeeper/custom.txt \
  --web /opt/gatekeeper/web \
  --dashboard 127.0.0.1:8080
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/var/lib/gatekeeper
Restart=on-failure
Environment=RUST_LOG=info

[Install]
WantedBy=multi-user.target
```

Tambahkan `--dot`, `--doq`, atau `--doh` dengan `--tls-cert/--tls-key` kalau perangkat memakai DNS terenkripsi.

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now gatekeeper
journalctl -u gatekeeper -f
```

Uji dari mesin lain: `dig @192.168.1.10 doubleclick.test` harus menjawab `NXDOMAIN`.

### 5. Arahkan perangkat

- **Seluruh jaringan:** di router, ubah DNS server DHCP ke IP mesin Gatekeeper. Perangkat memakainya setelah sewa DHCP diperbarui.
- **Satu perangkat:** isi DNS manual dengan IP yang sama.
- Matikan "DNS over HTTPS" bawaan browser kalau ingin browser ikut tersaring, atau arahkan DoH browser ke `/dns-query` Gatekeeper.

### 6. Dashboard

API tidak punya autentikasi. Biarkan `--dashboard` di `127.0.0.1` dan akses dengan salah satu cara:

- **SSH tunnel:** `ssh -L 8080:127.0.0.1:8080 user@192.168.1.10`, lalu buka <http://localhost:8080>.
- **Reverse proxy dengan login**, contoh Caddy:

  ```caddyfile
  gatekeeper.lan {
      basic_auth {
          admin <hash dari: caddy hash-password>
      }
      reverse_proxy 127.0.0.1:8080
  }
  ```

### 7. Firewall

Buka port DNS hanya untuk jaringan lokal. Jangan jadikan Gatekeeper resolver publik.

```sh
sudo ufw allow from 192.168.1.0/24 to any port 53
```

### Update

```sh
cd web && npm ci && npm run build && cd ..
cargo build --release
sudo install -m755 target/release/gatekeeper /opt/gatekeeper/gatekeeper
sudo rm -rf /opt/gatekeeper/web && sudo cp -r web/dist /opt/gatekeeper/web
sudo systemctl restart gatekeeper
```

Daftar blokir yang berubah tidak butuh restart: tekan **Muat ulang** di dashboard atau
`curl -X POST -H 'content-type: application/json' http://127.0.0.1:8080/api/reload`.

## Catatan produksi

- Arahkan perangkat/router ke IP host ini sebagai DNS server.
- Jangan ekspos dashboard ke internet tanpa autentikasi/reverse proxy.
- Gunakan sertifikat valid untuk DoH/DoT/DoQ jika dipakai publik.
- Ukuran daftar besar tetap cepat karena lookup trie tidak mengalokasikan
  memori per query; cache TTL mengurangi beban upstream.
