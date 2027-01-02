import type { AppErrorEnvelope, InstallStrategy, StoreKind } from "../types";

export function escapeHtml(raw: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }
  const decimals = unitIndex === 0 ? 0 : value >= 100 ? 0 : 1;
  return `${value.toFixed(decimals)} ${units[unitIndex]}`;
}

export function storeLabel(store: StoreKind | string): string {
  switch (store) {
    case "steam":
      return "Steam";
    case "epic":
      return "Epic";
    case "gog":
      return "GOG";
    case "heroic":
      return "Heroic";
    case "faugus":
      return "Faugus";
    case "lutris":
      return "Lutris";
    case "xbox":
      return "Xbox";
    case "manual":
      return "Manual";
    default:
      return store;
  }
}

export function strategyLabel(strategy: InstallStrategy): string {
  switch (strategy) {
    case "mod_folder_drop":
      return "Tanpa Mengubah File Asli";
    case "file_replace":
      return "Ganti File";
    case "user_appdata_drop":
      return "AppData";
    case "heaps_pak_patch":
      return "PAK Patch";
    case "agar_wad_patch":
      return "WAD Patch";
    case "rgg_parc_patch":
      return "PARC Patch";
  }
}

export function strategyBackupNote(strategy: InstallStrategy): string {
  switch (strategy) {
    case "mod_folder_drop":
      return "Non-destruktif, tidak mengubah file asli game";
    case "file_replace":
      return "Backup selektif otomatis sebelum menimpa file asli";
    case "user_appdata_drop":
      return "Backup otomatis folder lokal AppData / Proton prefix";
    case "heaps_pak_patch":
      return "Hanya backup entry .mo asli (~400 KB), restore bit-exact";
    case "agar_wad_patch":
      return "Backup selektif entry arsip WAD";
    case "rgg_parc_patch":
      return "Backup selektif entry arsip PARC (kompak, tanpa duplikasi GB)";
  }
}

export function catalogSourceLabel(source: string): {
  label: string;
  dotClass: "state-dot--online" | "state-dot--offline" | "state-dot--local";
} {
  switch (source) {
    case "remote":
    case "not_modified_cache":
      return { label: "Online", dotClass: "state-dot--online" };
    case "offline_cache":
      return { label: "Cache Offline", dotClass: "state-dot--offline" };
    case "local_file":
      return { label: "Berkas Lokal", dotClass: "state-dot--local" };
    case "browser_preview":
      return { label: "Pratinjau Web", dotClass: "state-dot--local" };
    default:
      return { label: "Online", dotClass: "state-dot--online" };
  }
}

export function gameMonogram(title: string): string {
  const words = title
    .replace(/[^a-zA-Z0-9\s]/g, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return "GM";
  if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
}

export function parseAppError(err: unknown): AppErrorEnvelope {
  if (typeof err === "object" && err !== null) {
    const rec = err as Record<string, unknown>;
    if (typeof rec.code === "string" && typeof rec.message === "string") {
      return {
        code: rec.code,
        message: rec.message,
        detail: rec.detail,
      };
    }
  }
  if (err instanceof Error) {
    return { code: "UNKNOWN_ERROR", message: err.message };
  }
  return { code: "UNKNOWN_ERROR", message: String(err) };
}

export function formatUserError(err: unknown): { title: string; message: string; code: string } {
  const parsed = parseAppError(err);
  switch (parsed.code) {
    case "GAME_RUNNING":
      return {
        code: parsed.code,
        title: "Game Sedang Berjalan",
        message: `Tutup game terlebih dahulu sebelum memasang atau memulihkan mod. (${parsed.message})`,
      };
    case "PERMISSION_REQUIRED":
      return {
        code: parsed.code,
        title: "Izin Tulis Diperlukan",
        message:
          "Folder game tidak dapat ditulis oleh akun standar. Periksa izin folder atau jalankan ulang pada direktori yang dapat ditulis.",
      };
    case "NETWORK_ERROR":
      return {
        code: parsed.code,
        title: "Gangguan Jaringan",
        message: `Gagal terhubung ke server GitHub/katalog. Periksa koneksi internet Anda. (${parsed.message})`,
      };
    case "HASH_MISMATCH":
      return {
        code: parsed.code,
        title: "Verifikasi SHA-256 Gagal",
        message:
          "Berkas unduhan tidak cocok dengan checksum resmi katalog dan ditolak demi keamanan. Coba unduh ulang.",
      };
    case "CANCELLED":
      return {
        code: parsed.code,
        title: "Unduhan Dibatalkan",
        message: "Proses unduhan dihentikan oleh pengguna.",
      };
    case "INSUFFICIENT_DISK_SPACE":
      return {
        code: parsed.code,
        title: "Ruang Disk Tidak Cukup",
        message: `Kosongkan ruang disk pada partisi game atau backup lalu coba lagi. (${parsed.message})`,
      };
    case "STALE_BACKUP":
      return {
        code: parsed.code,
        title: "Game Diperbarui Secara Eksternal",
        message: parsed.message,
      };
    default:
      return {
        code: parsed.code,
        title: "Terjadi Kesalahan",
        message: parsed.message,
      };
  }
}

export function extractCopyableCommand(hint: string): string | null {
  const launchOption = hint.match(/(?:WINEDLLOVERRIDES=[^\s]+(?:\s+%command%)?|--launcher-skip(?:\s+%command%)?)/);
  if (launchOption) {
    return launchOption[0].trim();
  }
  const backtick = hint.match(/`([^`]+)`/);
  if (backtick && backtick[1].trim().length > 0) {
    return backtick[1].trim();
  }
  return null;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to execCommand fallback
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(area);
    return ok;
  } catch {
    return false;
  }
}
