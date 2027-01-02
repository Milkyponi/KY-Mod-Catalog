// KY-Mod Catalog — Desktop Frontend Entrypoint & Sidebar Shell

import "./styles/tokens.css";
import "./styles/layout.css";
import "./styles/components.css";

import logoSvgUrl from "./assets/logo.svg?no-inline";
import { renderModal } from "./components/modals";
import { renderToasts } from "./components/toast";
import {
  acknowledgeChanges,
  bootstrap,
  closeModal,
  refreshCatalog,
  refreshLibrary,
  setActiveTab,
  state,
  subscribe,
  toggleSidebar,
} from "./state/store";
import type { ActiveTab } from "./types";
import { catalogSourceLabel, escapeHtml, storeLabel } from "./utils/format";
import { icons } from "./utils/icons";
import { renderCatalogView } from "./views/catalog";
import { renderLibraryView } from "./views/library";
import { renderSettingsView } from "./views/settings";

const rootEl = document.getElementById("app");
if (!rootEl) {
  throw new Error("Root #app element not found");
}

// Mount static shell containers once so modals & toasts never disturb focus unnecessarily
rootEl.innerHTML = `
  <div id="app-shell" class="app-shell">
    <aside id="sidebar-root" class="sidebar" aria-label="Navigasi samping"></aside>
    <main id="workspace-root" class="main-workspace" tabindex="-1"></main>
  </div>
  <div id="modal-root"></div>
  <div id="toast-root" class="toast-stack" aria-live="polite"></div>
`;

const shellEl = document.getElementById("app-shell") as HTMLElement;
const sidebarEl = document.getElementById("sidebar-root") as HTMLElement;
const workspaceEl = document.getElementById("workspace-root") as HTMLElement;
const modalEl = document.getElementById("modal-root") as HTMLElement;
const toastEl = document.getElementById("toast-root") as HTMLElement;

function renderSidebar(): void {
  shellEl.classList.toggle("is-sidebar-collapsed", state.sidebarCollapsed);

  const detectedCount = state.libraryGames.length;
  const catalogCount = state.catalog?.games.length ?? 0;
  const catalogVersion = state.catalog?.catalogVersion;
  const sourceMeta = state.catalog ? catalogSourceLabel(state.catalogSource)
    : { label: state.loadingCatalog ? "Memuat…" : "Belum tersedia", dotClass: "state-dot--offline" };
  const activeStoresLabel =
    state.scannedStores.length > 0
      ? state.scannedStores.map((s) => storeLabel(s)).join(", ")
      : "Belum dipindai";

  const navItems: Array<{
    id: ActiveTab;
    label: string;
    icon: string;
    count: number | null;
  }> = [
    { id: "library", label: "Game Saya", icon: icons.library, count: detectedCount },
    { id: "catalog", label: "Katalog", icon: icons.catalog, count: catalogCount },
    { id: "settings", label: "Pengaturan", icon: icons.settings, count: null },
  ];

  sidebarEl.innerHTML = `
    <div class="sidebar-brand">
      <img
        class="sidebar-logo"
        src="${logoSvgUrl}"
        width="38"
        height="38"
        alt="KY-Mod Catalog"
      />
      <div class="sidebar-brand-text">
        <div class="sidebar-brand-title">KY-Mod Catalog</div>
        <div class="sidebar-brand-sub">Katalog Lokalisasi Resmi</div>
      </div>
      <button
        type="button"
        class="sidebar-collapse-btn"
        data-toggle-sidebar="true"
        aria-expanded="${!state.sidebarCollapsed}"
        aria-label="${state.sidebarCollapsed ? "Perluas navigasi" : "Ciutkan navigasi"}"
        title="${state.sidebarCollapsed ? "Perluas navigasi" : "Ciutkan navigasi"}"
      >
        ${state.sidebarCollapsed ? icons.expand : icons.collapse}
      </button>
    </div>

    <div class="sidebar-section-label">Navigasi</div>
    <nav class="sidebar-nav" aria-label="Navigasi utama">
      ${navItems
        .map((item) => {
          const isActive = state.activeTab === item.id;
          return `
            <button
              type="button"
              class="nav-item ${isActive ? "is-active" : ""}"
              data-nav-tab="${item.id}"
              aria-current="${isActive ? "page" : "false"}"
              aria-label="${escapeHtml(item.label)}"
              title="${escapeHtml(item.label)}"
            >
              <span class="nav-icon">${item.icon}</span>
              <span class="nav-label">${escapeHtml(item.label)}</span>
              ${
                item.count !== null
                  ? `<span class="nav-count">${item.count}</span>`
                  : ""
              }
            </button>`;
        })
        .join("")}
    </nav>

    ${
      !state.isTauri
        ? `<div class="sidebar-preview-pill" role="note">
            <strong>Browser Preview Mode</strong>
            Data library contoh aktif. Jalankan via Tauri untuk pemindai &amp; installer asli.
          </div>`
        : ""
    }

    <div class="sidebar-footer">
      <div class="sidebar-catalog-status">
        <div class="sidebar-status-meta">
          <div class="sidebar-status-ver">Katalog${catalogVersion ? " v" + escapeHtml(catalogVersion) : ""}</div>
          <div class="sidebar-status-source">
            <span class="state-dot ${sourceMeta.dotClass}" aria-hidden="true"></span>
            <span>${escapeHtml(sourceMeta.label)}</span>
          </div>
        </div>
        <button
          type="button"
          class="btn--icon"
          data-sidebar-refresh-catalog="true"
          title="Segarkan Katalog"
          aria-label="Segarkan Katalog"
          ${state.loadingCatalog ? "disabled" : ""}
        >
          ${icons.refresh}
        </button>
      </div>

      <div class="sidebar-scanners-meta">
        <div class="sidebar-scanners-label">Sumber Deteksi Aktif</div>
        <div class="sidebar-scanners-list">${escapeHtml(activeStoresLabel)}</div>
      </div>

      <button
        type="button"
        class="btn btn--secondary btn--sm btn--full"
        data-sidebar-rescan="true"
        aria-label="Pindai Ulang"
        title="Pindai Ulang"
        ${state.loadingLibrary ? "disabled" : ""}
      >
        ${icons.refresh}
        <span class="sidebar-scan-label">Pindai Ulang</span>
      </button>
    </div>
  `;

  sidebarEl.querySelector<HTMLButtonElement>("[data-toggle-sidebar]")?.addEventListener("click", () => {
    toggleSidebar();
  });

  sidebarEl.querySelectorAll<HTMLButtonElement>("[data-nav-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const tab = btn.dataset.navTab as ActiveTab | undefined;
      if (tab) setActiveTab(tab);
    });
  });

  sidebarEl.querySelector<HTMLButtonElement>("[data-sidebar-refresh-catalog]")?.addEventListener("click", () => {
    void refreshCatalog(true, false);
  });

  sidebarEl.querySelector<HTMLButtonElement>("[data-sidebar-rescan]")?.addEventListener("click", () => {
    void refreshLibrary(false);
  });
}

function renderCatalogNotices(): void {
  if (state.activeTab === "settings") return;
  const header = workspaceEl.querySelector(".page-header");
  if (!header) return;
  if (state.catalogWarning && (state.catalog || state.activeTab !== "catalog")) {
    header.insertAdjacentHTML("afterend", `<div class="inset-box inset-box--warn" role="status">
      <span>${escapeHtml(state.catalogWarning)}</span>
      <button type="button" class="btn btn--secondary btn--sm" data-retry-catalog
        ${state.loadingCatalog ? "disabled" : ""}>Segarkan Katalog</button>
    </div>`);
    workspaceEl.querySelector("[data-retry-catalog]")?.addEventListener("click", () => void refreshCatalog(true));
  }
  if (!state.catalogChanges.length) return;
  header.insertAdjacentHTML("afterend", `<details class="changelog-toggle catalog-news" id="catalog-news">
    <summary id="news-summary">Perubahan katalog (${state.catalogChanges.length})<span class="section-meta">Lihat rincian</span></summary>
    <ul class="changelog-list">
      ${state.catalogChanges.map(({ game, labels }) => `<li>
        <strong>${escapeHtml(game.title)} v${escapeHtml(game.mod.version)}</strong> · ${labels.join(" · ")}
        ${game.mod.changelog.map(line => `<div>${escapeHtml(line)}</div>`).join("")}
        ${labels.includes("Kompatibilitas berubah") ? game.mod.platformHints.all.map(line => `<div>${escapeHtml(line)}</div>`).join("") : ""}
      </li>`).join("")}
    </ul>
    <button type="button" class="btn btn--secondary btn--sm" id="read-changes">Tandai sudah dibaca</button>
  </details>`);
  document.getElementById("read-changes")?.addEventListener("click", () => {
    acknowledgeChanges();
    workspaceEl.focus({ preventScroll: true });
  });
}

function renderWorkspace(): void {
  // Preserve focus & caret position for search inputs across reactive re-renders
  const active = document.activeElement;
  const activeId =
    active instanceof HTMLInputElement &&
    (active.id === "library-search-input" || active.id === "catalog-search-input")
      ? active.id
      : null;
  const selStart = activeId && active instanceof HTMLInputElement ? active.selectionStart : null;
  const selEnd = activeId && active instanceof HTMLInputElement ? active.selectionEnd : null;

  switch (state.activeTab) {
    case "library":
      renderLibraryView(workspaceEl);
      break;
    case "catalog":
      renderCatalogView(workspaceEl);
      break;
    case "settings":
      renderSettingsView(workspaceEl);
      break;
  }
  renderCatalogNotices();

  if (activeId) {
    const restored = document.getElementById(activeId);
    if (restored instanceof HTMLInputElement) {
      restored.focus();
      if (selStart !== null && selEnd !== null) {
        restored.setSelectionRange(selStart, selEnd);
      }
    }
  }
}

let lastModalRef = state.modal;
let lastTab = state.activeTab;

function controlKey(element: Element | null): string | null {
  if (!element || !shellEl.contains(element)) return null;
  if (element.id) return "#" + CSS.escape(element.id);
  if (element.matches(".game-guide summary")) {
    const card = element.closest<HTMLElement>("[data-lib-id]");
    if (card) return `[data-lib-id="${CSS.escape(card.dataset.libId!)}"] .game-guide summary`;
  }
  const attr = element.getAttributeNames().find(name => name.startsWith("data-"));
  if (!attr) return null;
  return `[${attr}="${CSS.escape(element.getAttribute(attr) ?? "")}"]`;
}

let returnFocus: string | null = null;

function renderAll(): void {
  const focused = controlKey(document.activeElement);
  const changedTab = lastTab !== state.activeTab;
  lastTab = state.activeTab;
  const newsOpen = document.querySelector<HTMLDetailsElement>("#catalog-news")?.open;
  const openGuides = new Set(Array.from(workspaceEl.querySelectorAll(".game-guide[open]"),
    guide => guide.closest<HTMLElement>("[data-lib-id]")?.dataset.libId));
  if (!lastModalRef && state.modal) returnFocus = focused;
  const closing = lastModalRef && !state.modal;
  renderSidebar();
  renderWorkspace();
  for (const guide of workspaceEl.querySelectorAll<HTMLDetailsElement>(".game-guide")) {
    guide.open = openGuides.has(guide.closest<HTMLElement>("[data-lib-id]")?.dataset.libId);
  }
  if (changedTab) workspaceEl.scrollTop = 0;
  const news = document.querySelector<HTMLDetailsElement>("#catalog-news");
  if (news && newsOpen && !changedTab) news.open = true;
  shellEl.inert = Boolean(state.modal);
  if (state.modal !== lastModalRef) {
    lastModalRef = state.modal;
    renderModal(modalEl);
  }
  renderToasts(toastEl);
  const target = closing ? returnFocus : focused;
  if (!state.modal && target && document.activeElement === document.body) {
    shellEl.querySelector<HTMLElement>(target)?.focus({ preventScroll: true });
  }
  if (closing) returnFocus = null;
}

subscribe(renderAll);

// Global Escape closes active modal
window.addEventListener("keydown", (evt) => {
  if (evt.key === "Escape" && state.modal !== null) {
    evt.preventDefault();
    closeModal();
  }
});

// Auto-collapse sidebar below 1080px when window resizes
window.addEventListener("resize", () => {
  const shouldCollapse = window.innerWidth < 1080;
  if (shouldCollapse !== state.sidebarCollapsed) {
    state.sidebarCollapsed = shouldCollapse;
    renderSidebar();
  }
});

// Initial render + async hydration
renderAll();
void bootstrap();
