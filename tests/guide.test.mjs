import test, {after} from "node:test";
import assert from "node:assert/strict";
import {createServer} from "vite";

const server = await createServer({
  server: {middlewareMode: true, ws: false, hmr: false, watch: null},
  optimizeDeps: {noDiscovery: true},
});
after(() => server.close());
// Exercise the webview's unavailable-storage fallback without touching host data.
Object.defineProperty(globalThis, "localStorage", {value: undefined, configurable: true});
const {state} = await server.ssrLoadModule("/src/state/store.ts");
const {renderLibraryView} = await server.ssrLoadModule("/src/views/library.ts");
const {renderModal} = await server.ssrLoadModule("/src/components/modals.ts");
const {FALLBACK_CATALOG} = await server.ssrLoadModule("/src/api/mockData.ts");
const game = structuredClone(FALLBACK_CATALOG.games[0]);
game.mod.platformHints = {
  all: ["Set <English>"],
  windows: ["Windows launcher"],
  linux: ['Steam WINEDLLOVERRIDES="d3d9=n,b" %command%'],
};
const detected = {id:"steam-123", title:game.title, store:"steam", installPath:"/g", inCatalog:true,
  catalogGame:game, receipt:{modVersion:game.mod.version}};
function render(view) {
  const container = {querySelector: () => null, querySelectorAll: () => []};
  view(container);
  return container.innerHTML;
}
test("installed game guide includes universal hints and only matching platform commands", () => {
  state.catalog = FALLBACK_CATALOG;
  state.libraryGames = [detected];
  state.settings = {os:"linux"};
  const linux = render(renderLibraryView);
  assert.match(linux, /Panduan Bermain/);
  assert.match(linux, /Set &lt;English&gt;/);
  assert.match(linux, /data-copy-text="WINEDLLOVERRIDES=&quot;d3d9=n,b&quot; %command%"/);
  assert.doesNotMatch(linux, /Windows launcher/);
  state.settings = {os:"windows"};
  const windows = render(renderLibraryView);
  assert.match(windows, /Set &lt;English&gt;/);
  assert.match(windows, /Windows launcher/);
  assert.doesNotMatch(windows, /WINEDLLOVERRIDES/);
  state.settings = null;
  assert.doesNotMatch(render(renderLibraryView), /WINEDLLOVERRIDES|Windows launcher/);
});
test("a missing catalog cannot establish that a game is unlisted", () => {
  state.catalog = null;
  state.libraryGames = [{...detected, inCatalog:false, catalogGame:null, receipt:null}];
  assert.doesNotMatch(render(renderLibraryView), /data-lib-request|Belum Ada Mod/);
  state.libraryGames = [{...detected, inCatalog:false, catalogGame:null}];
  assert.doesNotMatch(render(renderLibraryView), /data-lib-restore|data-lib-request/);
});
test("before downloading, show game folder, required file and separate dialogue and UI languages even without variants", () => {
  state.modal = {type:"install", step:"variant", game, gameRoot:"/my-game"};
  const html = render(renderModal);
  for (const value of ["/my-game", game.fingerprints.requiredFiles[0], game.mod.coverage.dialogueLang, game.mod.coverage.uiLang]) {
    assert.ok(html.includes(value), value);
  }
  assert.doesNotMatch(html, /radiogroup/);
});
