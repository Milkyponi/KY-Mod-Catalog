import {
  ALLOWED_STORES,
  type AllowedStoreName,
  type ValidatedGameRequest,
} from "./types.ts";

export const MAX_BODY_BYTES = 4096;
export const MAX_TITLE_LENGTH = 120;
export const MAX_STORE_ID_LENGTH = 64;
export const MAX_NOTE_LENGTH = 500;
export const MAX_APP_VERSION_LENGTH = 32;

const STORE_ID_PATTERN = /^[A-Za-z0-9_-]+$/;
const CONTROL_CHARS_SINGLE_LINE = /[\u0000-\u001F\u007F\u202A-\u202E\u2066-\u2069]/g;
const CONTROL_CHARS_MULTILINE = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F\u202A-\u202E\u2066-\u2069]/g;

const STORE_LOOKUP = new Map<string, AllowedStoreName>(
  ALLOWED_STORES.map((store) => [store.toLowerCase(), store])
);

export type ValidationResult =
  | { ok: true; data: ValidatedGameRequest }
  | { ok: false; status: 400 | 413; error: string };

/**
 * Strips control characters, escapes HTML/Markdown injection tokens,
 * neutralizes @mentions and #123 cross-issue auto-links.
 */
export function sanitizeMarkdown(input: string, options?: { multiline?: boolean }): string {
  const multiline = options?.multiline ?? false;
  let text = input;

  if (multiline) {
    text = text
      .replace(/\r\n?/g, "\n")
      .replace(/\t/g, "  ")
      .replace(CONTROL_CHARS_MULTILINE, "")
      .trim();
  } else {
    text = text
      .replace(/[\r\n\t]+/g, " ")
      .replace(CONTROL_CHARS_SINGLE_LINE, "")
      .replace(/\s{2,}/g, " ")
      .trim();
  }

  return text
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/\[/g, "\\[")
    .replace(/\]/g, "\\]")
    .replace(/`/g, "\\`")
    .replace(/@(?=[A-Za-z0-9_-])/g, "\\@\u200B")
    .replace(/#(?=\d+)/g, "\\#\u200B");
}

/**
 * Normalizes a game title into a deterministic deduplication key:
 * lowercased, trademark/punctuation stripped, whitespace collapsed.
 */
export function normalizeGameKey(title: string): string {
  return title
    .replace(/[™®©]/g, "")
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .replace(/\s+/g, " ")
    .trim();
}

export function normalizeStoreName(raw?: string): AllowedStoreName {
  if (!raw) {
    return "Lainnya";
  }
  const normalized = STORE_LOOKUP.get(raw.trim().toLowerCase());
  return normalized ?? "Lainnya";
}

export function validateRawBody(rawText: string): ValidationResult {
  const byteLength = new TextEncoder().encode(rawText).byteLength;
  if (byteLength > MAX_BODY_BYTES) {
    return {
      ok: false,
      status: 413,
      error: `Payload exceeds maximum allowed size of ${MAX_BODY_BYTES} bytes.`,
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch {
    return {
      ok: false,
      status: 400,
      error: "Request body must be valid JSON.",
    };
  }

  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return {
      ok: false,
      status: 400,
      error: "Request body must be a JSON object.",
    };
  }

  const body = parsed as Record<string, unknown>;

  if (typeof body.title !== "string") {
    return {
      ok: false,
      status: 400,
      error: "Field 'title' is required and must be a string.",
    };
  }

  const title = body.title.trim();
  if (title.length === 0) {
    return {
      ok: false,
      status: 400,
      error: "Field 'title' must not be empty.",
    };
  }

  if (title.length > MAX_TITLE_LENGTH) {
    return {
      ok: false,
      status: 400,
      error: `Field 'title' must be at most ${MAX_TITLE_LENGTH} characters.`,
    };
  }

  const normalizedKey = normalizeGameKey(title);
  if (normalizedKey.length === 0) {
    return {
      ok: false,
      status: 400,
      error: "Field 'title' must contain alphanumeric characters.",
    };
  }

  if (body.storeName !== undefined && body.storeName !== null && typeof body.storeName !== "string") {
    return {
      ok: false,
      status: 400,
      error: "Field 'storeName' must be a string.",
    };
  }
  const storeName = normalizeStoreName(
    typeof body.storeName === "string" ? body.storeName : undefined
  );

  let storeId: string | undefined;
  if (body.storeId !== undefined && body.storeId !== null) {
    if (typeof body.storeId !== "string") {
      return {
        ok: false,
        status: 400,
        error: "Field 'storeId' must be a string.",
      };
    }
    const trimmedStoreId = body.storeId.trim();
    if (trimmedStoreId.length > 0) {
      if (trimmedStoreId.length > MAX_STORE_ID_LENGTH) {
        return {
          ok: false,
          status: 400,
          error: `Field 'storeId' must be at most ${MAX_STORE_ID_LENGTH} characters.`,
        };
      }
      if (!STORE_ID_PATTERN.test(trimmedStoreId)) {
        return {
          ok: false,
          status: 400,
          error: "Field 'storeId' may only contain letters, digits, '-' and '_'.",
        };
      }
      storeId = trimmedStoreId;
    }
  }

  let note: string | undefined;
  let sanitizedNote: string | undefined;
  if (body.note !== undefined && body.note !== null) {
    if (typeof body.note !== "string") {
      return {
        ok: false,
        status: 400,
        error: "Field 'note' must be a string.",
      };
    }
    const trimmedNote = body.note.trim();
    if (trimmedNote.length > MAX_NOTE_LENGTH) {
      return {
        ok: false,
        status: 400,
        error: `Field 'note' must be at most ${MAX_NOTE_LENGTH} characters.`,
      };
    }
    if (trimmedNote.length > 0) {
      note = trimmedNote;
      sanitizedNote = sanitizeMarkdown(trimmedNote, { multiline: true });
    }
  }

  let appVersion: string | undefined;
  let sanitizedAppVersion: string | undefined;
  if (body.appVersion !== undefined && body.appVersion !== null) {
    if (typeof body.appVersion !== "string") {
      return {
        ok: false,
        status: 400,
        error: "Field 'appVersion' must be a string.",
      };
    }
    const trimmedVersion = body.appVersion.trim();
    if (trimmedVersion.length > MAX_APP_VERSION_LENGTH) {
      return {
        ok: false,
        status: 400,
        error: `Field 'appVersion' must be at most ${MAX_APP_VERSION_LENGTH} characters.`,
      };
    }
    if (trimmedVersion.length > 0) {
      appVersion = trimmedVersion;
      sanitizedAppVersion = sanitizeMarkdown(trimmedVersion, { multiline: false });
    }
  }

  return {
    ok: true,
    data: {
      title,
      sanitizedTitle: sanitizeMarkdown(title, { multiline: false }),
      normalizedKey,
      storeName,
      storeId,
      note,
      sanitizedNote,
      appVersion,
      sanitizedAppVersion,
    },
  };
}
