# ARF FutsalTag (`v0.4.3`)

**Aplikasi Desktop Analisis Video Pertandingan Futsal, Telestrasi Broadcast AI & Papan Taktik Interaktif (Windows & macOS — 100% Offline Bundle)**

ARF FutsalTag dibangun menggunakan **Tauri v2 (Rust)**, **Svelte 5 (Runes & TypeScript)**, **FFmpeg / FFprobe**, dan **ONNX Runtime (`ort`)** khusus untuk alur kerja pelatih dan analis futsal berstandar lapangan FIFA ($40\text{m} \times 20\text{m}$).

- **Download Installer Terbaru (`.exe`, `.msi`, `.dmg`):** [GitHub Releases](https://github.com/mezzalatech/FutsalTag/releases/latest)
- **Buku Panduan Pengguna (PDF Bergambar):** [Buku_Panduan_ARF_FutsalTag_v0.2.0.pdf](./Buku_Panduan_ARF_FutsalTag_v0.2.0.pdf)
- **Powered by:** [ARF Labs](https://arflabs.web.id)

---

## Fitur Utama

### 1. Project Hub, Impor Media & Kolaborasi Proyek (`.futsal`)
- **3 Jalur Masuk Cepat:** *Analisis Pertandingan Penuh*, *Studio Telestrasi Singkat (OnlyDraw 1-Klip)*, dan *Papan Taktik Futsal (2D)*.
- **Dukungan Sumber Video Lengkap:** Impor/gabung multi-video MP4, *Tagging Live* (Stopwatch tanpa video), Rekam Kamera / *Capture Card* (`LiveCameraCaptureStage`), hingga jembatan impor link online (`YouTube Bridge` / HLS `.m3u8` / `yt-dlp`).
- **Penyimpanan & Relink Portabel:** Penyimpanan proyek tunggal `.futsal` + *Auto-save* cepat (debounce 4 detik + interval 60 detik) & peringatan perubahan belum tersimpan saat tutup jendela / `Cmd+Q`, **Geser Waktu Tag**, dan **Relink Folder Massal**.
- **Antarmuka Responsif & Info Versi:** Pemeriksaan `yt-dlp`, perangkat kamera, pustaka pertandingan, deteksi peluit, dan Whisper berjalan *async* (tanpa membekukan UI), dilengkapi menu **Tentang Aplikasi** (versi terinstal + cek update) & footer *Powered by ARF Labs*.

### 2. Workspace Tagging 2-Tier, Action Pad & Menit Bermain 4v4
- **Workspace Cepat:** Panel **`TAG`** (mode *Kontinu Start → Stop* & *1-Klik*) dan **`LABEL`** di kiri, video bersih dengan *Pinned Live Players Bar*, daftar **`Klip | Playlist`** di kanan lengkap dengan filter (`Semua | H | A | ★ | 👍 | 👎`), serta **Linimasa full-width** (`1x–16x` zoom + *hover thumbnail scrubbing*).
- **Pintasan `I` / `O` (`Tag Kosong`) & `Alt+U`:** Menandai rentang *In/Out* langsung membuat `Tag Kosong` ala Momen Sports (tanpa memaksa masuk ke kategori bawaan) untuk dilengkapi label/pemainnya nanti.
- **Visual Coding Board Studio (`Action Pad`):** Atur tata letak & ukuran tombol bebas, buat garis relasi saling mematikan antar-tag, *Exclusion Group*, hotkey kustom, dan impor/ekspor `.momen.json`.
- **Menit Bermain & Quartet 4v4 (`+/-`):** Catat pergantian pemain cepat (*rolling substitution*), lihat grafik batang *shift*, serta evaluasi kombinasi 4 pemain lapangan (`GF`, `GA`, `+/-`, `Shot OT`).
- **Matriks Silang Statistik:** Tabulasi interaktif **Tag × Pemain** dan **Tag × Label** yang terhubung penuh ke custom board dengan pemutaran berurutan dan ekspor CSV.

### 3. Studio Telestrasi Broadcast & AI Tracking Offline
- **17+ Alat Gambar Taktis:** *3D Spotlight*, *Panah Lengkung / Operan / Lari / Dribble*, *Panah Parabolik 3D*, *Lingkaran Pemain (#)*, *Garis Formasi (Player Link)*, *Bayangan Pemain (Ghost)*, *Zona Taktik (Arsir Dinamis)*, *3D Wall Barrier (Dinding Blok)*, *Radar Visi (FOV)*, *Area Kompak Tim (Hull)*, *Garis Jarak (Meter)*, *Sudut Passing (Angle)*, *Kecepatan Lari (km/h)*, *Timer Transisi (4s)*, *2D Mini Radar Peta*, *Lensa Zoom (Magnifier)*, *Silang Taktik*, *Catatan Teks*, dan *Marker Bebas*.
- **Pratinjau *Live*, Warna Tool, Preset Gaya & Efek Broadcast:** Titik dan garis pratinjau mengikuti kursor sejak klik pertama; dilengkapi **Kustomisasi Warna Tool** (swatch & color picker), **Preset Gaya Telestrasi (1-Klik)** (3 bawaan + simpan/hapus preset kustom), **Undo/Redo 40 langkah** (`Cmd/Ctrl+Z`, `Cmd+Shift+Z` / `Ctrl+Y`), **`Garis Formasi` 3-titik segitiga tertutup (`closed`)** + tombol **Batal** pelacakan AI real-time, efek **Motion Comet Trail**, **3D Puddle Ripple**, pola **Hatched Zone**, *Multi Freeze-Frame Stops* **presisi mengikuti linimasa** (tanpa jeda otomatis siluman saat `Jeda Freeze (0)`), dan *Voiceover + Transkrip Whisper Offline*.
- **Hybrid AI Tracking & Kalibrasi $40\text{m} \times 20\text{m}$:**
  - Kalibrasi lapangan **Homography DLT 4-Titik** untuk pengukuran meter riil, luas area kompak ($m^2$), **3D Depth Perspective Scaling**, dan **Kunci Gambar Lantai ke Kamera Panning** (homography temporal tersimpan per klip sehingga zona/panah/dinding statis ikut bergerak saat kamera siaran bergeser).
  - Deteksi pemain lokal (**`YOLO26-S`** via ONNX Runtime GPU — CoreML di macOS / DirectML di Windows dengan fallback CPU) dipadukan dengan **All-Court 2-Stage ByteTrack**, **`Kalman2D`**, **Scanline Background Subtraction & 2-Team Foreground Chroma** (mencegah tukar-ID antar tim seperti pink vs putih sekaligus tetap tahan *motion blur* & putar badan), *4-part appearance descriptor* (kepala, baju, celana, sepatu), **4-slot *Multi-Angle Appearance Bank***, Spatial NCC, **penanganan *off-screen re-entry*** tanpa "ring hantu" di tepi layar, serta segmentasi siluet pemain 1-pass **`YOLO26-S Seg` (`yolo26s-seg.onnx`, `15 FPS`, fallback `u2netp.onnx`)** & *Chroma-Key* lantai yang konsisten di Studio Telestrasi, **Presentasi `9:16` / `16:9`**, Quick Export, Batch Export, dan WhatsApp.
  - Pembakaran grafis & animasi keyframe langsung ke MP4 melalui FFmpeg **direct binary RGBA pipe** (`25–30 FPS`, tanpa PNG per frame), hardware-accelerated video decode (`videotoolbox` / `d3d11va`), dan encoding (`h264_nvenc` / `h264_videotoolbox` / `libx264`).

### 4. Playlist, Studio Presentasi, Ekspor Multi-Format & Papan Taktik 2D
- **3 Mode Ekspor Video + Bingkai Vertikal `9:16 Reels`:** Gabung jadi 1 video utuh, klip terpisah, atau dikelompokkan per folder kategori aksi di `1080p`/`720p`, **Ekspor Paket WhatsApp (<15 MB per pemain)**, serta **Bingkai Vertikal 9:16 Pro Futsal yang bisa dikustomisasi** dengan **Preset Template 9:16 (1-Klik)** (3 bawaan + simpan/hapus kustom, teks brand, logo header, ID Instagram & TikTok, judul klip otomatis/manual, mode Zoom 4:5 atau Utuh 16:9, serta fokus crop **Auto AI / Kiri / Tengah / Kanan** + live mini-preview) di Presentasi maupun Quick Export.
- **Database Klub, Analitik Musim & Laporan Native `.xlsx`:** Manajemen roster klub & template impor/ekspor Excel `.xlsx`, analitik lintas pertandingan dalam satu musim, **Heatmap & Passing Network**, **Studio Presentasi Fullscreen**, dan **Ruang Ganti Chalkboard**.
- **Papan Taktik 2D (`Coach Board`) & Training Session Planner:** 4 lantai lapangan FIFA + lantai kustom, formasi `3-1 Pivot`, `4-0 Flat`, `2-2 Box`, `Power Play 5v4`, animasi *multi-step* yang bisa diekspor langsung ke **Video MP4**, **PNG**, dan **PDF Drill**, serta penyusun sesi latihan lengkap (*Warm-up → Main → Finishing → Cool-down*).

---

## Tech Stack
- **Desktop & Media Engine:** Tauri v2 (Rust) + FFmpeg & FFprobe + `rust_xlsxwriter`
- **AI Offline:** `ort` (ONNX Runtime) dengan `yolo26s.onnx` & `yolo26s-seg.onnx` (CoreML / DirectML), fallback `u2netp.onnx`, dan `whisper-cli` (`ggml-base-q5_1.bin`)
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

---

## Dukung Pengembangan (Donasi Sukarela)

ARF FutsalTag **100% gratis & open-source** — seluruh fitur terbuka tanpa paywall. Jika aplikasi ini membantu tim Anda, donasi sukarela akan digunakan untuk biaya perawatan, rilis pembaruan, dan riset fitur baru.

<details>
<summary><strong>Tampilkan QRIS GoPay Merchant — ARF LABS</strong></summary>

<p align="center">
  <img src="./static/qris-arflabs.png" alt="QRIS GoPay Merchant ARF LABS" width="280" />
  <br />
  <sub>Bisa di-scan dari GoPay, DANA, OVO, ShopeePay, BCA, Mandiri, BRI, BNI, dan semua m-banking berlogo QRIS.</sub>
</p>

</details>

---

## Lisensi & Atribusi

ARF FutsalTag dirilis di bawah lisensi **[GNU AGPL-3.0](./LICENSE)** (`AGPL-3.0-only`).

Komponen pihak ketiga utama:
- **Ultralytics YOLO26 (`yolo26s.onnx`, `yolo26s-seg.onnx`)** — `AGPL-3.0`
- **FFmpeg & FFprobe** — `GPL` (kode sumber tersedia di https://ffmpeg.org)
- **ONNX Runtime (`ort`)** — `MIT`
- **Whisper.cpp (`ggml-base-q5_1.bin`)** — `MIT`
- **U2NetP (`u2netp.onnx`)** — `Apache-2.0`
- **Tauri v2** — `MIT / Apache-2.0`
