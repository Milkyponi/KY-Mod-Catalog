export interface KVPutOptions {
  expirationTtl?: number;
}

export interface RateLimitKV {
  get(key: string): Promise<string | null>;
  put(key: string, value: string, options?: KVPutOptions): Promise<void>;
}

export type FetchLike = (
  input: string | URL | Request,
  init?: RequestInit
) => Promise<Response>;

export interface WorkerEnv {
  GITHUB_OWNER?: string;
  GITHUB_REPO?: string;
  ISSUE_LABEL?: string;
  MAX_REQUESTS_PER_WINDOW?: string;
  RATE_WINDOW_SECONDS?: string;
  GITHUB_TOKEN?: string;
  RATE_LIMIT_KV?: RateLimitKV;
  /** Optional injectable fetch implementation for unit tests. */
  fetchImpl?: FetchLike;
}

export interface ValidatedGameRequest {
  title: string;
  sanitizedTitle: string;
  normalizedKey: string;
  storeName: AllowedStoreName;
  storeId?: string;
  note?: string;
  sanitizedNote?: string;
  appVersion?: string;
  sanitizedAppVersion?: string;
}

export const ALLOWED_STORES = [
  "Steam",
  "Epic Games",
  "GOG",
  "Heroic",
  "Faugus Launcher",
  "Lutris",
  "Xbox",
  "Manual",
  "Lainnya",
] as const;

export type AllowedStoreName = (typeof ALLOWED_STORES)[number];
