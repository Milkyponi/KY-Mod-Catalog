import type { CatalogGame, ModCoverage } from "../types";
import { copyToClipboard, escapeHtml, extractCopyableCommand, strategyBackupNote } from "../utils/format";
import { icons } from "../utils/icons";
import "../styles/guide.css";

export function coverageLabel(coverage: ModCoverage): string {
  return `Dialog ${coverage.percent}% (${coverage.dialogueLang}) · Antarmuka (UI) ${coverage.uiLang}`;
}

export function renderHints(game: CatalogGame, os?: string): string {
  const hints = game.mod.platformHints;
  const specific = os === "linux" || os === "windows" ? hints[os] : [];
  const lines = [...new Set([...hints.all, ...specific].map(h => h.trim()).filter(Boolean))];
  if (!lines.length) return '<p class="game-card__summary">Katalog belum memuat petunjuk khusus untuk platform ini.</p>';
  return lines.map(hint => {
    const command = extractCopyableCommand(hint);
    return `<div class="hint-line ${command ? "hint-line--cmd" : ""}">
      <span>${escapeHtml(hint)}</span>
      ${command ? `<button type="button" class="btn btn--secondary btn--sm" data-copy-text="${escapeHtml(command)}">
        ${icons.copy} Salin
      </button><span role="status"></span>` : ""}
    </div>`;
  }).join("");
}

export function bindHintCopy(container: HTMLElement): void {
  container.querySelectorAll<HTMLButtonElement>("[data-copy-text]").forEach(btn => {
    btn.addEventListener("click", async () => {
      const ok = await copyToClipboard(btn.dataset.copyText ?? "");
      const status = btn.parentElement?.querySelector("[role=status]");
      if (status) status.textContent = ok ? "Tersalin" : "Gagal menyalin. Pilih dan salin teks secara manual.";
    });
  });
}

export function renderCompatibility(game: CatalogGame, os?: string): string {
  const files = game.fingerprints.requiredFiles;
  const baseline = Object.values(game.mod.knownVanillaHashes).some(hashes => hashes.length);
  return `<div class="hints-box game-compatibility">
    <strong class="hints-box__title">Kompatibilitas</strong>
    ${files.length ? `<p>File yang diperlukan</p><ul>${files.map(file => `<li><code>${escapeHtml(file)}</code></li>`).join("")}</ul>` : ""}
    <p>${escapeHtml(strategyBackupNote(game.mod.strategy))}</p>
    <p>${baseline ? "Katalog memuat hash file asli untuk pemeriksaan." : "Katalog belum memuat hash file asli."} Aplikasi akan memeriksa folder game setelah paket diunduh.</p>
    ${renderHints(game, os)}
  </div>`;
}
