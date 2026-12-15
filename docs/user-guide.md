# Panduan Pengguna (User Guide)

Panduan ini untuk pengguna yang ingin **menjalankan RustPulse** tanpa perlu
mengubah source code.

## Apa itu RustPulse?

RustPulse adalah aplikasi monitoring uptime/jaringan self-hosted yang ringan.
Satu binary berisi web UI, API, database SQLite, dan worker pengecekan.

Mendukung monitor:

- **HTTP/HTTPS** (status 2xx dianggap UP, ukur latency, peringatan expiry TLS)
- **ICMP Ping**
- **TCP port**

## Menjalankan

### Opsi A — dari source (butuh Rust)

Dari root proyek:

```bash
cargo run -- --host 127.0.0.1 --port 3000 --db-path ./rustpulse.db
```

### Opsi B — binary release

Build sekali:

```bash
cargo build --release
```

Lalu jalankan binary:

- Windows: `./target/release/rustpulse.exe`
- Linux/macOS: `./target/release/rustpulse`

Binary sudah memuat UI; tidak perlu Node.js, CDN, atau folder `frontend/`
saat runtime.

> Catatan: build release yang terdokumentasi saat ini berasal dari pengujian
> historis Windows x86_64 MSVC. Untuk platform lain, build di mesin/target
> tersebut. Lihat `HANDOVER.md` untuk bukti verifikasi historis.

## Setup pertama

1. Buka `http://127.0.0.1:3000` (atau host/port yang Anda pilih).
2. Jika belum ada admin, halaman login menampilkan form **initial setup**.
3. Buat akun admin (hanya sekali).
4. Login dan tambahkan monitor dari dashboard.

Halaman berguna:

- `/` — dashboard admin (perlu login)
- `/login` — login / setup awal
- `/status` — halaman status publik (read-only, tanpa login)
- `/health` — health check JSON (`status`, `setup_required`)

## Konfigurasi

Prioritas: **CLI > environment variable > default**. File `.env` opsional
(contoh: `.env.example`).

| CLI | Environment | Default | Keterangan |
| :--- | :--- | :--- | :--- |
| `--host` | `RUSTPULSE_HOST` | `0.0.0.0` | Alamat bind HTTP. |
| `--port` | `RUSTPULSE_PORT` | `3000` | Port HTTP. |
| `--db-path` | `RUSTPULSE_DB_PATH` | `./rustpulse.db` | Lokasi file SQLite. |
| `--retention-days` | `RUSTPULSE_RETENTION_DAYS` | `30` | Retensi heartbeat (1–3650 hari). |
| `--cleanup-interval-hours` | `RUSTPULSE_CLEANUP_INTERVAL_HOURS` | `6` | Interval cleanup (1–8760 jam). |
| — | `RUST_LOG` | `rustpulse=info,tower_http=info` | Level log. |

Contoh:

```bash
# Windows PowerShell
$env:RUSTPULSE_PORT=8080; ./target/release/rustpulse.exe

# Linux/macOS
RUSTPULSE_PORT=8080 ./target/release/rustpulse
```

## Mengelola monitor

Dari dashboard admin Anda bisa:

- menambah/mengubah/menghapus monitor (HTTP, Ping, TCP);
- pause/resume monitor saat maintenance;
- melihat riwayat heartbeat, latency, dan uptime (24j/7h/30h);
- mengelompokkan monitor dengan `group_name`;
- export/import konfigurasi monitor (JSON).

Catatan import/export:

- Export berisi **konfigurasi monitor saja** (bukan riwayat heartbeat).
- Import membuat monitor baru dari konfigurasi.

## Notifikasi

Channel notifikasi dikelola dari dashboard/API (perlu login):

- **Telegram**: butuh `bot_token` dan `chat_id`.
- **Webhook**: POST JSON ke URL Anda (cocok untuk Discord/Slack/endpoint internal).

Perilaku:

- Notifikasi dikirim saat transisi `UP -> DOWN` dan `DOWN -> UP`.
- Status `PENDING` (retry) tidak memicu notifikasi.
- Kredensial channel tidak ditampilkan kembali oleh API response.

## Backup & restore

Data utama ada di file SQLite (`rustpulse.db` secara default).

Backup sederhana (saat aplikasi berhenti lebih aman):

1. Salin file `.db`.
2. (Opsional) simpan juga hasil export konfigurasi monitor dari dashboard.

Jangan commit/copy-paste file `.db` ke publik; bisa berisi data operasional.

## Batasan yang perlu diketahui

- Status monitor: **UP**, **DOWN**, **PENDING**. `DEGRADED` belum didukung
  (latency tinggi hanya warning).
- Cookie sesi belum memakai atribut `Secure` (default diasumsikan HTTP
  LAN/self-hosted). Evaluasi sebelum expose publik di belakang HTTPS.
- Halaman status publik tidak menampilkan target/port/error internal.
- Hanya ada satu akun admin.

## Troubleshooting singkat

- **Port sudah dipakai:** ganti `--port` / `RUSTPULSE_PORT`.
- **Tidak bisa login setelah setup:** pastikan cookie diizinkan untuk host
  yang sama; coba browser private window.
- **Ping gagal:** ICMP bisa membutuhkan permission/capability tertentu di OS.
  Cek log (`RUST_LOG=rustpulse=debug`).
- **Perlu reset total (development):** hentikan aplikasi, hapus file `*.db`
  (dan `*.db-shm`/`*.db-wal` jika ada), lalu jalankan ulang. Ini menghapus semua data.

## Keamanan dasar

- Jangan expose instance langsung ke internet tanpa proteksi tambahan.
- Gunakan reverse proxy + HTTPS bila diakses dari jaringan tidak tepercaya.
- Simpan token Telegram/webhook sebagai rahasia.
- Gunakan password admin yang kuat.
