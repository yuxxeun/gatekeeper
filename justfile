# Gatekeeper: perintah harian. Jalankan `just` untuk daftar lengkap.

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Port 5353 bentrok dengan mDNS di Windows/macOS, jadi dev pakai 5354.
listen := "127.0.0.1:5354"
dashboard := "127.0.0.1:8080"
list := "lists/example.txt"
custom := "lists/custom.txt"

# Tampilkan semua perintah
default:
    @just --list

# Nyalakan semua: server Rust, ReScript watch, Vite (http://localhost:5173)
[parallel]
dev: server res web

# Server DNS + API dashboard. Argumen tambahan diteruskan ke gatekeeper.
server *args:
    cargo run -p sinkhole -- --list {{list}} --listen {{listen}} --tcp {{listen}} --dashboard {{dashboard}} --custom {{custom}} {{args}}

# Kompilasi ReScript tiap file berubah
res:
    npm --prefix web run res:dev

# Vite dev server, /api diproksikan ke server Rust
web:
    npm --prefix web run dev

# Pasang dependensi web
install:
    npm --prefix web ci

# Build rilis: web/dist + binary optimized
build:
    npm --prefix web run build
    cargo build --release

# Format, lint, dan tes, sama seperti CI
check:
    cargo fmt --all --check
    cargo clippy --all-targets -- -D warnings
    cargo test

# Rapikan format kode Rust
fmt:
    cargo fmt --all

# Matikan server gatekeeper yang masih jalan
[windows]
stop:
    -taskkill /F /IM gatekeeper.exe

[unix]
stop:
    -pkill -x gatekeeper
