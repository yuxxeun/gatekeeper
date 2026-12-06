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

## Pengembangan

```sh
cargo test --all            # termasuk test integrasi DNS dengan upstream palsu
cd web && npm run res:dev   # kompilasi ReScript terus-menerus
cd web && npm run dev       # Vite di :5173, /api diproksikan ke :8080
```
