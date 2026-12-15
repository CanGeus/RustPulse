# Panduan Developer (Development Guide)

Panduan ini untuk kontributor/developer yang ingin memodifikasi atau
mengembangkan RustPulse.

## Prasyarat

- Rust stable **>= 1.82** (lihat `rust-version` di `Cargo.toml`).
- Compiler C (untuk `ring`/rustls dan SQLite bundled):
  - Windows: Visual Studio Build Tools (MSVC)
  - Linux: `build-essential` atau `clang`
  - macOS: Xcode Command Line Tools
- Node.js + npm **opsional**, hanya jika mengubah markup Tailwind.

Jalankan perintah dari root proyek (folder yang berisi `Cargo.toml`).

## Perintah utama

```bash
# jalankan lokal
cargo run -- --host 127.0.0.1 --port 3000 --db-path ./rustpulse.db

# verifikasi (baseline)
cargo fmt --all -- --check
cargo check
cargo test

# opsional
cargo clippy --all-targets
cargo build --release
```

Catatan Windows PowerShell: redirect `2>&1` bisa menyesatkan exit code.
Gunakan:

```powershell
cmd /c "cargo check"
$LASTEXITCODE
```

## Struktur proyek

```text
<root-proyek>/
├── Cargo.toml
├── migrations/                # SQL migrations (auto-run at startup)
│   ├── 001_init.sql
│   └── 002_sessions.sql
├── frontend/                  # embedded UI assets
│   ├── index.html             # dashboard admin
│   ├── login.html             # login + initial setup
│   ├── status.html            # public status page
│   └── assets/
│       ├── app.js
│       ├── tailwind.css       # Tailwind source
│       └── app.css            # built CSS (committed, embedded)
└── src/
    ├── main.rs                # startup + graceful shutdown
    ├── config.rs              # CLI/env config
    ├── db.rs                  # SQLite pool, migrations, cleanup
    ├── models.rs              # DB/API models
    ├── worker.rs              # scheduler, retry, transitions
    ├── notifier.rs            # Telegram/webhook notifications
    ├── checker/               # monitor check implementations
    │   ├── mod.rs
    │   ├── http.rs
    │   ├── ping.rs
    │   └── tcp.rs
    └── api/                   # Axum routes
        ├── mod.rs             # router/state/error/middleware
        ├── auth.rs
        ├── monitors.rs
        ├── channels.rs
        ├── public.rs
        ├── assets.rs
        └── sse.rs
```

## Arsitektur singkat

- `main.rs` menyalakan komponen berurutan: config -> DB/migrasi -> bind listener
  -> worker -> notifier -> cleanup -> Axum server.
- `worker.rs` menjalankan satu task per monitor aktif, rekonsiliasi tiap 30 detik,
  menyimpan setiap percobaan ke `heartbeats`, dan broadcast transisi `UP<->DOWN`.
- `notifier.rs` subscribe ke transisi worker dan mengirim ke channel aktif.
- `api/public.rs` hanya mengekspos data tersanitasi (tanpa target/port/error
  internal).
- Frontend di-embed lewat `rust-embed` (`src/api/assets.rs`).

Detail keputusan/desain ada di `HANDOVER.md`.

## Aturan penting (jangan dilanggar)

- **Jangan tambah `openssl` / `native-tls`.** Pakai `rustls-tls`.
- DB hanya **SQLite via `sqlx`**.
- **Jangan edit migration yang sudah pernah dijalankan.** Buat migration baru.
- Jangan commit `.env` atau file `*.db*`.
- Endpoint publik harus tetap tersanitasi.
- Setelah perubahan, verifikasi dengan `cargo fmt`, `cargo check`, `cargo test`.
- Jangan klaim hasil test/build/cross-compile yang tidak benar-benar dijalankan.

Lihat juga `AGENTS.md` untuk aturan kerja lengkap.

## Database & migration

- Migration ada di `migrations/` dan dijalankan otomatis saat startup
  (`sqlx::migrate!`).
- Gunakan query runtime `sqlx::query` / `sqlx::query_as` (bukan macro compile-time
  yang butuh `DATABASE_URL`).
- Jika butuh perubahan skema: tambah file migration baru bernomor urut.

## Frontend / Tailwind

Sumber CSS: `frontend/assets/tailwind.css`  
Output (di-commit, di-embed): `frontend/assets/app.css`

Regenerate hanya saat markup/class berubah:

```bash
npm install
npm run build:css
```

Saat runtime tidak butuh Node/npm.

## Menambah fitur dengan aman

### Menambah tipe checker baru
1. Tambah implementasi di `src/checker/`.
2. Daftarkan di dispatcher `src/checker/mod.rs`.
3. Perluas model/validasi/API/UI sesuai kebutuhan.
4. Jika butuh skema baru, buat migration baru.
5. Tambah test.

### Menambah endpoint/API
1. Tambah handler di modul `src/api/*`.
2. Daftarkan route di `src/api/mod.rs`.
3. Pastikan auth/publik sesuai desain (jangan bocorkan data sensitif ke publik).
4. Update docs (`README.md` ringkas, `docs/*`/`HANDOVER.md` sesuai dampak).

## Dokumentasi yang harus dijaga

- `README.md`: pintu masuk singkat.
- `docs/user-guide.md`: panduan pengguna.
- `docs/development.md`: panduan developer (file ini).
- `HANDOVER.md`: sumber kebenaran status/keputusan/verifikasi.
- `AGENTS.md`: aturan kerja.
- `PRD.md`: dibekukan (jangan diubah tanpa izin user).

Prinsip: gunakan path relatif, tanggal ISO (`YYYY-MM-DD`), dan jangan tulis
kredensial/path mesin lokal ke dokumen. Tandai hasil verifikasi historis.