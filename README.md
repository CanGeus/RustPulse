# RustPulse

Aplikasi **self-hosted uptime & network monitoring** yang ringan dan *agentless*.
RustPulse dibangun sebagai **satu binary Rust** (UI di-embed) tanpa runtime
tambahan seperti Node.js, Python, atau Docker.

Mendukung pengecekan **HTTP/HTTPS**, **ICMP ping**, dan **TCP port**, dashboard
real-time (SSE), halaman status publik, notifikasi Telegram/webhook, autentikasi
admin, dan pembersihan data otomatis.

- **Status:** Fase 1–6 selesai (lihat [`HANDOVER.md`](HANDOVER.md) untuk status/detail/verifikasi).
- **Versi package:** `0.1.0` (`Cargo.toml`)
- **Lisensi:** [MIT](LICENSE)
- **Platform target:** Linux (x86_64/ARM64), Windows (x86_64), macOS (Intel/Apple Silicon).  
  *Build yang diverifikasi secara historis: Windows x86_64 MSVC (lihat `HANDOVER.md`).*

## Dokumentasi

Pilih panduan sesuai kebutuhan:

| Dokumen | Untuk siapa | Isi |
| :--- | :--- | :--- |
| [`docs/user-guide.md`](docs/user-guide.md) | **Pengguna** | Cara menjalankan, setup awal, konfigurasi, backup, troubleshooting. |
| [`docs/development.md`](docs/development.md) | **Developer** | Setup dev, struktur kode, aturan perubahan, test/build. |
| [`HANDOVER.md`](HANDOVER.md) | Maintainer/kontributor | Sumber kebenaran status, keputusan desain, verifikasi, pertanyaan terbuka. |
| [`AGENTS.md`](AGENTS.md) | Agen AI/kontributor | Aturan kerja dan batasan teknis. |
| [`PRD.md`](PRD.md) | Referensi produk | Spesifikasi produk v1.0 (**dibekukan**, jangan diubah tanpa izin). |

## Mulai cepat (pengguna)

Prasyarat untuk build dari source: Rust stable >= 1.82 + compiler C.
(Lihat [panduan pengguna](docs/user-guide.md) untuk detail.)

```bash
# jalankan dari root proyek
cargo run -- --host 127.0.0.1 --port 3000 --db-path ./rustpulse.db
```

Lalu buka `http://127.0.0.1:3000`:

- `/login` — setup admin pertama (sekali) lalu login.
- `/` — dashboard admin.
- `/status` — halaman status publik (tanpa login).
- `/health` — health check.

Build release:

```bash
cargo build --release
```

Binary hasil build: `./target/release/rustpulse` (Linux/macOS) atau
`./target/release/rustpulse.exe` (Windows). UI sudah ter-embed di binary.

## Konfigurasi ringkas

Prioritas: **CLI > environment variable > default** (`.env` opsional).

| CLI | Environment | Default | Keterangan |
| :--- | :--- | :--- | :--- |
| `--host` | `RUSTPULSE_HOST` | `0.0.0.0` | Alamat bind HTTP |
| `--port` | `RUSTPULSE_PORT` | `3000` | Port HTTP |
| `--db-path` | `RUSTPULSE_DB_PATH` | `./rustpulse.db` | Path file SQLite |
| `--retention-days` | `RUSTPULSE_RETENTION_DAYS` | `30` | Retensi heartbeat (hari) |
| `--cleanup-interval-hours` | `RUSTPULSE_CLEANUP_INTERVAL_HOURS` | `6` | Interval cleanup (jam) |
| — | `RUST_LOG` | `rustpulse=info,tower_http=info` | Filter log |

Contoh: lihat [`.env.example`](.env.example).

## Untuk developer

```bash
cargo fmt --all -- --check
cargo check
cargo test
```

Lihat [`docs/development.md`](docs/development.md) untuk struktur proyek,
alur kerja, dan aturan teknis.

## Batasan penting

- Status monitor saat ini: **UP**, **DOWN**, **PENDING** (`DEGRADED` belum didukung).
- Cookie sesi belum memakai `Secure` (default untuk HTTP LAN/self-hosted).
- Endpoint publik tidak mengekspos target/port/error internal.
- Jangan commit `.env` atau file `*.db*`.

## Kontribusi / perubahan

- Untuk perubahan kode, ikuti [`AGENTS.md`](AGENTS.md) dan [`docs/development.md`](docs/development.md).
- Jangan mengubah `PRD.md` tanpa izin.
- Jangan mengedit migration yang sudah ada; buat migration baru.
- Gunakan path relatif di dokumentasi dan jangan menulis kredensial.

<!-- Dokumentasi ini sengaja ringkas. Detail status/keputusan/verifikasi ada di HANDOVER.md. -->
