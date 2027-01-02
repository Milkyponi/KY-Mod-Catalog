// Screen 2 — Katalog Resmi Milkyponi (FigCraft Artboard 02 1:1 split grid + inspector panel).

import {
  openExternalUrlAction,
  openInstallModal,
  openRequestModal,
  promptAddManualFolder,
  refreshCatalog,
  selectCatalogGame,
  goToLibrary,
  notify,
  setCatalogFilter,
  setCatalogSearch,
  state,
} from "../state/store";
import type { CatalogFilter, CatalogGame, DetectedGameView } from "../types";
import {
  escapeHtml,
  formatBytes,
  strategyLabel,
} from "../utils/format";
import { icons } from "../utils/icons";
import { bindHintCopy, coverageLabel, renderCompatibility } from "../components/guide";
import { catalogResults, type CatalogSort, type PlayerFilter } from "../utils/catalog";
import { isNewerVersion } from "../utils/version";
import "../styles/catalog.css";

let playerFilter: PlayerFilter = "all";
let sort: CatalogSort = "release";
const playerFilters: Record<PlayerFilter, string> = {
  all: "Semua game", local: "Ada di PC saya", missing: "Belum terpasang",
  installed: "Sudah terpasang", updates: "Update tersedia", recent: "Terbaru",
};
const sortLabels: Record<CatalogSort, string> = {
  release: "Rilis terbaru", title: "Judul A–Z", size: "Ukuran terkecil",
};

function renderDetailPanel(
  game: CatalogGame,
  detected: DetectedGameView | null
): string {
  const receipt = detected?.receipt ?? state.receipts[game.id] ?? null;
  const isInstalled = Boolean(receipt);
  const updateAvailable = Boolean(receipt && isNewerVersion(game.mod.version, receipt.modVersion));

  let statusBadge = `<span class="badge badge--neutral">Belum Terdeteksi di PC</span>`;
  if (isInstalled && updateAvailable) {
    statusBadge = `<span class="badge badge--accent">Update v${escapeHtml(game.mod.version)} tersedia</span>`;
  } else if (isInstalled && receipt) {
    statusBadge = `<span class="badge badge--success">Terpasang v${escapeHtml(receipt.modVersion)}</span>`;
  } else if (detected) {
    statusBadge = `<span class="badge badge--success">Terdeteksi di PC</span>`;
  }

  const appIdLabel = game.storeIds.steam
    ? `Steam AppID ${game.storeIds.steam}`
    : game.storeIds.gog
      ? `GOG ID ${game.storeIds.gog}`
      : game.storeIds.epic
        ? `Epic ID ${game.storeIds.epic}`
        : `ID ${game.id}`;

  let primaryCta = "";
  if (detected && isInstalled && updateAvailable) {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-install="${escapeHtml(game.id)}">
        ${icons.download}
        Perbarui ke v${escapeHtml(game.mod.version)}
      </button>`;
  } else if (detected && isInstalled) {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-goto-library="true">
        Kelola di Game Saya
      </button>`;
  } else if (detected) {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-install="${escapeHtml(game.id)}">
        ${icons.download}
        Pasang Terjemahan
      </button>`;
  } else {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-pick-folder="${escapeHtml(game.id)}">
        ${icons.folderPlus}
        Pilih Folder Game
      </button>`;
  }

  return `
    <aside class="detail-panel" id="catalog-detail" tabindex="-1" data-game="${escapeHtml(game.id)}" aria-label="Detail terjemahan ${escapeHtml(game.title)}">
      <button type="button" class="btn btn--secondary btn--sm catalog-return" data-cat-return>Kembali ke daftar</button>
      <div class="detail-panel__cover-wrap">
        <img
          class="detail-panel__cover"
          src="${escapeHtml(game.coverImage)}"
          alt="${escapeHtml(game.title)}"
          width="460"
          height="215"
        />
      </div>

      <div class="detail-panel__status-row">
        ${statusBadge}
        <span class="detail-panel__appid">${escapeHtml(appIdLabel)}</span>
      </div>

      <div>
        <h2 class="detail-panel__title">${escapeHtml(game.title)}</h2>
        <div class="detail-panel__subtitle">
          ${escapeHtml(game.developer)} · Versi v${escapeHtml(game.mod.version)} · ${escapeHtml(formatBytes(game.mod.archiveSizeBytes))}
        </div>
      </div>

      <div class="spec-box">
        <span class="spec-box__label">Cakupan</span>
        <span class="spec-box__value">${escapeHtml(coverageLabel(game.mod.coverage))}</span>

        <span class="spec-box__label">Metode</span>
        <span class="spec-box__value">${escapeHtml(strategyLabel(game.mod.strategy))}</span>

        <span class="spec-box__label">Rilis</span>
        <span class="spec-box__value">${escapeHtml(game.mod.releasedAt)}</span>
      </div>

      <div>
        <div class="detail-section-label">Ringkasan Lokalisasi</div>
        <p class="detail-summary-text">${escapeHtml(game.mod.coverage.summary)}</p>
      </div>

      ${
        game.mod.changelog.length > 0
          ? `<details class="changelog-toggle">
              <summary id="catalog-changelog">
                <span>Catatan Rilis (${game.mod.changelog.length})</span>
                <span aria-hidden="true" class="catalog-disclosure">▾</span>
              </summary>
              <ul class="changelog-list">
                ${game.mod.changelog.map((line) => `<li>${escapeHtml(line)}</li>`).join("")}
              </ul>
            </details>`
          : ""
      }

      ${renderCompatibility(game, state.settings?.os)}
      <div class="compat-strip">Aplikasi akan memeriksa SHA-256 paket setelah diunduh.</div>

      <div class="detail-actions">
        ${primaryCta}
        ${
          game.mod.steamWorkshopUrl
            ? `<button type="button" class="btn btn--secondary btn--full" data-cat-external="${escapeHtml(game.mod.steamWorkshopUrl)}">
                ${icons.external}
                Buka Steam Workshop
              </button>`
            : ""
        }
      </div>
    </aside>`;
}

export function renderCatalogView(container: HTMLElement): void {
  const games = state.catalog?.games ?? [];
  const totalCount = games.length;

  const detectedById = new Map<string, DetectedGameView>();
  for (const d of state.libraryGames) {
    if (d.inCatalog) {
      detectedById.set(d.id, d);
    }
  }

  const filtered = catalogResults(games, detectedById, state.receipts, playerFilter,
    sort, state.catalogFilter, state.catalogSearch);
  const previousPanel = container.querySelector<HTMLElement>("#catalog-detail");
  const previousScroll = previousPanel?.scrollTop ?? 0;

  const selectedGame =
    filtered.find((g) => g.id === state.selectedCatalogGameId) ??
    filtered[0] ??
    null;

  const strategyFilters: Array<{ id: CatalogFilter; label: string }> = [
    { id: "all", label: "Semua" },
    { id: "mod_folder_drop", label: strategyLabel("mod_folder_drop") },
    { id: "file_replace", label: "Ganti File" },
    { id: "user_appdata_drop", label: "AppData" },
    { id: "heaps_pak_patch", label: "PAK Patch" },
    { id: "agar_wad_patch", label: "WAD Patch" },
    { id: "rgg_parc_patch", label: "PARC Patch" },
  ];

  let bodyHtml = "";
  if (state.loadingCatalog && games.length === 0) {
    bodyHtml = `
      <div class="skeleton-grid" aria-busy="true" aria-label="Memuat katalog resmi">
        <div class="skeleton-card"><div class="skeleton-bar" style="width:60%"></div><div class="skeleton-bar" style="width:90%"></div></div>
        <div class="skeleton-card"><div class="skeleton-bar" style="width:55%"></div><div class="skeleton-bar" style="width:82%"></div></div>
      </div>`;
  } else if (games.length === 0) {
    bodyHtml = `
      <section class="state-panel">
        <h2 class="state-panel__title">Katalog Resmi Belum Berhasil Dimuat</h2>
        <p class="state-panel__body">
          ${state.settings?.config.autoCheckCatalog === false
            ? "Pemeriksaan otomatis dimatikan. Segarkan katalog untuk menyimpan salinan lokal."
            : "Periksa koneksi internet Anda lalu coba muat ulang."}
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--primary" data-cat-refresh="true">
            ${icons.refresh}
            Segarkan Katalog
          </button>
        </div>
      </section>`;
  } else if (filtered.length === 0) {
    bodyHtml = `
      <section class="state-panel">
        <h2 class="state-panel__title">Tidak Ada Mod yang Cocok</h2>
        <p class="state-panel__body">
          Coba ubah filter atau gunakan kata kunci lain.
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--secondary" data-cat-request="true">
            ${icons.request}
            Ajukan Terjemahan
          </button>
        </div>
      </section>`;
  } else {
    bodyHtml = `
      <div class="catalog-split">
        <div class="catalog-grid">
          ${filtered
            .map((g, idx) => {
              const detected = detectedById.get(g.id) ?? null;
              const receipt = detected?.receipt ?? state.receipts[g.id];
              const isSelected = selectedGame?.id === g.id;

              const cornerBadge = receipt
                ? isNewerVersion(g.mod.version, receipt.modVersion)
                  ? `<span class="badge badge--accent">Update tersedia</span>`
                  : `<span class="badge badge--success">Terpasang</span>`
                : detected
                  ? `<span class="badge badge--info">Ada di PC</span>`
                  : "";

              return `
                <button
                  type="button"
                  class="catalog-card ${isSelected ? "is-selected" : ""}"
                  data-cat-select="${escapeHtml(g.id)}"
                  aria-controls="catalog-detail"
                  aria-pressed="${isSelected}"
                >
                  <div class="catalog-card__cover-wrap">
                    <img
                      class="catalog-card__cover"
                      src="${escapeHtml(g.coverImage)}"
                      alt=""
                      width="460"
                      height="215"
                      ${idx < 4 ? 'fetchpriority="high"' : 'loading="lazy"'}
                    />
                  </div>
                  <div class="catalog-card__body">
                    <div class="catalog-card__badges">
                      <span class="badge badge--neutral">${escapeHtml(strategyLabel(g.mod.strategy))}</span>
                      ${cornerBadge}
                    </div>
                    <div class="catalog-card__title">${escapeHtml(g.title)}</div>
                    <div class="catalog-card__dev">${escapeHtml(g.developer)}</div>
                    <div class="catalog-card__meta">
                      <span>v${escapeHtml(g.mod.version)}</span>
                      <span>·</span>
                      <span>Dialog ${g.mod.coverage.percent}%</span>
                      <span>·</span>
                      <span>${escapeHtml(formatBytes(g.mod.archiveSizeBytes))}</span>
                    </div>
                  </div>
                </button>`;
            })
            .join("")}
        </div>

        ${selectedGame ? renderDetailPanel(selectedGame, detectedById.get(selectedGame.id) ?? null) : ""}
      </div>`;
  }

  container.innerHTML = `
    <div class="workspace-inner catalog-page">
      <header class="page-header">
        <div class="page-title-block">
          <h1 class="page-title">Katalog Resmi Milkyponi</h1>
          <p class="page-subtitle" role="status">
            ${filtered.length} dari ${totalCount} game dengan terjemahan Bahasa Indonesia
            ${playerFilter === "recent" ? " · 5 rilis terbaru di katalog" : ""}
          </p>
        </div>
        <div class="page-actions">
          <label for="catalog-search-input">Cari</label>
          <div class="search-field">
            <span class="search-field__icon">${icons.search}</span>
            <input
              id="catalog-search-input"
              class="input"
              type="search"
              placeholder="Cari judul atau developer..."
              value="${escapeHtml(state.catalogSearch)}"
            />
          </div>
          <button type="button" class="btn btn--secondary" data-cat-request="true">
            ${icons.request}
            Ajukan Terjemahan
          </button>
        </div>
      </header>

      <div class="catalog-controls">
        <div class="filter-pills" role="group" aria-label="Filter game dan terjemahan">
          ${Object.entries(playerFilters).map(([key, label]) => `
            <button type="button" class="filter-pill ${playerFilter === key ? "is-active" : ""}"
              data-cat-player="${key}" aria-pressed="${playerFilter === key}">${label}</button>`).join("")}
        </div>
        <div class="catalog-options">
          <label>Urutkan
            <select id="catalog-sort" class="select">
              ${Object.entries(sortLabels).map(([key, label]) =>
                `<option value="${key}" ${sort === key ? "selected" : ""}>${label}</option>`).join("")}
            </select>
          </label>
          <label>Metode pemasangan
            <select id="catalog-strategy" class="select">
              ${strategyFilters.map(f =>
                `<option value="${f.id}" ${state.catalogFilter === f.id ? "selected" : ""}>${f.label}</option>`).join("")}
            </select>
          </label>
          <button type="button" class="btn btn--secondary btn--sm" data-cat-reset>Reset Filter</button>
        </div>
      </div>

      ${bodyHtml}
    </div>`;

  bindHintCopy(container);
  const panel = container.querySelector<HTMLElement>("#catalog-detail");
  if (panel && previousPanel?.dataset.game === panel.dataset.game) {
    const changelog = panel.querySelector<HTMLDetailsElement>(".changelog-toggle");
    if (changelog && previousPanel?.querySelector(".changelog-toggle[open]")) changelog.open = true;
    panel.scrollTop = previousScroll;
  }
  const returnToCard = () => {
    container.querySelector<HTMLElement>(".catalog-card.is-selected")?.focus();
  };
  panel?.querySelector("[data-cat-return]")?.addEventListener("click", returnToCard);
  panel?.addEventListener("keydown", event => {
    if (event.key === "Escape" && !state.modal) returnToCard();
  });
  const searchInput = container.querySelector<HTMLInputElement>("#catalog-search-input");
  searchInput?.addEventListener("input", () => {
    setCatalogSearch(searchInput.value);
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-player]").forEach((btn) => {
    btn.addEventListener("click", () => {
      playerFilter = btn.dataset.catPlayer as PlayerFilter;
      notify();
    });
  });
  const sortSelect = container.querySelector<HTMLSelectElement>("#catalog-sort");
  sortSelect?.addEventListener("change", () => {
    sort = sortSelect.value as CatalogSort;
    notify();
  });
  const strategy = container.querySelector<HTMLSelectElement>("#catalog-strategy");
  strategy?.addEventListener("change", () => setCatalogFilter(strategy.value as CatalogFilter));

  container.querySelectorAll<HTMLButtonElement>("[data-cat-select]").forEach((btn) => {
    btn.addEventListener("click", event => {
      const id = btn.dataset.catSelect;
      if (!id) return;
      selectCatalogGame(id);
      const detail = container.querySelector<HTMLElement>("#catalog-detail");
      if (detail && (event.detail === 0 || window.matchMedia("(max-width: 1120px)").matches)) {
        detail.focus({ preventScroll: true });
        detail.scrollIntoView({ block: "nearest" });
      }
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-request]").forEach((btn) => {
    btn.addEventListener("click", () => openRequestModal());
  });

  container.querySelector<HTMLButtonElement>("[data-cat-refresh]")?.addEventListener("click", () => {
    void refreshCatalog(true, false);
  });

  container.querySelector<HTMLButtonElement>("[data-cat-reset]")?.addEventListener("click", () => {
    playerFilter = "all";
    sort = "release";
    state.catalogSearch = "";
    setCatalogFilter("all");
    container.querySelector<HTMLElement>("#catalog-search-input")?.focus();
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-install]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.catInstall;
      const game = games.find((g) => g.id === id);
      const detected = id ? detectedById.get(id) : null;
      if (game && detected) {
        openInstallModal(game, detected.installPath, detected.protonPrefix, detected.storeBuildId);
      }
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-pick-folder]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.catPickFolder;
      const game = games.find((g) => g.id === id) ?? null;
      void promptAddManualFolder(game);
    });
  });

  container.querySelector<HTMLButtonElement>("[data-cat-goto-library]")?.addEventListener("click", () => {
    if (selectedGame) goToLibrary(selectedGame.id);
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-external]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const url = btn.dataset.catExternal;
      if (url) void openExternalUrlAction(url);
    });
  });
}
