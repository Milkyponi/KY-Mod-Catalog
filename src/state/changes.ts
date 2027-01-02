import type { CatalogGame, InstallReceipt } from "../types";
import { isNewerVersion } from "../utils/version.ts";

export function requestConfirmed(status: string): boolean {
  return ["created", "submitted", "upvoted"].includes(status);
}

export function snapshot(games: CatalogGame[]) {
  return Object.fromEntries(games.map(({ id, mod, fingerprints, storeIds }) => [
    id, {
      version: mod.version,
      compatibility: JSON.stringify([storeIds, fingerprints, mod.platformHints, mod.conflictRules, mod.strategy]),
    },
  ] as const));
}

type Snapshot = ReturnType<typeof snapshot>;
const key = "ky-mod.catalog.seen.v1";

export function loadSnapshot(): Snapshot | null {
  try {
    const data = JSON.parse(localStorage.getItem(key) ?? "null");
    if (data && typeof data === "object" && !Array.isArray(data) &&
      Object.values(data).every(item => item && typeof item === "object" &&
        "version" in item && typeof item.version === "string" &&
        "compatibility" in item && typeof item.compatibility === "string")) return data;
  } catch {
    // Storage may be blocked or cleared by the webview.
  }
  return null;
}

export function saveSnapshot(data: Snapshot): boolean {
  try {
    localStorage.setItem(key, JSON.stringify(data));
    return true;
  } catch {
    return false;
  }
}

export function changesSince(previous: Snapshot | null, games: CatalogGame[], receipts: Record<string, InstallReceipt>) {
  if (!previous) return [];
  const current = snapshot(games);
  return games.flatMap(game => {
    const { id, mod } = game;
    const before = Object.hasOwn(previous, id) ? previous[id] : undefined;
    const labels: string[] = [];
    if (!before) labels.push("Baru");
    else {
      if (isNewerVersion(mod.version, before.version)) {
        const installed = receipts[id]?.modVersion;
        labels.push(installed && isNewerVersion(mod.version, installed)
          ? "Pembaruan untuk mod Anda" : "Versi baru");
      }
      if (before.compatibility !== current[id].compatibility) labels.push("Kompatibilitas berubah");
    }
    return labels.length ? [{ game, labels }] : [];
  });
}
