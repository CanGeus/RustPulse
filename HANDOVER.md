# HANDOVER — RustPulse

**Status proyek:** Fase 1–6 selesai (implementasi + verifikasi historis).
**Terakhir diperbarui:** 2026-12-15
**Versi dokumen:** 2.0 (ditulis ulang agar portabel dan bebas path mesin)
**Package Cargo:** `rustpulse` (versi `0.1.0`)
**Dokumen acuan produk:** `PRD.md` v1.0 — **dibekukan, jangan diedit tanpa izin user**.

> Dokumen ini adalah **sumber kebenaran tunggal** untuk status proyek,
> keputusan teknis, hasil verifikasi, dan pertanyaan terbuka. `README.md`
> menjelaskan cara menjalankan; `AGENTS.md` berisi aturan kerja;
> `PRD.md` berisi spesifikasi produk awal.

---

## 1. Tentang dokumen ini

### 1.1. Prinsip

- Dokumen harus bisa dibaca dan diperbarui **di komputer mana pun, oleh siapa pun**.
- Gunakan **path relatif** (`./target/release/...`) atau placeholder
  (`<root-proyek>`). Jangan menulis path absolut, nama user, atau nama mesin.
- Gunakan tanggal **ISO 8601** (`YYYY-MM-DD`).
- Bedakan **kondisi saat ini** dan **catatan historis**. Hasil build/test/ukur
  yang tidak dijalankan ulang di mesin pembaca wajib diberi label "historis".
- Jangan mengklaim hasil yang belum benar-benar dijalankan.

### 1.2. Kapan memperbarui apa

| Perubahan | Perbarui |
| :--- | :--- |
| Status fase / keputusan / hasil verifikasi / pertanyaan terbuka | `HANDOVER.md` |
| Cara install, menjalankan, konfigurasi, daftar endpoint | `README.md` |
| Aturan kerja agen, batasan stack/keamanan | `AGENTS.md` |
| Spesifikasi produk | `PRD.md` — hanya dengan izin user |

### 1.3. Riwayat & portabilitas

- Kode awalnya dibuat dengan bantuan agen AI di komputer lain, lalu dipindahkan
  sebagai folder proyek mandiri.
- Folder ini sekarang adalah **repository Git** (`origin` mengarah ke GitHub
  `CanGeus/RustPulse`). Riwayat commit bisa berubah; dokumentasi tetap harus
  memuat konteks penting yang dibutuhkan untuk melanjutkan pekerjaan.
- Dokumentasi tidak boleh bergantung pada lokasi folder. Perintah selalu
  dijalankan dari root proyek (folder yang berisi `Cargo.toml`).

---

## 2. Ringkasan proyek & status

RustPulse adalah aplikasi **self-hosted uptime & network monitoring** yang
ringan dan *agentless*, dibangun sebagai **satu binary Rust** tanpa runtime
tambahan. Fokus: konsumsi memori rendah, SQLite satu file, UI yang di-embed,
dan deployment tanpa Node/CDN.

### 2.1. Status fase

| Fase | Status | Ringkasan |
| :--- | :--- | :--- |
| 1 — Inisialisasi & Database | ✅ Selesai | Cargo, config CLI/env, SQLite pool, migration, health. |
| 2 — Monitoring Engine & Worker | ✅ Selesai | Checker HTTP/ping/TCP, retry, heartbeat, cancellation, transisi. |
| 3 — REST API & SSE | ✅ Selesai | Auth cookie, CRUD monitor, statistik, import/export, SSE. |
| 4 — Notifikasi & Cleanup | ✅ Selesai | Telegram/webhook, CRUD channel, cleanup retensi. |
| 5 — Frontend & Embedding | ✅ Selesai | Dashboard/login/status, Tailwind lokal, rust-embed, endpoint publik tersanitasi. |
| 6 — Testing & Release | ✅ Selesai | fmt/check/test/clippy, release build, smoke test, ukuran/RSS (historis). |

**Tidak ada pekerjaan aktif.** Perubahan baru di luar riwayat fase dianggap
**change request** dan harus disepakati dulu dengan user.

### 2.2. Fakta kunci

- Stack wajib: `tokio`, `axum` 0.7, `sqlx` + SQLite, `reqwest` dengan
  `rustls-tls`, `surge-ping`, `rust-embed`, `argon2`, `clap` + `dotenvy`.
- **Dilarang** menambahkan `openssl` atau `native-tls`.
- Database hanya SQLite via `sqlx`; migration lama tidak boleh diedit.
- UI di-embed dari `frontend/`; `frontend/assets/app.css` di-commit.
- Build/ukur yang tercatat hanya untuk **Windows x86_64 MSVC**. Tidak ada klaim
  cross-compile Linux/macOS.

---

## 3. Menjalankan & memverifikasi

Panduan lengkap ada di `README.md`. Ringkasan:

```bash
# dari root proyek
cargo run -- --host 127.0.0.1 --port 3000 --db-path ./rustpulse.db

# verifikasi
cargo fmt --all -- --check
cargo check
cargo test
cargo clippy --all-targets

# release
cargo build --release
```

Prasyarat: Rust stable ≥ 1.82 dan compiler C (MSVC Build Tools di Windows,
`build-essential`/`clang` di Linux, Xcode CLT di macOS) karena `ring` dan
SQLite bundled. Node hanya dibutuhkan untuk regenerate CSS.

Konfigurasi: CLI menang atas environment; `.env` opsional. Flag/env/default
tercatat di `README.md` dan `src/config.rs`.

Health check:

```bash
curl http://127.0.0.1:3000/health
```

Respons sehat memuat `status: "ok"` dan `setup_required` (true bila belum ada
admin).

---

## 4. Struktur proyek

```text
<root-proyek>/
├── Cargo.toml / Cargo.lock
├── .env.example
├── .gitignore
├── package.json / package-lock.json   # build Tailwind (dev-only)
├── README.md                          # pintu masuk & cara pakai
├── PRD.md                             # spesifikasi produk (dibekukan)
├── HANDOVER.md                        # dokumen ini
├── AGENTS.md                          # aturan kerja agen/kontributor
├── migrations/
│   ├── 001_init.sql                   # skema awal
│   └── 002_sessions.sql               # sesi login persisten
├── frontend/
│   ├── index.html                     # dashboard admin
│   ├── login.html                     # login + initial setup
│   ├── status.html                    # status publik
│   └── assets/
│       ├── app.js                     # logika UI + SSE
│       ├── tailwind.css               # sumber Tailwind
│       └── app.css                    # hasil build, di-commit & di-embed
└── src/
    ├── main.rs                        # entry point + lifecycle
    ├── config.rs                      # CLI/env
    ├── db.rs                          # pool, migrasi, cleanup
    ├── models.rs                      # model DB + payload API
    ├── worker.rs                      # scheduler, retry, heartbeat, transisi
    ├── notifier.rs                    # Telegram + webhook
    ├── checker/
    │   ├── mod.rs                     # dispatcher & tipe hasil
    │   ├── http.rs                    # HTTP + latency + TLS expiry
    │   ├── ping.rs                    # ICMP
    │   └── tcp.rs                     # TCP handshake
    └── api/
        ├── mod.rs                     # router, state, error, middleware
        ├── auth.rs                    # setup, login, logout, me
        ├── monitors.rs                # CRUD, stats, uptime, export/import
        ├── channels.rs                # CRUD channel + redaksi kredensial
        ├── public.rs                  # status & SSE publik tersanitasi
        ├── assets.rs                  # handler rust-embed
        └── sse.rs                     # SSE dashboard
```

`target/`, `node_modules/`, `.env`, dan file `*.db`/WAL diabaikan
`.gitignore` dan tidak boleh di-commit.

---

## 5. Arsitektur & alur data

### 5.1. Startup dan shutdown

Urutan di `src/main.rs`:

1. Init tracing (`RUST_LOG`, default `rustpulse=info,tower_http=info`).
2. Load config → init DB + auto-migration.
3. Bind TCP listener.
4. Start monitoring worker.
5. Start notifier (berlangganan transisi worker).
6. Start cleanup heartbeat.
7. Serve router: `/health` + asset UI + `/api`.
8. Saat shutdown: server berhenti → **notifier → worker → cleanup → pool SQLite**.

Graceful shutdown menangani `Ctrl+C` di semua platform dan `SIGTERM` di Unix.

### 5.2. Worker monitoring

- Satu task Tokio per monitor aktif (`is_active = 1`).
- Supervisor merekonsiliasi monitor setiap **30 detik**; perubahan konfigurasi
  me-restart task, pause/delete menghentikan task, tanpa duplikasi.
- `WorkerHandle::reload()` memicu rekonsiliasi segera (dipanggil setelah CRUD).
- Setiap percobaan disimpan ke `heartbeats`:
  - sukses → `UP`, streak reset;
  - gagal di bawah `max_retries` → `PENDING` + `error_message`;
  - gagal mencapai `max_retries` berturut-turut → `DOWN`.
- `max_retries` = jumlah kegagalan berturut-turut (minimum 1). Recovery ke
  `UP` pada keberhasilan pertama.
- Latency di atas `latency_threshold_ms` hanya `tracing::warn!`; status tetap
  `UP` (skema belum mendukung `DEGRADED`).
- Status terkonfirmasi terakhir (`UP`/`DOWN`) dibaca dari heartbeat saat task
  mulai, sehingga restart tidak kehilangan konteks. Status awal setelah
  startup **bukan** transisi.
- Transisi `UP -> DOWN` dan `DOWN -> UP` disiarkan via
  `tokio::sync::broadcast` (`WorkerHandle::subscribe()`). `PENDING` tidak
  dianggap transisi.

### 5.3. Checker

- **HTTP/HTTPS:** satu `reqwest::Client` reusable, `rustls-tls`,
  `tls_info(true)`, redirect maks. 10. Status `200..=299` = sukses; selain itu
  `DOWN` dengan pesan status. Expiry TLS diambil dari `reqwest::tls::TlsInfo`
  + `x509-parser`; warning bila sisa < 14 hari. Tidak ada handshake manual.
- **Ping:** `surge-ping`; target IP literal dipakai langsung, hostname
  di-resolve via `tokio::net::lookup_host`; error socket/permission/DNS
  dikembalikan sebagai heartbeat error, bukan panic.
- **TCP:** `TcpStream::connect` + timeout; `port` wajib valid `u16`.

Kegagalan jaringan adalah hasil `DOWN`/error heartbeat, bukan `CheckError`.
`CheckError` hanya untuk konfigurasi monitor yang tidak valid.

### 5.4. Notifikasi

- Notifier berlangganan `WorkerHandle::subscribe()`; hanya transisi `UP`/`DOWN`
  yang dikirim. `PENDING` tidak dikirim.
- Channel aktif dibaca dari `notification_channels`; pengiriman konkuren dengan
  timeout 10 detik per request.
- Telegram: `POST https://api.telegram.org/bot<token>/sendMessage` dengan
  `chat_id` + teks terstruktur.
- Webhook: JSON POST dengan `event`, `status`, `monitor_id`, `monitor_name`,
  `target`, `previous`, `error_message`, `occurred_at`, plus `text`/`content`.
- Kegagalan satu channel hanya di-log (`warn`); loop tidak berhenti.
- Kredensial **tidak boleh** muncul di log atau response API.

### 5.5. Auth & sesi

- Single admin. `POST /api/auth/setup` hanya sekali; setelah `users` terisi
  akan ditolak (409).
- Password di-hash Argon2id.
- Sesi disimpan di tabel `sessions` (migration `002`), token 32 byte acak
  di-encode hex, umur 7 hari. Sesi kedaluwarsa dibersihkan saat login.
- Cookie `rustpulse_session`: `HttpOnly`, `Path=/`, `SameSite=Lax`.
  **Belum memakai `Secure`** (default HTTP LAN/self-hosted).
- Middleware `require_auth` memvalidasi `expires_at > now` dan menyisipkan
  `AuthUser`.

### 5.6. SSE & endpoint publik

- `GET /api/events` (sesi): event awal `snapshot` berisi monitor + status
  terakhir, lalu event `status` untuk setiap transisi. `RecvError::Lagged`
  dikirim sebagai event `lagged` agar klien refetch. Keep-alive 15 detik.
- `/api/public/status` dan `/api/public/events` **wajib tersanitasi**:
  hanya nama, grup, tipe, status, latency, waktu cek, dan 30 heartbeat terakhir.
  Jangan menambahkan target, port, error internal, atau field
  `StatusTransition` internal ke payload publik.
- `PENDING` tetap tampil publik sebagai "retrying" tanpa error internal.

### 5.7. Cleanup retensi

- `db::CleanupHandle` berjalan saat startup lalu setiap interval.
- Menghapus heartbeat lebih lama dari retensi, lalu `PRAGMA optimize`.
- Default 30 hari / 6 jam; dapat diubah via CLI/env. Jangan hardcode di worker.

### 5.8. Frontend

- `#[derive(RustEmbed)] #[folder = "frontend/"]` menyajikan `/`, `/login`,
  `/status`, dan `/assets/*path` langsung dari binary.
- MIME via `mime_guess`; cache `no-cache`.
- Tailwind lokal: `frontend/assets/tailwind.css` sumber,
  `frontend/assets/app.css` hasil build di-commit dan di-embed.
- Runtime tidak membutuhkan Node, CDN, atau file UI eksternal.

---

## 6. Keputusan desain final

1. **Axum 0.7.x**, path parameter `/:id` (bukan `/{id}`). Upgrade ke 0.8
   memerlukan penyesuaian route.
2. **SQLx runtime query** (`sqlx::query`, `query_as`) agar build tidak butuh
   `DATABASE_URL`. Fitur `macros` aktif, tetapi tidak ada query compile-time.
3. **Status hanya `UP`, `DOWN`, `PENDING`.** `DEGRADED` tidak ditulis ke DB;
   latency tinggi hanya warning. Status degraded persisten butuh keputusan user
   + migration baru.
4. **SSL expiry** memakai `reqwest::tls::TlsInfo` + `x509-parser`; tanpa
   OpenSSL/native-tls dan tanpa handshake manual.
5. **Sesi di tabel `sessions`** (`migrations/002_sessions.sql`), bukan
   in-memory. Migration `001` tidak diubah. Single admin, setup sekali.
6. **Setiap percobaan retry disimpan** ke `heartbeats` sebagai `PENDING`
   (keputusan Fase 2). Uptime mengabaikan `PENDING`.
7. **Transisi** hanya `UP <-> DOWN`; status awal setelah restart bukan
   transisi. Notifier dan SSE berlangganan broadcast yang sama.
8. **Notifikasi** hanya pada transisi `UP -> DOWN` / `DOWN -> UP`; `PENDING`
   tidak dikirim.
9. **Channel via CRUD API** terproteksi. `config_json` Telegram =
   `{bot_token, chat_id}`, webhook = `{url}`. Response meredaksi kredensial;
   PATCH tanpa `config` mempertahankan nilai tersimpan.
10. **Endpoint publik tersanitasi** (tanpa target/port/error internal/field
    internal). Jangan memakai payload `StatusTransition` internal untuk publik.
11. **Cleanup** memakai `db::CleanupHandle` + `PRAGMA optimize`, dapat
    dikonfigurasi. Jangan hardcode.
12. **Asset di-embed** dari folder `frontend/`; jangan menyajikan UI dari disk
    saat runtime.
13. **Tailwind lokal**; `app.css` di-commit. Regenerate hanya saat markup
    berubah.
14. **`[lints.cargo] unused_dependencies = "allow"`** dipertahankan dengan
    sengaja. Jangan hapus tanpa memeriksa seluruh dependensi.
15. **Cookie belum `Secure`**; keputusan untuk HTTPS/reverse proxy masih
    terbuka (lihat bagian 11).

---

## 7. Implementasi per fase

### 7.1. Fase 1 — Inisialisasi & Database

- `Cargo.toml`: seluruh dependensi lintas platform dideklarasikan; `reqwest`
  `default-features = false` + `rustls-tls`; profil release `opt-level="z"`,
  LTO, `codegen-units=1`, `panic="abort"`, `strip`.
- `config.rs`: flag `--host`, `--port`, `--db-path`, `--retention-days`,
  `--cleanup-interval-hours`; env setara; `.env` opsional; CLI menang.
- `db.rs`: parent directory dibuat, `create_if_missing`, `foreign_keys`,
  WAL, `synchronous=Normal`, busy timeout 5 detik, pool maks. 5 / min. 1,
  acquire timeout 10 detik, auto-migration `sqlx::migrate!("./migrations")`.
- `models.rs`: model DB + payload API; status/tipe disimpan sebagai `String`
  sesuai kolom TEXT + CHECK; enum untuk validasi/serialisasi.
- `main.rs`: health endpoint + graceful shutdown.
- Smoke test historis: migrasi berjalan, health `ok`, `setup_required=true`.

### 7.2. Fase 2 — Monitoring Engine & Worker

- `checker/mod.rs`: `CheckOutcome`, `TlsExpiry`, `CheckError`, dispatcher,
  timeout fallback 5000 ms.
- `checker/http.rs`: 2xx sukses, latency, TLS expiry, pesan error terbaca.
- `checker/ping.rs`: IPv4/IPv6, resolusi hostname, error non-panic.
- `checker/tcp.rs`: timeout handshake, validasi port.
- `worker.rs`: supervisor 30 detik, task per monitor, cancellation token,
  restart-on-change, retry `PENDING -> DOWN`, simpan setiap heartbeat,
  broadcast transisi.
- Verifikasi historis: 16 test lulus, termasuk end-to-end worker dan ping
  loopback Windows.

### 7.3. Fase 3 — REST API & SSE

- `migrations/002_sessions.sql`: tabel `sessions` + index `expires_at`.
- `api/auth.rs`: setup atomik, login Argon2, logout, me, middleware cookie.
  Validasi username 3–64 (`[A-Za-z0-9._-]`), password 8–128.
- `api/monitors.rs`: list/detail dengan heartbeat terakhir (window function,
  bukan N+1), create/patch/delete, pause/resume, heartbeats, uptime, stats,
  groups, export/import.
- Validasi monitor: nama/group/target; `interval_sec` 1–86400;
  `timeout_ms` 1–120000; `max_retries` 1–100; TCP port wajib; HTTP URL absolut
  `http`/`https`; ping host tanpa scheme. HTTP/ping port dinormalisasi `null`.
- `PATCH` memakai nested `Option` + `deserialize_some`: field absen = tidak
  berubah, `null` = dikosongkan (`port`, `latency_threshold_ms`).
- Setiap mutasi memanggil `WorkerHandle::reload()`.
- `api/sse.rs`: snapshot + status + lagged + keep-alive.
- `api/mod.rs`: `AppState`, `ApiError` JSON tanpa detail DB.
- Statistik: uptime = `UP/(UP+DOWN)`, `PENDING` diabaikan; window tanpa
  heartbeat = `100.0`; `DashboardStats.pending` dari heartbeat terakhir
  `PENDING`.
- Verifikasi historis: 45 test total, smoke test HTTP + cookie + SSE + worker.

### 7.4. Fase 4 — Notifikasi & Cleanup

- `notifier.rs`: subscriber transisi, channel aktif, konkuren, timeout 10 detik,
  Telegram + webhook, error per channel di-log.
- `api/channels.rs`: CRUD channel terproteksi; validasi nama maks. 128,
  tipe `telegram`/`webhook`, kredensial Telegram wajib, URL webhook absolut;
  PATCH parsial; `is_active` bisa dinonaktifkan.
- `db.rs`: `cleanup_heartbeats` + `PRAGMA optimize`; `CleanupHandle`.
- `config.rs` + `.env.example`: retensi/interval.
- `main.rs`: notifier + cleanup lifecycle.
- Verifikasi historis: test validasi/payload/webhook nyata/channel aktif/
  cleanup/end-to-end worker → notifier.

### 7.5. Fase 5 — Frontend & Embedding

- `api/public.rs`: snapshot publik + SSE publik tersanitasi.
- `api/assets.rs`: rust-embed handler `/`, `/login`, `/status`,
  `/assets/*path`; route `/` plain-text lama dihapus.
- `api/channels.rs`: `ChannelResponse` meredaksi kredensial.
- `api/mod.rs` / `main.rs`: route publik di luar middleware sesi; asset router
  digabung sebelum API.
- `frontend/index.html` + `app.js`: dashboard, statistik, pencarian, grup,
  bar 30 heartbeat (CSS Grid responsif + legenda status), indikator *high latency*,
  CRUD monitor, detail uptime (tabel `overflow-x-auto`), pause/resume, delete
  via modal konfirmasi, import/export, CRUD channel, SSE + toast + indikator live.
- `frontend/login.html`: deteksi setup via `/health`, konfirmasi password saat
  setup, redirect ke `/`, palet utama Navy `#152b57`.
- `frontend/status.html`: ringkasan operasional (`Up`/`Down`/`Retrying`/`Monitors`),
  bar heartbeat + legenda, SSE publik, fallback refresh 30 detik, tanpa target.
- Tailwind lokal: token warna PRD (`#152b57` / `#efc629`), centering `<dialog>`
  (`margin: auto`), komponen manual, `npm run build:css`.
- Verifikasi historis: 45 test, asset/MIME, endpoint publik, proteksi 401,
  alur admin, redaksi token, SSE.

### 7.6. Fase 6 — Testing & Release

- fmt/check/test/clippy; release build; smoke test binary release.
- `cargo tree -i openssl-sys` / `native-tls` tidak menemukan dependensi
  terlarang.
- Verifikasi dan artefak historis tercatat di bagian 9.
- Tidak ada cross-compile Linux/macOS yang diklaim.

---

## 8. Kontrak API & perilaku penting

### 8.1. Auth

| Endpoint | Akses | Catatan |
| :--- | :--- | :--- |
| `POST /api/auth/setup` | publik, sekali | 409 setelah admin ada. |
| `POST /api/auth/login` | publik | Set cookie sesi. |
| `POST /api/auth/logout` | publik | Hapus sesi + cookie. |
| `GET /api/auth/me` | sesi | Admin aktif. |

### 8.2. Monitor

| Endpoint | Akses |
| :--- | :--- |
| `GET/POST /api/monitors` | sesi |
| `GET/PATCH/DELETE /api/monitors/:id` | sesi |
| `POST /api/monitors/:id/pause` / `resume` | sesi |
| `GET /api/monitors/:id/heartbeats?limit=30` | sesi |
| `GET /api/monitors/:id/uptime` | sesi |
| `GET /api/monitors/export` / `POST /api/monitors/import` | sesi |
| `GET /api/stats`, `GET /api/groups` | sesi |
| `GET /api/events` | sesi (SSE) |

### 8.3. Notification channel

| Endpoint | Akses |
| :--- | :--- |
| `GET/POST /api/notification-channels` | sesi |
| `GET/PATCH/DELETE /api/notification-channels/:id` | sesi |

### 8.4. Publik

| Endpoint | Akses |
| :--- | :--- |
| `GET /health` | publik |
| `GET /api/public/status` | publik |
| `GET /api/public/events` | publik (SSE) |
| `GET /`, `/login`, `/status`, `/assets/*path` | publik |

### 8.5. Import/export

Bundle JSON `{"monitors":[...]}` berisi **konfigurasi saja** (tanpa `id` atau
riwayat heartbeat). Import membuat monitor baru; tidak memulihkan riwayat.

---

## 9. Verifikasi historis

> **Penting:** angka di bawah adalah catatan historis saat fase dikerjakan,
> bukan jaminan untuk mesin/toolchain lain. Jalankan ulang verifikasi di mesin
> Anda sebelum mengklaim status.

| Pemeriksaan | Hasil historis |
| :--- | :--- |
| `cargo fmt --all -- --check` | ✅ bersih |
| `cargo check` | ✅ exit 0, tanpa warning |
| `cargo test` | ✅ 45 test lulus, 0 gagal |
| `cargo clippy --all-targets` | ✅ exit 0 saat itu |
| `cargo build --release` | ✅ exit 0 |
| Dependensi terlarang | ✅ tidak ada `openssl-sys`/`native-tls` |
| Smoke test release | ✅ health, UI, asset, auth, monitor UP, transisi DOWN, SSE dashboard + publik |
| Ukuran binary (Windows x86_64) | 4.642.304 byte (~4,43 MB) |
| RSS saat smoke test | ~10,3 MB working set; ~2,9 MB private (pengukuran singkat) |

Catatan:

- 45 test adalah jumlah atribut test di source saat dokumen ini diperbarui
  (26 `#[test]` + 19 `#[tokio::test]`). Hasil lulus tetap perlu diverifikasi
  ulang.
- Tidak ada build Linux/macOS. Jangan mengklaim cross-compile berhasil tanpa
  build di target tersebut (CI matrix atau mesin asli).
- Pengukuran RSS lokal singkat bukan bukti universal < 30 MB di semua OS/beban.

### 9.1. Verifikasi change request UI/UX (`2026-12-14`, Windows x86_64 MSVC)

| Pemeriksaan | Hasil |
| :--- | :--- |
| `npm run build:css` (Tailwind v4.3.5) | ✅ selesai (108 ms), `frontend/assets/app.css` diperbarui |
| `node --check frontend/assets/app.js` | ✅ exit 0 |
| `cargo fmt --all -- --check` | ✅ bersih |
| `cargo check` | ✅ exit 0, tanpa warning |
| `cargo test` | ✅ 45 test lulus, 0 gagal |

*Catatan:* `cargo clippy --all-targets` dan `cargo build --release` tidak dijalankan ulang pada change request UI/UX ini (angka release binary/RSS di atas tetap historis).

### 9.2. Verifikasi change request dokumentasi publik (`2026-12-15`, Windows x86_64 MSVC)

| Pemeriksaan | Hasil |
| :--- | :--- |
| `cargo fmt --all -- --check` | ✅ bersih |
| `cargo check` | ✅ exit 0 |
| `cargo test` | ✅ 45 test lulus, 0 gagal |

*Catatan:* tidak ada perubahan kode/migration. Perubahan hanya dokumentasi/struktur dokumen (`README.md` diringkas, tambah `docs/user-guide.md`, `docs/development.md`, `LICENSE`, dan koreksi konteks repo Git di `HANDOVER.md`).

---

## 10. PRD vs implementasi

| Hal | PRD | Implementasi saat ini |
| :--- | :--- | :--- |
| Tabel sesi | Tidak ada di skema awal | `sessions` via migration `002`. |
| `DEGRADED` | Opsional | Tidak didukung; hanya warning latency. |
| Channel notifikasi | Disebut fungsional | CRUD API penuh + redaksi kredensial. |
| Endpoint publik | Halaman `/status` | `/api/public/status` + SSE publik tersanitasi. |
| Asset UI | Tailwind lokal | `tailwind.css` sumber + `app.css` hasil build di-commit. |
| Status bar | Hijau/kuning/merah | Kuning = latency di atas threshold (UI saja), bukan status DB. |
| Cookie `Secure` | Tidak dirinci | Belum dipakai; default HTTP LAN. |
| Import/export | Backup konfigurasi | Konfigurasi monitor saja, tanpa riwayat. |

Perbedaan ini **bukan bug**; jangan mengubah PRD tanpa izin user. Jika
implementasi berubah, perbarui tabel ini.

---

## 11. Pertanyaan terbuka

Hanya pertanyaan yang masih benar-benar belum diputuskan:

1. **`DEGRADED` persisten:** apakah perlu status degraded yang disimpan di DB
   (butuh migration baru + perubahan UI/notifikasi), atau cukup warning latency
   seperti sekarang?
2. **Cookie `Secure`:** apakah deployment target akan memakai HTTPS/reverse
   proxy sehingga cookie perlu `Secure` (mis. lewat config atau deteksi
   `X-Forwarded-Proto`)?
3. **Verifikasi lintas platform:** apakah akan disiapkan CI matrix Linux/macOS
   agar klaim cross-platform punya bukti nyata?
4. **Versioning/release workflow:** repository Git sudah ada; apakah perlu
   strategi rilis/branching dan CI (fmt/check/test/build matrix) untuk
   mendukung distribusi publik lintas platform?

Keputusan yang sudah final: sesi di tabel `sessions`, single admin,
export/import konfigurasi saja, `PENDING` diabaikan untuk uptime, channel via
CRUD API, retensi/cleanup dapat dikonfigurasi, kredensial dimasking, halaman
publik menyembunyikan target, Tailwind dibangun lokal, dan `PENDING` per
percobaan retry tetap disimpan.

---

## 12. Protokol perubahan & serah terima

Berlaku untuk agen AI maupun manusia:

1. Baca `README.md`, `PRD.md`, `HANDOVER.md`, dan `AGENTS.md`.
2. Jalankan baseline: `cargo fmt --all -- --check`, `cargo check`, `cargo test`.
3. Konfirmasi scope perubahan ke user. Jangan menambah fitur di luar scope.
4. Implementasikan hanya scope tersebut; pertahankan keputusan di bagian 6.
5. Tambahkan test/verifikasi manual yang relevan.
6. Jalankan verifikasi; jangan mengklaim hasil yang tidak dijalankan.
7. Perbarui `HANDOVER.md` (tanggal, status, keputusan, verifikasi, pertanyaan)
   dan `README.md` bila cara pakai berubah.
8. Laporkan file yang diubah, hasil verifikasi, risiko, lalu **berhenti** dan
   tunggu konfirmasi.

Aturan portabilitas dokumen:

- Path relatif/placeholder saja; tanpa `C:\Users\...`, `/home/...`, nama user,
  atau nama mesin.
- Tanggal ISO 8601; hasil historis diberi label.
- Satu sumber status: `HANDOVER.md` bagian 2.
- README adalah pintu masuk ringkas; detail penggunaan/pengembangan dipisah ke
  `docs/user-guide.md` dan `docs/development.md`.
- Jangan menyalin spesifikasi PRD ke dokumen lain; cukup rujuk.
- Jangan menulis token, password, URL webhook asli, atau isi `.env`.

---

## 13. Prompt siap pakai

### Prompt A — orientasi (tanpa menulis kode)

```text
Anda melanjutkan proyek RustPulse. Sebelum melakukan apa pun:
1. Baca README.md, PRD.md, HANDOVER.md, dan AGENTS.md.
2. Periksa struktur proyek dan source yang relevan.
3. Dari root proyek, jalankan cargo fmt --all -- --check, cargo check, dan
   cargo test untuk memastikan baseline masih bersih.

Status: Fase 1–6 selesai. Jangan menulis kode pada langkah ini. Laporkan:
- pemahaman status proyek,
- risiko/jebakan utama,
- pertanyaan yang perlu diklarifikasi,
- rencana perubahan bila ada.

Patuhi batasan: SQLite via sqlx, rustls-tls tanpa OpenSSL/native-tls, axum,
tokio, rust-embed, jangan edit migration lama, jangan commit .env/DB.
Gunakan path relatif dan jangan mengklaim cross-platform tanpa bukti.
Berhenti dan tunggu konfirmasi.
```

### Prompt B — change request (setelah user menyetujui scope)

```text
Lanjutkan RustPulse dengan perubahan berikut: <uraikan scope>.
Baca README.md, PRD.md, HANDOVER.md, dan AGENTS.md; periksa kode terkait.
Jangan menambah fitur di luar scope dan jangan mengubah migration yang sudah
dijalankan.

Langkah:
1. Jalankan baseline fmt/check/test.
2. Implementasikan perubahan + test/verifikasi relevan.
3. Jalankan cargo fmt --all, cargo check, cargo test; clippy bila relevan.
4. Perbarui HANDOVER.md (tanggal, keputusan, verifikasi, pertanyaan terbuka)
   dan README.md bila cara pakai berubah.
5. Laporkan file diubah, hasil verifikasi, dan risiko yang tersisa.
6. Berhenti dan tunggu konfirmasi user.
```

---

## 14. Checklist serah terima

- [x] PRD sudah dibaca dan tidak diubah tanpa izin.
- [x] Struktur direktori sesuai PRD + tambahan yang tercatat.
- [x] `Cargo.toml` kompatibel rustls-only (tanpa OpenSSL/native-tls).
- [x] `.env.example` tersedia.
- [x] Migration `001_init.sql` dan `002_sessions.sql` tersedia dan dijalankan
      otomatis saat startup.
- [x] Config CLI/env, SQLite pool, auto-migration, health endpoint.
- [x] Checker HTTP/ping/TCP + retry + heartbeat + transisi.
- [x] Auth cookie HttpOnly, single admin, setup sekali.
- [x] CRUD monitor, pause/resume, stats, uptime, import/export.
- [x] SSE dashboard + endpoint publik tersanitasi.
- [x] Notifier Telegram/webhook + CRUD channel + redaksi kredensial.
- [x] Cleanup retensi + `PRAGMA optimize` + konfigurasi.
- [x] Frontend dashboard/login/status di-embed via rust-embed.
- [x] Tailwind lokal; `app.css` di-commit.
- [x] 45 test terdaftar; hasil lulus historis tercatat.
- [x] Release build + smoke test Windows historis tercatat.
- [x] Dokumentasi portabel: tanpa path absolut/nama mesin.
- [x] Verifikasi ulang di mesin pembaca (`2026-12-14`: `fmt`, `check`, dan 45 `test` lulus di Windows x86_64 MSVC; release build tetap historis).
