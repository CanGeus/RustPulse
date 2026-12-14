# AGENTS.md — RustPulse

Aturan operasional untuk agen AI dan kontributor manusia yang melanjutkan
proyek ini. Dokumentasi ini harus bisa dipakai di komputer mana pun.

---

## 1. Urutan membaca wajib

1. `README.md` — ringkasan, cara menjalankan, peta dokumentasi.
2. `PRD.md` — spesifikasi produk dan batasan teknis (dibekukan).
3. `HANDOVER.md` — status proyek, keputusan, implementasi, verifikasi.
4. `AGENTS.md` — aturan kerja ini.
5. Source code dan migration yang relevan.

---

## 2. Status & scope

- **Fase 1–6 selesai.** Tidak ada fase berikutnya yang otomatis.
- Jangan mengerjakan fitur baru tanpa persetujuan user. Pekerjaan lanjutan
  diperlakukan sebagai **change request** dengan scope yang disepakati.
- Jangan membuka ulang fase lama, mengubah keputusan final, atau mengubah
  `PRD.md` tanpa izin user.
- Jika ada konflik antara dokumen dan kode, **source code adalah kondisi
  aktual**; catat perbedaannya di `HANDOVER.md` bagian "PRD vs implementasi".

---

## 3. Aturan yang tidak boleh dilanggar

1. **Jangan menambahkan `openssl` atau `native-tls`.** Gunakan `rustls-tls`.
2. Database hanya **SQLite via `sqlx`**.
3. Jangan mengedit migration yang sudah pernah dijalankan. Buat migration baru.
4. Jangan commit `.env`, `*.db`, `*.db-shm`, atau `*.db-wal`.
5. Jangan mengklaim cross-compile Linux/macOS berhasil tanpa build nyata di
   target tersebut.
6. Jangan mengklaim hasil test, ukuran binary, atau RSS tanpa benar-benar
   menjalankannya.
7. Jangan menambahkan fitur di luar scope yang disepakati.
8. Jangan menulis token, password, atau kredensial asli ke kode, log, test,
   dokumentasi, atau commit.
9. Pertahankan endpoint publik tetap tersanitasi (tanpa target, port, error
   internal, atau payload internal).
10. Setelah menyelesaikan pekerjaan, berhenti dan tunggu konfirmasi user.

---

## 4. Environment & perintah

Jalankan semua perintah dari **root proyek** (folder yang berisi `Cargo.toml`).
Jangan hardcode path absolut.

Prasyarat:

- Rust stable minimal 1.82.
- Compiler C: MSVC Build Tools (Windows), `build-essential`/`clang` (Linux),
  atau Xcode CLT (macOS).
- Node/npm hanya untuk regenerate CSS.

Verifikasi standar:

```bash
cargo fmt --all -- --check
cargo check
cargo test
```

Opsional:

```bash
cargo build
cargo clippy --all-targets
cargo build --release
```

PowerShell: redirect `2>&1` dapat membuat exit code cargo menyesatkan. Gunakan:

```powershell
cmd /c "cargo check"
$code = $LASTEXITCODE
Write-Output "CARGO_EXIT=$code"
exit $code
```

`cargo check` dan `cargo fmt --all -- --check` wajib bersih. Clippy bisa
berbeda antar toolchain; jangan mengubah perilaku hanya untuk memuaskan clippy.

---

## 5. Protokol perubahan

1. Baca dokumentasi dan periksa kode.
2. Konfirmasi scope dengan user.
3. Implementasikan hanya scope tersebut.
4. Tambahkan test atau verifikasi manual yang relevan.
5. Jalankan `cargo fmt --all` bila perlu.
6. Jalankan `cargo check` sampai exit 0 tanpa warning kritis.
7. Jalankan `cargo test`; pastikan tidak ada regresi.
8. Perbarui `HANDOVER.md` (tanggal, status, keputusan, verifikasi, pertanyaan
   terbuka). Perbarui `README.md` bila cara pakai/endpoint berubah.
9. Laporkan hasil dengan format bagian 8, lalu **berhenti**.

---

## 6. Batasan desain penting

- **Axum 0.7.x**: path parameter `/:id`, bukan `/{id}`.
- Gunakan runtime query SQLx (`sqlx::query`, `query_as`) agar build tidak
  bergantung pada `DATABASE_URL`, kecuali sengaja menyiapkan metadata offline.
- `[lints.cargo] unused_dependencies = "allow"` di `Cargo.toml` dipertahankan
  dengan sengaja. Jangan hapus tanpa memeriksa seluruh dependensi.
- Status DB hanya `UP`, `DOWN`, `PENDING`. `DEGRADED` belum didukung; latency
  tinggi hanya warning. Status degraded persisten butuh keputusan user +
  migration baru.
- Auth memakai tabel `sessions` (migration `002`) dan cookie `HttpOnly`;
  single admin, setup hanya sekali. Jangan kembali ke sesi in-memory tanpa
  keputusan user.
- SSL expiry memakai `reqwest::tls::TlsInfo` + `x509-parser`. Jangan menambah
  OpenSSL/native-tls atau handshake TLS manual.
- Worker:
  - setiap percobaan disimpan ke `heartbeats`;
  - sukses → `UP` dan streak reset;
  - gagal di bawah `max_retries` → `PENDING`;
  - mencapai `max_retries` kegagalan berturut-turut → `DOWN`.
- Supervisor merekonsiliasi monitor setiap 30 detik dan bisa dipicu lewat
  `WorkerHandle::reload()`. Jangan membuat mekanisme task duplikat.
- Transisi `UP -> DOWN` dan `DOWN -> UP` disiarkan via
  `WorkerHandle::subscribe()`. Status awal setelah restart bukan transisi.
- Notifikasi hanya pada transisi `UP <-> DOWN`; `PENDING` tidak dikirim.
  Notifier berlangganan broadcast worker; jangan menduplikasi logika transisi.
- Channel notifikasi via CRUD API terproteksi (`src/api/channels.rs`).
  Telegram = `{bot_token, chat_id}`, webhook = `{url}`. Jangan mengembalikan
  token/URL ke log. Response meredaksi kredensial; PATCH tanpa `config`
  mempertahankan nilai tersimpan.
- Cleanup memakai `db::CleanupHandle` (default 30 hari / 6 jam) +
  `PRAGMA optimize`. Dapat diubah via `RUSTPULSE_RETENTION_DAYS`,
  `RUSTPULSE_CLEANUP_INTERVAL_HOURS`, atau flag CLI. Jangan hardcode.
- Endpoint publik (`/api/public/status`, `/api/public/events`) wajib
  tersanitasi. Jangan menambahkan target, port, error internal, atau field
  `StatusTransition` internal.
- Asset frontend di-embed dari `frontend/` lewat `src/api/assets.rs`
  (`/`, `/login`, `/status`, `/assets/*path`). Jangan menyajikan UI dari disk
  saat runtime.
- Tailwind lokal: `frontend/assets/tailwind.css` sumber,
  `frontend/assets/app.css` di-commit dan di-embed. Runtime tanpa Node/CDN.

---

## 7. Aturan dokumentasi

Dokumentasi harus bisa diperbaiki di mana saja dan oleh siapa saja:

1. Gunakan **path relatif** atau placeholder (`<root-proyek>`). Jangan menulis
   `C:\Users\...`, `/home/...`, nama user, atau nama mesin.
2. Gunakan tanggal **ISO 8601** (`YYYY-MM-DD`).
3. Satu sumber status: `HANDOVER.md` bagian 2. Dokumen lain merujuk, bukan
   menduplikasi klaim status.
4. Tandai hasil build/test/ukur sebagai **historis** bila tidak dijalankan
   ulang di mesin pembaca; sertakan OS/toolchain.
5. `PRD.md` dibekukan. Perbedaan implementasi dicatat di `HANDOVER.md`.
6. Jangan menyalin kredensial, isi `.env`, atau URL webhook asli ke dokumen.
7. Saat selesai mengubah sesuatu, perbarui bagian yang relevan saja agar
   dokumen tetap pendek dan tidak kontradiktif.
8. Jika menemukan dokumentasi usang/berbeda dengan kode, perbaiki dokumentasi
   dan sebutkan di laporan.

---

## 8. Format laporan akhir

```text
PERUBAHAN — [ringkasan]

Status: selesai / terhambat konfirmasi

File diubah:
- ...

Implementasi:
- ...

Verifikasi:
- cargo fmt: ...
- cargo check: ...
- cargo test: ...
- uji manual: ...

Keputusan/risiko:
- ...

Menunggu konfirmasi untuk pekerjaan berikutnya.
```

---

## 9. Prompt lanjutan

Prompt orientasi dan prompt change request yang siap dipakai tersedia di
`HANDOVER.md` bagian 13. Gunakan Prompt A untuk orientasi tanpa menulis kode,
dan Prompt B hanya setelah user menyetujui scope perubahan.
