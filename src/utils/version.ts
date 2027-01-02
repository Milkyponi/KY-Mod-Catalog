import valid from "semver/functions/valid.js";
import gt from "semver/functions/gt.js";

export function isNewerVersion(candidate: string, installed: string): boolean {
  const next = valid(candidate.trim().replace(/^v/i, ""));
  const current = valid(installed.trim().replace(/^v/i, ""));
  return Boolean(next && current && gt(next, current));
}
