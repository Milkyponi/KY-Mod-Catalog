import type { CatalogFilter, CatalogGame, DetectedGameView, InstallReceipt } from "../types";
import { strategyLabel } from "./format.ts";
import { isNewerVersion } from "./version.ts";

export type PlayerFilter = "all" | "local" | "missing" | "installed" | "updates" | "recent";
export type CatalogSort = "release" | "title" | "size";

const byTitle = (a: CatalogGame, b: CatalogGame) =>
  a.title.localeCompare(b.title, "id", { numeric: true });
const byRelease = (a: CatalogGame, b: CatalogGame) =>
  b.mod.releasedAt.localeCompare(a.mod.releasedAt) || byTitle(a, b);

export function catalogResults(
  games: CatalogGame[],
  local: Map<string, DetectedGameView>,
  receipts: Record<string, InstallReceipt>,
  filter: PlayerFilter,
  sort: CatalogSort,
  strategy: CatalogFilter,
  search: string
): CatalogGame[] {
  const query = search.trim().toLowerCase();
  const pool = filter === "recent" ? [...games].sort(byRelease).slice(0, 5) : games;
  const matches = pool.filter(g => {
    if (strategy !== "all" && strategy !== g.mod.strategy) return false;
    if (query && ![g.title, g.developer, ...g.tags, strategyLabel(g.mod.strategy)]
      .some(value => value.toLowerCase().includes(query))) return false;

    const receipt = local.get(g.id)?.receipt ?? receipts[g.id];
    switch (filter) {
      case "local": return local.has(g.id);
      case "missing": return !receipt;
      case "installed": return Boolean(receipt);
      case "updates": return Boolean(receipt && isNewerVersion(g.mod.version, receipt.modVersion));
      default: return true;
    }
  });
  if (sort === "title") return matches.sort(byTitle);
  if (sort === "size") return matches.sort((a, b) =>
    a.mod.archiveSizeBytes - b.mod.archiveSizeBytes || byTitle(a, b));
  return matches.sort(byRelease);
}
