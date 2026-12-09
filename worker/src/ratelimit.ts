import type { WorkerEnv } from "./types.ts";

export interface RateLimitResult {
  allowed: boolean;
  remaining: number;
  retryAfterSeconds: number;
}

interface RateLimitRecord {
  count: number;
  resetAt: number;
}

const DEFAULT_MAX_REQUESTS = 3;
const DEFAULT_WINDOW_SECONDS = 600;
const MIN_KV_TTL_SECONDS = 60;

// In-memory fallback used only when RATE_LIMIT_KV binding is absent (local dev).
const memoryStore = new Map<string, RateLimitRecord>();

export function clearMemoryRateLimitStore(): void {
  memoryStore.clear();
}

export function extractClientIp(request: Request): string {
  const cfIp = request.headers.get("CF-Connecting-IP")?.trim();
  if (cfIp) {
    return cfIp;
  }

  const forwarded = request.headers.get("X-Forwarded-For");
  if (forwarded) {
    const first = forwarded.split(",")[0]?.trim();
    if (first) {
      return first;
    }
  }

  return "unknown";
}

export async function hashClientIp(ip: string, utcDateSalt: string): Promise<string> {
  const encoded = new TextEncoder().encode(`${utcDateSalt}:${ip}`);
  const digest = await crypto.subtle.digest("SHA-256", encoded);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

function parsePositiveInt(raw: string | undefined, fallback: number): number {
  if (!raw) {
    return fallback;
  }
  const parsed = Number.parseInt(raw, 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

async function readRecord(key: string, env: WorkerEnv, nowMs: number): Promise<RateLimitRecord | null> {
  if (env.RATE_LIMIT_KV) {
    const raw = await env.RATE_LIMIT_KV.get(key);
    if (!raw) {
      return null;
    }
    try {
      const parsed = JSON.parse(raw) as Partial<RateLimitRecord>;
      if (typeof parsed.count === "number" && typeof parsed.resetAt === "number") {
        return { count: parsed.count, resetAt: parsed.resetAt };
      }
    } catch {
      return null;
    }
    return null;
  }

  const mem = memoryStore.get(key);
  if (!mem) {
    return null;
  }
  if (nowMs >= mem.resetAt) {
    memoryStore.delete(key);
    return null;
  }
  return mem;
}

async function writeRecord(
  key: string,
  record: RateLimitRecord,
  ttlSeconds: number,
  env: WorkerEnv
): Promise<void> {
  if (env.RATE_LIMIT_KV) {
    await env.RATE_LIMIT_KV.put(key, JSON.stringify(record), {
      expirationTtl: Math.max(MIN_KV_TTL_SECONDS, Math.ceil(ttlSeconds)),
    });
    return;
  }

  memoryStore.set(key, record);
}

export async function checkRateLimit(
  request: Request,
  env: WorkerEnv,
  nowMs: number = Date.now()
): Promise<RateLimitResult> {
  const maxRequests = parsePositiveInt(env.MAX_REQUESTS_PER_WINDOW, DEFAULT_MAX_REQUESTS);
  const windowSeconds = parsePositiveInt(env.RATE_WINDOW_SECONDS, DEFAULT_WINDOW_SECONDS);

  const utcDateSalt = new Date(nowMs).toISOString().slice(0, 10);
  const clientIp = extractClientIp(request);
  const ipHash = await hashClientIp(clientIp, utcDateSalt);
  const kvKey = `rl:${utcDateSalt}:${ipHash}`;

  const existing = await readRecord(kvKey, env, nowMs);

  if (!existing || nowMs >= existing.resetAt) {
    const resetAt = nowMs + windowSeconds * 1000;
    await writeRecord(kvKey, { count: 1, resetAt }, windowSeconds, env);
    return {
      allowed: true,
      remaining: Math.max(0, maxRequests - 1),
      retryAfterSeconds: 0,
    };
  }

  if (existing.count >= maxRequests) {
    const retryAfterSeconds = Math.max(1, Math.ceil((existing.resetAt - nowMs) / 1000));
    return {
      allowed: false,
      remaining: 0,
      retryAfterSeconds,
    };
  }

  const nextCount = existing.count + 1;
  const remainingTtlSeconds = Math.max(1, Math.ceil((existing.resetAt - nowMs) / 1000));
  await writeRecord(
    kvKey,
    { count: nextCount, resetAt: existing.resetAt },
    remainingTtlSeconds,
    env
  );

  return {
    allowed: true,
    remaining: Math.max(0, maxRequests - nextCount),
    retryAfterSeconds: 0,
  };
}
