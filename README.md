# KY-Mod Catalog

Aplikasi desktop resmi dari **Milkyponi** untuk menemukan, menginstal, dan memulihkan (*Restore Vanilla*) mod lokalisasi Bahasa Indonesia secara aman di **Linux (`.AppImage`)** dan **Windows (NSIS Installer `.exe`)**.

Dibangun dengan **Rust (`kymod-core`) + Tauri v2** — tanpa skrip instalasi diam-diam (`.bat`/`.ps1`/`.sh`), seluruh instalasi digerakkan oleh manifest deklaratif dengan verifikasi SHA-256 wajib.

## Fitur Utama
- **Deteksi Multi-Store Otomatis:** Steam (multi-disk + Proton prefix), Epic Games, Heroic Games Launcher (Legendary, GOG, Sideload), GOG Galaxy, **Faugus Launcher** (Linux), Lutris, dan Folder Manual.
- **Katalog Resmi Terkunci:** Memuat seluruh 11 mod lokalisasi resmi Milkyponi dari `Milkyponi/ky-mod-catalog-data` dengan cache ETag & dukungan mode offline.
- **Smart Pre-Install Inspector:** Memindai folder game sebelum instalasi untuk mendeteksi file non-original, konflik mod pihak ketiga (karantina non-destruktif), dan kerusakan arsip.
- **Backup Selektif, Transaksi Atomik & Restore Guard:** Auto-rollback bila gagal di tengah proses, serta menolak *restore* backup basi bila game baru diperbarui oleh Steam/Epic/GOG.
- **4 Strategi Instalasi Native Rust:** `file_replace`, `mod_folder_drop`, `user_appdata_drop` (Windows `%APPDATA%` & Proton/Faugus prefix), dan `heaps_pak_patch` (streaming append-only patcher untuk *Dead Cells* dengan backup ~500 byte & restore bit-exact).
- **Request Game 1-Klik:** Mengajukan game baru ke `api.milkybrain.my.id/v1/mod-request` dengan deduplikasi `+1 Vote` otomatis.

## Pengembangan Lokal

```bash
npm install
npm run tauri dev
```

### Menjalankan Tes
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
