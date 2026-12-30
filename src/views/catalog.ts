// Screen 2 — Katalog Resmi Milkyponi (FigCraft Artboard 02 1:1 split grid + inspector panel).

import {
  openExternalUrlAction,
  openInstallModal,
  openRequestModal,
  promptAddManualFolder,
  refreshCatalog,
  selectCatalogGame,
  setActiveTab,
  setCatalogFilter,
  setCatalogSearch,
  state,
} from "../state/store";
import type { CatalogFilter, CatalogGame, DetectedGameView } from "../types";
import {
  escapeHtml,
  formatBytes,
  strategyBackupNote,
  strategyLabel,
} from "../utils/format";
import { icons } from "../utils/icons";

function renderDetailPanel(
  game: CatalogGame,
  detected: DetectedGameView | null
): string {
  const receipt = detected?.receipt ?? state.receipts[game.id] ?? null;
  const isInstalled = Boolean(receipt);
  const updateAvailable = Boolean(receipt && receipt.modVersion !== game.mod.version);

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

  const compatStores: string[] = [];
  if (game.storeIds.steam) compatStores.push("Steam");
  if (game.storeIds.epic) compatStores.push("Epic");
  if (game.storeIds.gog) compatStores.push("GOG");
  compatStores.push("Manual");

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
        Kelola di Games Library
      </button>`;
  } else if (detected) {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-install="${escapeHtml(game.id)}">
        ${icons.download}
        Pasang ke Library
      </button>`;
  } else {
    primaryCta = `
      <button type="button" class="btn btn--primary btn--full" data-cat-pick-folder="${escapeHtml(game.id)}">
        ${icons.folderPlus}
        Pilih Folder Game
      </button>`;
  }

  return `
    <aside class="detail-panel" aria-label="Detail mod ${escapeHtml(game.title)}">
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
        <span class="spec-box__value">${game.mod.coverage.percent}% (${escapeHtml(game.mod.coverage.dialogueLang)})</span>

        <span class="spec-box__label">UI &amp; Menu</span>
        <span class="spec-box__value">${escapeHtml(game.mod.coverage.uiLang)}</span>

        <span class="spec-box__label">Metode</span>
        <span class="spec-box__value">${escapeHtml(strategyLabel(game.mod.strategy))}</span>

        <span class="spec-box__label">Backup</span>
        <span class="spec-box__value">${escapeHtml(strategyBackupNote(game.mod.strategy))}</span>
      </div>

      <div>
        <div class="detail-section-label">Ringkasan Lokalisasi</div>
        <p class="detail-summary-text">${escapeHtml(game.mod.coverage.summary)}</p>
      </div>

      ${
        game.mod.changelog.length > 0
          ? `<details class="changelog-toggle">
              <summary>
                <span>Catatan Rilis (${game.mod.changelog.length})</span>
                <span class="section-meta">${escapeHtml(game.mod.releasedAt)}</span>
              </summary>
              <ul class="changelog-list">
                ${game.mod.changelog.map((line) => `<li>${escapeHtml(line)}</li>`).join("")}
              </ul>
            </details>`
          : ""
      }

      <div class="compat-strip">
        Kompatibel: ${escapeHtml(compatStores.join(", "))} · SHA-256 Terverifikasi
      </div>

      <div class="detail-actions">
        ${primaryCta}
        ${
          game.mod.steamWorkshopUrl
            ? `<button type="button" class="btn btn--secondary btn--full" data-cat-external="${escapeHtml(game.mod.steamWorkshopUrl)}">
                ${icons.external}
                Buka via Steam Workshop (Alternatif)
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

  const query = state.catalogSearch.trim().toLowerCase();
  const filtered = games.filter((g) => {
    if (state.catalogFilter !== "all" && g.mod.strategy !== state.catalogFilter) {
      return false;
    }
    if (!query) return true;
    return (
      g.title.toLowerCase().includes(query) ||
      g.developer.toLowerCase().includes(query) ||
      g.tags.some((t) => t.toLowerCase().includes(query)) ||
      strategyLabel(g.mod.strategy).toLowerCase().includes(query)
    );
  });

  const selectedGame =
    filtered.find((g) => g.id === state.selectedCatalogGameId) ??
    filtered[0] ??
    null;

  const strategyFilters: Array<{ id: CatalogFilter; label: string }> = [
    { id: "all", label: "Semua" },
    { id: "mod_folder_drop", label: "Non-Destruktif" },
    { id: "file_replace", label: "Ganti File" },
    { id: "user_appdata_drop", label: "AppData" },
    { id: "heaps_pak_patch", label: "PAK Patch" },
    { id: "agar_wad_patch", label: "WAD Patch" },
    { id: "rgg_parc_patch", label: "PARC Patch" },
  ];

  const countFor = (filter: CatalogFilter) =>
    filter === "all"
      ? games.length
      : games.filter((g) => g.mod.strategy === filter).length;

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
          Tidak dapat mengambil daftar mod dari repositori resmi dan tidak ada cache offline lokal. Periksa koneksi internet Anda lalu coba muat ulang.
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--primary" data-cat-refresh="true">
            ${icons.refresh}
            Muat Ulang Katalog
          </button>
        </div>
      </section>`;
  } else if (filtered.length === 0) {
    bodyHtml = `
      <section class="state-panel">
        <h2 class="state-panel__title">Tidak Ada Mod yang Cocok</h2>
        <p class="state-panel__body">
          Filter atau kata kunci "${escapeHtml(state.catalogSearch || "—")}" tidak cocok dengan ${totalCount} game di katalog resmi.
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--primary" data-cat-reset="true">
            Reset Filter
          </button>
          <button type="button" class="btn btn--secondary" data-cat-request="true">
            ${icons.request}
            Request Game Lain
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
              const installed = Boolean(detected?.receipt ?? state.receipts[g.id]);
              const isSelected = selectedGame?.id === g.id;

              const cornerBadge = installed
                ? `<span class="badge badge--success">Terpasang</span>`
                : detected
                  ? `<span class="badge badge--info">Ada di PC</span>`
                  : `<span class="badge badge--neutral">v${escapeHtml(g.mod.version)}</span>`;

              return `
                <button
                  type="button"
                  class="catalog-card ${isSelected ? "is-selected" : ""}"
                  data-cat-select="${escapeHtml(g.id)}"
                  aria-pressed="${isSelected}"
                >
                  <div class="catalog-card__cover-wrap">
                    <img
                      class="catalog-card__cover"
                      src="${escapeHtml(g.coverImage)}"
                      alt="${escapeHtml(g.title)}"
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
                      <span>${g.mod.coverage.percent}%</span>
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
    <div class="workspace-inner">
      <header class="page-header">
        <div class="page-title-block">
          <h1 class="page-title">Katalog Resmi Milkyponi</h1>
          <p class="page-subtitle">
            ${totalCount} game lokalisasi Bahasa Indonesia terverifikasi SHA-256
          </p>
        </div>
        <div class="page-actions">
          <div class="search-field">
            <span class="search-field__icon">${icons.search}</span>
            <label for="catalog-search-input" class="sr-only">Cari judul game di katalog</label>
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
            Request Game Lain
          </button>
        </div>
      </header>

      <div class="filter-pills" role="group" aria-label="Filter strategi instalasi">
        ${strategyFilters
          .map(
            (f) => `
            <button
              type="button"
              class="filter-pill ${state.catalogFilter === f.id ? "is-active" : ""}"
              data-catalog-filter="${f.id}"
              aria-pressed="${state.catalogFilter === f.id}"
            >
              ${escapeHtml(f.label)} (${countFor(f.id)})
            </button>`
          )
          .join("")}
      </div>

      ${bodyHtml}
    </div>`;

  // Bind events
  const searchInput = container.querySelector<HTMLInputElement>("#catalog-search-input");
  searchInput?.addEventListener("input", () => {
    setCatalogSearch(searchInput.value);
  });

  container.querySelectorAll<HTMLButtonElement>("[data-catalog-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const f = btn.dataset.catalogFilter as CatalogFilter | undefined;
      if (f) setCatalogFilter(f);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-select]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const id = btn.dataset.catSelect;
      if (id) selectCatalogGame(id);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-request]").forEach((btn) => {
    btn.addEventListener("click", () => openRequestModal());
  });

  container.querySelector<HTMLButtonElement>("[data-cat-refresh]")?.addEventListener("click", () => {
    void refreshCatalog(true, false);
  });

  container.querySelector<HTMLButtonElement>("[data-cat-reset]")?.addEventListener("click", () => {
    setCatalogSearch("");
    setCatalogFilter("all");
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
    setActiveTab("library");
  });

  container.querySelectorAll<HTMLButtonElement>("[data-cat-external]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const url = btn.dataset.catExternal;
      if (url) void openExternalUrlAction(url);
    });
  });
}
