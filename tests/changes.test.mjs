import test from "node:test";
import assert from "node:assert/strict";
import { isNewerVersion } from "../src/utils/version.ts";
import { snapshot, changesSince, requestConfirmed } from "../src/state/changes.ts";

test("only a higher semantic version can trigger an update", () => {
  for (const [next, current, expected] of [
    ["1.10.0", "1.9.0", true], ["1.2.0", "1.10.0", false],
    ["V1.1.0", "v1.1.0-rc.2", true], ["1.1.0+build", "1.1.0", false],
    ["1.2.0-rc.1", "1.2.0", false], ["invalid", "1.0.0", false],
  ]) assert.equal(isNewerVersion(next, current), expected);
});

test("a prepared issue is not a submitted request", () => {
  for (const status of ["fallback_url", "unknown"]) assert.equal(requestConfirmed(status), false);
  for (const status of ["created", "submitted", "upvoted"]) assert.equal(requestConfirmed(status), true);
});

const game = (id, version, hint = "") => ({
  id, mod: { version, platformHints: { all: [hint] }, changelog: ["Catatan"] },
});
test("first visit is quiet, later visits report new games, compatibility and installed updates", () => {
  const old = [game("a", "1.0.0"), game("b", "2.0.0")];
  const current = [game("a", "1.1.0"), game("b", "2.0.0", "Build 2"), game("c", "1.0.0")];
  assert.deepEqual(changesSince(null, current, {}), []);
  assert.deepEqual(changesSince(snapshot(current), current, {}), []);
  const diff = changesSince(snapshot(old), current, { a: { modVersion: "1.0.0" } });
  assert.deepEqual(diff.map(c => c.labels), [["Pembaruan untuk mod Anda"], ["Kompatibilitas berubah"], ["Baru"]]);
  assert.deepEqual(changesSince(snapshot(current), old.slice(0, 1), {}), []);
});
