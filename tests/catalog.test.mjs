import test from "node:test";
import assert from "node:assert/strict";
import { catalogResults } from "../src/utils/catalog.ts";

const game = (id, releasedAt, archiveSizeBytes) => ({
  id, title: id, developer: "Studio", tags: ["RPG"],
  mod: { releasedAt, archiveSizeBytes, version: "1.0.0", strategy: "file_replace" },
});
const games = [
  game("Beta", "2026-01-03", 100), game("Alpha", "2026-01-01", 30),
  game("Delta", "2026-01-06", 4), game("Eta", "2026-01-02", 5),
  game("Gamma", "2026-01-04", 11), game("Zeta", "2026-01-05", 3),
];
const local = new Map([["Alpha", {}], ["Beta", {receipt: {modVersion: "0.9.0"}}]]);
const receipts = { Delta: {modVersion: "5.0.0"} };
const ids = (filter, sort = "release", strategy = "all", search = "") =>
  catalogResults(games, local, receipts, filter, sort, strategy, search).map(g => g.id);

test("detection and translation installation are separate filters", () => {
  assert.deepEqual(ids("local", "title"), ["Alpha", "Beta"]);
  assert.deepEqual(ids("installed", "title"), ["Beta", "Delta"]);
  assert.deepEqual(ids("updates"), ["Beta"]);
  assert.deepEqual(ids("missing", "title"), ["Alpha", "Eta", "Gamma", "Zeta"]);
});

test("recent is the five latest releases, even when other filters are applied", () => {
  assert.deepEqual(ids("recent"), ["Delta", "Zeta", "Gamma", "Beta", "Eta"]);
  assert.deepEqual(ids("recent", "title", "all", "alpha"), []);
});

test("size sort is numeric and combines with advanced strategy and search", () => {
  assert.deepEqual(ids("all", "size", "file_replace", "  STUDIO "), ["Zeta", "Delta", "Eta", "Gamma", "Alpha", "Beta"]);
  assert.deepEqual(ids("all", "size", "mod_folder_drop", "studio"), []);
});
