// Screen 1 — Games Library (FigCraft Artboard 01 + Anti-Slop compliance).

import {
  openExternalUrlAction,
  openInstallModal,
  openManagedFolder,
  openRequestModal,
  openRestoreModal,
  promptAddManualFolder,
  pushToast,
  refreshLibrary,
  removeManualGameFolder,
  setLibraryFilter,
  setLibrarySearch,
  state,
} from "../state/store";
import type { DetectedGameView, LibraryFilter } from "../types";
import {
  copyToClipboard,
  escapeHtml,
  extractCopyableCommand,
  formatBytes,
  gameMonogram,
  storeLabel,
  strategyLabel,
} from "../utils/format";
import { icons } from "../utils/icons";

function matchesFilter(game: DetectedGameView, filter: LibraryFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "available":
      return game.inCatalog && !game.receipt;
    case "installed":
      return Boolean(game.receipt);
    case "unlisted":
      return !game.inCatalog;
  }
}

function renderGameCard(game: DetectedGameView, index: number): string {
  const cg = game.catalogGame;
  const isInstalled = Boolean(game.receipt);
  const isRequested = state.requestedTitles.has(game.title.toLowerCase());
  const isManual = game.store === "manual";
  const coverUrl = cg?.coverImage?.trim() ?? "";

  const currentOs = state.settings?.os === "windows" ? "windows" : "linux";
  const hints = cg
    ? [
        ...(currentOs === "windows"
          ? cg.mod.platformHints.windows
          : cg.mod.platformHints.linux),
      ]
    : [];
  const firstCmdHint = hints.find((h) => extractCopyableCommand(h) !== null) ?? null;
  const copyableCmd = firstCmdHint ? extractCopyableCommand(firstCmdHint) : null;

  let statusBadge = "";
  if (isInstalled && game.receipt) {
    if (game.updateAvailable && cg) {
      statusBadge = `<span class="badge badge--accent">Update v${escapeHtml(cg.mod.version)} tersedia</span>`;
    } else {
      statusBadge = `<span class="badge badge--success">Terpasang v${escapeHtml(game.receipt.modVersion)}</span>`;
    }
  } else if (cg) {
    statusBadge = `<span class="badge badge--neutral">${escapeHtml(strategyLabel(cg.mod.strategy))}</span>`;
  } else if (isRequested) {
    statusBadge = `<span class="badge badge--accent">Sudah di-Request</span>`;
  }

  let actionsHtml = "";
  if (cg && !isInstalled) {
    actionsHtml = `
      <button type="button" class="btn btn--primary btn--sm" data-lib-install="${escapeHtml(game.id)}">
        ${icons.download}
        Instal Mod
      </button>
      ${
        cg.mod.steamWorkshopUrl
          ? `<button type="button" class="btn btn--secondary btn--sm" data-lib-external="${escapeHtml(cg.mod.steamWorkshopUrl)}">
              ${icons.external}
              Steam Workshop
            </button>`
          : ""
      }`;
  } else if (cg && isInstalled && game.updateAvailable) {
    actionsHtml = `
      <button type="button" class="btn btn--primary btn--sm" data-lib-install="${escapeHtml(game.id)}">
        ${icons.download}
        Perbarui Mod
      </button>
      <button type="button" class="btn btn--secondary btn--sm" data-lib-restore="${escapeHtml(game.id)}">
        ${icons.restore}
        Restore Vanilla
      </button>`;
  } else if (cg && isInstalled) {
    actionsHtml = `
      <button type="button" class="btn btn--secondary btn--sm" data-lib-restore="${escapeHtml(game.id)}">
        ${icons.restore}
        Restore Vanilla
      </button>
      <button type="button" class="btn btn--ghost btn--sm" data-lib-install="${escapeHtml(game.id)}">
        Instal Ulang
      </button>`;
  } else {
    actionsHtml = `
      <button type="button" class="btn btn--secondary btn--sm" data-lib-request="${escapeHtml(game.id)}">
        ${icons.request}
        ${isRequested ? "Ajukan Lagi" : "Request Lokalisasi"}
      </button>`;
  }

  return `
    <article class="game-card">
      <div class="game-card__cover-wrap">
        ${
          coverUrl
            ? `<img
                class="game-card__cover"
                src="${escapeHtml(coverUrl)}"
                alt="${escapeHtml(game.title)}"
                width="460"
                height="215"
                ${index < 2 ? 'fetchpriority="high"' : 'loading="lazy"'}
              />
              <div class="game-card__scrim"></div>`
            : `<div class="game-card__monogram" aria-hidden="true">${escapeHtml(gameMonogram(game.title))}</div>`
        }
        <div class="game-card__cover-badges">
          <span class="store-chip">${escapeHtml(storeLabel(game.store))}</span>
          ${statusBadge}
        </div>
      </div>
      <div class="game-card__body">
        <div class="game-card__head">
          <h2 class="game-card__title">${escapeHtml(game.title)}</h2>
        </div>

        <div class="game-card__path-row">
          <div class="game-card__path" title="${escapeHtml(game.installPath)}">
            ${escapeHtml(game.installPath)}
          </div>
          <button
            type="button"
            class="btn--icon"
            data-lib-open-folder="${escapeHtml(game.installPath)}"
            title="Buka Folder Game"
            aria-label="Buka folder ${escapeHtml(game.title)}"
          >
            ${icons.folderOpen}
          </button>
          ${
            isManual
              ? `<button
                  type="button"
                  class="btn--icon btn--icon-danger"
                  data-lib-remove-manual="${escapeHtml(game.installPath)}"
                  data-lib-title="${escapeHtml(game.title)}"
                  title="Hapus dari daftar folder manual"
                  aria-label="Hapus folder manual ${escapeHtml(game.title)}"
                >
                  ${icons.trash}
                </button>`
              : ""
          }
        </div>

        ${
          cg
            ? `<p class="game-card__summary">${escapeHtml(cg.mod.coverage.summary)}</p>
               <div class="game-card__meta-strip">
                 <span>v${escapeHtml(cg.mod.version)}</span>
                 <span>·</span>
                 <span>Cakupan ${cg.mod.coverage.percent}%</span>
                 <span>·</span>
                 <span>${escapeHtml(formatBytes(cg.mod.archiveSizeBytes))}</span>
               </div>`
            : `<p class="game-card__summary game-card__summary--muted">
                 Belum tersedia di katalog resmi Milkyponi. Anda dapat mengajukan permintaan lokalisasi dalam 1 klik.
               </p>`
        }

        ${
          isInstalled && firstCmdHint && copyableCmd
            ? `<div class="game-card__hint-strip">
                 <span class="game-card__hint-code" title="${escapeHtml(firstCmdHint)}">${escapeHtml(copyableCmd)}</span>
                 <button
                   type="button"
                   class="btn btn--secondary btn--sm"
                   data-lib-copy="${escapeHtml(copyableCmd)}"
                 >
                   Salin
                 </button>
               </div>`
            : ""
        }

        <div class="game-card__actions">
          ${actionsHtml}
        </div>
      </div>
    </article>`;
}

export function renderLibraryView(container: HTMLElement): void {
  const allGames = state.libraryGames;
  const totalCount = allGames.length;
  const catalogMatchedCount = allGames.filter((g) => g.inCatalog).length;
  const installedCount = allGames.filter((g) => Boolean(g.receipt)).length;
  const availableCount = allGames.filter((g) => g.inCatalog && !g.receipt).length;
  const unlistedCount = allGames.filter((g) => !g.inCatalog).length;

  const query = state.librarySearch.trim().toLowerCase();
  const filtered = allGames.filter((g) => {
    if (!matchesFilter(g, state.libraryFilter)) return false;
    if (!query) return true;
    return (
      g.title.toLowerCase().includes(query) ||
      g.installPath.toLowerCase().includes(query) ||
      storeLabel(g.store).toLowerCase().includes(query)
    );
  });

  // Sort catalog-matched & installed games first so actionable items lead
  const sorted = [...filtered].sort((a, b) => {
    const score = (g: DetectedGameView) => {
      if (g.updateAvailable) return 0;
      if (g.receipt) return 1;
      if (g.inCatalog) return 2;
      return 3;
    };
    const diff = score(a) - score(b);
    return diff !== 0 ? diff : a.title.localeCompare(b.title);
  });

  const subtitle = state.loadingLibrary
    ? "Memindai Steam, Heroic, GOG, Faugus Launcher, dan folder manual..."
    : `${totalCount} game terdeteksi · ${catalogMatchedCount} tersedia mod resmi · ${installedCount} terpasang`;

  const pills: Array<{ id: LibraryFilter; label: string; count: number }> = [
    { id: "all", label: "Semua", count: totalCount },
    { id: "available", label: "Tersedia Mod", count: availableCount },
    { id: "installed", label: "Terpasang", count: installedCount },
    { id: "unlisted", label: "Belum Ada Mod", count: unlistedCount },
  ];

  let contentHtml = "";
  if (state.loadingLibrary && totalCount === 0) {
    contentHtml = `
      <div class="skeleton-grid" aria-busy="true" aria-label="Memindai daftar game">
        <div class="skeleton-card"><div class="skeleton-bar" style="width:55%"></div><div class="skeleton-bar" style="width:90%"></div><div class="skeleton-bar" style="width:40%"></div></div>
        <div class="skeleton-card"><div class="skeleton-bar" style="width:62%"></div><div class="skeleton-bar" style="width:85%"></div><div class="skeleton-bar" style="width:35%"></div></div>
      </div>`;
  } else if (totalCount === 0) {
    contentHtml = `
      <section class="state-panel">
        <h2 class="state-panel__title">Belum Ada Game Terdeteksi di PC Anda</h2>
        <p class="state-panel__body">
          Pemindai tidak menemukan instalasi game pada Steam, Epic, GOG, Heroic, atau Faugus Launcher yang aktif. Anda dapat menambahkan folder game secara manual atau memeriksa pengaturan pemindai.
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--primary" data-action="add-manual">
            ${icons.folderPlus}
            Tambah Folder Manual
          </button>
          <button type="button" class="btn btn--secondary" data-action="rescan">
            ${icons.refresh}
            Scan Ulang
          </button>
        </div>
      </section>`;
  } else if (sorted.length === 0) {
    contentHtml = `
      <section class="state-panel">
        <h2 class="state-panel__title">Tidak Ada Game yang Cocok dengan Filter</h2>
        <p class="state-panel__body">
          Pencarian "${escapeHtml(state.librarySearch || "—")}" pada kategori terpilih tidak mengembalikan hasil dari ${totalCount} game terdeteksi.
        </p>
        <div class="state-panel__actions">
          <button type="button" class="btn btn--primary" data-action="reset-library-filters">
            Reset Filter
          </button>
        </div>
      </section>`;
  } else {
    contentHtml = `
      <div class="library-grid">
        ${sorted.map((g, idx) => renderGameCard(g, idx)).join("")}
      </div>`;
  }

  container.innerHTML = `
    <div class="workspace-inner">
      <header class="page-header">
        <div class="page-title-block">
          <h1 class="page-title">Games Library</h1>
          <p class="page-subtitle">${escapeHtml(subtitle)}</p>
        </div>
        <div class="page-actions">
          <button type="button" class="btn btn--secondary" data-action="add-manual">
            ${icons.folderPlus}
            Tambah Folder Manual
          </button>
          <button type="button" class="btn btn--secondary" data-action="rescan" ${state.loadingLibrary ? "disabled" : ""}>
            ${icons.refresh}
            ${state.loadingLibrary ? "Memindai..." : "Scan Ulang"}
          </button>
        </div>
      </header>

      <div class="toolbar-row">
        <div class="filter-pills" role="group" aria-label="Filter status game">
          ${pills
            .map(
              (p) => `
              <button
                type="button"
                class="filter-pill ${state.libraryFilter === p.id ? "is-active" : ""}"
                data-library-filter="${p.id}"
                aria-pressed="${state.libraryFilter === p.id}"
              >
                ${escapeHtml(p.label)} (${p.count})
              </button>`
            )
            .join("")}
        </div>
        <div class="search-field">
          <span class="search-field__icon">${icons.search}</span>
          <label for="library-search-input" class="sr-only">Cari game di library</label>
          <input
            id="library-search-input"
            class="input"
            type="search"
            placeholder="Cari game atau folder..."
            value="${escapeHtml(state.librarySearch)}"
          />
        </div>
      </div>

      ${
        state.libraryWarnings.length > 0
          ? `<details class="warnings-banner">
              <summary>
                <span>Peringatan Pemindai Store (${state.libraryWarnings.length}) — klik untuk detail</span>
                <span class="badge badge--warn">Non-Fatal</span>
              </summary>
              <ul class="warnings-banner__list">
                ${state.libraryWarnings.map((w) => `<li><code>${escapeHtml(w)}</code></li>`).join("")}
              </ul>
            </details>`
          : ""
      }

      ${contentHtml}
    </div>`;

  // Bind header & filter actions
  container.querySelectorAll<HTMLButtonElement>("[data-action='add-manual']").forEach((btn) => {
    btn.addEventListener("click", () => void promptAddManualFolder(null));
  });

  container.querySelectorAll<HTMLButtonElement>("[data-action='rescan']").forEach((btn) => {
    btn.addEventListener("click", () => void refreshLibrary(false));
  });

  container.querySelector<HTMLButtonElement>("[data-action='reset-library-filters']")?.addEventListener("click", () => {
    setLibrarySearch("");
    setLibraryFilter("all");
  });

  container.querySelectorAll<HTMLButtonElement>("[data-library-filter]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const f = btn.dataset.libraryFilter as LibraryFilter | undefined;
      if (f) setLibraryFilter(f);
    });
  });

  const searchInput = container.querySelector<HTMLInputElement>("#library-search-input");
  searchInput?.addEventListener("input", () => {
    setLibrarySearch(searchInput.value);
  });

  // Bind per-card actions
  const findGame = (id: string | undefined) => allGames.find((g) => g.id === id);

  container.querySelectorAll<HTMLButtonElement>("[data-lib-install]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const g = findGame(btn.dataset.libInstall);
      if (g?.catalogGame) {
        openInstallModal(g.catalogGame, g.installPath, g.protonPrefix, g.storeBuildId);
      }
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-restore]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const g = findGame(btn.dataset.libRestore);
      if (g) openRestoreModal(g);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-request]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const g = findGame(btn.dataset.libRequest);
      if (g) {
        openRequestModal({ title: g.title, store: g.store, storeId: g.storeId });
      }
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-open-folder]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const path = btn.dataset.libOpenFolder;
      if (path) void openManagedFolder("game", path);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-remove-manual]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const path = btn.dataset.libRemoveManual;
      const title = btn.dataset.libTitle ?? "Folder";
      if (path) void removeManualGameFolder(path, title);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-external]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const url = btn.dataset.libExternal;
      if (url) void openExternalUrlAction(url);
    });
  });

  container.querySelectorAll<HTMLButtonElement>("[data-lib-copy]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const cmd = btn.dataset.libCopy ?? "";
      const ok = await copyToClipboard(cmd);
      if (ok) {
        pushToast("success", "Disalin ke Clipboard", cmd, 2600);
      }
    });
  });
}
