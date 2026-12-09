import { submitGameRequest } from "./github.ts";
import { checkRateLimit } from "./ratelimit.ts";
import type { WorkerEnv } from "./types.ts";
import { MAX_BODY_BYTES, validateRawBody } from "./validation.ts";

const DEFAULT_OWNER = "Milkyponi";
const DEFAULT_REPO = "ky-mod-catalog-data";
const DEFAULT_ISSUE_LABEL = "game-request";

function baseHeaders(extra?: Record<string, string>): Headers {
  const headers = new Headers({
    "X-Content-Type-Options": "nosniff",
    "Cache-Control": "no-store",
    "Access-Control-Allow-Origin": "*",
    "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type",
    "Access-Control-Max-Age": "86400",
  });
  if (extra) {
    for (const [key, value] of Object.entries(extra)) {
      headers.set(key, value);
    }
  }
  return headers;
}

function jsonResponse(
  body: Record<string, unknown>,
  status: number,
  extraHeaders?: Record<string, string>
): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: baseHeaders({
      "Content-Type": "application/json; charset=utf-8",
      ...extraHeaders,
    }),
  });
}

function normalizePathname(pathname: string): string {
  if (pathname.length > 1 && pathname.endsWith("/")) {
    return pathname.slice(0, -1);
  }
  return pathname;
}

export default {
  async fetch(request: Request, env: WorkerEnv = {}): Promise<Response> {
    const url = new URL(request.url);
    const pathname = normalizePathname(url.pathname);
    const method = request.method.toUpperCase();

    if (
      method === "GET" &&
      (pathname === "/v1/mod-request/health" || pathname === "/health")
    ) {
      return jsonResponse({ ok: true, service: "kymod-request-relay" }, 200);
    }

    if (method === "OPTIONS" && pathname === "/v1/mod-request") {
      return new Response(null, {
        status: 204,
        headers: baseHeaders(),
      });
    }

    if (method === "POST" && pathname === "/v1/mod-request") {
      const contentLengthHeader = request.headers.get("Content-Length");
      if (contentLengthHeader !== null) {
        const declaredLength = Number.parseInt(contentLengthHeader, 10);
        if (Number.isFinite(declaredLength) && declaredLength > MAX_BODY_BYTES) {
          return jsonResponse(
            { error: `Payload exceeds maximum allowed size of ${MAX_BODY_BYTES} bytes.` },
            413
          );
        }
      }

      const rawText = await request.text();
      if (new TextEncoder().encode(rawText).byteLength > MAX_BODY_BYTES) {
        return jsonResponse(
          { error: `Payload exceeds maximum allowed size of ${MAX_BODY_BYTES} bytes.` },
          413
        );
      }

      const rateLimit = await checkRateLimit(request, env);
      if (!rateLimit.allowed) {
        return jsonResponse(
          {
            error: "Too many requests. Please try again later.",
            retryAfterSeconds: rateLimit.retryAfterSeconds,
          },
          429,
          { "Retry-After": String(rateLimit.retryAfterSeconds) }
        );
      }

      const validation = validateRawBody(rawText);
      if (!validation.ok) {
        return jsonResponse({ error: validation.error }, validation.status);
      }

      const token = env.GITHUB_TOKEN?.trim();
      if (!token) {
        return jsonResponse(
          { error: "Service temporarily unavailable." },
          503
        );
      }

      try {
        const result = await submitGameRequest(
          validation.data,
          {
            owner: env.GITHUB_OWNER?.trim() || DEFAULT_OWNER,
            repo: env.GITHUB_REPO?.trim() || DEFAULT_REPO,
            issueLabel: env.ISSUE_LABEL?.trim() || DEFAULT_ISSUE_LABEL,
            token,
          },
          env.fetchImpl
        );

        return jsonResponse(
          {
            status: result.status,
            issueNumber: result.issueNumber,
            issueUrl: result.issueUrl,
          },
          result.status === "created" ? 201 : 200
        );
      } catch {
        return jsonResponse(
          { error: "Failed to submit game request upstream." },
          502
        );
      }
    }

    return jsonResponse({ error: "Not Found" }, 404);
  },
};
