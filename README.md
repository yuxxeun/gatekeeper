# Gatekeeper

DNS sinkhole. Iklan dan pelacak ditolak sebelum sampai ke perangkat.

- **Filter** (`crates/filter`): parser daftar hosts, adblock, dan plain. Tanpa dependensi.
- **Server** (`crates/server`): DNS lewat UDP dan TCP, cache TTL, aturan kustom, API HTTP.
- **Dashboard** (`web`): ReScript + React. Hanya tampilan; semua logika ada di Rust.

## Jalankan

```sh
cd web && npm ci && npm run build && cd ..
cargo run -p sinkhole -- --list lists/example.txt
```

Buka <http://127.0.0.1:8080>. Arahkan DNS perangkat ke `127.0.0.1:5353`.

> Windows dan macOS memakai port 5353 untuk mDNS. Kalau bind gagal, pakai `--listen 127.0.0.1:5354`.

## Opsi

| Opsi | Default | Fungsi |
|---|---|---|
| `--list <file>` | wajib | Daftar blokir. Boleh diulang. |
| `--listen <addr:port>` | `127.0.0.1:5353` | Alamat DNS (UDP + TCP). |
| `--upstream <ip:port>` | `1.1.1.1:53` | Resolver tujuan. |
| `--block-mode <mode>` | `nxdomain` | `nxdomain` atau `null` (0.0.0.0 / ::). |
| `--http <addr:port>` | `127.0.0.1:8080` | Dashboard dan API. |
| `--web <dir>` | `web/dist` | Folder build dashboard. |
| `--custom <file>` | — | Simpan aturan kustom dari dashboard. Tanpa ini, hanya di memori. |
| `--cache-size <n>` | `10000` | Jumlah jawaban di cache. `0` mematikan cache. |
| `--no-http` | — | Matikan dashboard dan API. |

API tidak punya autentikasi. Jangan buka `--http` ke jaringan publik.

## API

| Rute | Isi |
|---|---|
| `GET /api/summary` | Penghitung, daftar, konfigurasi. |
| `GET /api/queries?limit=&outcome=&q=` | Log query terbaru. `outcome`: `blocked`, `allowed`, `exception`, `failed`. |
| `GET /api/timeline` | Query per menit, 60 menit terakhir. |
| `GET /api/top?n=` | Domain ditolak, domain lolos, klien teraktif. |
| `GET /api/check?domain=` | Putusan filter dan aturan pemicunya. |
| `POST /api/reload` | Baca ulang semua daftar dari disk. |
| `GET /api/rules` | Aturan kustom. |
| `POST /api/rules` | `{"domain": "...", "action": "block" \| "allow"}`. Berlaku seketika. |
| `DELETE /api/rules?domain=` | Hapus aturan kustom. |
| `POST /api/test` | `{"rules": "...", "domains": [...]}`. Uji aturan tanpa mengubah filter aktif. |
| `POST /api/cache/clear` | Kosongkan cache. |

## Aturan filter

- Memblokir `example.com` ikut memblokir semua subdomainnya.
- Pengecualian `@@||domain^` selalu menang atas blokir.
- Element hiding, regex, wildcard, dan path dilewati: tidak berlaku di DNS.
- Aturan kustom diproses sama seperti daftar; pengecualian kustom bisa membuka blokir dari daftar mana pun.
- Jawaban UDP yang terpotong diteruskan apa adanya; klien mengulang lewat TCP.
- Cache memakai TTL terkecil dari jawaban (maks. 1 jam); jawaban negatif memakai SOA (RFC 2308).

## Deployment

Target: satu mesin Linux di jaringan rumah atau kantor (server, mini PC, Raspberry Pi). Gatekeeper jadi DNS untuk semua perangkat di jaringan itu.

### 1. Build

Di mesin build (butuh Rust stabil dan Node.js 20+):

```sh
cd web && npm ci && npm run build && cd ..
cargo build --release
```

Hasilnya: binary `target/release/sinkhole` dan folder `web/dist`. Untuk Raspberry Pi, build langsung di Pi atau pakai `cross build --release --target aarch64-unknown-linux-gnu`.

### 2. Pasang

```sh
sudo useradd --system --no-create-home --shell /usr/sbin/nologin gatekeeper
sudo install -Dm755 target/release/sinkhole /opt/gatekeeper/sinkhole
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
ExecStart=/opt/gatekeeper/sinkhole \
  --listen 192.168.1.10:53 \
  --upstream 1.1.1.1:53 \
  --list /opt/gatekeeper/lists/example.txt \
  --custom /var/lib/gatekeeper/custom.txt \
  --web /opt/gatekeeper/web \
  --http 127.0.0.1:8080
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

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now gatekeeper
journalctl -u gatekeeper -f
```

Uji dari mesin lain: `dig @192.168.1.10 doubleclick.test` harus menjawab `NXDOMAIN`.

### 5. Arahkan perangkat

- **Seluruh jaringan:** di router, ubah DNS server DHCP ke IP mesin Gatekeeper. Perangkat memakainya setelah sewa DHCP diperbarui.
- **Satu perangkat:** isi DNS manual dengan IP yang sama.
- Matikan "DNS over HTTPS" di browser kalau ingin browser ikut tersaring.

### 6. Dashboard

API tidak punya autentikasi. Biarkan `--http` di `127.0.0.1` dan akses dengan salah satu cara:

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

Buka port 53 hanya untuk jaringan lokal. Jangan jadikan Gatekeeper resolver publik.

```sh
sudo ufw allow from 192.168.1.0/24 to any port 53
```

### Update

```sh
cd web && npm ci && npm run build && cd ..
cargo build --release
sudo install -m755 target/release/sinkhole /opt/gatekeeper/sinkhole
sudo rm -rf /opt/gatekeeper/web && sudo cp -r web/dist /opt/gatekeeper/web
sudo systemctl restart gatekeeper
```

Daftar blokir yang berubah tidak butuh restart: tekan **Muat ulang** di dashboard atau `curl -X POST http://127.0.0.1:8080/api/reload`.

## Pengembangan

```sh
cargo test --all            # termasuk test integrasi DNS dengan upstream palsu
cd web && npm run res:dev   # kompilasi ReScript terus-menerus
cd web && npm run dev       # Vite di :5173, /api diproksikan ke :8080
```
