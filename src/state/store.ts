// Centralized reactive state store and application actions.

import * as api from "../api/tauri";
import type {
  ActiveTab,
  AppConfig,
  AppUpdateProgressEvent,
  Catalog,
  CatalogFilter,
  CatalogGame,
  DetectedGameView,
  ExecuteInstallResponse,
  FolderKind,
  GameRequestResponse,
  InstallDecision,
  InstallProgressEvent,
  InstallReceipt,
  LibraryFilter,
  PrepareInstallResponse,
  ScannerConfig,
  SettingsResponse,
  ToastItem,
  ToastKind,
  UpdateCheckResult,
} from "../types";
import { formatUserError, parseAppError, storeLabel } from "../utils/format";
import { changesSince, loadSnapshot, requestConfirmed, saveSnapshot, snapshot } from "./changes";

export type InstallModalState = {
  type: "install";
  game: CatalogGame;
  gameRoot: string;
  protonPrefix: string | null;
  storeBuildId: string | null;
  step: "variant" | "preparing" | "review" | "installing" | "success" | "error";
  selectedVariantId: string | null;
  progress: InstallProgressEvent | null;
  prepared: PrepareInstallResponse | null;
  warnConfirmed: boolean;
  result: ExecuteInstallResponse | null;
  errorText: string | null;
};

export type RestoreModalState = {
  type: "restore";
  game: DetectedGameView;
  step: "confirm" | "restoring" | "stale_backup" | "error";
  staleReason: string | null;
  errorText: string | null;
};

export type RequestModalState = {
  type: "request";
  title: string;
  storeName: string;
  storeId: string;
  note: string;
  submitting: boolean;
  response: GameRequestResponse | null;
  errorText: string | null;
};

export type ManualFolderModalState = {
  type: "manual_folder";
  targetCatalogGame: CatalogGame | null;
  pathInput: string;
  submitting: boolean;
  errorText: string | null;
};

export type ActiveModal =
  | InstallModalState
  | RestoreModalState
  | RequestModalState
  | ManualFolderModalState
  | null;

export interface AppState {
  isTauri: boolean;
  activeTab: ActiveTab;
  sidebarCollapsed: boolean;

  catalog: Catalog | null;
  catalogSource: string;
  catalogWarning: string | null;
  catalogChanges: ReturnType<typeof changesSince>;
  receipts: Record<string, InstallReceipt>;

  libraryGames: DetectedGameView[];
  libraryWarnings: string[];
  scannedStores: string[];

  settings: SettingsResponse | null;

  loadingCatalog: boolean;
  loadingLibrary: boolean;
  loadingSettings: boolean;
  savingSettings: boolean;
  settingsSavedAt: number | null;
  lastError: string | null;

  librarySearch: string;
  libraryFilter: LibraryFilter;
  catalogSearch: string;
  catalogFilter: CatalogFilter;
  selectedCatalogGameId: string | null;

  requestedTitles: Set<string>;
  toasts: ToastItem[];
  modal: ActiveModal;

  checkingAppUpdate: boolean;
  applyingAppUpdate: boolean;
  appUpdateInfo: UpdateCheckResult | null;
  appUpdateProgress: AppUpdateProgressEvent | null;
  appUpdateCheckedAt: number | null;
}

type Listener = () => void;

let nextToastId = 1;
const listeners = new Set<Listener>();

export const state: AppState = {
  isTauri: api.isTauriRuntime(),
  activeTab: "library",
  sidebarCollapsed: typeof window !== "undefined" ? window.innerWidth < 1080 : false,

  catalog: null,
  catalogSource: "online",
  catalogWarning: null,
  catalogChanges: [],
  receipts: {},

  libraryGames: [],
  libraryWarnings: [],
  scannedStores: [],

  settings: null,

  loadingCatalog: true,
  loadingLibrary: true,
  loadingSettings: true,
  savingSettings: false,
  settingsSavedAt: null,
  lastError: null,

  librarySearch: "",
  libraryFilter: "all",
  catalogSearch: "",
  catalogFilter: "all",
  selectedCatalogGameId: null,

  requestedTitles: new Set<string>(),
  toasts: [],
  modal: null,

  checkingAppUpdate: false,
  applyingAppUpdate: false,
  appUpdateInfo: null,
  appUpdateProgress: null,
  appUpdateCheckedAt: null,
};

export function subscribe(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function notify(): void {
  for (const fn of listeners) {
    fn();
  }
}

export function pushToast(kind: ToastKind, title: string, message: string, durationMs = 4500): void {
  const id = nextToastId++;
  state.toasts = [...state.toasts, { id, kind, title, message }];
  notify();
  if (durationMs > 0) {
    window.setTimeout(() => {
      dismissToast(id);
    }, durationMs);
  }
}

export function dismissToast(id: number): void {
  const next = state.toasts.filter((t) => t.id !== id);
  if (next.length !== state.toasts.length) {
    state.toasts = next;
    notify();
  }
}

export function setActiveTab(tab: ActiveTab): void {
  if (state.activeTab === tab) return;
  state.activeTab = tab;
  notify();
}

export function goToLibrary(gameId: string): void {
  state.librarySearch = "";
  state.libraryFilter = "all";
  state.activeTab = "library";
  notify();
  const card = document.querySelector<HTMLElement>(`[data-lib-game="${CSS.escape(gameId)}"]`);
  card?.focus({ preventScroll: true });
  card?.scrollIntoView({ block: "nearest" });
}

export function toggleSidebar(): void {
  state.sidebarCollapsed = !state.sidebarCollapsed;
  notify();
}

export function setLibraryFilter(filter: LibraryFilter): void {
  state.libraryFilter = filter;
  notify();
}

export function setLibrarySearch(query: string): void {
  state.librarySearch = query;
  notify();
}

export function setCatalogFilter(filter: CatalogFilter): void {
  state.catalogFilter = filter;
  notify();
}

export function setCatalogSearch(query: string): void {
  state.catalogSearch = query;
  notify();
}

export function selectCatalogGame(gameId: string): void {
  state.selectedCatalogGameId = gameId;
  notify();
}

export function closeModal(): void {
  if (state.modal?.type === "install" && state.modal.step === "installing") {
    return;
  }
  if (state.modal?.type === "install" && state.modal.step === "preparing") {
    void api.cancelDownload(state.modal.game.id);
  }
  state.modal = null;
  notify();
}

// ---------------- Data Loading & Synchronization ----------------

export async function bootstrap(): Promise<void> {
  await api.listenInstallProgress((event) => {
    if (
      state.modal &&
      state.modal.type === "install" &&
      state.modal.game.id === event.gameId
    ) {
      state.modal = {
        ...state.modal,
        progress: event,
      };
      notify();
    }
  });

  await api.listenAppUpdateProgress((event) => {
    state.appUpdateProgress = event;
    notify();
  });

  await Promise.all([refreshSettings(true), refreshCatalog(false, true)]);
  await refreshLibrary(true);
}

let seen = loadSnapshot();

export function acknowledgeChanges(): void {
  if (!state.catalog) return;
  seen = snapshot(state.catalog.games);
  state.catalogChanges = [];
  if (!saveSnapshot(seen)) {
    pushToast("warn", "Penyimpanan tidak tersedia", "Perubahan ditandai dibaca untuk sesi ini saja.");
  } else notify();
}

export async function refreshCatalog(forceRefresh = false, silent = false): Promise<void> {
  state.loadingCatalog = true;
  notify();
  try {
    const resp = await api.getCatalog(forceRefresh);
    state.catalog = resp.catalog;
    state.catalogSource = resp.source;
    state.catalogWarning = resp.warning;
    state.receipts = resp.receipts;
    state.catalogChanges = changesSince(seen, resp.catalog.games, resp.receipts);
    if (!seen && resp.catalog.games.length) {
      seen = snapshot(resp.catalog.games);
      saveSnapshot(seen);
    }
    if (
      !state.selectedCatalogGameId &&
      resp.catalog.games.length > 0
    ) {
      state.selectedCatalogGameId = resp.catalog.games[0].id;
    }
    if (forceRefresh) await refreshLibrary(true);
    if (!silent) {
      pushToast(
        resp.warning ? "warn" : "success",
        "Katalog Diperbarui",
        resp.warning ??
          `Katalog v${resp.catalog.catalogVersion} memuat ${resp.catalog.games.length} terjemahan.`
      );
    }
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    state.catalogWarning = info.message;
    if (!silent) {
      pushToast("danger", info.title, info.message, 6000);
    }
  } finally {
    state.loadingCatalog = false;
    notify();
  }
}

export async function refreshLibrary(silent = false): Promise<void> {
  state.loadingLibrary = true;
  notify();
  try {
    const resp = await api.scanGames();
    state.libraryGames = resp.games;
    state.libraryWarnings = resp.warnings;
    state.scannedStores = resp.scannedStores;
    if (!silent) {
      const matchedCount = resp.games.filter((g) => g.inCatalog).length;
      pushToast(
        "success",
        "Pemindaian Library Selesai",
        `${resp.games.length} game terdeteksi (${matchedCount} cocok katalog resmi).`
      );
    }
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    pushToast("danger", info.title, info.message, 6000);
  } finally {
    state.loadingLibrary = false;
    notify();
  }
}

export async function refreshSettings(silent = false): Promise<void> {
  state.loadingSettings = true;
  notify();
  try {
    state.settings = await api.getSettings();
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    if (!silent) {
      pushToast("danger", info.title, info.message, 6000);
    }
  } finally {
    state.loadingSettings = false;
    notify();
  }
}

// ---------------- Manual Folder Actions ----------------

export async function promptAddManualFolder(targetCatalogGame: CatalogGame | null = null): Promise<void> {
  if (state.isTauri) {
    try {
      const selectedPath = await api.pickGameFolderDialog();
      if (!selectedPath) return;
      await submitManualFolderPath(selectedPath, targetCatalogGame);
    } catch (err) {
      const info = formatUserError(err);
      pushToast("danger", info.title, info.message, 6000);
    }
    return;
  }

  state.modal = {
    type: "manual_folder",
    targetCatalogGame,
    pathInput: targetCatalogGame
      ? `/home/user/Games/${targetCatalogGame.title.replace(/[:']/g, "")}`
      : "",
    submitting: false,
    errorText: null,
  };
  notify();
}

export async function submitManualFolderPath(
  path: string,
  targetCatalogGame: CatalogGame | null = null
): Promise<void> {
  const trimmed = path.trim();
  if (!trimmed) {
    if (state.modal?.type === "manual_folder") {
      state.modal = { ...state.modal, errorText: "Masukkan path folder instalasi game terlebih dahulu." };
      notify();
    }
    return;
  }

  if (state.modal?.type === "manual_folder") {
    state.modal = { ...state.modal, submitting: true, errorText: null };
    notify();
  }

  try {
    const res = await api.addManualFolder(trimmed);
    state.libraryGames = res.library.games;
    state.libraryWarnings = res.library.warnings;
    state.scannedStores = res.library.scannedStores;
    await refreshSettings(true);

    if (state.modal?.type === "manual_folder") {
      state.modal = null;
    }
    notify();

    if (targetCatalogGame) {
      const matched =
        res.added.inCatalog && res.added.catalogGame
          ? res.added.catalogGame
          : targetCatalogGame;
      pushToast(
        "success",
        "Folder Game Ditambahkan",
        `${res.added.title} berhasil ditambahkan. Membuka pemeriksa instalasi...`
      );
      openInstallModal(
        matched,
        res.added.installPath,
        res.added.protonPrefix,
        res.added.storeBuildId
      );
      return;
    }

    pushToast(
      "success",
      "Folder Game Ditambahkan",
      res.added.inCatalog
        ? `${res.added.title} dikenali di katalog resmi Milkyponi.`
        : `${res.added.title} ditambahkan sebagai game non-katalog.`
    );
  } catch (err) {
    const info = formatUserError(err);
    if (state.modal?.type === "manual_folder") {
      state.modal = { ...state.modal, submitting: false, errorText: info.message };
      notify();
    } else {
      pushToast("danger", info.title, info.message, 6000);
    }
  }
}

export async function removeManualGameFolder(path: string, title: string): Promise<void> {
  try {
    const updated = await api.removeManualFolder(path);
    state.libraryGames = updated.games;
    state.libraryWarnings = updated.warnings;
    state.scannedStores = updated.scannedStores;
    await refreshSettings(true);
    pushToast("info", "Folder Manual Dihapus", `${title} dihapus dari daftar folder manual.`);
  } catch (err) {
    const info = formatUserError(err);
    pushToast("danger", info.title, info.message, 6000);
  }
}

// ---------------- Install & Smart Pre-Install Inspector Flow ----------------

export function openInstallModal(
  game: CatalogGame,
  gameRoot: string,
  protonPrefix: string | null,
  storeBuildId: string | null
): void {
  const defaultVariant =
    game.mod.variants.find((v) => v.isDefault)?.id ?? game.mod.variants[0]?.id ?? null;

  state.modal = {
    type: "install",
    game,
    gameRoot,
    protonPrefix,
    storeBuildId,
    step: "variant",
    selectedVariantId: defaultVariant,
    progress: {
      gameId: game.id,
      stage: "downloading",
      bytesDownloaded: 0,
      totalBytes: game.mod.archiveSizeBytes,
      percent: 0,
      message: `Menyiapkan unduhan ${game.title} v${game.mod.version}...`,
    },
    prepared: null,
    warnConfirmed: false,
    result: null,
    errorText: null,
  };
  notify();

}

export function setSelectedInstallVariant(variantId: string): void {
  if (state.modal?.type !== "install") return;
  state.modal = { ...state.modal, selectedVariantId: variantId };
  notify();
}

export function setInstallWarnConfirmed(checked: boolean): void {
  if (state.modal?.type !== "install") return;
  state.modal = { ...state.modal, warnConfirmed: checked };
  notify();
}

export async function startPrepareInstall(): Promise<void> {
  if (state.modal?.type !== "install") return;
  const { game, gameRoot, selectedVariantId } = state.modal;

  state.modal = {
    ...state.modal,
    step: "preparing",
    errorText: null,
    progress: {
      gameId: game.id,
      stage: "downloading",
      bytesDownloaded: 0,
      totalBytes: game.mod.archiveSizeBytes,
      percent: 0,
      message: `Mengunduh paket ${game.title} v${game.mod.version}...`,
    },
  };
  notify();

  try {
    const prepared = await api.downloadAndInspectMod({
      gameId: game.id,
      gameRoot,
      variantId: selectedVariantId,
    });
    if (state.modal?.type !== "install" || state.modal.game.id !== game.id) {
      return;
    }
    state.modal = {
      ...state.modal,
      step: "review",
      prepared,
      warnConfirmed: false,
      errorText: null,
    };
    notify();
  } catch (err) {
    const parsed = parseAppError(err);
    if (parsed.code === "CANCELLED") {
      state.modal = null;
      notify();
      pushToast("info", "Unduhan Dibatalkan", `Unduhan untuk ${game.title} telah dibatalkan.`);
      return;
    }
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    if (state.modal?.type === "install") {
      state.modal = {
        ...state.modal,
        step: "error",
        errorText: `${info.title}: ${info.message}`,
      };
      notify();
    }
  }
}

export async function cancelActiveInstallDownload(): Promise<void> {
  if (state.modal?.type !== "install") return;
  const gameId = state.modal.game.id;
  try {
    await api.cancelDownload(gameId);
  } catch {
    // Ignore cancel errors if download already ended
  }
}

export async function confirmExecuteInstall(decision: InstallDecision): Promise<void> {
  if (state.modal?.type !== "install" || !state.modal.prepared) return;
  const { game, gameRoot, protonPrefix, storeBuildId, prepared } = state.modal;

  state.modal = {
    ...state.modal,
    step: "installing",
    errorText: null,
    progress: {
      gameId: game.id,
      stage: "installing",
      bytesDownloaded: game.mod.archiveSizeBytes,
      totalBytes: game.mod.archiveSizeBytes,
      percent: 55,
      message: `Menerapkan mod & membuat backup aman untuk ${game.title}...`,
    },
  };
  notify();

  try {
    const result = await api.executeInstallMod({
      gameId: game.id,
      gameRoot,
      protonPrefix,
      archivePath: prepared.archivePath,
      variantId: prepared.variantId,
      decision,
      storeBuildId,
    });

    state.receipts = { ...state.receipts, [game.id]: result.receipt };
    await Promise.all([refreshLibrary(true), refreshSettings(true)]);

    if (state.modal?.type === "install" && state.modal.game.id === game.id) {
      state.modal = {
        ...state.modal,
        step: "success",
        result,
        errorText: null,
      };
      notify();
    }
    pushToast(
      "success",
      "Mod Berhasil Dipasang",
      `${game.title} v${result.receipt.modVersion} (${result.receipt.files.length} berkas) siap dimainkan.`
    );
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    if (state.modal?.type === "install") {
      state.modal = {
        ...state.modal,
        step: "error",
        errorText: `${info.title}: ${info.message}`,
      };
      notify();
    }
    pushToast("danger", info.title, info.message, 6000);
  }
}

// ---------------- Restore Vanilla Flow (with Restore Guard) ----------------

export function openRestoreModal(game: DetectedGameView): void {
  state.modal = {
    type: "restore",
    game,
    step: "confirm",
    staleReason: null,
    errorText: null,
  };
  notify();
}

export async function confirmRestoreVanilla(forceRestore = false): Promise<void> {
  if (state.modal?.type !== "restore") return;
  const { game } = state.modal;

  state.modal = {
    ...state.modal,
    step: "restoring",
    errorText: null,
  };
  notify();

  try {
    const res = await api.restoreModVanilla({
      gameId: game.id,
      gameRoot: game.installPath,
      protonPrefix: game.protonPrefix,
      currentStoreBuildId: game.storeBuildId,
      forceRestore,
    });
    const nextReceipts = { ...state.receipts };
    delete nextReceipts[game.id];
    state.receipts = nextReceipts;

    await Promise.all([refreshLibrary(true), refreshSettings(true)]);
    state.modal = null;
    notify();

    pushToast(
      "success",
      "File Asli Dipulihkan",
      `${game.title}: ${res.restoredFiles} file dipulihkan.`
    );
  } catch (err) {
    const parsed = parseAppError(err);
    state.lastError = `${parsed.code}: ${parsed.message}`;
    if (parsed.code === "STALE_BACKUP" && state.modal?.type === "restore") {
      state.modal = {
        ...state.modal,
        step: "stale_backup",
        staleReason: parsed.message,
      };
      notify();
      return;
    }

    const info = formatUserError(err);
    if (state.modal?.type === "restore") {
      state.modal = {
        ...state.modal,
        step: "error",
        errorText: `${info.title}: ${info.message}`,
      };
      notify();
    }
    pushToast("danger", info.title, info.message, 6000);
  }
}

// ---------------- Request Game Flow ----------------

export function openRequestModal(prefill?: {
  title?: string;
  store?: string;
  storeId?: string | null;
}): void {
  state.modal = {
    type: "request",
    title: prefill?.title ?? "",
    storeName: prefill?.store ? storeLabel(prefill.store) : "Steam",
    storeId: prefill?.storeId ?? "",
    note: "",
    submitting: false,
    response: null,
    errorText: null,
  };
  notify();
}

export function updateRequestForm(patch: Partial<Pick<RequestModalState, "title" | "storeName" | "storeId" | "note">>): void {
  if (state.modal?.type !== "request") return;
  state.modal = { ...state.modal, ...patch };
}

export async function submitGameRequestForm(): Promise<void> {
  if (state.modal?.type !== "request") return;
  const title = state.modal.title.trim();
  const storeName = state.modal.storeName.trim() || "Steam";
  const storeId = state.modal.storeId.trim() || null;
  const note = state.modal.note.trim() || null;

  if (!title) {
    state.modal = { ...state.modal, errorText: "Judul game wajib diisi." };
    notify();
    return;
  }

  state.modal = { ...state.modal, submitting: true, errorText: null };
  notify();

  try {
    const resp = await api.submitGameRequest({ title, storeName, storeId, note });
    if (requestConfirmed(resp.status)) state.requestedTitles.add(title.toLowerCase());
    if (state.modal?.type === "request") {
      state.modal = {
        ...state.modal,
        submitting: false,
        response: resp,
        errorText: null,
      };
      notify();
    }
    if (resp.status === "created" || resp.status === "submitted") {
      pushToast("success", "Permintaan Terkirim", resp.message);
    } else if (resp.status === "upvoted") {
      pushToast("info", "+1 Vote Ditambahkan", resp.message);
    }
  } catch (err) {
    const info = formatUserError(err);
    if (state.modal?.type === "request") {
      state.modal = {
        ...state.modal,
        submitting: false,
        errorText: info.message,
      };
      notify();
    }
  }
}

// ---------------- Settings Persistence & Folder Opener ----------------

export async function updateScannerToggle(
  key: keyof Pick<
    ScannerConfig,
    "steam" | "epic" | "gog" | "heroic" | "faugus" | "lutris" | "xboxExperimental"
  >,
  enabled: boolean
): Promise<void> {
  if (!state.settings) return;
  const nextConfig: AppConfig = {
    ...state.settings.config,
    scanners: {
      ...state.settings.config.scanners,
      [key]: enabled,
    },
  };
  // Keep Epic + Heroic synced cleanly when user toggles "Epic Games / Heroic"
  await persistConfig(nextConfig);
}

export async function updateEpicHeroicToggle(enabled: boolean): Promise<void> {
  if (!state.settings) return;
  const nextConfig: AppConfig = {
    ...state.settings.config,
    scanners: {
      ...state.settings.config.scanners,
      epic: enabled,
      heroic: enabled,
    },
  };
  await persistConfig(nextConfig);
}

export async function updateAutoCheckCatalog(enabled: boolean): Promise<void> {
  if (!state.settings) return;
  const nextConfig: AppConfig = {
    ...state.settings.config,
    autoCheckCatalog: enabled,
  };
  await persistConfig(nextConfig);
}

async function persistConfig(nextConfig: AppConfig): Promise<void> {
  state.savingSettings = true;
  notify();
  try {
    state.settings = await api.saveSettings(nextConfig);
    state.settingsSavedAt = Date.now();
    pushToast("success", "Pengaturan Tersimpan", "Perubahan konfigurasi langsung disimpan.");
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    pushToast("danger", info.title, info.message, 6000);
  } finally {
    state.savingSettings = false;
    notify();
  }
}

export async function openManagedFolder(kind: FolderKind, path: string | null = null): Promise<void> {
  if (!state.isTauri) {
    pushToast(
      "info",
      "Mode Pratinjau Browser",
      `Buka folder OS (${kind}) hanya tersedia pada aplikasi desktop Tauri.`
    );
    return;
  }
  try {
    await api.openFolder(kind, path);
  } catch (err) {
    const info = formatUserError(err);
    pushToast("danger", info.title, info.message, 5000);
  }
}

export async function openExternalUrlAction(url: string): Promise<void> {
  try {
    await api.openExternalLink(url);
  } catch (err) {
    const info = formatUserError(err);
    pushToast("danger", info.title, info.message, 5000);
  }
}

// ---------------- App Auto-Updater Actions ----------------

export async function checkForAppUpdateAction(): Promise<void> {
  if (state.checkingAppUpdate || state.applyingAppUpdate) return;
  state.checkingAppUpdate = true;
  notify();
  try {
    const result = await api.checkAppUpdate();
    state.appUpdateInfo = result;
    state.appUpdateCheckedAt = Date.now();
    if (result.updateAvailable) {
      pushToast(
        "info",
        `Pembaruan v${result.latestVersion} Tersedia`,
        `Versi terbaru v${result.latestVersion} siap diunduh.`
      );
    } else {
      pushToast(
        "success",
        "Aplikasi Sudah Terbaru",
        `KY-Mod Catalog v${result.currentVersion} adalah versi terbaru.`
      );
    }
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    pushToast("danger", info.title, info.message, 6000);
  } finally {
    state.checkingAppUpdate = false;
    notify();
  }
}

export async function applyAppUpdateAction(): Promise<void> {
  if (state.applyingAppUpdate) return;
  state.applyingAppUpdate = true;
  state.appUpdateProgress = {
    stage: "checking",
    bytesDownloaded: 0,
    totalBytes: state.appUpdateInfo?.assetSizeBytes ?? null,
    percent: 0,
    message: "Menyiapkan pembaruan aplikasi...",
  };
  notify();
  try {
    const res = await api.applyAppUpdate();
    if (res.status === "restarting" || res.status === "installer_launched") {
      pushToast("success", "Pembaruan Diterapkan", res.message, 8000);
    } else {
      pushToast("info", "Unduh dari Halaman Rilis", res.message, 6000);
      if (res.targetPath && res.targetPath.startsWith("http")) {
        await openExternalUrlAction(res.targetPath);
      }
    }
  } catch (err) {
    const info = formatUserError(err);
    state.lastError = `${info.code}: ${info.message}`;
    pushToast("danger", info.title, info.message, 6000);
  } finally {
    state.applyingAppUpdate = false;
    state.appUpdateProgress = null;
    notify();
  }
}
