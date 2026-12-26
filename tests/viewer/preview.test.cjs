// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const {readFileSync} = require("node:fs");
const {join} = require("node:path");

function harness(beforeController) {
  class Element {
    constructor() { this.value = ""; this.textContent = ""; this.hidden = false;
      this.open = false; this.disabled = false; this.children = []; this.events = {};
      this.options = [{value: "", cloneNode() {return this;}}]; }
    addEventListener(event, callback) { (this.events[event] ||= []).push(callback); }
    fire(event, extra = {}) { for (const callback of this.events[event] || [])
      callback({target: this, currentTarget: this, preventDefault() {}, ...extra}); }
    setAttribute() {} removeAttribute() {} appendChild(child) {this.children.push(child);}
    append(...children) {this.children.push(...children);}
    replaceChildren(...children) {this.children = children;}
    add(option) {this.options.push(option);} querySelector() {return this;}
    closest() {return null;} focus() {this.focused = true;}
    showModal() {this.open = true;} close() {this.open = false; this.fire("close");}
  }
  const elements = new Map(), data = new Map(), downloads = [], windowEvents = {};
  const el = id => {if (!elements.has(id)) elements.set(id, new Element()); return elements.get(id);};
  const window = {localStorage: {get length() {return data.size;}, key: i => [...data.keys()][i] ?? null,
    getItem: k => data.get(k) ?? null, setItem: (k, v) => data.set(k, v)},
    addEventListener(event, callback) { (windowEvents[event] ||= []).push(callback); },
    removeEventListener(event, callback) { windowEvents[event] = windowEvents[event].filter(fn => fn !== callback); },
    confirm: () => true};
  const context = {window, document: {getElementById: el, createElement: () => new Element(),
    body: {classList: {add() {}, remove() {}}}}, location: {href: "http://localhost/", search: ""},
    history: {replaceState() {}}, URL, Blob, setTimeout, console,
    Option: class {constructor(text, value) {this.text = text; this.value = value;}},
    applyFilters() {}, renderGrid() {}, thumbVersion: () => "1", favLabel: v => v ? "Remove favourite" : "Add favourite",
    toggleFavorite(id) {context.userStore.set("favorite", id, !context.userStore.get("favorite", id));},
    toggleShortlist(id) {
      const next = context.toggleShortlistItem(context.state.shortlist, id);
      context.state.shortlist = next.shortlist;
      context.syncShortlistUI();
    },
    updateShortlistCount() {},
    syncAllShortlistCards() {},
    moveCursor(at) {context.cursor = at;}, savedDataError() {}};
  for (const name of ["user-store", "discovery", "dedup", "filters", "prefs", "agents", "catalogue", "kinds", "view-state", "shortlist", "shortcuts"])
    Object.assign(context, require(`../../viewer/${name}.js`));
  context.state = {albums: [], filtered: [], albumAliases: {}, listingAliases: {}, favorites: new Set(), shortlist: new Map(),
    view: {filters: context.defaultFilters(), storedFilters: context.defaultFilters()},
    prefs: context.normalizePrefs({}), index: {sellers: []}, loadedSellers: 0, failedShards: [],
    listingCopies: new Map()};
  context.els = {collection: el("collection-filter"), tag: el("tag-filter"),
    seller: el("seller-filter"), exportFavs: el("export-favs"), grid: el("grid")};
  vm.createContext(context);
  const app = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  const startup = app.match(/const userStore = [\s\S]*?const initialUserData = [^;]+;/)[0];
  context.userStore = vm.runInContext(startup + "\nuserStore;", context);
  beforeController?.(context, key => windowEvents.storage.forEach(fn => fn({key})));
  vm.runInContext(readFileSync(join(__dirname, "../../viewer/saved-work.js"), "utf8"), context);
  assert.equal(windowEvents.storage.length, 1);
  context.downloadWork = text => downloads.push(JSON.parse(text));
  return {context, state: context.state, store: context.userStore, el, downloads, window,
    storageEvent(key) { for (const callback of windowEvents.storage || []) callback({key}); }};
}
const album = id => ({id, seller: "one", title: `Album ${id}`, thumb: "", links: [],
  album_url: `https://one.x.yupoo.com/albums/${id}`, history: [{at: "2026-10-01", after: id}]});
function open(h, ids = ["100", "300"]) {
  h.state.albums = ids.map(album); h.state.filtered = [...h.state.albums]; h.context.openPreview(ids[0]);
}
function replace(h, trusted = true) {
  h.state.albums = [album("200"), album("300")]; h.state.filtered = [...h.state.albums];
  h.state.albumAliases = trusted ? {100: "200"} : {};
  h.context.refreshSavedState(false);
}

test("startup reuses the first scan unless another tab wrote before the controller loaded", () => {
  let scans = 0;
  function countReloads({userStore}) {
    const load = userStore.load;
    userStore.load = () => { scans++; return load(); };
  }
  harness(countReloads);
  assert.equal(scans, 0);
  const h = harness((context, notify) => {
    countReloads(context);
    const other = context.createUserStore(context.window);
    other.set("search", "Recent", {q: "recent"});
    notify("lamp.user.v1.search.Recent");
    other.setInherited("favorite", "100", true);
    notify("lamp.inherited.v1.favorite.100");
  });
  // Neither change should need a successful catalogue fetch to become visible.
  assert.equal(scans, 1);
  assert.equal(h.state.favorites.has("100"), true);
  assert.ok(h.el("saved-search").options.some(option => option.value === "Recent"));
  harness((context, notify) => { countReloads(context); notify(null); });
  assert.equal(scans, 2);
});

test("inherited storage events refresh saved state, retain open drafts and preserve explicit saves", () => {
  const h = harness(); open(h, ["200", "300"]);
  const other = h.context.createUserStore(h.window);
  other.set("note", "100", "Inherited in another tab");
  other.set("favorite", "100", true);
  assert.equal(h.context.inheritDuplicateWork(other, {100: "200"}), 2);
  h.el("preview-notes").value = "Open draft";
  h.storageEvent("lamp.inherited.v1.note.200");
  assert.equal(h.state.favorites.has("200"), true);
  assert.equal(h.el("preview-notes").value, "Open draft");
  h.el("album-preview").close(); h.context.openPreview("200");
  assert.equal(h.el("preview-notes").value, "Inherited in another tab");
  assert.equal(h.el("preview-title").textContent, "Album 200");
  h.el("preview-notes").value = "Explicit preview save";
  h.el("preview-form").fire("submit");
  h.storageEvent("lamp.inherited.v1.note.200");
  assert.equal(h.el("preview-notes").value, "Explicit preview save");
  assert.equal(other.get("note", "200"), "Explicit preview save");
  assert.equal(other.get("note", "100"), "Inherited in another tab");
});

test("clean replacement reconciles display, history, draft and storage target", () => {
  const h = harness(); h.store.set("note", "200", "Destination note"); open(h); replace(h);
  assert.equal(h.el("preview-title").textContent, "Album 200");
  assert.equal(h.el("preview-notes").value, "Destination note");
  h.el("preview-notes").value = "Edited 200"; h.el("preview-form").fire("submit");
  assert.equal(h.store.get("note", "200"), "Edited 200");
  assert.equal(h.store.get("note", "100"), undefined);
  assert.match(h.el("preview-history").children[0].textContent, /200/);
});

test("dirty replacement keeps the draft and blocks mixed-target actions", () => {
  const h = harness(); open(h); h.el("preview-notes").value = "Unsaved original"; replace(h);
  assert.equal(h.el("preview-title").textContent, "Album 100");
  assert.equal(h.el("preview-notes").value, "Unsaved original");
  h.el("preview-form").fire("submit"); h.el("preview-favourite").fire("click");
  h.el("preview-next").fire("click"); h.el("preview-similar").open = true; h.el("preview-similar").fire("toggle");
  assert.equal(h.store.get("note", "100"), undefined); assert.equal(h.store.get("note", "200"), undefined);
  assert.equal(h.store.get("favorite", "100"), undefined);
  assert.equal(h.el("preview-title").textContent, "Album 100");
  assert.equal(h.el("preview-notes").value, "Unsaved original");
});

test("navigation failure leaves the displayed save target unchanged", () => {
  const h = harness(); open(h); h.el("preview-next").fire("click"); replace(h, false);
  h.el("preview-prev").fire("click");
  assert.equal(h.el("preview-title").textContent, "Album 300");
  h.el("preview-notes").value = "For 300"; h.el("preview-form").fire("submit");
  assert.equal(h.store.get("note", "300"), "For 300"); assert.equal(h.store.get("note", "100"), undefined);
});

test("an untitled album keeps the preview heading, which names the dialog", () => {
  const h = harness(); open(h);
  for (const title of ["", "  "]) {
    h.el("album-preview").close(); h.state.albums[1].title = title; h.context.openPreview("300");
    assert.equal(h.el("preview-title").textContent, "Album preview");
  }
  h.el("preview-prev").fire("click");
  assert.equal(h.el("preview-title").textContent, "Album 100");
});

test("untrusted replacement is unresolved and exports original saved work", () => {
  const h = harness(); h.store.set("note", "100", "Saved original"); open(h); replace(h, false);
  h.el("preview-notes").value = "Draft"; h.el("preview-form").fire("submit");
  assert.equal(h.store.get("note", "100"), "Saved original");
  h.el("export-favs").fire("click");
  assert.equal(h.downloads[0].entries.find(e => e.kind === "note").value, "Saved original");
  assert.deepEqual(h.downloads[0].unresolved_ids, ["100"]);
});

test("transfer keeps explicit destination fields and stages only missing edited fields", () => {
  const h = harness(); h.store.set("note", "200", ""); open(h);
  h.el("preview-notes").value = "Original draft"; h.el("preview-tags").value = "Compare"; replace(h);
  h.el("preview-transfer").fire("click");
  assert.equal(h.el("preview-title").textContent, "Album 200");
  assert.equal(h.el("preview-notes").value, ""); assert.equal(h.el("preview-tags").value, "Compare");
  assert.equal(h.store.get("tags", "200"), undefined);
  h.el("preview-form").fire("submit");
  assert.deepEqual(h.store.get("tags", "200"), ["Compare"]); assert.equal(h.store.get("note", "200"), "");
});

test("failed save preserves unsaved fields and cross-tab values outside the edit", () => {
  const h = harness(); open(h); h.store.set("collection", "100", "Other tab");
  h.el("preview-notes").value = "Draft";
  const set = h.store.set; h.store.set = () => false; h.el("preview-form").fire("submit");
  assert.equal(h.el("preview-notes").value, "Draft");
  h.store.set = set; h.el("preview-form").fire("submit");
  assert.equal(h.store.get("note", "100"), "Draft"); assert.equal(h.store.get("collection", "100"), "Other tab");
});

test("filter options list in alphabetical order, not code-unit order", () => {
  const h = harness(); const select = h.el("collection-filter");
  h.context.selectOptions(select, ["Beta", "alpha", "gamma", "alpha"]);
  assert.deepEqual(select.options.slice(1).map(o => o.value), ["alpha", "Beta", "gamma"]);
});

test("the preview lists every listing of the item, cheapest first, with price and date", () => {
  const h = harness();
  const shown = {...album("300"), seller: "three", price: 120, date_published: "2026-11-01"};
  const cheaper = {...album("100"), seller: "one", price: 95, first_seen: "2026-10-02T09:00:00+11:00",
    gone_since: "2026-11-02T09:00:00+11:00"};
  const unpriced = {...album("200"), seller: "two", date_published: "2026-10-20"};
  h.state.listingCopies = new Map([["300", [unpriced, cheaper]]]); h.state.listingAliases = {100: "300", 200: "300"};
  h.state.albums = [shown]; h.state.filtered = [shown]; h.context.openPreview("300");
  assert.equal(h.el("preview-copies").hidden, false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 3 times, cheapest first:");
  assert.deepEqual(h.el("preview-copies").children.map(li => li.textContent), [
    "one · CNY 95 · first seen 2026-10-02 09:00:00+11:00 · no longer listed ",
    "three · CNY 120 · posted 2026-11-01 · shown here ",
    "two · Price unknown · posted 2026-10-20 "]);
  assert.deepEqual(h.el("preview-copies").children.map(li => li.children[0].href),
    ["100", "300", "200"].map(id => `https://one.x.yupoo.com/albums/${id}`));
  // A complete index names every listing of the item; one not loaded is
  // counted, not silently left out, and an open preview catches up as
  // shards arrive.
  h.el("album-preview").close(); h.state.listingAliases = {100: "300", 200: "300", 400: "300"};
  h.state.index = {selection_version: 1, sellers: [{}, {}, {}, {}]}; h.state.loadedSellers = 3; h.context.openPreview("300");
  assert.equal(h.el("preview-copies-note").textContent, "Listed 4 times; 1 still loading. Cheapest first:");
  assert.equal(h.el("preview-copies").children.length, 3);
  h.state.failedShards = ["five"]; h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 4 times; 1 still loading or could not be read. Cheapest first:");
  h.state.loadedSellers = 4; h.state.failedShards = ["four"]; h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 4 times; 1 could not be read. Cheapest first:");
  h.el("album-preview").close(); h.state.listingAliases = {400: "300"}; h.state.listingCopies = new Map();
  h.state.loadedSellers = 3; h.state.failedShards = []; h.context.openPreview("300");
  assert.equal(h.el("preview-copies").hidden, false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times; 1 still loading. Cheapest first:");
  assert.deepEqual(h.el("preview-copies").children.map(li => li.textContent), ["three · CNY 120 · posted 2026-11-01 · shown here "]);
  const later = {...album("400"), seller: "four", price: 80, date_published: "2026-10-05"};
  h.state.listingCopies = new Map([["300", [later]]]); h.state.loadedSellers = 4; h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times, cheapest first:");
  assert.deepEqual(h.el("preview-copies").children.map(li => li.textContent),
    ["four · CNY 80 · posted 2026-10-05 ", "three · CNY 120 · posted 2026-11-01 · shown here "]);
  // An older index names no listings, so with a seller unread the count
  // covers only the sellers read.
  h.state.index = {sellers: [{}, {}, {}, {}]};
  h.state.listingAliases = {}; h.state.failedShards = ["five"]; h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times in the sellers read, cheapest first:");
  h.state.index = {selection_version: 1, sellers: [{}, {}, {}, {}]}; h.state.listingAliases = {400: "300"};
  h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times, cheapest first:");
  h.state.failedShards = [];
  h.el("album-preview").close(); h.state.listingAliases = {}; h.state.listingCopies = new Map(); h.context.openPreview("300");
  assert.equal(h.el("preview-copies").hidden, true);
  assert.equal(h.el("preview-copies-note").hidden, true);
  assert.deepEqual(h.el("preview-copies").children, []);
});

// The index a scrape writes when it could not read a seller names only the
// listings of the sellers it read: rebuilt from that index as app.js does,
// the heading says its count covers the sellers read.
test("a partial index's heading counts only the sellers read", () => {
  const h = harness();
  const {publishedMs} = require("../../viewer/age.js");
  const source = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  vm.runInContext(source.match(/\nfunction rebuildAlbums\([\s\S]*?\n\}\n/)[0], h.context);
  const record = (id, seller, date) => {
    const a = {...album(id), seller, title: "Blue shirt", title_lc: "blue shirt", price: 90, date_published: date,
      links: [{url: "https://weidian.com/item.html?itemID=7"}]};
    a.dup_key = h.context.dupKey(a); a.published_ms = publishedMs(a);
    return a;
  };
  const older = record("100", "one", "2026-01-01"), shown = record("200", "two", "2026-02-01");
  h.state.index = {album_aliases: {100: "200"}, sellers: [{id: "one", album_ids: []},
    {id: "two", album_ids: ["200"]}, {id: "three", shard: "catalog/three.json"}]};
  Object.assign(h.state, {loadedSellers: 3, failedShards: ["three"], shardAlbums: new Map([["one", []], ["two", [shown]]]),
    unselectedAlbums: new Map([["one", [older]]])});
  h.context.rebuildAlbums(); h.state.filtered = [...h.state.albums]; h.context.openPreview("200");
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times in the sellers read, cheapest first:");
  assert.equal(h.el("preview-copies").children.length, 2);
  h.state.failedShards = ["one", "three"]; h.state.shardAlbums.delete("one"); h.state.unselectedAlbums.delete("one");
  h.context.rebuildAlbums(); h.context.refreshSavedState(false);
  assert.equal(h.el("preview-copies-note").textContent, "Listed 2 times in the sellers read; 1 could not be read. Cheapest first:");
});

test("toggleFavorite updates state and buttons in O(1) without scanning storage; favsOnly triggers applyFilters", () => {
  const source = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  const data = new Map();
  let keyCalls = 0;
  const store = require("../../viewer/user-store.js").createUserStore({
    localStorage: {
      get length() { return data.size; },
      key: i => { keyCalls++; return [...data.keys()][i] ?? null; },
      getItem: k => data.get(k) ?? null,
      setItem: (k, v) => data.set(k, v),
    },
  });
  const attrs = () => {
    const map = new Map();
    return {
      isConnected: true,
      id: "",
      textContent: "",
      getAttribute: k => map.get(k) ?? null,
      setAttribute: (k, v) => map.set(k, v),
    };
  };
  const cardBtn = attrs();
  const previewBtn = attrs();
  previewBtn.id = "preview-favourite";
  const previewEl = {open: true};
  const state = {favorites: new Set(), view: {filters: {favsOnly: false}}};
  let applied = 0, previewSynced = 0;
  const cardCache = new Map([["s1\u0000100", {querySelector: () => cardBtn}]]);
  const toggleFavorite = new Function(
    "userStore", "state", "favLabel", "cardCache", "setIfChanged", "document", "updatePreviewFavourite", "applyFilters",
    source.match(/\nfunction toggleFavorite\([\s\S]*?\n\}\n/)[0] + "\nreturn toggleFavorite;"
  )(
    store,
    state,
    v => v ? "Remove from favourites" : "Add to favourites",
    cardCache,
    (el, k, v) => { if (el.getAttribute(k) !== v) el.setAttribute(k, v); },
    {getElementById: id => id === "album-preview" ? previewEl : null},
    () => { previewSynced++; previewBtn.setAttribute("aria-pressed", String(state.favorites.has("100"))); },
    () => { applied++; }
  );

  // favsOnly = false: 0 full storage scans, no applyFilters(), updates clicked button + matching card + preview.
  keyCalls = 0;
  toggleFavorite("100", previewBtn);
  assert.equal(keyCalls, 0);
  assert.equal(applied, 0);
  assert.equal(previewSynced, 1);
  assert.equal(state.favorites.has("100"), true);
  assert.equal(previewBtn.getAttribute("aria-pressed"), "true");
  assert.equal(previewBtn.textContent, "Remove from favourites");
  assert.equal(cardBtn.getAttribute("aria-pressed"), "true");
  assert.equal(cardBtn.getAttribute("aria-label"), "Remove from favourites");

  // favsOnly = true: still 0 full storage scans, calls applyFilters().
  state.view.filters.favsOnly = true;
  toggleFavorite("100", cardBtn);
  assert.equal(keyCalls, 0);
  assert.equal(applied, 1);
  assert.equal(state.favorites.has("100"), false);
  assert.equal(cardBtn.getAttribute("aria-pressed"), "false");
  assert.equal(previewBtn.getAttribute("aria-pressed"), "false");
});

test("cross-tab storage events refresh saved state with a single storage scan when nothing new is copied", () => {
  const h = harness();
  h.store.set("favorite", "100", true);
  h.state.albumAliases = {100: "200"};
  assert.equal(h.context.inheritDuplicateWork(h.store, h.state.albumAliases), 1);
  let keyCalls = 0;
  const origKey = h.window.localStorage.key;
  h.window.localStorage.key = i => { keyCalls++; return origKey(i); };
  h.storageEvent("lamp.user.v1.favorite.300");
  assert.equal(keyCalls, h.window.localStorage.length);
});

test("cross-tab imports refresh immediately and once more with the latest saved values", () => {
  const h = harness(); open(h);
  h.el("preview-notes").value = "Open draft";
  const other = h.context.createUserStore(h.window);
  const timers = [];
  h.context.setTimeout = callback => timers.push(callback);
  let scans = 0;
  const load = h.store.load;
  h.store.load = () => { scans++; return load(); };
  h.storageEvent("unrelated");
  assert.equal(timers.length, 0);
  other.set("favorite", "100", true);
  h.storageEvent("lamp.user.v1.favorite.100");
  assert.equal(h.state.favorites.has("100"), true);
  for (let i = 0; i < 100; i++) {
    other.set("note", String(i), "Imported");
    h.storageEvent("lamp.user.v1.note." + i);
  }
  other.setInherited("favorite", "300", true);
  h.storageEvent("lamp.inherited.v1.favorite.300");
  h.store.set("favorite", "100", false);
  assert.equal(scans, 1);
  assert.equal(timers.length, 1);
  timers.shift()();
  assert.equal(scans, 2);
  assert.deepEqual([...h.state.favorites], ["300"]);
  assert.equal(h.el("preview-notes").value, "Open draft");
  other.set("favorite", "300", false);
  h.storageEvent("lamp.user.v1.favorite.300");
  assert.equal(h.state.favorites.size, 0);
  timers.shift()();
  assert.equal(scans, 3);
});
