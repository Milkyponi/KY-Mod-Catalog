// Tauri v2 IPC bridge with clean Browser Preview fallback outside the desktop webview.

import { invoke } from "@tauri-apps/api/core";
import { isNewerVersion } from "../utils/version";
import { version } from "../../package.json";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl as openExternalUrl } from "@tauri-apps/plugin-opener";
import {
  createPreviewConfig,
  createPreviewLibrary,
  createPreviewSettings,
  FALLBACK_CATALOG,
  OFFICIAL_CATALOG_URL,
} from "./mockData";
import type {
  AppConfig,
  ApplyUpdateResponse,
  AppUpdateProgressEvent,
  Catalog,
  CatalogResponse,
  DetectedGameView,
  ExecuteInstallResponse,
  FolderKind,
  GameRequestResponse,
  InspectionReport,
  InstallDecision,
  InstallProgressEvent,
  InstallReceipt,
  LibraryScanResponse,
  ManualFolderResponse,
  PrepareInstallResponse,
  RestoreResponse,
  SettingsResponse,
  UpdateCheckResult,
} from "../types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

// ---------------- Browser Preview In-Memory State ----------------

type ProgressListener = (payload: InstallProgressEvent) => void;

const previewListeners = new Set<ProgressListener>();
const previewCancelled = new Set<string>();
let previewCatalog: Catalog | null = null;
let previewConfig: AppConfig = createPreviewConfig();
const previewReceipts: Record<string, InstallReceipt> = {
  "lies-of-p": {
    schemaVersion: 1,
    gameId: "lies-of-p",
    modVersion: "1.1.0",
    variantId: null,
    strategy: "mod_folder_drop",
    installRoot: "/mnt/Games/SteamLibrary/steamapps/common/Lies of P",
    store: "steam",
    storeBuildIdAtInstall: "15201944",
    installedAt: "2026-12-08T10:15:00Z",
    backupIsVanilla: true,
    backupDir: "~/.local/share/ky-mod-catalog/backups/lies-of-p",
    quarantinedItems: [],
    files: [
      {
        relativePath: "LiesofP/Content/Paks/~mods/LiesOfPIndo_P.pak",
        action: "added",
        originalSha256: null,
        installedSha256: "b".repeat(64),
      },
    ],
  },
  hades: {
    schemaVersion: 1,
    gameId: "hades",
    modVersion: "1.0.0",
    variantId: null,
    strategy: "file_replace",
    installRoot: "/home/user/Games/Heroic/Hades",
    store: "heroic",
    storeBuildIdAtInstall: null,
    installedAt: "2026-12-09T09:00:00Z",
    backupIsVanilla: true,
    backupDir: "~/.local/share/ky-mod-catalog/backups/hades",
    quarantinedItems: [],
    files: [
      {
        relativePath: "Content/Game/Text/en/_NPCData.en.sjson",
        action: "replaced",
        originalSha256: "c".repeat(64),
        installedSha256: "d".repeat(64),
      },
    ],
  },
};
const previewManualEntries: DetectedGameView[] = [];

function emitPreviewProgress(payload: InstallProgressEvent): void {
  for (const listener of previewListeners) {
    listener(payload);
  }
}

async function ensurePreviewCatalog(forceRefresh: boolean): Promise<{
  catalog: Catalog;
  source: string;
}> {
  if (previewCatalog && !forceRefresh) {
    return { catalog: previewCatalog, source: "browser_preview" };
  }
  try {
    const resp = await fetch(OFFICIAL_CATALOG_URL, { cache: "no-cache" });
    if (resp.ok) {
      const data = (await resp.json()) as Catalog;
      if (Array.isArray(data.games) && data.games.length > 0) {
        previewCatalog = data;
        return { catalog: data, source: "remote" };
      }
    }
  } catch {
    // Offline or blocked in preview — use embedded real 11-game catalog
  }
  previewCatalog = FALLBACK_CATALOG;
  return { catalog: FALLBACK_CATALOG, source: "browser_preview" };
}

function buildPreviewScanResponse(catalog: Catalog): LibraryScanResponse {
  const base = createPreviewLibrary(catalog, previewReceipts);
  const manual = previewManualEntries.map((entry) => {
    const cg = catalog.games.find((g) => g.id === entry.id) ?? null;
    const rec = previewReceipts[entry.id] ?? null;
    return {
      ...entry,
      inCatalog: cg !== null,
      catalogGame: cg,
      receipt: rec,
      updateAvailable: Boolean(cg && rec && isNewerVersion(cg.mod.version, rec.modVersion)),
    };
  });
  const scannedStores: string[] = [];
  if (previewConfig.scanners.steam) scannedStores.push("steam");
  if (previewConfig.scanners.epic) scannedStores.push("epic");
  if (previewConfig.scanners.gog) scannedStores.push("gog");
  if (previewConfig.scanners.heroic) scannedStores.push("heroic");
  if (previewConfig.scanners.faugus) scannedStores.push("faugus");
  if (previewConfig.scanners.lutris) scannedStores.push("lutris");
  if (previewConfig.scanners.xboxExperimental) scannedStores.push("xbox");
  if (manual.length > 0) scannedStores.push("manual");

  return {
    games: [...base, ...manual],
    warnings: [],
    scannedStores,
  };
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

// ---------------- 12 Locked Tauri IPC Commands ----------------

export async function getCatalog(forceRefresh = false): Promise<CatalogResponse> {
  if (isTauriRuntime()) {
    return invoke<CatalogResponse>("get_catalog", { forceRefresh });
  }
  const { catalog, source } = await ensurePreviewCatalog(forceRefresh);
  return {
    catalog,
    source,
    warning: null,
    receipts: { ...previewReceipts },
  };
}

export async function scanGames(): Promise<LibraryScanResponse> {
  if (isTauriRuntime()) {
    return invoke<LibraryScanResponse>("scan_games");
  }
  const { catalog } = await ensurePreviewCatalog(false);
  return buildPreviewScanResponse(catalog);
}

export async function addManualFolder(path: string): Promise<ManualFolderResponse> {
  if (isTauriRuntime()) {
    return invoke<ManualFolderResponse>("add_manual_folder", { path });
  }
  const trimmed = path.trim();
  if (!trimmed) {
    throw { code: "VALIDATION_ERROR", message: "Path folder tidak boleh kosong." };
  }
  const { catalog } = await ensurePreviewCatalog(false);
  const lower = trimmed.toLowerCase();
  const matched =
    catalog.games.find(
      (g) =>
        lower.includes(g.id.replaceAll("-", " ")) ||
        lower.includes(g.id) ||
        lower.includes(g.title.toLowerCase().split(":")[0])
    ) ?? null;

  const folderName = trimmed.split(/[\\/]/).filter(Boolean).pop() ?? "Game Manual";
  const added: DetectedGameView = matched
    ? {
        id: matched.id,
        title: matched.title,
        store: "manual",
        storeId: null,
        installPath: trimmed,
        protonPrefix: null,
        storeBuildId: null,
        inCatalog: true,
        catalogGame: matched,
        receipt: previewReceipts[matched.id] ?? null,
        updateAvailable: false,
      }
    : {
        id: `unlisted:${folderName.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`,
        title: folderName,
        store: "manual",
        storeId: null,
        installPath: trimmed,
        protonPrefix: null,
        storeBuildId: null,
        inCatalog: false,
        catalogGame: null,
        receipt: null,
        updateAvailable: false,
      };

  const existsIdx = previewManualEntries.findIndex((e) => e.installPath === trimmed);
  if (existsIdx === -1) {
    previewManualEntries.push(added);
  }
  const library = buildPreviewScanResponse(catalog);
  return { added, library };
}

export async function removeManualFolder(path: string): Promise<LibraryScanResponse> {
  if (isTauriRuntime()) {
    return invoke<LibraryScanResponse>("remove_manual_folder", { path });
  }
  const idx = previewManualEntries.findIndex((e) => e.installPath === path);
  if (idx !== -1) {
    previewManualEntries.splice(idx, 1);
  }
  const { catalog } = await ensurePreviewCatalog(false);
  return buildPreviewScanResponse(catalog);
}

export async function downloadAndInspectMod(params: {
  gameId: string;
  gameRoot: string;
  variantId: string | null;
}): Promise<PrepareInstallResponse> {
  if (isTauriRuntime()) {
    return invoke<PrepareInstallResponse>("download_and_inspect_mod", {
      gameId: params.gameId,
      gameRoot: params.gameRoot,
      variantId: params.variantId,
    });
  }

  const { catalog } = await ensurePreviewCatalog(false);
  const game = catalog.games.find((g) => g.id === params.gameId);
  if (!game) {
    throw { code: "NOT_FOUND", message: `Game '${params.gameId}' tidak ditemukan di katalog.` };
  }

  previewCancelled.delete(game.id);
  const total = game.mod.archiveSizeBytes;
  for (const pct of [15, 45, 78, 100]) {
    if (previewCancelled.has(game.id)) {
      previewCancelled.delete(game.id);
      throw { code: "CANCELLED", message: "Unduhan dibatalkan oleh pengguna." };
    }
    emitPreviewProgress({
      gameId: game.id,
      stage: "downloading",
      bytesDownloaded: Math.round((total * pct) / 100),
      totalBytes: total,
      percent: pct,
      message: `Mengunduh ${game.title} v${game.mod.version}...`,
    });
    await delay(140);
  }

  emitPreviewProgress({
    gameId: game.id,
    stage: "inspecting",
    bytesDownloaded: total,
    totalBytes: total,
    percent: 100,
    message: "Memeriksa SHA-256 dan konflik mod pada direktori game...",
  });
  await delay(180);

  let inspection: InspectionReport;
  const existing = previewReceipts[game.id];

  if (game.id === "witcher-3" && !existing) {
    inspection = {
      gameId: game.id,
      status: "conflict_resolvable",
      summary: "Terdeteksi 1 mod bahasa pihak ketiga di folder mods/ yang akan menimpa mod resmi.",
      files: [
        {
          relativePath: "content/content0/en.w3strings",
          exists: true,
          currentSha256: "e".repeat(64),
          matchesVanilla: true,
          matchesInstalledMod: false,
          matchesPreviousMod: false,
          note: null,
        },
      ],
      conflicts: [
        {
          pattern: "mods/*/content/*.w3strings",
          matchedPath: "mods/modIndoLama/content/en.w3strings",
          severity: "warn",
          message:
            "Mod terjemahan pihak ketiga di folder mods/ memiliki prioritas muat lebih tinggi dan akan menutupi file content0.",
        },
      ],
      existingReceiptVersion: null,
    };
  } else if (existing) {
    inspection = {
      gameId: game.id,
      status: "clean_upgrade",
      summary: `Upgrade bersih dari v${existing.modVersion} ke v${game.mod.version}. Backup vanilla asli tetap aman tidak tertimpa.`,
      files: [],
      conflicts: [],
      existingReceiptVersion: existing.modVersion,
    };
  } else {
    inspection = {
      gameId: game.id,
      status: "safe",
      summary: "Seluruh berkas target cocok dan siap dipasang secara transaksional.",
      files: [],
      conflicts: [],
      existingReceiptVersion: null,
    };
  }

  return {
    gameId: game.id,
    archivePath: `~/.cache/ky-mod-catalog/downloads/${game.id}-${game.mod.version}.zip`,
    inspection,
    modVersion: game.mod.version,
    variantId: params.variantId,
  };
}

export async function cancelDownload(gameId: string): Promise<boolean> {
  if (isTauriRuntime()) {
    return invoke<boolean>("cancel_download", { gameId });
  }
  previewCancelled.add(gameId);
  return true;
}

export async function executeInstallMod(params: {
  gameId: string;
  gameRoot: string;
  protonPrefix: string | null;
  archivePath: string;
  variantId: string | null;
  decision: InstallDecision;
  storeBuildId: string | null;
}): Promise<ExecuteInstallResponse> {
  if (isTauriRuntime()) {
    return invoke<ExecuteInstallResponse>("execute_install_mod", {
      gameId: params.gameId,
      gameRoot: params.gameRoot,
      protonPrefix: params.protonPrefix,
      archivePath: params.archivePath,
      variantId: params.variantId,
      decision: params.decision,
      storeBuildId: params.storeBuildId,
    });
  }

  const { catalog } = await ensurePreviewCatalog(false);
  const game = catalog.games.find((g) => g.id === params.gameId);
  if (!game) {
    throw { code: "NOT_FOUND", message: `Game '${params.gameId}' tidak ditemukan.` };
  }

  await delay(260);
  const quarantinedItems =
    params.decision === "quarantine_conflicts_and_proceed" && game.id === "witcher-3"
      ? ["mods/modIndoLama/content/en.w3strings"]
      : [];

  const receipt: InstallReceipt = {
    schemaVersion: 1,
    gameId: game.id,
    modVersion: game.mod.version,
    variantId: params.variantId,
    strategy: game.mod.strategy,
    installRoot: params.gameRoot,
    store: "steam",
    storeBuildIdAtInstall: params.storeBuildId,
    installedAt: new Date().toISOString(),
    backupIsVanilla: params.decision !== "proceed_with_warning",
    backupDir: `~/.local/share/ky-mod-catalog/backups/${game.id}`,
    quarantinedItems,
    files: [
      {
        relativePath: game.fingerprints.requiredFiles[0] ?? "localization.pak",
        action: game.mod.strategy === "mod_folder_drop" ? "added" : "replaced",
        originalSha256: "a".repeat(64),
        installedSha256: "f".repeat(64),
      },
    ],
  };

  previewReceipts[game.id] = receipt;
  const platformHints = [
    ...game.mod.platformHints.all,
    ...game.mod.platformHints.linux,
  ];

  return {
    receipt,
    inspection: {
      gameId: game.id,
      status: "safe",
      summary: "Berhasil dipasang.",
      files: [],
      conflicts: [],
      existingReceiptVersion: null,
    },
    quarantinedItems,
    platformHints,
  };
}

export async function restoreModVanilla(params: {
  gameId: string;
  gameRoot: string;
  protonPrefix: string | null;
  currentStoreBuildId: string | null;
  forceRestore: boolean;
}): Promise<RestoreResponse> {
  if (isTauriRuntime()) {
    return invoke<RestoreResponse>("restore_mod_vanilla", {
      gameId: params.gameId,
      gameRoot: params.gameRoot,
      protonPrefix: params.protonPrefix,
      currentStoreBuildId: params.currentStoreBuildId,
      forceRestore: params.forceRestore,
    });
  }

  await delay(200);
  const existing = previewReceipts[params.gameId];
  const restoredFiles = existing ? existing.files.length : 1;
  delete previewReceipts[params.gameId];
  return {
    gameId: params.gameId,
    restoredFiles,
    message: `${restoredFiles} berkas asli berhasil dipulihkan.`,
  };
}

export async function getSettings(): Promise<SettingsResponse> {
  if (isTauriRuntime()) {
    return invoke<SettingsResponse>("get_settings");
  }
  return createPreviewSettings(previewConfig, Object.keys(previewReceipts).length);
}

export async function saveSettings(config: AppConfig): Promise<SettingsResponse> {
  if (isTauriRuntime()) {
    return invoke<SettingsResponse>("save_settings", { config });
  }
  previewConfig = structuredClone(config);
  return createPreviewSettings(previewConfig, Object.keys(previewReceipts).length);
}

export async function openFolder(kind: FolderKind, path: string | null = null): Promise<void> {
  if (isTauriRuntime()) {
    return invoke<void>("open_folder", { kind, path });
  }
  // No OS file manager in browser preview mode
}

export async function submitGameRequest(params: {
  title: string;
  storeName: string;
  storeId: string | null;
  note: string | null;
}): Promise<GameRequestResponse> {
  if (isTauriRuntime()) {
    return invoke<GameRequestResponse>("submit_game_request", {
      title: params.title,
      storeName: params.storeName,
      storeId: params.storeId,
      note: params.note,
    });
  }

  await delay(200);
  const issueTitle = encodeURIComponent(`[Game Request] ${params.title}`);
  const issueBody = encodeURIComponent(
    `### Game Localization Request\n\n- **Game Title:** ${params.title}\n- **Store / Launcher:** ${params.storeName}${
      params.storeId ? `\n- **Store App ID:** \`${params.storeId}\`` : ""
    }${params.note ? `\n\n### Notes\n${params.note}` : ""}`
  );
  return {
    status: "fallback_url",
    issueUrl: `https://github.com/Milkyponi/ky-mod-catalog-data/issues/new?labels=game-request&title=${issueTitle}&body=${issueBody}`,
    message:
      "Mode Pratinjau Browser: tautan GitHub Issue telah disiapkan untuk mengajukan permintaan lokalisasi.",
  };
}

// ---------------- Event Listener & Native Dialog / Opener Helpers ----------------

export async function listenInstallProgress(
  handler: (event: InstallProgressEvent) => void
): Promise<UnlistenFn> {
  if (isTauriRuntime()) {
    return listen<InstallProgressEvent>("install-progress", (evt) => {
      handler(evt.payload);
    });
  }
  previewListeners.add(handler);
  return () => {
    previewListeners.delete(handler);
  };
}

export async function pickGameFolderDialog(): Promise<string | null> {
  if (isTauriRuntime()) {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: "Pilih Folder Instalasi Game",
    });
    if (typeof selected === "string" && selected.trim().length > 0) {
      return selected;
    }
    return null;
  }
  // In browser preview, return null so caller opens the clean custom path-input modal
  return null;
}

export async function openExternalLink(url: string): Promise<void> {
  if (isTauriRuntime()) {
    await openExternalUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

// ---------------- App Auto-Updater IPC Commands ----------------

export async function checkAppUpdate(): Promise<UpdateCheckResult> {
  if (isTauriRuntime()) {
    return invoke<UpdateCheckResult>("check_app_update");
  }
  await delay(220);
  return {
    currentVersion: version,
    latestVersion: version,
    updateAvailable: false,
    releaseNotes: "Pemeriksaan pembaruan tersedia di aplikasi desktop.",
    publishedAt: null,
    releasePageUrl: "https://github.com/Milkyponi/KY-Mod-Catalog/releases",
    assetName: null,
    assetSizeBytes: null,
    downloadUrl: null,
    expectedSha256: null,
    canAutoApply: false,
  };
}

export async function applyAppUpdate(): Promise<ApplyUpdateResponse> {
  if (isTauriRuntime()) {
    return invoke<ApplyUpdateResponse>("apply_app_update");
  }
  await delay(220);
  return {
    status: "open_release_page",
    message:
      "Mode Pratinjau Browser: pembaruan otomatis hanya tersedia pada aplikasi desktop (.AppImage / Windows installer).",
    targetPath: "https://github.com/Milkyponi/KY-Mod-Catalog/releases",
  };
}

export async function listenAppUpdateProgress(
  handler: (event: AppUpdateProgressEvent) => void
): Promise<UnlistenFn> {
  if (isTauriRuntime()) {
    return listen<AppUpdateProgressEvent>("app-update-progress", (evt) => {
      handler(evt.payload);
    });
  }
  return () => {};
}
