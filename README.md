<div align="center">
  <img src="docs/assets/logo.png" alt="KY-Mod Catalog Logo" width="112" height="112" />
  <h1>KY-Mod Catalog</h1>
  <p><strong>Aplikasi katalog &amp; installer resmi mod lokalisasi Bahasa Indonesia oleh Milkyponi</strong></p>
  <p>
    <a href="https://github.com/Milkyponi/KY-Mod-Catalog/releases/tag/v1.1.0">
      <img src="https://img.shields.io/badge/Release-v1.1.0-9E195D?style=for-the-badge" alt="Release v1.1.0" />
    </a>
    <img src="https://img.shields.io/badge/Linux-AppImage-16131E?style=for-the-badge&logo=linux&logoColor=white" alt="Linux AppImage" />
    <img src="https://img.shields.io/badge/Windows-NSIS_Installer_(3.3_MB)-16131E?style=for-the-badge&logo=windows&logoColor=white" alt="Windows Installer" />
    <img src="https://img.shields.io/badge/Core-Rust_+_Tauri_v2-16131E?style=for-the-badge&logo=rust&logoColor=white" alt="Rust + Tauri v2" />
  </p>
  <p>
    <a href="https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.1.0/KY-Mod-Catalog-1.1.0-linux-amd64.AppImage"><strong>Unduh Linux (.AppImage)</strong></a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.1.0/KY-Mod-Catalog-1.1.0-windows-x64-setup.exe"><strong>Unduh Windows (Installer .exe)</strong></a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/Milkyponi/KY-Mod-Catalog/releases/tag/v1.1.0"><strong>Catatan Rilis &amp; SHA-256</strong></a>
  </p>
</div>

<br />

![KY-Mod Catalog — Games Library](docs/screenshots/01-games-library.png)

---

## Pratinjau Antarmuka

### Katalog Resmi 11 Mod Lokalisasi Bahasa Indonesia
Seluruh katalog diambil dari repositori resmi [`Milkyponi/ky-mod-catalog-data`](https://github.com/Milkyponi/ky-mod-catalog-data) dengan verifikasi SHA-256 wajib sebelum ekstraksi, lengkap dengan detail cakupan dialog, strategi instalasi, dan catatan rilis.

![KY-Mod Catalog — Katalog Resmi](docs/screenshots/02-katalog-resmi.png)

### Pengaturan & Deteksi Multi-Launcher (Steam, Heroic, GOG, Faugus Launcher)
Mendukung pemindaian otomatis lintas store beserta isolasi folder backup vanilla dan karantina konflik di direktori data OS.

![KY-Mod Catalog — Pengaturan & Faugus Launcher](docs/screenshots/03-pengaturan-faugus.png)

### Dukungan Penuh Windows 11 (Installer NSIS 3,36 MB)
Menggunakan antarmuka gelap native Windows 11 dengan mode *Standard User + UAC On-Demand* agar tetap aman untuk drag-and-drop dan pembacaan `%APPDATA%`.

![KY-Mod Catalog — Tampilan Windows 11](docs/screenshots/04-windows-library.png)

---

## Fitur Utama

- **11 Mod Lokalisasi Resmi Siap Pasang:** *Hades, Hades II, Lies of P, Cyberpunk 2077, The Witcher 3: Wild Hunt, Atlas Fallen: Reign of Sand, Dead Cells, Danganronpa: Trigger Happy Havoc, Balatro, Metal Gear Rising: Revengeance,* dan *Clive Barker's Hellraiser: Revival*.
- **Native Streaming Patcher (`res.pak` & AGAR `.wad`):** Patch *Dead Cells* (~500 byte backup) dan delta patch *Danganronpa* (**649 MB → 8,8 MB**, compact delta backup ~10 MB) dengan *Restore Vanilla* aman dan rekonstruksi pohon direktori penuh.
- **Deteksi Multi-Store Otomatis:** Steam (multi-disk + Proton `compatdata`), Epic Games, Heroic Games Launcher (Legendary, GOG, Sideload), GOG Galaxy, **Faugus Launcher** (Linux), Lutris, Xbox (eksperimental), dan Folder Manual berbasis fingerprint.
- **Declarative Manifest Engine (Nol Skrip Diam-Diam):** Tanpa eksekusi `.bat`/`.ps1`/`.sh` tersembunyi. Seluruh instalasi dijalankan oleh mesin native Rust (`kymod-core`) dengan verifikasi SHA-256, anti Zip-Slip, dan HTTP `Range` resume untuk arsip besar.
- **Smart Pre-Install Inspector & Karantina Konflik:** Memindai direktori game sebelum menimpa berkas — memberi peringatan jelas bila file sudah tidak original dan memindahkan mod pihak ketiga yang bentrok ke folder Karantina secara non-destruktif.
- **Backup Selektif, Transaksi Atomik & Restore Guard:** Auto-rollback bila gagal di tengah proses, serta menolak *restore* backup basi bila game baru diperbarui oleh Steam/Epic/GOG.
- **Native Streaming `res.pak` Patcher (Dead Cells):** Patch append-only dengan metadata backup ~500 byte (hemat >2 GB SSD) dan *Restore Vanilla* instan secara *bit-exact*.
- **Request Game 1-Klik:** Game yang terdeteksi di PC namun belum ada lokalisasinya otomatis menampilkan tombol **Request Game** terhubung ke relay resmi dengan deduplikasi `+1 Vote`.

---

## Unduh & Instalasi

| Platform | Berkas Rilis v1.1.0 | Ukuran | Keterangan |
| :--- | :--- | :---: | :--- |
| **Linux (x86_64)** | [`KY-Mod-Catalog-1.1.0-linux-amd64.AppImage`](https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.1.0/KY-Mod-Catalog-1.1.0-linux-amd64.AppImage) | 80,6 MiB | Portabel; integrasi penuh dengan **Gear Lever** & auto-update in-place |
| **Windows (x64)** | [`KY-Mod-Catalog-1.1.0-windows-x64-setup.exe`](https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.1.0/KY-Mod-Catalog-1.1.0-windows-x64-setup.exe) | 3,2 MiB | NSIS Installer (`currentUser` + UAC On-Demand), menggunakan WebView2 bawaan Windows |
| **Checksums** | [`SHA256SUMS.txt`](https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.1.0/SHA256SUMS.txt) | 217 B | Verifikasi integritas SHA-256 |

---

## Pengembangan Lokal

```bash
npm install
npm run tauri dev
```

### Menjalankan Seluruh Pengujian
```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npx tsc --noEmit && npm run build
cd worker && node --test
```

### Build Paket Produksi
```bash
# Linux .AppImage
NO_STRIP=true npm run tauri build -- --bundles appimage

# Windows NSIS Installer (.exe) — dijalankan di Windows / GitHub Actions
npm run tauri build -- --bundles nsis
```
