// KY-Mod Catalog — Desktop Frontend Entrypoint & Sidebar Shell

import "./styles/tokens.css";
import "./styles/layout.css";
import "./styles/components.css";

import logoSvgUrl from "./assets/logo.svg?no-inline";
import { renderModal } from "./components/modals";
import { renderToasts } from "./components/toast";
import {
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
  const catalogVersion = state.catalog?.catalogVersion ?? "1.0.0";
  const sourceMeta = catalogSourceLabel(state.catalogSource);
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
    { id: "library", label: "Games Library", icon: icons.library, count: detectedCount },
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
          <div class="sidebar-status-ver">Katalog v${escapeHtml(catalogVersion)}</div>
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
        aria-label="Scan Ulang Library"
        title="Scan Ulang Library"
        ${state.loadingLibrary ? "disabled" : ""}
      >
        ${icons.refresh}
        <span class="sidebar-scan-label">Scan Ulang Library</span>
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

function renderAll(): void {
  renderSidebar();
  renderWorkspace();
  if (state.modal !== lastModalRef) {
    lastModalRef = state.modal;
    renderModal(modalEl);
  }
  renderToasts(toastEl);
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
