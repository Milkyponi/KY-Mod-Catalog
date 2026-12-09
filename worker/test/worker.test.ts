import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";
import worker from "../src/index.ts";
import { clearMemoryRateLimitStore } from "../src/ratelimit.ts";
import type { FetchLike, KVPutOptions, RateLimitKV, WorkerEnv } from "../src/types.ts";
import { normalizeGameKey, sanitizeMarkdown } from "../src/validation.ts";

class MockKV implements RateLimitKV {
  store = new Map<string, { value: string; options?: KVPutOptions }>();

  async get(key: string): Promise<string | null> {
    return this.store.get(key)?.value ?? null;
  }

  async put(key: string, value: string, options?: KVPutOptions): Promise<void> {
    this.store.set(key, { value, options });
  }
}

interface MockIssue {
  number: number;
  title: string;
  body: string;
  labels: string[];
  html_url: string;
  comments: string[];
}

function createMockGitHubFetch(initialIssues: MockIssue[] = []) {
  const issues: MockIssue[] = initialIssues.map((i) => ({ ...i, comments: [...i.comments] }));
  let nextIssueNumber = issues.reduce((max, i) => Math.max(max, i.number), 100) + 1;
  const calls: Array<{ method: string; url: string; body?: unknown }> = [];

  const fetchImpl: FetchLike = async (input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const method = (init?.method ?? "GET").toUpperCase();
    const parsedBody =
      typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : undefined;

    calls.push({ method, url, body: parsedBody });

    // GET open issues
    if (method === "GET" && url.includes("/issues?")) {
      return new Response(JSON.stringify(issues), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }

    // POST comment on existing issue
    const commentMatch = url.match(/\/issues\/(\d+)\/comments$/);
    if (method === "POST" && commentMatch) {
      const num = Number.parseInt(commentMatch[1], 10);
      const target = issues.find((i) => i.number === num);
      if (!target) {
        return new Response(JSON.stringify({ message: "Not Found" }), { status: 404 });
      }
      target.comments.push(String(parsedBody?.body ?? ""));
      return new Response(JSON.stringify({ id: 999, body: parsedBody?.body ?? "" }), {
        status: 201,
        headers: { "Content-Type": "application/json" },
      });
    }

    // POST create new issue
    if (method === "POST" && url.endsWith("/issues")) {
      const created: MockIssue = {
        number: nextIssueNumber++,
        title: String(parsedBody?.title ?? ""),
        body: String(parsedBody?.body ?? ""),
        labels: Array.isArray(parsedBody?.labels) ? (parsedBody.labels as string[]) : [],
        html_url: `https://github.com/Milkyponi/ky-mod-catalog-data/issues/${nextIssueNumber - 1}`,
        comments: [],
      };
      issues.push(created);
      return new Response(JSON.stringify(created), {
        status: 201,
        headers: { "Content-Type": "application/json" },
      });
    }

    return new Response(JSON.stringify({ message: "Unexpected mock route" }), { status: 500 });
  };

  return { fetchImpl, issues, calls };
}

function makePostRequest(
  payload: unknown,
  options?: { ip?: string; rawBody?: string; contentLength?: string }
): Request {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    "CF-Connecting-IP": options?.ip ?? "203.0.113.42",
  };
  if (options?.contentLength) {
    headers["Content-Length"] = options.contentLength;
  }
  return new Request("https://api.milkybrain.my.id/v1/mod-request", {
    method: "POST",
    headers,
    body: options?.rawBody ?? JSON.stringify(payload),
  });
}

describe("kymod-request-relay worker", () => {
  beforeEach(() => {
    clearMemoryRateLimitStore();
  });

  it("1. Health check returns 200 with security headers", async () => {
    for (const path of ["/v1/mod-request/health", "/health"]) {
      const res = await worker.fetch(
        new Request(`https://api.milkybrain.my.id${path}`, { method: "GET" }),
        {}
      );
      assert.equal(res.status, 200);
      assert.equal(res.headers.get("X-Content-Type-Options"), "nosniff");
      assert.equal(res.headers.get("Cache-Control"), "no-store");
      const json = (await res.json()) as { ok: boolean; service: string };
      assert.deepEqual(json, { ok: true, service: "kymod-request-relay" });
    }

    // OPTIONS preflight
    const preflight = await worker.fetch(
      new Request("https://api.milkybrain.my.id/v1/mod-request", { method: "OPTIONS" }),
      {}
    );
    assert.equal(preflight.status, 204);
    assert.equal(preflight.headers.get("X-Content-Type-Options"), "nosniff");

    // Unknown route -> 404
    const notFound = await worker.fetch(
      new Request("https://api.milkybrain.my.id/v1/unknown", { method: "GET" }),
      {}
    );
    assert.equal(notFound.status, 404);
  });

  it("2. Creates GitHub Issue with sanitized Markdown (@Milkyponi, <script>, #123 neutralized)", async () => {
    const kv = new MockKV();
    const gh = createMockGitHubFetch();
    const env: WorkerEnv = {
      GITHUB_OWNER: "Milkyponi",
      GITHUB_REPO: "ky-mod-catalog-data",
      ISSUE_LABEL: "game-request",
      MAX_REQUESTS_PER_WINDOW: "3",
      RATE_WINDOW_SECONDS: "600",
      GITHUB_TOKEN: "ghp_test_token_123",
      RATE_LIMIT_KV: kv,
      fetchImpl: gh.fetchImpl,
    };

    const req = makePostRequest({
      title: "Hollow Knight: Silksong™ <script>alert(1)</script>",
      storeName: "steam",
      storeId: "1030300",
      appVersion: "1.4.2",
      note: "Tolong tambahin @Milkyponi cek #123 dan [link](https://evil.test) `code` <img src=x>",
    });

    const res = await worker.fetch(req, env);
    assert.equal(res.status, 201);
    assert.equal(res.headers.get("X-Content-Type-Options"), "nosniff");
    assert.equal(res.headers.get("Cache-Control"), "no-store");

    const data = (await res.json()) as {
      status: string;
      issueNumber: number;
      issueUrl: string;
    };
    assert.equal(data.status, "created");
    assert.equal(data.issueNumber, 101);
    assert.equal(data.issueUrl, "https://github.com/Milkyponi/ky-mod-catalog-data/issues/101");

    assert.equal(gh.issues.length, 1);
    const created = gh.issues[0];
    assert.deepEqual(created.labels, ["game-request"]);
    assert.ok(created.title.startsWith("[Request] "));
    assert.ok(!created.title.includes("<script>"), "Raw <script> must not appear in title");
    assert.ok(created.title.includes("&lt;script&gt;"), "HTML angle brackets must be escaped");
    assert.ok(!created.body.includes("@Milkyponi"), "Raw @Milkyponi mention must be neutralized");
    assert.ok(!created.body.includes("#123"), "Raw #123 issue reference must be neutralized");
    assert.ok(!created.body.includes("<img"), "Raw HTML tags must be neutralized");
    assert.ok(created.body.includes("<!-- kymod-key:"), "Normalized key marker must exist");
    assert.ok(created.body.includes("- **Store:** Steam"), "storeName must be normalized to Steam");

    // Verify zero raw IP is stored in KV keys or values
    for (const [key, entry] of kv.store.entries()) {
      assert.ok(!key.includes("203.0.113.42"), "Raw IP must never appear in KV key");
      assert.ok(!entry.value.includes("203.0.113.42"), "Raw IP must never appear in KV value");
    }
  });

  it("3. Deduplicates existing open issue (casing/punctuation normalized) and posts +1 Vote comment", async () => {
    const kv = new MockKV();
    const gh = createMockGitHubFetch([
      {
        number: 42,
        title: "[Request] Hollow Knight: Silksong™",
        body: "### Permintaan Game Baru\n- **Store:** Steam\nStore ID: 1030300\n<!-- kymod-key:hollow knight silksong -->",
        labels: ["game-request"],
        html_url: "https://github.com/Milkyponi/ky-mod-catalog-data/issues/42",
        comments: [],
      },
    ]);

    const env: WorkerEnv = {
      GITHUB_OWNER: "Milkyponi",
      GITHUB_REPO: "ky-mod-catalog-data",
      ISSUE_LABEL: "game-request",
      GITHUB_TOKEN: "ghp_test_token_123",
      RATE_LIMIT_KV: kv,
      fetchImpl: gh.fetchImpl,
    };

    const req = makePostRequest({
      title: "hollow knight silksong",
      storeName: "Epic Games",
      note: "Ikut vote @Milkyponi!",
    });

    const res = await worker.fetch(req, env);
    assert.equal(res.status, 200);

    const data = (await res.json()) as {
      status: string;
      issueNumber: number;
      issueUrl: string;
    };
    assert.equal(data.status, "upvoted");
    assert.equal(data.issueNumber, 42);
    assert.equal(data.issueUrl, "https://github.com/Milkyponi/ky-mod-catalog-data/issues/42");

    // Must NOT create a duplicate issue
    assert.equal(gh.issues.length, 1);
    assert.equal(gh.issues[0].comments.length, 1);
    assert.ok(gh.issues[0].comments[0].includes("+1 Vote dari pengguna KY-Mod Catalog"));
    assert.ok(!gh.issues[0].comments[0].includes("@Milkyponi"));
  });

  it("3b. Deduplicates by matching Store ID even when title differs", async () => {
    const kv = new MockKV();
    const gh = createMockGitHubFetch([
      {
        number: 77,
        title: "[Request] Persona 3 Reload",
        body: "### Permintaan Game Baru\nStore ID: 2161700",
        labels: ["game-request"],
        html_url: "https://github.com/Milkyponi/ky-mod-catalog-data/issues/77",
        comments: [],
      },
    ]);

    const env: WorkerEnv = {
      GITHUB_TOKEN: "ghp_test_token_123",
      RATE_LIMIT_KV: kv,
      fetchImpl: gh.fetchImpl,
    };

    const req = makePostRequest({
      title: "P3R Remake",
      storeName: "Steam",
      storeId: "2161700",
    });

    const res = await worker.fetch(req, env);
    assert.equal(res.status, 200);
    const data = (await res.json()) as { status: string; issueNumber: number };
    assert.equal(data.status, "upvoted");
    assert.equal(data.issueNumber, 77);
    assert.equal(gh.issues.length, 1);
    assert.equal(gh.issues[0].comments.length, 1);
  });

  it("4. Rate limits rapid spam exceeding MAX_REQUESTS_PER_WINDOW with 429 + Retry-After", async () => {
    const kv = new MockKV();
    const gh = createMockGitHubFetch();
    const env: WorkerEnv = {
      MAX_REQUESTS_PER_WINDOW: "3",
      RATE_WINDOW_SECONDS: "600",
      GITHUB_TOKEN: "ghp_test_token_123",
      RATE_LIMIT_KV: kv,
      fetchImpl: gh.fetchImpl,
    };

    const sameIp = "198.51.100.99";

    for (let i = 1; i <= 3; i++) {
      const res = await worker.fetch(
        makePostRequest({ title: `Game Number ${i}` }, { ip: sameIp }),
        env
      );
      assert.equal(res.status, 201, `Request #${i} should succeed`);
    }

    // 4th request from same IP must be rejected with 429 + Retry-After
    const blocked = await worker.fetch(
      makePostRequest({ title: "Game Number 4" }, { ip: sameIp }),
      env
    );
    assert.equal(blocked.status, 429);
    const retryAfter = blocked.headers.get("Retry-After");
    assert.ok(retryAfter !== null && Number.parseInt(retryAfter, 10) > 0, "Retry-After header required");

    // Different IP is still allowed
    const otherIpRes = await worker.fetch(
      makePostRequest({ title: "Game From Other User" }, { ip: "198.51.100.100" }),
      env
    );
    assert.equal(otherIpRes.status, 201);
  });

  it("5. Rejects invalid payloads (empty title, >120 chars, >4KB body, malformed JSON, bad storeId)", async () => {
    const env: WorkerEnv = {
      MAX_REQUESTS_PER_WINDOW: "50",
      GITHUB_TOKEN: "ghp_test_token_123",
      RATE_LIMIT_KV: new MockKV(),
      fetchImpl: createMockGitHubFetch().fetchImpl,
    };

    // Empty title -> 400
    const emptyTitle = await worker.fetch(makePostRequest({ title: "   " }), env);
    assert.equal(emptyTitle.status, 400);

    // Title > 120 chars -> 400
    const longTitle = await worker.fetch(makePostRequest({ title: "A".repeat(121) }), env);
    assert.equal(longTitle.status, 400);

    // Malformed JSON -> 400
    const badJson = await worker.fetch(makePostRequest(null, { rawBody: "{broken json" }), env);
    assert.equal(badJson.status, 400);

    // Invalid storeId characters -> 400
    const badStoreId = await worker.fetch(
      makePostRequest({ title: "Hades II", storeId: "bad id/with spaces!" }),
      env
    );
    assert.equal(badStoreId.status, 400);

    // Payload > 4096 bytes -> 413
    const hugeBody = JSON.stringify({ title: "Hades II", note: "x".repeat(4200) });
    const tooLarge = await worker.fetch(makePostRequest(null, { rawBody: hugeBody }), env);
    assert.equal(tooLarge.status, 413);
  });

  it("6. Missing GITHUB_TOKEN returns 503 cleanly without leaking internals", async () => {
    const env: WorkerEnv = {
      RATE_LIMIT_KV: new MockKV(),
      // GITHUB_TOKEN intentionally omitted
    };

    const res = await worker.fetch(
      makePostRequest({ title: "Stardew Valley", storeName: "Steam" }),
      env
    );
    assert.equal(res.status, 503);
    assert.equal(res.headers.get("X-Content-Type-Options"), "nosniff");

    const text = await res.text();
    assert.ok(!text.includes("GITHUB_TOKEN"), "Must not leak env var names");
    assert.ok(!text.includes("stack"), "Must not leak stack traces");
    const parsed = JSON.parse(text) as { error: string };
    assert.equal(typeof parsed.error, "string");
  });

  it("Helper sanity: normalizeGameKey and sanitizeMarkdown", () => {
    assert.equal(
      normalizeGameKey("Hollow Knight: Silksong™"),
      normalizeGameKey("hollow knight silksong")
    );
    assert.equal(
      normalizeGameKey("FINAL FANTASY VII REMAKE® INTERGRADE!"),
      "final fantasy vii remake intergrade"
    );

    const sanitized = sanitizeMarkdown("Ping @admin see #42 <script>x</script> [a](b) `cmd`");
    assert.ok(!sanitized.includes("@admin"));
    assert.ok(!sanitized.includes("#42"));
    assert.ok(!sanitized.includes("<script>"));
    assert.ok(sanitized.includes("\\[a\\]"));
    assert.ok(sanitized.includes("\\`cmd\\`"));
  });
});
