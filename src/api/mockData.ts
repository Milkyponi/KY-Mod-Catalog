// Browser preview fallback data (used ONLY when running outside Tauri webview).
// Uses the real 11 official Milkyponi catalog entries and realistic sample local games.

import { isNewerVersion } from "../utils/version";
import { version } from "../../package.json";
import type {
  AppConfig,
  Catalog,
  DetectedGameView,
  InstallReceipt,
  SettingsResponse,
} from "../types";

export const OFFICIAL_CATALOG_URL =
  "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/catalog.json";

const COVER_BASE =
  "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers";

const PLACEHOLDER_SHA = "a".repeat(64);

export const FALLBACK_CATALOG: Catalog = {
  schemaVersion: 1,
  catalogVersion: "1.0.0",
  updatedAt: "2026-12-09T00:00:00Z",
  minAppVersion: "0.1.0",
  requestEndpoint: "https://api.milkybrain.my.id/v1/mod-request",
  games: [
    {
      id: "hades",
      title: "Hades",
      developer: "Supergiant Games",
      coverImage: `${COVER_BASE}/hades.webp`,
      tags: ["Roguelike", "Action RPG"],
      storeIds: { steam: "1145360", epic: "Min", gog: null },
      fingerprints: {
        requiredFiles: ["Content/Game/Text/en/_NPCData.en.sjson"],
        processNames: ["Hades.exe", "Hades"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-10-17",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "20.757 baris dialog cerita, boon, dan subtitle ambient.",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip",
        archiveSizeBytes: 1_929_379,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "HadesIndo/",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Pastikan bahasa di dalam game diatur ke English."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: [
          "v1.0.0 — Cakupan 100% dialog cerita, boon, dan subtitle ambient (20.757 baris).",
        ],
      },
    },
    {
      id: "hades-2",
      title: "Hades II",
      developer: "Supergiant Games",
      coverImage: `${COVER_BASE}/hades-2.webp`,
      tags: ["Roguelike", "Action RPG"],
      storeIds: { steam: "1145350", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["Content/Game/Text/en/_HeroData.en.sjson"],
        processNames: ["Hades2.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-11-02",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "171 file .sjson terjemahan cerita lengkap dual-slot (en + pt-BR).",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/Hades2IndoLocalization/releases/download/v1.0.0/Hades2Indo-v1.0.0.zip",
        archiveSizeBytes: 3_250_585,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "Hades2Indo/",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Mendukung slot bahasa English dan Portugues (BR)."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis awal 171 file .sjson dual-slot."],
      },
    },
    {
      id: "lies-of-p",
      title: "Lies of P",
      developer: "NEOWIZ / Round8 Studio",
      coverImage: `${COVER_BASE}/lies-of-p.webp`,
      tags: ["Soulslike", "Action RPG"],
      storeIds: { steam: "1627720", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["LiesofP/Content/Paks/pakchunk0-WindowsNoEditor.pak"],
        processNames: ["LOP-Win64-Shipping.exe"],
      },
      mod: {
        version: "1.2.0",
        releasedAt: "2026-11-18",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "Bahasa Indonesia",
          summary: "Terjemahan cerita utama, catatan lore, dialog NPC, dan UI inti.",
        },
        strategy: "mod_folder_drop",
        downloadUrl:
          "https://github.com/Milkyponi/LiesOfPIndoLocalization/releases/download/v1.2/LiesOfPIndo-v1.2.zip",
        archiveSizeBytes: 4_120_000,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "LiesofP/Content/Paks/~mods",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Drop non-destruktif ke folder ~mods, aman dari update patch minor."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: [
          "v1.2.0 — Perbaikan istilah senjata, deskripsi Amulet, dan dialog Hotel Krat.",
          "v1.1.0 — Cakupan penuh seluruh chapter & ending.",
        ],
      },
    },
    {
      id: "cyberpunk-2077",
      title: "Cyberpunk 2077",
      developer: "CD PROJEKT RED",
      coverImage: `${COVER_BASE}/cyberpunk-2077.webp`,
      tags: ["RPG", "Open World"],
      storeIds: { steam: "1091500", epic: null, gog: "1423049311" },
      fingerprints: {
        requiredFiles: ["archive/pc/content/lang_en_text.archive"],
        processNames: ["Cyberpunk2077.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-11-22",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "Subtitle cerita Night City & Phantom Liberty via archive override non-destruktif.",
        },
        strategy: "mod_folder_drop",
        downloadUrl:
          "https://github.com/Milkyponi/Cyberpunk2077IndoLocalization/releases/download/v1.0.0/Cyberpunk2077Indo-v1.0.0.zip",
        archiveSizeBytes: 18_400_000,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "archive/pc/mod",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Aktifkan Enable Mods pada REDlauncher jika diperlukan."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis penuh archive override Cyberpunk 2077."],
      },
    },
    {
      id: "witcher-3",
      title: "The Witcher 3: Wild Hunt",
      developer: "CD PROJEKT RED",
      coverImage: `${COVER_BASE}/witcher-3.webp`,
      tags: ["RPG", "Open World"],
      storeIds: { steam: "292030", epic: null, gog: "1495134320" },
      fingerprints: {
        requiredFiles: ["content/content0/en.w3strings"],
        processNames: ["witcher3.exe"],
      },
      mod: {
        version: "1.0.1",
        releasedAt: "2026-11-25",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "Terjemahan penuh cerita utama, Hearts of Stone, dan Blood and Wine.",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/Witcher3IndoLocalization/releases/download/v1.0.1/Witcher3Indo-v1.0.1.zip",
        archiveSizeBytes: 9_850_000,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [
          {
            type: "glob_exists",
            pattern: "mods/*/content/*.w3strings",
            severity: "warn",
            message: "Terdeteksi mod bahasa pihak ketiga yang akan menimpa content0/en.w3strings.",
          },
        ],
        platformHints: {
          all: ["Pastikan bahasa subtitle game diatur ke English."],
          linux: ["Steam Launch Option Linux: --launcher-skip %command%"],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: [
          "v1.0.1 — Perbaikan konsistensi istilah monster & nama karakter DLC.",
        ],
      },
    },
    {
      id: "atlas-fallen",
      title: "Atlas Fallen: Reign of Sand",
      developer: "Deck13 Interactive",
      coverImage: `${COVER_BASE}/atlas-fallen.webp`,
      tags: ["Action RPG"],
      storeIds: { steam: "1230530", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["data_packages/pc/data_bin.toc"],
        processNames: ["AtlasFallen.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-10-30",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "Paket penuh Reign of Sand (mendukung unduhan resume untuk arsip besar).",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/AtlasFallenIndoLocalization/releases/download/v1.0.0/AtlasFallenIndo-v1.0.0.zip",
        archiveSizeBytes: 136_839_168,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Pastikan ruang disk mencukupi untuk backup data_bin_0.dat."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis penuh Atlas Fallen: Reign of Sand."],
      },
    },
    {
      id: "dead-cells",
      title: "Dead Cells",
      developer: "Motion Twin",
      coverImage: `${COVER_BASE}/dead-cells.webp`,
      tags: ["Roguelike", "Action Platformer"],
      storeIds: { steam: "588650", epic: null, gog: "1456460669" },
      fingerprints: {
        requiredFiles: ["res.pak"],
        processNames: ["deadcells.exe", "deadcells"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-11-12",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "Bahasa Indonesia",
          summary: "Patch streaming res.pak langsung tanpa menyalin ulang 2,08 GB arsip.",
        },
        strategy: "heaps_pak_patch",
        downloadUrl:
          "https://github.com/Milkyponi/DeadCellsIndoLocalization/releases/download/v1.0.0/DeadCellsIndo-v1.0.0.zip",
        archiveSizeBytes: 351_232,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "DeadCellsIndo/patch_data/",
        targetSubdir: "",
        patchEntries: ["lang/main.en.mo", "lang/main.en-US.mo"],
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Pengguna Steam juga dapat berlangganan langsung via Steam Workshop."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: "https://steamcommunity.com/sharedfiles/filedetails/?id=3852783785",
        changelog: [
          "v1.0.0 — 7.055+ entri res.pak diaudit, mendukung native streaming patcher & Steam Workshop.",
        ],
      },
    },
    {
      id: "danganronpa-thh",
      title: "Danganronpa: Trigger Happy Havoc",
      developer: "Spike Chunsoft",
      coverImage: `${COVER_BASE}/danganronpa-thh.webp`,
      tags: ["Visual Novel", "Mystery"],
      storeIds: { steam: "413410", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["dr1_data_us.wad"],
        processNames: ["DR1_us.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-11-28",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "Bahasa Indonesia",
          summary: "Seluruh Class Trial, Free Time, dan Truth Bullet. Tersedia varian Keyboard & Gamepad.",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/Danganronpa1IndoLocalization/releases/download/v1.0.0/Danganronpa1Indo-v1.0.0.zip",
        archiveSizeBytes: 680_842_854,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        variants: [
          {
            id: "keyboard",
            label: "Default (Keyboard & Mouse)",
            description: "Tampilan ikon tombol standar PC keyboard dan mouse.",
            isDefault: true,
            archiveSubdir: "variant_keyboard/",
          },
          {
            id: "gamepad",
            label: "Gamepad / Controller",
            description: "Tampilan ikon tombol controller (Xbox / Steam Deck).",
            isDefault: false,
            archiveSubdir: "variant_gamepad/",
          },
        ],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Pilih varian tombol Keyboard atau Gamepad sebelum menginstal."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis penuh dengan opsi varian Keyboard & Gamepad."],
      },
    },
    {
      id: "balatro",
      title: "Balatro",
      developer: "LocalThunk",
      coverImage: `${COVER_BASE}/balatro.webp`,
      tags: ["Deckbuilder", "Roguelike"],
      storeIds: { steam: "2379780", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["Balatro.exe"],
        processNames: ["Balatro.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-10-12",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "Bahasa Indonesia",
          summary: "150 Joker, kartu Tarot, Planet, Spectral, Voucher, dan menu penuh Bahasa Indonesia.",
        },
        strategy: "user_appdata_drop",
        downloadUrl:
          "https://github.com/Milkyponi/BalatroIndoLocalization/releases/download/v1.0/BalatroIndo-v1.0.zip",
        archiveSizeBytes: 184_320,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        appdataSubdir: "Balatro/localization",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Dipasang ke folder AppData pengguna (Windows) atau prefix Proton/Faugus (Linux)."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Terjemahan penuh seluruh kartu dan UI Balatro."],
      },
    },
    {
      id: "mgr-revengeance",
      title: "Metal Gear Rising: Revengeance",
      developer: "PlatinumGames",
      coverImage: `${COVER_BASE}/mgr-revengeance.webp`,
      tags: ["Action", "Hack and Slash"],
      storeIds: { steam: "235460", epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["GameData/data000.cpk"],
        processNames: ["METAL GEAR RISING REVENGEANCE.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-11-05",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "Seluruh cutscene, percakapan Codec, dan DLC Jetstream Sam & Blade Wolf.",
        },
        strategy: "mod_folder_drop",
        downloadUrl:
          "https://github.com/Milkyponi/MGRIndoLocalization/releases/download/v1.0/MGRIndo-v1.0.zip",
        archiveSizeBytes: 6_400_000,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Gunakan subtitle English di menu opsi game."],
          linux: ['Steam Launch Option Linux: WINEDLLOVERRIDES="d3d9=n,b" %command%'],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis penuh cerita utama, Codec, dan DLC."],
      },
    },
    {
      id: "hellraiser-revival",
      title: "Clive Barker's Hellraiser: Revival",
      developer: "Saber Interactive",
      coverImage: `${COVER_BASE}/hellraiser-revival.webp`,
      tags: ["Survival Horror"],
      storeIds: { steam: null, epic: null, gog: null },
      fingerprints: {
        requiredFiles: ["Hellraiser/Content/Paks/pakchunk0-Windows.pak"],
        processNames: ["Hellraiser.exe"],
      },
      mod: {
        version: "1.0.0",
        releasedAt: "2026-12-01",
        author: "Milky Brain Localization",
        coverage: {
          percent: 100,
          dialogueLang: "Bahasa Indonesia",
          uiLang: "English Original",
          summary: "Terjemahan cerita dan subtitle lengkap Clive Barker's Hellraiser: Revival.",
        },
        strategy: "file_replace",
        downloadUrl:
          "https://github.com/Milkyponi/HellraiserRevivalIndoLocalization/releases/download/v1.0/HellraiserRevivalIndo-v1.0.zip",
        archiveSizeBytes: 97_307_852,
        archiveSha256: PLACEHOLDER_SHA,
        stripPrefix: "",
        targetSubdir: "",
        variants: [],
        knownVanillaHashes: {},
        previousModHashes: {},
        conflictRules: [],
        platformHints: {
          all: ["Backup otomatis pakchunk0-Windows.pak dilakukan sebelum pemasangan."],
          linux: [],
          windows: [],
        },
        steamWorkshopUrl: null,
        changelog: ["v1.0.0 — Rilis awal lokalisasi Bahasa Indonesia."],
      },
    },
  ],
};

export function createPreviewConfig(): AppConfig {
  return {
    schemaVersion: 1,
    language: "id",
    catalogUrl: OFFICIAL_CATALOG_URL,
    scanners: {
      steam: true,
      epic: true,
      gog: true,
      heroic: true,
      faugus: true,
      lutris: false,
      xboxExperimental: false,
    },
    manualGames: [],
    customBackupDir: null,
    autoCheckCatalog: true,
  };
}

export function createPreviewSettings(
  config: AppConfig,
  installedCount: number
): SettingsResponse {
  return {
    config,
    os: "linux",
    appVersion: version,
    dataDir: "~/.local/share/ky-mod-catalog",
    backupDir: "~/.local/share/ky-mod-catalog/backups",
    quarantineDir: "~/.local/share/ky-mod-catalog/quarantine",
    cacheDir: "~/.cache/ky-mod-catalog",
    backupSizeBytes: installedCount > 0 ? 11_428_100 : 0,
    installedCount,
  };
}

export function createPreviewLibrary(
  catalog: Catalog,
  receipts: Record<string, InstallReceipt>
): DetectedGameView[] {
  const byId = (id: string) => catalog.games.find((g) => g.id === id) ?? null;

  const lies = byId("lies-of-p");
  const hades = byId("hades");
  const witcher = byId("witcher-3");
  const deadCells = byId("dead-cells");

  const entries: DetectedGameView[] = [];

  if (lies) {
    const rec = receipts[lies.id] ?? null;
    entries.push({
      id: lies.id,
      title: lies.title,
      store: "steam",
      storeId: lies.storeIds.steam ?? "1627720",
      installPath: "/mnt/Games/SteamLibrary/steamapps/common/Lies of P",
      protonPrefix: "/mnt/Games/SteamLibrary/steamapps/compatdata/1627720/pfx",
      storeBuildId: "15201944",
      inCatalog: true,
      catalogGame: lies,
      receipt: rec,
      updateAvailable: rec ? isNewerVersion(lies.mod.version, rec.modVersion) : false,
    });
  }

  if (witcher) {
    const rec = receipts[witcher.id] ?? null;
    entries.push({
      id: witcher.id,
      title: witcher.title,
      store: "steam",
      storeId: witcher.storeIds.steam ?? "292030",
      installPath: "/mnt/Games/SteamLibrary/steamapps/common/The Witcher 3",
      protonPrefix: "/mnt/Games/SteamLibrary/steamapps/compatdata/292030/pfx",
      storeBuildId: "15928374",
      inCatalog: true,
      catalogGame: witcher,
      receipt: rec,
      updateAvailable: rec ? isNewerVersion(witcher.mod.version, rec.modVersion) : false,
    });
  }

  if (deadCells) {
    const rec = receipts[deadCells.id] ?? null;
    entries.push({
      id: deadCells.id,
      title: deadCells.title,
      store: "steam",
      storeId: deadCells.storeIds.steam ?? "588650",
      installPath: "/mnt/Games/SteamLibrary/steamapps/common/Dead Cells",
      protonPrefix: null,
      storeBuildId: "14820112",
      inCatalog: true,
      catalogGame: deadCells,
      receipt: rec,
      updateAvailable: rec ? isNewerVersion(deadCells.mod.version, rec.modVersion) : false,
    });
  }

  if (hades) {
    const rec = receipts[hades.id] ?? null;
    entries.push({
      id: hades.id,
      title: hades.title,
      store: "heroic",
      storeId: hades.storeIds.epic ?? "Min",
      installPath: "/home/user/Games/Heroic/Hades",
      protonPrefix: "/home/user/Games/Heroic/Prefixes/default/Hades",
      storeBuildId: null,
      inCatalog: true,
      catalogGame: hades,
      receipt: rec,
      updateAvailable: rec ? isNewerVersion(hades.mod.version, rec.modVersion) : false,
    });
  }

  // Unlisted Faugus Launcher game for Request Localization flow preview
  entries.push({
    id: "unlisted:expedition-33",
    title: "Clair Obscur: Expedition 33",
    store: "faugus",
    storeId: null,
    installPath: "/home/user/Games/Faugus/Expedition33",
    protonPrefix: "/home/user/Faugus/prefixes/expedition33",
    storeBuildId: null,
    inCatalog: false,
    catalogGame: null,
    receipt: null,
    updateAvailable: false,
  });

  return entries;
}
