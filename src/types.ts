// Locked TypeScript domain & Tauri v2 IPC DTOs matching `kymod-core` and `src-tauri`.

export type InstallStrategy =
  | "mod_folder_drop"
  | "file_replace"
  | "user_appdata_drop"
  | "heaps_pak_patch"
  | "agar_wad_patch"
  | "rgg_parc_patch";

export type StoreKind =
  | "steam"
  | "epic"
  | "gog"
  | "heroic"
  | "faugus"
  | "lutris"
  | "xbox"
  | "manual";

export type ConflictSeverity = "info" | "warn" | "block";

export type InspectionStatus =
  | "safe"
  | "clean_upgrade"
  | "warn_modified"
  | "conflict_resolvable"
  | "blocked_incompatible";

export type InstallDecision =
  | "allow_safe_only"
  | "proceed_with_warning"
  | "quarantine_conflicts_and_proceed";

export type FileAction = "added" | "replaced" | "patched";

export type FolderKind = "data" | "backups" | "quarantine" | "game";

export interface StoreIds {
  steam?: string | null;
  epic?: string | null;
  gog?: string | null;
  xbox?: string | null;
}

export interface GameFingerprints {
  requiredFiles: string[];
  processNames: string[];
}

export interface ModCoverage {
  percent: number;
  dialogueLang: string;
  uiLang: string;
  summary: string;
}

export interface ModVariant {
  id: string;
  label: string;
  description: string;
  isDefault: boolean;
  archiveSubdir: string;
}

export interface ConflictRule {
  type: string;
  pattern: string;
  severity: ConflictSeverity;
  message: string;
}

export interface PlatformHints {
  all: string[];
  linux: string[];
  windows: string[];
}

export interface ModSpec {
  version: string;
  releasedAt: string;
  author: string;
  coverage: ModCoverage;
  strategy: InstallStrategy;
  downloadUrl: string;
  archiveSizeBytes: number;
  archiveSha256: string;
  stripPrefix: string;
  targetSubdir: string;
  excludeFiles?: string[];
  appdataSubdir?: string | null;
  patchEntries?: string[];
  targetWad?: string | null;
  variants: ModVariant[];
  knownVanillaHashes: Record<string, string[]>;
  previousModHashes: Record<string, string[]>;
  conflictRules: ConflictRule[];
  platformHints: PlatformHints;
  steamWorkshopUrl?: string | null;
  changelog: string[];
}

export interface CatalogGame {
  id: string;
  title: string;
  developer: string;
  coverImage: string;
  tags: string[];
  storeIds: StoreIds;
  fingerprints: GameFingerprints;
  mod: ModSpec;
}

export interface Catalog {
  schemaVersion: number;
  catalogVersion: string;
  updatedAt: string;
  minAppVersion: string;
  requestEndpoint?: string | null;
  games: CatalogGame[];
}

export interface InstalledFileRecord {
  relativePath: string;
  action: FileAction;
  originalSha256?: string | null;
  installedSha256: string;
}

export interface InstallReceipt {
  schemaVersion: number;
  gameId: string;
  modVersion: string;
  variantId?: string | null;
  strategy: InstallStrategy;
  installRoot: string;
  store: StoreKind;
  storeBuildIdAtInstall?: string | null;
  installedAt: string;
  backupIsVanilla: boolean;
  backupDir?: string | null;
  quarantinedItems: string[];
  files: InstalledFileRecord[];
}

export interface FileInspectionDetail {
  relativePath: string;
  exists: boolean;
  currentSha256?: string | null;
  matchesVanilla: boolean;
  matchesInstalledMod: boolean;
  matchesPreviousMod: boolean;
  note?: string | null;
}

export interface ConflictMatch {
  pattern: string;
  matchedPath: string;
  severity: ConflictSeverity;
  message: string;
}

export interface InspectionReport {
  gameId: string;
  status: InspectionStatus;
  summary: string;
  files: FileInspectionDetail[];
  conflicts: ConflictMatch[];
  existingReceiptVersion?: string | null;
}

export interface ScannerConfig {
  steam: boolean;
  epic: boolean;
  gog: boolean;
  heroic: boolean;
  faugus: boolean;
  lutris: boolean;
  xboxExperimental: boolean;
  [key: string]: unknown;
}

export interface ManualGameEntry {
  gameId: string;
  installRoot: string;
  protonPrefix?: string | null;
  addedAt?: string | null;
}

export interface AppConfig {
  schemaVersion: number;
  language: string;
  catalogUrl: string;
  scanners: ScannerConfig;
  manualGames: ManualGameEntry[];
  customBackupDir?: string | null;
  autoCheckCatalog: boolean;
  [key: string]: unknown;
}

// ---------------- Tauri IPC DTOs ----------------

export interface CatalogResponse {
  catalog: Catalog;
  source: string;
  warning: string | null;
  receipts: Record<string, InstallReceipt>;
}

export interface DetectedGameView {
  id: string;
  title: string;
  store: StoreKind;
  storeId: string | null;
  installPath: string;
  protonPrefix: string | null;
  storeBuildId: string | null;
  inCatalog: boolean;
  catalogGame: CatalogGame | null;
  receipt: InstallReceipt | null;
  updateAvailable: boolean;
}

export interface LibraryScanResponse {
  games: DetectedGameView[];
  warnings: string[];
  scannedStores: string[];
}

export interface ManualFolderResponse {
  added: DetectedGameView;
  library: LibraryScanResponse;
}

export interface InstallProgressEvent {
  gameId: string;
  stage: string;
  bytesDownloaded: number;
  totalBytes: number | null;
  percent: number | null;
  message: string;
}

export interface PrepareInstallResponse {
  gameId: string;
  archivePath: string;
  inspection: InspectionReport;
  modVersion: string;
  variantId: string | null;
}

export interface ExecuteInstallResponse {
  receipt: InstallReceipt;
  inspection: InspectionReport;
  quarantinedItems: string[];
  platformHints: string[];
}

export interface RestoreResponse {
  gameId: string;
  restoredFiles: number;
  message: string;
}

export interface SettingsResponse {
  config: AppConfig;
  os: string;
  appVersion: string;
  dataDir: string;
  backupDir: string;
  quarantineDir: string;
  cacheDir: string;
  backupSizeBytes: number;
  installedCount: number;
}

export type GameRequestStatus = "created" | "upvoted" | "submitted" | "fallback_url";

export interface GameRequestResponse {
  status: GameRequestStatus;
  issueUrl: string | null;
  message: string;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  releaseNotes: string;
  publishedAt: string | null;
  releasePageUrl: string;
  assetName: string | null;
  assetSizeBytes: number | null;
  downloadUrl: string | null;
  expectedSha256: string | null;
  canAutoApply: boolean;
}

export type ApplyUpdateStatus = "restarting" | "installer_launched" | "open_release_page";

export interface ApplyUpdateResponse {
  status: ApplyUpdateStatus;
  message: string;
  targetPath: string | null;
}

export interface AppUpdateProgressEvent {
  stage: string;
  bytesDownloaded: number;
  totalBytes: number | null;
  percent: number | null;
  message: string;
}

export interface AppErrorEnvelope {
  code: string;
  message: string;
  detail?: unknown;
}

// ---------------- UI State Types ----------------

export type ActiveTab = "library" | "catalog" | "settings";

export type LibraryFilter = "all" | "available" | "installed" | "unlisted";

export type CatalogFilter =
  | "all"
  | "mod_folder_drop"
  | "file_replace"
  | "user_appdata_drop"
  | "heaps_pak_patch"
  | "agar_wad_patch"
  | "rgg_parc_patch";

export type ToastKind = "success" | "warn" | "danger" | "info";

export interface ToastItem {
  id: number;
  kind: ToastKind;
  title: string;
  message: string;
}
