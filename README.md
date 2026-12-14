# RustPulse

Aplikasi **self-hosted uptime & network monitoring** yang ringan dan *agentless*
(serupa Uptime Kuma), dibangun sebagai **satu binary Rust** tanpa runtime
tambahan. Mendukung pengecekan **HTTP/HTTPS**, **ICMP ping**, dan **TCP port**,
dashboard real-time via **SSE**, halaman status publik, notifikasi
**Telegram/webhook**, autentikasi sesi, dan pembersihan data otomatis.

- **Status proyek:** Fase 1–6 selesai (detail, keputusan, dan bukti ada di
  `HANDOVER.md` bagian 2).
- **Versi package:** `0.1.0` (lihat `Cargo.toml`).
- **Lisensi:** MIT (sesuai metadata `Cargo.toml`; tambahkan file `LICENSE`
  bila akan didistribusikan).
- **Target:** Linux (x86_64/ARM64), Windows (x86_64), macOS (Intel/Apple Silicon).
  Build yang benar-benar diuji sejauh ini hanya **Windows x86_64 MSVC**.

> Proyek ini adalah folder mandiri. Riwayat pengembangan sebelumnya tidak
> tersedia sebagai repository Git di folder ini; semua informasi yang
> dibutuhkan untuk melanjutkan ada di dokumentasi dan source code di sini.

---

## 1. Peta dokumentasi

| Dokumen | Peran | Siapa yang mengubah |
| :--- | :--- | :--- |
| `README.md` | Pintu masuk: ringkasan, cara menjalankan, aturan dokumentasi. | Siapa saja, saat cara pakai/dokumentasi berubah. |
| `PRD.md` | Spesifikasi produk v1.0. **Dibekukan**; jangan diedit tanpa izin user. | Hanya dengan izin eksplisit user. |
| `HANDOVER.md` | **Sumber kebenaran tunggal** untuk status proyek, keputusan, implementasi, hasil verifikasi, dan pertanyaan terbuka. | Siapa saja yang menyelesaikan perubahan, pada bagian yang relevan. |
| `AGENTS.md` | Aturan kerja untuk agen AI / kontributor yang melanjutkan proyek. | Saat aturan kerja atau batasan proyek berubah. |

Aturan anti-konflik:

1. **Status dan bukti verifikasi hanya diumumkan di `HANDOVER.md`** (bagian
   Status & fase dan Verifikasi). Ringkasan satu baris di `README.md` boleh,
   tetapi harus selalu sinkron dan merujuk ke `HANDOVER.md`.
2. Jika implementasi berbeda dari `PRD.md`, catat perbedaannya di
   `HANDOVER.md` bagian "PRD vs implementasi". Jangan mengubah PRD.
3. Gunakan **path relatif** (`./target/release/...`) atau placeholder
   (`<root-proyek>`). Jangan menulis path absolut milik satu komputer.
4. Gunakan tanggal **ISO 8601** (`YYYY-MM-DD`) dan beri label
   **"historis"** untuk hasil build/ukur yang tidak dijalankan ulang di mesin
   pembaca.
5. Jangan mengklaim cross-compile, RSS, atau hasil test tanpa bukti nyata.

---

## 2. Prasyarat

Wajib:

- Rust stable minimal **1.82** (lihat `rust-version` di `Cargo.toml`).
- Compiler C untuk `ring` (rustls) dan SQLite bundled:
  - **Windows:** Visual Studio Build Tools 2022 + VCTools + Windows SDK.
  - **Linux:** `build-essential` atau `clang`.
  - **macOS:** Xcode Command Line Tools.

Opsional (hanya untuk regenerate CSS):

- Node.js + npm (Tailwind dibangun lokal; tidak dibutuhkan saat runtime).

Semua perintah di bawah dijalankan dari **root folder proyek** (folder yang
berisi `Cargo.toml`), bukan dari path absolut tertentu.

---

## 3. Mulai cepat

### 3.1. Jalankan (debug)

```bash
cargo run -- --host 127.0.0.1 --port 3000 --db-path ./rustpulse.db
```

Buka `http://127.0.0.1:3000`:

- Jika belum ada admin, halaman `/login` menampilkan form **initial setup**.
- Setelah setup, login sebagai admin tunggal.
- Halaman status publik: `/status` (tanpa login).
- Health check: `http://127.0.0.1:3000/health`.

### 3.2. Build release

```bash
cargo build --release
```

Binary:

- Windows: `./target/release/rustpulse.exe`
- Linux/macOS: `./target/release/rustpulse`

Binary sudah memuat UI (`rust-embed`); tidak perlu `node_modules`, CDN, atau
folder frontend eksternal saat runtime.

### 3.3. Verifikasi standar

```bash
cargo fmt --all -- --check
cargo check
cargo test
cargo clippy --all-targets
```

Catatan:

- `cargo check` dan `cargo fmt --all -- --check` wajib bersih.
- `cargo clippy` bisa berbeda antar toolchain; jangan mengubah perilaku hanya
  untuk memuaskan clippy.
- Di PowerShell, redirect `2>&1` bisa membuat exit code cargo menyesatkan.
  Gunakan pola `cmd /c "cargo check"` lalu periksa `$LASTEXITCODE`.

### 3.4. Regenerate CSS frontend (hanya bila markup berubah)

```bash
npm install
npm run build:css
```

Sumber: `frontend/assets/tailwind.css`. Hasil: `frontend/assets/app.css`
**di-commit** karena di-embed ke binary.

---

## 4. Konfigurasi

Prioritas: **CLI > environment > default**. `.env` dimuat otomatis bila ada;
file `.env` tidak wajib.

| CLI | Environment | Default | Keterangan |
| :--- | :--- | :--- | :--- |
| `--host` | `RUSTPULSE_HOST` | `0.0.0.0` | Alamat bind HTTP. |
| `--port` | `RUSTPULSE_PORT` | `3000` | Port HTTP. |
| `--db-path` | `RUSTPULSE_DB_PATH` | `./rustpulse.db` | File SQLite. |
| `--retention-days` | `RUSTPULSE_RETENTION_DAYS` | `30` | Retensi heartbeat (1–3650 hari). |
| `--cleanup-interval-hours` | `RUSTPULSE_CLEANUP_INTERVAL_HOURS` | `6` | Interval cleanup (1–8760 jam). |
| — | `RUST_LOG` | `rustpulse=info,tower_http=info` | Filter tracing. |

Contoh `.env` tersedia di `.env.example`.

---

## 5. Endpoint penting

| Method & path | Auth | Fungsi |
| :--- | :--- | :--- |
| `GET /health` | publik | Status DB + `setup_required`. |
| `GET /`, `/login`, `/status` | publik | UI yang di-embed. |
| `GET /assets/*path` | publik | CSS/JS yang di-embed. |
| `POST /api/auth/setup` | publik (sekali) | Buat admin pertama. |
| `POST /api/auth/login` / `logout` | publik | Sesi cookie. |
| `GET /api/auth/me` | sesi | Admin aktif. |
| `GET/POST /api/monitors` | sesi | List / buat monitor. |
| `GET/PATCH/DELETE /api/monitors/:id` | sesi | Detail / ubah / hapus. |
| `POST /api/monitors/:id/pause` / `resume` | sesi | Pause / resume. |
| `GET /api/monitors/:id/heartbeats` | sesi | Riwayat heartbeat. |
| `GET /api/monitors/:id/uptime` | sesi | Uptime 24j/7h/30h. |
| `GET /api/monitors/export` / `POST .../import` | sesi | Backup/restore konfigurasi. |
| `GET /api/stats`, `/api/groups` | sesi | Ringkasan dashboard. |
| `GET/POST/PATCH/DELETE /api/notification-channels...` | sesi | CRUD channel; kredensial diredaksi. |
| `GET /api/events` | sesi | SSE dashboard. |
| `GET /api/public/status`, `/api/public/events` | publik | Status tersanitasi (tanpa target/error internal). |

Detail lengkap ada di `HANDOVER.md` dan source code `src/api/`.

---

## 6. Batasan yang diketahui

- **Status hanya `UP`, `DOWN`, `PENDING`.** `DEGRADED` belum diimplementasikan;
  latency di atas ambang hanya dicatat sebagai warning.
- **Cookie sesi belum memakai `Secure`.** Default deployment diasumsikan HTTP
  LAN/self-hosted. Jika di belakang HTTPS, perlu keputusan perubahan.
- **Build & ukuran memori** yang terdokumentasi berasal dari pengujian historis
  di Windows MSVC. Bukan bukti untuk Linux/macOS.
- **Tidak ada Git history** di folder ini; simpan backup folder secara utuh
  atau inisialisasi repository baru bila diperlukan.
- **Jangan commit** `.env`, `*.db`, `*.db-shm`, `*.db-wal` (sudah ada di
  `.gitignore`).

---

## 7. Cara memperbarui dokumentasi

Saat menyelesaikan perubahan kode:

1. Perbarui `HANDOVER.md`:
   - tanggal "Terakhir diperbarui";
   - status/fase bila berubah;
   - keputusan baru di bagian keputusan;
   - hasil verifikasi dengan label tanggal + OS/toolchain;
   - pertanyaan terbuka (hapus yang sudah dijawab).
2. Perbarui `README.md` hanya jika cara menjalankan, konfigurasi, endpoint, atau
   prasyarat berubah.
3. Perbarui `AGENTS.md` hanya jika aturan kerja/batasan berubah.
4. Jangan mengubah `PRD.md` tanpa izin user.
5. Pastikan tidak ada path absolut, nama user, atau nama mesin di dokumentasi.
6. Laporkan file yang diubah dan hasil verifikasi; berhenti menunggu
   konfirmasi untuk pekerjaan berikutnya.
