# Product Requirements Document (PRD) — RustPulse
**Versi:** 1.0  
**Target Platform:** Linux (x86_64, ARM64), Windows (x86_64), macOS (Intel & Apple Silicon)  
**Bahasa Pemrograman:** Rust (Single Binary Architecture)

---

## 1. Ringkasan Proyek (Project Overview)
* **Nama Proyek:** RustPulse
* **Deskripsi:** Aplikasi *self-hosted uptime & network monitoring* 24/7 yang ringan, cepat, dan *agentless* (serupa dengan Uptime Kuma), dibangun sepenuhnya menggunakan bahasa pemrograman **Rust**.
* **Tujuan Utama:** Menghasilkan satu file *executable* mandiri (*single binary*) yang tidak memerlukan *runtime* tambahan (seperti Node.js, Python, atau Docker), memiliki konsumsi memori sangat rendah (< 30 MB RAM), dan dapat dijalankan langsung di **Linux, Windows, maupun macOS**.

---

## 2. Tech Stack & Aturan Ketat (Strict Constraints for AI Agent)
AI Coding Agent **WAJIB** mematuhi *stack* teknologi berikut untuk memastikan kompilasi lintas platform (*cross-compilation*) berjalan mulus tanpa error dependensi C/sistem operasi:

| Komponen | Crate / Teknologi | Aturan & Alasan |
| :--- | :--- | :--- |
| **Async Runtime** | `tokio` (full) | Menangani penjadwalan ribuan pengecekan jaringan secara paralel. |
| **Web Framework** | `axum` (v0.7+) | Ringan, modular, dan terintegrasi langsung dengan ekosistem Tokio. |
| **Database** | `sqlx` + **SQLite** | Gunakan fitur `runtime-tokio`, `sqlite`, dan `migrate`. Database tersimpan dalam 1 file `.db`. |
| **HTTP/TLS Client** | `reqwest` (`rustls-tls`) | **DILARANG** menggunakan `openssl` atau `native-tls` agar mudah dikompilasi ke Windows/macOS/Linux musl. |
| **ICMP Ping** | `surge-ping` | Mendukung *unprivileged ICMP socket* maupun raw socket lintas OS. |
| **TCP Port Check** | `tokio::net::TcpStream` | Pengecekan koneksi port TCP asinkron dengan batas waktu (*timeout*). |
| **Real-Time UI** | `axum::response::Sse` | Gunakan Server-Sent Events (SSE) untuk pembaruan *dashboard* secara langsung. |
| **Asset Embedding** | `rust-embed` | Membungkus seluruh file HTML, CSS, dan JS ke dalam *binary* akhir. |
| **Password Hashing** | `argon2` | Keamanan penyimpanan kredensial admin. |
| **CLI & Config** | `clap` + `dotenvy` | Pengaturan port server, lokasi database, dan variabel lingkungan via CLI/`.env`. |

---

## 3. Kebutuhan Fungsional (Functional Requirements)

### 3.1. Mesin Monitoring (Monitoring Engine)
Setiap monitor aktif berjalan sebagai *task* asinkron independen (`tokio::spawn`) dengan dukungan jenis pengecekan berikut:
1. **HTTP / HTTPS Check:**
   * Memvalidasi kode status HTTP yang diharapkan (default: `200..=299`).
   * Mengukur waktu respons (*latency* dalam milidetik).
   * Memeriksa masa kedaluwarsa sertifikat SSL/TLS (memberi peringatan jika sisa masa berlaku $< 14$ hari).
2. **ICMP Ping Check:**
   * Mengirim paket ICMP Echo Request ke IP lokal/publik atau hostname (router, switch, access point, server, CCTV).
   * Mencatat *Round-Trip Time* (ms) dan status paket.
3. **TCP Port Check:**
   * Melakukan *handshake* TCP ke `host:port` spesifik (misalnya port `22`, `80`, `443`, `3306`, `554`).
4. **Logika Anti-False Alarm (Retry & Threshold):**
   * Mendukung konfigurasi `max_retries` (default: 3 kali). Status hanya berubah menjadi `DOWN` dan memicu notifikasi jika gagal berturut-turut sebanyak `max_retries`.
   * Mendukung pengaturan `interval_sec` (default: 60 detik) dan `timeout_ms` (default: 5000 ms) per monitor.
   * Peringatan status `DEGRADED` (opsional) jika *latency* melebihi ambang batas (`latency_threshold_ms`).

### 3.2. Manajemen Monitor (CRUD & Operasional)
* **CRUD Lengkap:** Tambah, baca, ubah, dan hapus monitor melalui antarmuka web dan REST API.
* **Pause / Resume Monitor:** Menonaktifkan sementara pengecekan perangkat saat sedang pemeliharaan (*maintenance*) tanpa menghapus riwayat log.
* **Pengelompokan (Grouping):** Mengelompokkan target berdasarkan kategori (contoh: *Core Network*, *Server*, *CCTV*, *Web Services*).
* **Backup & Restore:** Fitur *Export* dan *Import* konfigurasi seluruh monitor dalam format JSON.

### 3.3. Dashboard & Visualisasi Real-Time
* **Kartu Ringkasan Status:** Menampilkan total perangkat dipantau, jumlah `UP`, jumlah `DOWN`, dan rata-rata *latency* global.
* **Heartbeat History Bar:** Grafik batang mini pada setiap baris monitor yang menampilkan riwayat 30 pengecekan terakhir (hijau = `UP`, kuning = *high latency*, merah = `DOWN`).
* **Statistik Uptime:** Perhitungan persentase *uptime* untuk rentang waktu 24 jam, 7 hari, dan 30 hari terakhir.
* **Live Update (SSE):** Pembaruan status dan grafik di browser tanpa perlu me-refresh halaman.
* **Halaman Status Publik (`/status`):** Tampilan *read-only* yang dapat dibagikan kepada pengguna umum tanpa memerlukan login.

### 3.4. Sistem Notifikasi (Alerting)
Mengirim notifikasi otomatis ketika status berubah dari `UP -> DOWN` dan saat pulih `DOWN -> UP`:
* **Telegram Bot:** Mengirim pesan terstruktur berisi nama perangkat, target IP/URL, pesan error, dan stempel waktu menggunakan `bot_token` dan `chat_id`.
* **Webhook (JSON POST):** Mengirim *payload* JSON standar ke URL eksternal (kompatibel dengan Discord, Slack, atau sistem internal).

### 3.5. Autentikasi & Manajemen Sesi
* **Initial Setup Wizard:** Jika tabel `users` kosong saat aplikasi pertama kali dijalankan, pengguna otomatis diarahkan ke halaman registrasi admin pertama.
* **Login & Proteksi API:** Autentikasi menggunakan `argon2` dan sesi berbasis cookie `HttpOnly` untuk melindungi seluruh *endpoint* modifikasi data.

---

## 4. Desain Skema Database (SQLite)

Buat file migrasi `migrations/001_init.sql` dengan skema berikut:

```sql
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS monitors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    group_name TEXT NOT NULL DEFAULT 'General',
    monitor_type TEXT NOT NULL CHECK(monitor_type IN ('http', 'ping', 'tcp')),
    target TEXT NOT NULL,
    port INTEGER,
    interval_sec INTEGER NOT NULL DEFAULT 60,
    timeout_ms INTEGER NOT NULL DEFAULT 5000,
    max_retries INTEGER NOT NULL DEFAULT 3,
    latency_threshold_ms INTEGER DEFAULT 500,
    is_active BOOLEAN NOT NULL DEFAULT 1,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS heartbeats (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    monitor_id INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('UP', 'DOWN', 'PENDING')),
    latency_ms INTEGER,
    error_message TEXT,
    checked_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (monitor_id) REFERENCES monitors(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_heartbeats_monitor_time 
ON heartbeats(monitor_id, checked_at DESC);

CREATE TABLE IF NOT EXISTS notification_channels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    channel_type TEXT NOT NULL CHECK(channel_type IN ('telegram', 'webhook')),
    config_json TEXT NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT 1,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
```

---

## 5. Struktur Direktori Proyek

```text
rustpulse/
├── Cargo.toml
├── .env.example
├── migrations/
│   └── 001_init.sql
├── frontend/
│   ├── index.html           # Dashboard utama (Admin)
│   ├── status.html          # Halaman status publik (Read-only)
│   ├── login.html           # Halaman login & initial setup
│   └── assets/
│       └── app.js           # Logika UI, fetch API, & listener SSE
└── src/
    ├── main.rs              # Entry point, CLI parser, & server initialization
    ├── config.rs            # Manajemen konfigurasi CLI & environment
    ├── db.rs                # Inisialisasi SQLite pool & auto-migration
    ├── models.rs            # Struct database & payload API (Serde)
    ├── checker/
    │   ├── mod.rs           # Trait & dispatcher pengecekan
    │   ├── http.rs          # Pengecekan HTTP/HTTPS & SSL
    │   ├── ping.rs          # Pengecekan ICMP Ping cross-platform
    │   └── tcp.rs           # Pengecekan TCP Port
    ├── worker.rs            # Scheduler latar belakang, retry logic, & log retention
    ├── notifier.rs          # Pengirim notifikasi Telegram & Webhook
    └── api/
        ├── mod.rs           # Router Axum, middleware auth, & rust-embed handler
        ├── auth.rs          # Endpoint setup admin, login, & logout
        ├── monitors.rs      # Endpoint CRUD monitor, statistik, & import/export
        └── sse.rs           # Endpoint real-time Server-Sent Events
```

---

## 6. Spesifikasi Antarmuka (UI/UX Guidelines)
* **Tema Visual:** Bersih, modern, dan kontras tinggi menggunakan palet warna utama **Navy (`#152b57`)** dan aksen **Kuning (`#efc629`)**, dengan indikator status standar hijau (`#10b981`) untuk `UP` dan merah (`#ef4444`) untuk `DOWN`.
* **Responsivitas:** Tampilan harus optimal dibuka baik di layar desktop NOC/monitoring maupun perangkat mobile.
* **Portabilitas:** Gunakan Tailwind CSS (via file statis lokal atau *standalone build*) dan JavaScript standar (Vanilla JS / Alpine.js) yang seluruhnya di-bundle melalui `rust-embed` sehingga dashboard tetap dapat dibuka meski server tidak memiliki akses internet.

---

## 7. Kebutuhan Non-Fungsional (Non-Functional Requirements)
1. **Retensi Data Otomatis (Auto-Cleanup):** Jalankan *background task* setiap 6 jam untuk menghapus data `heartbeats` yang berusia lebih dari 30 hari serta menjalankan `PRAGMA optimize;` agar ukuran database SQLite tetap efisien.
2. **Graceful Shutdown:** Tangkap sinyal `SIGINT` dan `SIGTERM` secara lintas platform (`tokio::signal`) untuk menghentikan seluruh *worker* pengecekan dan menutup koneksi SQLite secara aman.
3. **Konfigurasi CLI:** Aplikasi mendukung argumen baris perintah standar:
   * `--host` (default: `0.0.0.0`)
   * `--port` (default: `3000`)
   * `--db-path` (default: `./rustpulse.db`)

---

## 8. Panduan Eksekusi Bertahap untuk AI Agent
AI Agent diminta menyelesaikan pengembangan secara berurutan per fase berikut dan memverifikasi kompilasi di setiap akhir fase:

1. **Fase 1 — Inisialisasi Proyek & Database:**
   * Buat `Cargo.toml`, konfigurasi CLI (`config.rs`), koneksi SQLite (`db.rs`), dan migrasi `001_init.sql`.
2. **Fase 2 — Mesin Monitoring & Worker:**
   * Implementasikan modul `checker` (`http.rs`, `ping.rs`, `tcp.rs`) serta `worker.rs` lengkap dengan mekanisme `max_retries` dan penyimpanan ke tabel `heartbeats`.
3. **Fase 3 — REST API & Real-Time SSE:**
   * Bangun seluruh *endpoint* API untuk autentikasi (`auth.rs`), manajemen monitor (`monitors.rs`), dan *streaming* status langsung (`sse.rs`).
4. **Fase 4 — Sistem Notifikasi & Pembersihan Log:**
   * Implementasikan `notifier.rs` (Telegram & Webhook) yang terpicu saat transisi status serta penjadwal pembersihan log otomatis.
5. **Fase 5 — Frontend UI & Embedding:**
   * Buat antarmuka HTML/JS pada folder `frontend/` sesuai panduan UI/UX dan integrasikan ke dalam *binary* menggunakan `rust-embed`.
6. **Fase 6 — Pengujian & Verifikasi Build:**
   * Pastikan proyek lolos kompilasi penuh menggunakan `cargo build --release` tanpa *warning* kritis atau error.