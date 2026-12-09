import type { FetchLike, ValidatedGameRequest } from "./types.ts";
import { normalizeGameKey } from "./validation.ts";

export interface GitHubRelayConfig {
  owner: string;
  repo: string;
  issueLabel: string;
  token: string;
}

export interface GitHubRelayResult {
  status: "created" | "upvoted";
  issueNumber: number;
  issueUrl: string;
}

interface GitHubIssueItem {
  number: number;
  title: string;
  body?: string | null;
  html_url: string;
  pull_request?: unknown;
}

const GITHUB_API_BASE = "https://api.github.com";

function buildHeaders(token: string, hasJsonBody = false): Record<string, string> {
  const headers: Record<string, string> = {
    Authorization: `Bearer ${token}`,
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
    "User-Agent": "kymod-request-relay/1.0",
    "Cache-Control": "no-cache",
  };
  if (hasJsonBody) {
    headers["Content-Type"] = "application/json";
  }
  return headers;
}

function stripRequestPrefix(issueTitle: string): string {
  return issueTitle.replace(/^\s*\[request\]\s*/i, "").trim();
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function issueMatchesRequest(issue: GitHubIssueItem, payload: ValidatedGameRequest): boolean {
  const body = issue.body ?? "";

  // 1. Exact machine-readable normalized key marker in body
  if (body.includes(`<!-- kymod-key:${payload.normalizedKey} -->`)) {
    return true;
  }

  // 2. Normalized title comparison (ignoring optional [Request] prefix)
  const existingKey = normalizeGameKey(stripRequestPrefix(issue.title));
  if (existingKey.length > 0 && existingKey === payload.normalizedKey) {
    return true;
  }

  // 3. Matching Store ID marker in body
  if (payload.storeId) {
    const escapedId = escapeRegExp(payload.storeId);
    const storeIdLinePattern = new RegExp(`Store ID:\\s*${escapedId}(?:\\s|$)`, "i");
    if (storeIdLinePattern.test(body)) {
      return true;
    }
    if (body.toLowerCase().includes(`<!-- kymod-store-id:${payload.storeId.toLowerCase()} -->`)) {
      return true;
    }
  }

  return false;
}

export function buildIssueBody(payload: ValidatedGameRequest): string {
  const lines: string[] = [
    "### Permintaan Game Baru (KY-Mod Catalog)",
    "",
    `- **Game:** ${payload.sanitizedTitle}`,
    `- **Store:** ${payload.storeName}`,
    `- **Store ID:** ${payload.storeId ?? "-"}`,
    `- **App Version:** ${payload.sanitizedAppVersion ?? "-"}`,
  ];

  if (payload.sanitizedNote) {
    lines.push("", "### Catatan Pengguna", "", payload.sanitizedNote);
  }

  lines.push("", `Store ID: ${payload.storeId ?? "none"}`);
  lines.push(`<!-- kymod-key:${payload.normalizedKey} -->`);
  if (payload.storeId) {
    lines.push(`<!-- kymod-store-id:${payload.storeId.toLowerCase()} -->`);
  }

  return lines.join("\n");
}

export function buildUpvoteCommentBody(payload: ValidatedGameRequest): string {
  const lines: string[] = [
    "+1 Vote dari pengguna KY-Mod Catalog.",
    "",
    `- **Store:** ${payload.storeName}`,
  ];

  if (payload.storeId) {
    lines.push(`- **Store ID:** ${payload.storeId}`);
  }
  if (payload.sanitizedAppVersion) {
    lines.push(`- **App Version:** ${payload.sanitizedAppVersion}`);
  }
  if (payload.sanitizedNote) {
    lines.push(`- **Catatan:** ${payload.sanitizedNote}`);
  }

  return lines.join("\n");
}

export async function submitGameRequest(
  payload: ValidatedGameRequest,
  config: GitHubRelayConfig,
  fetchImpl: FetchLike = fetch
): Promise<GitHubRelayResult> {
  const listUrl =
    `${GITHUB_API_BASE}/repos/${encodeURIComponent(config.owner)}/${encodeURIComponent(config.repo)}` +
    `/issues?state=open&labels=${encodeURIComponent(config.issueLabel)}&per_page=100`;

  const listResponse = await fetchImpl(listUrl, {
    method: "GET",
    headers: buildHeaders(config.token),
    cache: "no-store",
  } as RequestInit);

  if (!listResponse.ok) {
    throw new Error(`GitHub list issues failed with status ${listResponse.status}`);
  }

  const rawIssues = (await listResponse.json()) as GitHubIssueItem[];
  const openIssues = Array.isArray(rawIssues)
    ? rawIssues.filter((item) => !item.pull_request)
    : [];

  const matched = openIssues.find((issue) => issueMatchesRequest(issue, payload));

  if (matched) {
    const commentUrl =
      `${GITHUB_API_BASE}/repos/${encodeURIComponent(config.owner)}/${encodeURIComponent(config.repo)}` +
      `/issues/${matched.number}/comments`;

    const commentResponse = await fetchImpl(commentUrl, {
      method: "POST",
      headers: buildHeaders(config.token, true),
      body: JSON.stringify({
        body: buildUpvoteCommentBody(payload),
      }),
    });

    if (!commentResponse.ok) {
      throw new Error(`GitHub create comment failed with status ${commentResponse.status}`);
    }

    return {
      status: "upvoted",
      issueNumber: matched.number,
      issueUrl: matched.html_url,
    };
  }

  const createUrl =
    `${GITHUB_API_BASE}/repos/${encodeURIComponent(config.owner)}/${encodeURIComponent(config.repo)}/issues`;

  const createResponse = await fetchImpl(createUrl, {
    method: "POST",
    headers: buildHeaders(config.token, true),
    body: JSON.stringify({
      title: `[Request] ${payload.sanitizedTitle}`,
      labels: [config.issueLabel],
      body: buildIssueBody(payload),
    }),
  });

  if (!createResponse.ok) {
    throw new Error(`GitHub create issue failed with status ${createResponse.status}`);
  }

  const created = (await createResponse.json()) as GitHubIssueItem;
  return {
    status: "created",
    issueNumber: created.number,
    issueUrl: created.html_url,
  };
}
