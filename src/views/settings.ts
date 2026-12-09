// Screen 3 — Pengaturan & Diagnostik (FigCraft Artboard 03 1:1 2x2 grid).

import {
  applyAppUpdateAction,
  checkForAppUpdateAction,
  openExternalUrlAction,
  openManagedFolder,
  openRequestModal,
  pushToast,
  refreshCatalog,
  refreshLibrary,
  state,
  updateAutoCheckCatalog,
  updateEpicHeroicToggle,
  updateScannerToggle,
} from "../state/store";
import {
  catalogSourceLabel,
  copyToClipboard,
  escapeHtml,
  formatBytes,
} from "../utils/format";
import { icons } from "../utils/icons";

function buildDiagnosticsText(): string {
  const s = state.settings;
  const cfg = s?.config;
  const activeScanners: string[] = [];
  if (cfg) {
    if (cfg.scanners.steam) activeScanners.push("steam=on");
    if (cfg.scanners.epic || cfg.scanners.heroic) activeScanners.push("epic_heroic=on");
    if (cfg.scanners.gog) activeScanners.push("gog=on");
    if (cfg.scanners.faugus) activeScanners.push("faugus=on");
    if (cfg.scanners.lutris) activeScanners.push("lutris=on");
    if (cfg.scanners.xboxExperimental) activeScanners.push("xbox=on");
  }

  return [
    `app_version: ${s?.appVersion ?? "0.1.0"}`,
    `os: ${s?.os ?? "linux"}`,
    `runtime: ${state.isTauri ? "tauri-desktop" : "browser-preview"}`,
    `catalog_version: ${state.catalog?.catalogVersion ?? "unknown"} (${state.catalogSource})`,
    `scanners: ${activeScanners.join(", ") || "none"}`,
    `detected_games: ${state.libraryGames.length} (installed=${s?.installedCount ?? 0})`,
    `backup_size: ${formatBytes(s?.backupSizeBytes ?? 0)}`,
    `last_error: ${state.lastError ?? "none"}`,
  ].join("\n");
}

function renderToggleRow(opts: {
  id: string;
  title: string;
  subtitle: string;
  checked: boolean;
  badge?: string;
}): string {
  return `
    <div class="toggle-row">
      <div class="toggle-row__info">
        <label class="toggle-row__title" for="${escapeHtml(opts.id)}">
          <span>${escapeHtml(opts.title)}</span>
          ${opts.badge ? `<span class="badge badge--neutral">${escapeHtml(opts.badge)}</span>` : ""}
        </label>
        <div class="toggle-row__sub">${escapeHtml(opts.subtitle)}</div>
      </div>
      <label class="switch">
        <input
          id="${escapeHtml(opts.id)}"
          type="checkbox"
          ${opts.checked ? "checked" : ""}
          ${state.savingSettings ? "disabled" : ""}
        />
        <span class="switch__track" aria-hidden="true"></span>
      </label>
    </div>`;
}

export function renderSettingsView(container: HTMLElement): void {
  const s = state.settings;
  if (state.loadingSettings && !s) {
    container.innerHTML = `
      <div class="workspace-inner">
        <header class="page-header">
          <div class="page-title-block">
            <h1 class="page-title">Pengaturan &amp; Diagnostik</h1>
            <p class="page-subtitle">Memuat konfigurasi aplikasi...</p>
          </div>
        </header>
        <div class="skeleton-grid" aria-busy="true">
          <div class="skeleton-card"><div class="skeleton-bar" style="width:50%"></div><div class="skeleton-bar" style="width:90%"></div></div>
          <div class="skeleton-card"><div class="skeleton-bar" style="width:45%"></div><div class="skeleton-bar" style="width:85%"></div></div>
        </div>
      </div>`;
    return;
  }

  if (!s) {
    container.innerHTML = `
      <div class="workspace-inner">
        <section class="state-panel">
          <h1 class="state-panel__title">Konfigurasi Tidak Tersedia</h1>
          <p class="state-panel__body">Gagal memuat pengaturan dari backend aplikasi.</p>
        </section>
      </div>`;
    return;
  }

  const osLabel = s.os.toLowerCase() === "windows" ? "Windows" : "Linux";
  const cfg = s.config;
  const catMeta = catalogSourceLabel(state.catalogSource);
  const diagText = buildDiagnosticsText();
  const savedRecently =
    state.settingsSavedAt !== null && Date.now() - state.settingsSavedAt < 8000;

  container.innerHTML = `
    <div class="workspace-inner">
      <header class="page-header">
        <div class="page-title-block">
          <h1 class="page-title">Pengaturan &amp; Diagnostik (${escapeHtml(osLabel)})</h1>
          <p class="page-subtitle">
            Pemindai platform store, lokasi backup &amp; karantina lokal, serta info keamanan katalog
          </p>
        </div>
        <div class="page-actions">
          ${
            savedRecently
              ? `<span class="badge badge--success">Tersimpan</span>`
              : ""
          }
          <button type="button" class="btn btn--secondary" data-settings-rescan="true">
            ${icons.refresh}
            Scan Ulang Library
          </button>
        </div>
      </header>

      <div class="settings-grid">
        <!-- Section 1: Pemindai Platform Store -->
        <section class="settings-card" aria-labelledby="sec-scanners">
          <div class="settings-card__header">
            <div>
              <h2 class="settings-card__title" id="sec-scanners">Pemindai Platform Store</h2>
              <p class="settings-card__desc">
                Pilih launcher yang dipindai otomatis untuk mendeteksi game dan prefix Proton/Wine.
              </p>
            </div>
          </div>

          <div class="toggle-list">
            ${renderToggleRow({
              id: "toggle-steam",
              title: "Steam",
              subtitle: "libraryfolders.vdf, appmanifest, dan Proton compatdata",
              checked: cfg.scanners.steam,
            })}
            ${renderToggleRow({
              id: "toggle-epic-heroic",
              title: "Epic Games / Heroic",
              subtitle: "Manifest Epic Games Launcher & Heroic Games Launcher",
              checked: cfg.scanners.epic || cfg.scanners.heroic,
            })}
            ${renderToggleRow({
              id: "toggle-gog",
              title: "GOG",
              subtitle: "Instalasi lokal GOG Galaxy dan konfigurasi Heroic GOG",
              checked: cfg.scanners.gog,
            })}
            ${renderToggleRow({
              id: "toggle-faugus",
              title: "Faugus Launcher",
              subtitle: "Membaca games.json & prefix Wine/UMU aktif",
              checked: cfg.scanners.faugus,
              badge: "Linux",
            })}
            ${renderToggleRow({
              id: "toggle-lutris",
              title: "Lutris",
              subtitle: "Membaca instalasi lokal dari database Lutris",
              checked: cfg.scanners.lutris,
              badge: "Linux",
            })}
            ${renderToggleRow({
              id: "toggle-xbox",
              title: "Xbox Games",
              subtitle: "Deteksi direktori C:\\XboxGames\\<Game>\\Content",
              checked: cfg.scanners.xboxExperimental,
              badge: "Eksperimental",
            })}
            ${renderToggleRow({
              id: "toggle-auto-catalog",
              title: "Periksa katalog otomatis saat mulai",
              subtitle: "Sinkronisasi manifest resmi (ETag hemat bandwidth) saat aplikasi dibuka",
              checked: cfg.autoCheckCatalog,
            })}
          </div>
        </section>

        <!-- Section 2: Lokasi Data & Penyimpanan -->
        <section class="settings-card" aria-labelledby="sec-storage">
          <div class="settings-card__header">
            <div>
              <h2 class="settings-card__title" id="sec-storage">Lokasi Data &amp; Penyimpanan</h2>
              <p class="settings-card__desc">
                Seluruh backup vanilla dan karantina konflik diisolasi di direktori data OS agar aman saat aplikasi diperbarui.
              </p>
            </div>
          </div>

          <div class="path-list">
            <div>
              <div class="path-item__label">Data Aplikasi</div>
              <div class="path-item__box">${escapeHtml(s.dataDir)}</div>
            </div>
            <div>
              <div class="path-item__label">Backup Vanilla</div>
              <div class="path-item__box">${escapeHtml(s.backupDir)}</div>
            </div>
            <div>
              <div class="path-item__label">Karantina Konflik</div>
              <div class="path-item__box">${escapeHtml(s.quarantineDir)}</div>
            </div>
            <div>
              <div class="path-item__label">Cache Unduhan</div>
              <div class="path-item__box">${escapeHtml(s.cacheDir)}</div>
            </div>
          </div>

          <div class="metrics-list">
            <div class="metrics-row">
              <span class="metrics-row__label">Ukuran Backup Vanilla</span>
              <span class="metrics-row__val">${escapeHtml(formatBytes(s.backupSizeBytes))}</span>
            </div>
            <div class="metrics-row">
              <span class="metrics-row__label">Mod Aktif Terpasang</span>
              <span class="metrics-row__val">${s.installedCount} game</span>
            </div>
          </div>

          <div class="settings-actions-row">
            <button type="button" class="btn btn--secondary btn--sm" data-open-kind="backups">
              ${icons.folderOpen}
              Folder Backup
            </button>
            <button type="button" class="btn btn--secondary btn--sm" data-open-kind="quarantine">
              ${icons.folderOpen}
              Folder Karantina
            </button>
            <button type="button" class="btn btn--secondary btn--sm" data-open-kind="data">
              ${icons.folderOpen}
              Folder Data
            </button>
          </div>
        </section>

        <!-- Section 3: Info Aplikasi & Keamanan -->
        <section class="settings-card" aria-labelledby="sec-appinfo">
          <div class="settings-card__header">
            <div>
              <h2 class="settings-card__title" id="sec-appinfo">Info Aplikasi &amp; Keamanan</h2>
              <p class="settings-card__desc">
                Katalog terkunci ke repositori resmi Milkyponi dengan verifikasi integritas sebelum ekstraksi.
              </p>
            </div>
            <span class="badge badge--success">${icons.shield} Terverifikasi</span>
          </div>

          <div class="meta-stack">
            <div>
              <div class="meta-block__label">Sistem Operasi</div>
              <div class="meta-block__value">${escapeHtml(osLabel)}</div>
            </div>
            <div>
              <div class="meta-block__label">Versi Aplikasi</div>
              <div class="meta-block__value" style="display:flex;align-items:center;gap:8px;flex-wrap:wrap;">
                <span>v${escapeHtml(s.appVersion)}</span>
                ${
                  state.appUpdateInfo
                    ? state.appUpdateInfo.updateAvailable
                      ? `<span class="badge badge--accent">Pembaruan v${escapeHtml(state.appUpdateInfo.latestVersion)} tersedia</span>`
                      : `<span class="badge badge--success">Versi terbaru</span>`
                    : ""
                }
              </div>
            </div>
            ${
              state.appUpdateInfo?.updateAvailable
                ? `<div class="inset-box inset-box--success" style="gap:8px;">
                    <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;flex-wrap:wrap;">
                      <strong>Pembaruan v${escapeHtml(state.appUpdateInfo.latestVersion)} tersedia</strong>
                      ${
                        state.appUpdateInfo.assetSizeBytes
                          ? `<span class="badge badge--neutral">${escapeHtml(formatBytes(state.appUpdateInfo.assetSizeBytes))}</span>`
                          : ""
                      }
                    </div>
                    ${
                      state.appUpdateInfo.releaseNotes
                        ? `<div class="toggle-row__sub" style="white-space:pre-line;max-height:110px;overflow-y:auto;">${escapeHtml(state.appUpdateInfo.releaseNotes)}</div>`
                        : ""
                    }
                    ${
                      state.applyingAppUpdate && state.appUpdateProgress
                        ? `<div class="progress-block" style="margin-top:4px;">
                            <div class="progress-header">
                              <span>${escapeHtml(state.appUpdateProgress.message)}</span>
                              <span>${state.appUpdateProgress.percent ?? 0}%</span>
                            </div>
                            <div class="progress-track" role="progressbar" aria-valuenow="${state.appUpdateProgress.percent ?? 0}" aria-valuemin="0" aria-valuemax="100">
                              <div class="progress-fill" style="width:${state.appUpdateProgress.percent ?? 0}%"></div>
                            </div>
                          </div>`
                        : ""
                    }
                    <div class="settings-actions-row settings-actions-row--2" style="margin-top:4px;">
                      <button
                        type="button"
                        class="btn btn--primary btn--sm"
                        data-settings-apply-update="true"
                        ${state.applyingAppUpdate ? "disabled" : ""}
                      >
                        ${icons.download}
                        ${state.applyingAppUpdate ? "Memperbarui..." : "Perbarui Sekarang"}
                      </button>
                      <button
                        type="button"
                        class="btn btn--secondary btn--sm"
                        data-settings-open-release="${escapeHtml(state.appUpdateInfo.releasePageUrl)}"
                      >
                        ${icons.external}
                        Halaman Rilis
                      </button>
                    </div>
                  </div>`
                : state.appUpdateInfo && state.appUpdateInfo.releaseNotes
                  ? `<div class="toggle-row__sub">${escapeHtml(state.appUpdateInfo.releaseNotes)}</div>`
                  : ""
            }
            <div>
              <div class="meta-block__label">Katalog Resmi (Terkunci Read-Only)</div>
              <div class="meta-block__value meta-block__value--mono">${escapeHtml(cfg.catalogUrl)}</div>
            </div>
            <div>
              <div class="meta-block__label">Status Katalog</div>
              <div class="meta-block__value">
                v${escapeHtml(state.catalog?.catalogVersion ?? "—")} · ${escapeHtml(catMeta.label)} (${state.catalog?.games.length ?? 0} mod)
              </div>
            </div>
            <div>
              <div class="meta-block__label">Arsitektur Keamanan</div>
              <div class="security-pillars" style="margin-top: 6px;">
                <span class="badge badge--neutral">Declarative Manifest</span>
                <span class="badge badge--neutral">SHA-256 Wajib</span>
                <span class="badge badge--neutral">UAC On-Demand</span>
              </div>
            </div>
          </div>

          <div class="settings-actions-row">
            <button
              type="button"
              class="btn btn--secondary btn--sm"
              data-settings-check-update="true"
              ${state.checkingAppUpdate || state.applyingAppUpdate ? "disabled" : ""}
            >
              ${icons.download}
              ${state.checkingAppUpdate ? "Memeriksa..." : "Cek Pembaruan Aplikasi"}
            </button>
            <button type="button" class="btn btn--primary btn--sm" data-settings-refresh-cat="true">
              ${icons.refresh}
              Sinkronkan Katalog
            </button>
            <button type="button" class="btn btn--secondary btn--sm" data-settings-request="true">
              ${icons.request}
              Request Game Baru
            </button>
          </div>
        </section>

        <!-- Section 4: Diagnostik -->
        <section class="settings-card" aria-labelledby="sec-diag">
          <div class="settings-card__header">
            <div>
              <h2 class="settings-card__title" id="sec-diag">Diagnostik</h2>
              <p class="settings-card__desc">
                Salin ringkasan diagnostik bersih untuk membantu pelaporan kendala instalasi atau deteksi launcher.
              </p>
            </div>
          </div>

          <pre class="diag-box">${escapeHtml(diagText)}</pre>

          <div class="settings-actions-row settings-actions-row--2">
            <button type="button" class="btn btn--secondary btn--sm" data-copy-diag="true">
              ${icons.copy}
              Salin Log Diagnostik
            </button>
            <button type="button" class="btn btn--secondary btn--sm" data-settings-rescan="true">
              ${icons.refresh}
              Uji Pemindai Sekarang
            </button>
          </div>
        </section>
      </div>
    </div>`;

  // Bind scanner toggles (immediate save via save_settings)
  const bindToggle = (id: string, handler: (checked: boolean) => void) => {
    const el = container.querySelector<HTMLInputElement>(`#${id}`);
    el?.addEventListener("change", () => handler(el.checked));
  };

  bindToggle("toggle-steam", (c) => void updateScannerToggle("steam", c));
  bindToggle("toggle-epic-heroic", (c) => void updateEpicHeroicToggle(c));
  bindToggle("toggle-gog", (c) => void updateScannerToggle("gog", c));
  bindToggle("toggle-faugus", (c) => void updateScannerToggle("faugus", c));
  bindToggle("toggle-lutris", (c) => void updateScannerToggle("lutris", c));
  bindToggle("toggle-xbox", (c) => void updateScannerToggle("xboxExperimental", c));
  bindToggle("toggle-auto-catalog", (c) => void updateAutoCheckCatalog(c));

  // Bind folder opener buttons
  container.querySelectorAll<HTMLButtonElement>("[data-open-kind]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const kind = btn.dataset.openKind as "data" | "backups" | "quarantine" | undefined;
      if (kind) void openManagedFolder(kind, null);
    });
  });

  // Bind secondary actions
  container.querySelectorAll<HTMLButtonElement>("[data-settings-rescan]").forEach((btn) => {
    btn.addEventListener("click", () => void refreshLibrary(false));
  });

  container.querySelector<HTMLButtonElement>("[data-settings-check-update]")?.addEventListener("click", () => {
    void checkForAppUpdateAction();
  });

  container.querySelector<HTMLButtonElement>("[data-settings-apply-update]")?.addEventListener("click", () => {
    void applyAppUpdateAction();
  });

  container.querySelector<HTMLButtonElement>("[data-settings-open-release]")?.addEventListener("click", (evt) => {
    const btn = evt.currentTarget as HTMLButtonElement;
    const url = btn.dataset.settingsOpenRelease;
    if (url) {
      void openExternalUrlAction(url);
    }
  });

  container.querySelector<HTMLButtonElement>("[data-settings-refresh-cat]")?.addEventListener("click", () => {
    void refreshCatalog(true, false);
  });

  container.querySelector<HTMLButtonElement>("[data-settings-request]")?.addEventListener("click", () => {
    openRequestModal();
  });

  container.querySelector<HTMLButtonElement>("[data-copy-diag]")?.addEventListener("click", async () => {
    const ok = await copyToClipboard(diagText);
    if (ok) {
      pushToast("success", "Log Diagnostik Disalin", "Ringkasan diagnostik siap ditempel.");
    }
  });
}
