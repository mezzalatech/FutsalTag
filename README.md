# ARF FutsalTag (`v0.2.6`)

**Aplikasi Desktop Analisis Video Pertandingan Futsal, Telestrasi Broadcast AI & Papan Taktik Interaktif (Windows & macOS — 100% Offline Bundle)**

ARF FutsalTag dibangun menggunakan **Tauri v2 (Rust)**, **Svelte 5 (Runes & TypeScript)**, **FFmpeg / FFprobe**, dan **ONNX Runtime (`ort`)** khusus untuk alur kerja pelatih dan analis futsal berstandar lapangan FIFA ($40\text{m} \times 20\text{m}$).

- **Download Installer Terbaru (`.exe`, `.msi`, `.dmg`):** [GitHub Releases](https://github.com/mezzalatech/FutsalTag/releases/latest)
- **Buku Panduan Pengguna (PDF Bergambar):** [Buku_Panduan_ARF_FutsalTag_v0.2.0.pdf](./Buku_Panduan_ARF_FutsalTag_v0.2.0.pdf)

---

## Fitur Utama

### 1. Project Hub, Impor Media & Kolaborasi Proyek (`.futsal`)
- **3 Jalur Masuk Cepat:** *Analisis Pertandingan Penuh*, *Studio Telestrasi Singkat (OnlyDraw 1-Klip)*, dan *Papan Taktik Futsal (2D)*.
- **Dukungan Sumber Video Lengkap:** Impor/gabung multi-video MP4, *Tagging Live* (Stopwatch tanpa video), Rekam Kamera / *Capture Card* (`LiveCameraCaptureStage`), hingga jembatan impor link online (`YouTube Bridge` / HLS `.m3u8` / `yt-dlp`).
- **Kolaborasi & Relink Portabel:** Penyimpanan proyek tunggal `.futsal` + *Auto-save* setiap 60 detik, **Multi-Analyst Tag Merge** (gabung tag dari laptop lain dengan sinkronisasi detik *kickoff*), **Geser Waktu Tag**, dan **Relink Folder Massal**.

### 2. Workspace Tagging 2-Tier, Action Pad & Menit Bermain 4v4
- **Workspace Cepat:** Panel **`TAG`** (mode *Kontinu Start → Stop* & *1-Klik*) dan **`LABEL`** di kiri, video bersih dengan *Pinned Live Players Bar*, daftar **`Klip | Playlist`** di kanan lengkap dengan filter (`Semua | H | A | ★ | 👍 | 👎`), serta **Linimasa full-width** (`1x–16x` zoom + *hover thumbnail scrubbing*).
- **Pintasan `I` / `O` (`Tag Kosong`) & `Alt+U`:** Menandai rentang *In/Out* langsung membuat `Tag Kosong` ala Momen Sports (tanpa memaksa masuk ke kategori bawaan) untuk dilengkapi label/pemainnya nanti.
- **Visual Coding Board Studio (`Action Pad`):** Atur tata letak & ukuran tombol bebas, buat garis relasi saling mematikan antar-tag, *Exclusion Group*, hotkey kustom, dan impor/ekspor `.momen.json`.
- **Menit Bermain & Quartet 4v4 (`+/-`):** Catat pergantian pemain cepat (*rolling substitution*), lihat grafik batang *shift*, serta evaluasi kombinasi 4 pemain lapangan (`GF`, `GA`, `+/-`, `Shot OT`).
- **Matriks Silang Statistik:** Tabulasi interaktif **Tag × Pemain** dan **Tag × Label** yang terhubung penuh ke custom board dengan pemutaran berurutan dan ekspor CSV.

### 3. Studio Telestrasi Broadcast & AI Tracking Offline
- **17+ Alat Gambar Taktis:** *3D Spotlight*, *Panah Lengkung / Operan / Lari / Dribble*, *Panah Parabolik 3D*, *Lingkaran Pemain (#)*, *Garis Formasi (Player Link)*, *Bayangan Pemain (Ghost)*, *Zona Taktik (Arsir Dinamis)*, *3D Wall Barrier (Dinding Blok)*, *Radar Visi (FOV)*, *Area Kompak Tim (Hull)*, *Garis Jarak (Meter)*, *Sudut Passing (Angle)*, *Kecepatan Lari (km/h)*, *Timer Transisi (4s)*, *2D Mini Radar Peta*, *Lensa Zoom (Magnifier)*, *Silang Taktik*, *Catatan Teks*, dan *Marker Bebas*.
- **Pratinjau *Live* & Efek Broadcast:** Titik dan garis pratinjau mengikuti kursor sejak klik pertama; dilengkapi efek **Motion Comet Trail**, **3D Puddle Ripple**, pola **Hatched Zone**, *Multi Freeze-Frame Stops*, dan *Voiceover + Transkrip Whisper Offline*.
- **Hybrid AI Tracking & Kalibrasi $40\text{m} \times 20\text{m}$:**
  - Kalibrasi lapangan **Homography DLT 4-Titik** untuk pengukuran meter riil & luas area kompak ($m^2$).
  - Deteksi pemain lokal (**`YOLOX-S` + SAHI** untuk pemindaian frame, **`YOLOX-Nano`** + Spatial NCC untuk pelacakan cepat dengan pembatasan thread CPU agar pemutaran video tetap lancar), **Shared-Frame Multi-Point Tracking** (termasuk mode *hybrid* pemain/lantai kamera untuk *Zona Taktik*), serta segmentasi siluet pemain (`u2netp.onnx`) & *Chroma-Key* lantai.
  - Pembakaran grafis & animasi keyframe langsung ke MP4 melalui FFmpeg (`h264_nvenc` / `h264_videotoolbox` / `libx264`).

### 4. Playlist, Studio Presentasi, Ekspor Multi-Format & Papan Taktik 2D
- **3 Mode Ekspor Video + `9:16 Reels`:** Gabung jadi 1 video utuh, klip terpisah, atau dikelompokkan per folder kategori aksi di `1080p`/`720p`, serta **Ekspor Paket WhatsApp (<15 MB per pemain)**.
- **Database Klub, Analitik Musim & Laporan Native `.xlsx`:** Manajemen roster klub & template impor/ekspor Excel `.xlsx`, analitik lintas pertandingan dalam satu musim, **Heatmap & Passing Network**, **Studio Presentasi Fullscreen**, dan **Ruang Ganti Chalkboard**.
- **Papan Taktik 2D (`Coach Board`) & Training Session Planner:** 4 lantai lapangan FIFA + lantai kustom, formasi `3-1 Pivot`, `4-0 Flat`, `2-2 Box`, `Power Play 5v4`, animasi *multi-step* yang bisa diekspor langsung ke **Video MP4**, **PNG**, dan **PDF Drill**, serta penyusun sesi latihan lengkap (*Warm-up → Main → Finishing → Cool-down*).

---

## Tech Stack
- **Desktop & Media Engine:** Tauri v2 (Rust) + FFmpeg & FFprobe + `rust_xlsxwriter`
- **AI Offline:** `ort` (ONNX Runtime) dengan `yolox_nano.onnx`, `yolox_s.onnx`, `u2netp.onnx`, dan `whisper-cli` (`ggml-base-q5_1.bin`)
- **Frontend:** Svelte 5 (Runes), SvelteKit (`adapter-static`), TypeScript, Vite

---

## Menjalankan & Membangun Installer Lokal

```bash
bun install
bun run check
bun run tauri dev
```

- **Windows (`.exe` / `.msi`):** Jalankan `build-installer.bat` (memverifikasi aset offline via `scripts/prepare-offline-bundle.ps1`).
- **macOS (`.dmg`):** Jalankan `bash build-macos-dmg.sh` atau otomatis lewat workflow GitHub Actions ([`.github/workflows/build-macos.yml`](./.github/workflows/build-macos.yml)) saat push ke `main` atau tag `v*`.
