// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");

const {
  SHORTLIST_STORAGE_KEY,
  SHORTLIST_LIMITS,
  safeHttpUrl,
  normalizeShortlistItem,
  normalizeShortlist,
  readShortlist,
  writeShortlist,
  toggleShortlistItem,
  updateShortlistItem,
  removeShortlistItem,
  inheritShortlistAliases,
  mergeShortlistBackup,
  primaryAgentUrl,
  shortlistToJson,
  escapeMarkdownCell,
  shortlistToMarkdown,
} = require("../../viewer/shortlist.js");
const { defaultFilters, anyFilterActive, serializeFilters, filtersFromURL, filtersToURL } =
  require("../../viewer/filters.js");
const { createViewState, selectCatalogue } = require("../../viewer/view-state.js");

function fakeHost(initial = {}, fail = false) {
  const data = { ...initial };
  return {
    data,
    localStorage: {
      getItem(k) {
        if (fail) throw new Error("storage disabled");
        return Object.prototype.hasOwnProperty.call(data, k) ? data[k] : null;
      },
      setItem(k, v) {
        if (fail) throw new Error("quota exceeded");
        data[k] = String(v);
      },
    },
  };
}

function blockedHost() {
  const host = {};
  Object.defineProperty(host, "localStorage", {
    get() {
      const err = new Error("Access is denied");
      err.name = "SecurityError";
      throw err;
    },
  });
  return host;
}

test("shortlist storage round-trips items with size, colour and note", () => {
  const host = fakeHost();
  let list = readShortlist(host);
  assert.equal(list.size, 0);

  const first = toggleShortlistItem(list, "100", {
    size: "  L  ",
    colour: "Navy",
    note: "Check sleeve length\nprefer heavy batch",
  }, "2026-11-24T08:00:00.000Z");
  assert.equal(first.added, true);
  list = first.shortlist;

  list = updateShortlistItem(list, "100", { size: "XL" }, "2026-11-24T09:00:00.000Z");
  assert.equal(list.get("100").size, "XL");
  assert.equal(list.get("100").colour, "Navy");
  assert.equal(list.get("100").added_at, "2026-11-24T08:00:00.000Z");

  assert.equal(writeShortlist(host, list), true);
  const reloaded = readShortlist(host);
  assert.deepEqual([...reloaded.values()], [{
    id: "100",
    size: "XL",
    colour: "Navy",
    note: "Check sleeve length\nprefer heavy batch",
    added_at: "2026-11-24T08:00:00.000Z",
  }]);

  const toggledOff = toggleShortlistItem(reloaded, "100");
  assert.equal(toggledOff.added, false);
  assert.equal(toggledOff.shortlist.size, 0);
});

test("shortlist storage handles blocked, failing and corrupt storage safely", () => {
  assert.equal(readShortlist(blockedHost()).size, 0);
  assert.equal(writeShortlist(blockedHost(), new Map()), false);
  assert.equal(readShortlist(fakeHost({}, true)).size, 0);
  assert.equal(writeShortlist(fakeHost({}, true), new Map()), false);
  assert.equal(readShortlist(fakeHost({ [SHORTLIST_STORAGE_KEY]: "{not-json" })).size, 0);
  assert.equal(readShortlist(fakeHost({ [SHORTLIST_STORAGE_KEY]: "42" })).size, 0);
});

test("shortlist normalisation trims control characters, caps lengths and deduplicates IDs", () => {
  const item = normalizeShortlistItem({
    id: " 200\u0000 ",
    size: "X".repeat(80),
    colour: "Blue\u0007",
    note: "Line 1\u0000\nLine 2",
    added_at: "2026-11-24",
  });
  assert.equal(item.id, "200");
  assert.equal(item.size.length, SHORTLIST_LIMITS.maxSize);
  assert.equal(item.colour, "Blue");
  assert.equal(item.note, "Line 1\nLine 2");

  const map = normalizeShortlist({
    version: 1,
    items: [
      { id: "100", size: "M", colour: "Black", note: "first" },
      { id: "100", size: "L", colour: "Grey", note: "duplicate" },
      { id: "" },
      null,
      { id: "200", size: 42 },
    ],
  });
  assert.deepEqual([...map.keys()], ["100", "200"]);
  assert.equal(map.get("100").size, "M");
  assert.equal(map.get("200").size, "");

  const removed = removeShortlistItem(map, "100");
  assert.deepEqual([...removed.keys()], ["200"]);
});

test("shortlistOnly filter integrates with filters.js and selectCatalogue including delisted albums", () => {
  const active = { ...defaultFilters(), shortlistOnly: true };
  assert.equal(anyFilterActive(active), true);
  assert.deepEqual(serializeFilters(active), { shortlistOnly: true });
  assert.deepEqual(filtersFromURL(filtersToURL(active)), active);

  const shortlist = new Map([["gone-1", { id: "gone-1", size: "L", colour: "", note: "", added_at: "" }]]);
  const albums = [
    { id: "live-1", seller: "one", title: "Live jacket", gone_since: "", published_ms: 2 },
    { id: "gone-1", seller: "one", title: "Gone hoodie", gone_since: "2026-11-20", published_ms: 1 },
  ];
  const catalogue = { albums, favorites: new Set(), shortlist, bannedKeys: new Set() };
  assert.deepEqual(selectCatalogue(createViewState(), catalogue).filtered.map(a => a.id), ["live-1"]);
  assert.deepEqual(
    selectCatalogue(createViewState({ shortlistOnly: true }), catalogue).filtered.map(a => a.id),
    ["gone-1"],
  );
});

test("primaryAgentUrl rebuilds for configured agent, falls back to direct agent links and rejects unsafe schemes", () => {
  const album = {
    id: "100",
    links: [
      { platform: "weidian", url: "https://weidian.com/item.html?itemID=7234567890" },
    ],
  };
  const rebuilt = primaryAgentUrl(album, "superbuy");
  assert.match(rebuilt, /^https:\/\/www\.superbuy\.com\//);
  assert.equal(primaryAgentUrl(album, ""), "");

  const directAgent = {
    id: "101",
    links: [
      { platform: "superbuy", url: "https://www.superbuy.com/en/page/buy/?url=https%3A%2F%2Fweidian.com%2Fitem.html%3FitemID%3D7234567890" },
    ],
  };
  assert.equal(primaryAgentUrl(directAgent, ""), directAgent.links[0].url);

  const unsafe = {
    id: "102",
    links: [{ platform: "weidian", url: "javascript:alert(1)" }],
  };
  assert.equal(primaryAgentUrl(unsafe, "superbuy"), "");
  assert.equal(safeHttpUrl("javascript:alert(1)"), "");
  assert.equal(safeHttpUrl("data:text/html,<h1>x</h1>"), "");
  assert.equal(safeHttpUrl("https://user:pass@shop.example/"), "");
  assert.equal(safeHttpUrl("https://user@shop.example/"), "");
  assert.equal(safeHttpUrl("http://:pass@shop.example/"), "");
  assert.equal(safeHttpUrl("https://example.com/a(1)"), "https://example.com/a(1)");
});

test("shortlistToJson and shortlistToMarkdown export structured data, escape hostile text and omit em dashes", () => {
  let list = new Map();
  list = updateShortlistItem(list, "100", {
    size: "L",
    colour: "Black | <script>alert(1)</script>",
    note: "Check [chest](javascript:alert(1))\nsecond line",
  }, "2026-11-24T08:00:00.000Z");
  list = updateShortlistItem(list, "999", { size: "43", colour: "White", note: "Unloaded" }, "2026-11-24T08:01:00.000Z");

  const albumsById = new Map([
    ["100", {
      id: "100",
      seller: "seller_a",
      title: "Heavy | Hoodie [v2]",
      price: 250,
      album_url: "https://seller_a.x.yupoo.com/albums/100(test)",
      links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7234567890" }],
    }],
  ]);
  const prefs = { agent: "superbuy", lookups: false, currency: "AUD", rate: "0.21" };

  const json = JSON.parse(shortlistToJson(list, albumsById, prefs, "2026-11-24T08:05:00.000Z"));
  assert.equal(json.format, "diogeneslamp-shortlist");
  assert.equal(json.version, 1);
  assert.equal(json.count, 2);
  assert.equal(json.priced_count, 1);
  assert.equal(json.total_cny, 250);
  assert.equal(json.agent, "superbuy");
  assert.equal(json.items[0].loaded, true);
  assert.match(json.items[0].agent_url, /^https:\/\/www\.superbuy\.com\//);
  assert.equal(json.items[1].loaded, false);
  assert.equal(json.items[1].price_cny, null);

  const md = shortlistToMarkdown(list, albumsById, prefs);
  assert.match(md, /^# DiogenesLamp Shortlist \(2 items, est\. ¥250/);
  assert.match(md, /\| Item \| Seller \| Price \| Size \| Colour \| Note \| Links \|/);
  assert.match(md, /Heavy \\\| Hoodie \\\[v2\\\]/);
  assert.match(md, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
  assert.match(md, /Check \\\[chest\\\]\(javascript:alert\(1\)\) second line/);
  assert.match(md, /\[Yupoo\]\(https:\/\/seller_a\.x\.yupoo\.com\/albums\/100%28test%29\)/);
  assert.match(md, /\[Agent\]\(https:\/\/www\.superbuy\.com\//);
  assert.match(md, /Album 999 \(not loaded\)/);
  assert.equal(md.includes("\u2014"), false, "Markdown export must not contain em dashes");
  assert.equal(escapeMarkdownCell("a|b\nc"), "a\\|b c");

  const emptyMd = shortlistToMarkdown(new Map(), albumsById, prefs);
  assert.match(emptyMd, /No items shortlisted\./);
});

function createSavedWorkHarness({
  albums = [],
  albumAliases = {},
  shortlist = new Map(),
  viewFilters = {},
  prefs = { agent: "superbuy" },
  onApplyFilters = null,
  onSavedDataError = () => {},
} = {}) {
  class Element {
    constructor(tag = "div") {
      this.tagName = tag.toUpperCase();
      this.value = "";
      this.textContent = "";
      this.hidden = false;
      this.open = false;
      this.disabled = false;
      this.checked = false;
      this.isConnected = true;
      this.children = [];
      this.events = {};
      this.attrs = {};
      this.options = [{ value: "", cloneNode() { return this; } }];
    }
    addEventListener(name, cb) { (this.events[name] ||= []).push(cb); }
    fire(name, extra = {}) {
      for (const cb of this.events[name] || []) {
        cb({ target: this, currentTarget: this, preventDefault() {}, ...extra });
      }
    }
    setAttribute(k, v) { this.attrs[k] = String(v); }
    removeAttribute(k) { delete this.attrs[k]; }
    appendChild(child) { this.children.push(child); return child; }
    append(...children) { this.children.push(...children); }
    replaceChildren(...children) { this.children = children; }
    add(option) { this.options.push(option); }
    querySelector() { return this; }
    closest() { return null; }
    contains() { return false; }
    focus() { this.focused = true; }
    showModal() { this.open = true; }
    close() { this.open = false; this.fire("close"); }
  }

  const elements = new Map();
  const data = new Map();
  const downloads = [];
  const copied = [];
  const windowEvents = {};
  const el = id => {
    if (!elements.has(id)) elements.set(id, new Element());
    return elements.get(id);
  };
  const win = {
    localStorage: {
      get length() { return data.size; },
      key: i => [...data.keys()][i] ?? null,
      getItem: k => data.get(k) ?? null,
      setItem: (k, v) => data.set(k, String(v)),
    },
    addEventListener(name, cb) { (windowEvents[name] ||= []).push(cb); },
    confirm: () => true,
    scrollTo() {},
  };

  const context = {
    window: win,
    navigator: { clipboard: { async writeText(text) { copied.push(text); } } },
    HTMLElement: Element,
    document: {
      activeElement: null,
      getElementById: el,
      createElement: tag => new Element(tag),
      body: { classList: { add() {}, remove() {} } },
    },
    location: { href: "http://localhost/", search: "" },
    history: { pushState() {}, replaceState() {} },
    URL,
    Blob,
    setTimeout,
    console,
    Option: class { constructor(text, value) { this.text = text; this.value = value; } },
    applyFilters() {
      if (onApplyFilters) onApplyFilters(context);
    },
    renderGrid() {},
    thumbVersion: () => "1",
    favLabel: v => v ? "Remove favourite" : "Add favourite",
    toggleFavorite(id) { context.userStore.set("favorite", id, !context.userStore.get("favorite", id)); },
    toggleShortlist(id) {
      const next = context.toggleShortlistItem(context.state.shortlist, id);
      context.writeShortlist(win, next.shortlist);
      context.state.shortlist = next.shortlist;
      context.syncShortlistUI();
    },
    updateShortlistCount() {},
    syncAllShortlistCards() {},
    moveCursor(at) { context.cursor = at; },
    savedDataError: onSavedDataError,
  };

  for (const name of ["user-store", "discovery", "dedup", "filters", "prefs", "agents", "catalogue", "kinds", "view-state", "shortlist", "shortcuts"]) {
    Object.assign(context, require(`../../viewer/${name}.js`));
  }
  context.userStore = context.createUserStore(win);
  context.state = {
    albums,
    filtered: [...albums],
    albumAliases,
    listingAliases: {},
    favorites: new Set(),
    shortlist,
    view: context.createViewState(viewFilters),
    prefs: context.normalizePrefs(prefs),
    index: { sellers: [] },
    loadedSellers: 0,
    failedShards: [],
    listingCopies: new Map(),
    bannedKeys: new Set(),
  };
  context.els = {
    collection: el("collection-filter"),
    tag: el("tag-filter"),
    seller: el("seller-filter"),
    shortlistOnly: el("shortlist-only"),
    search: el("search"),
    exportFavs: el("export-favs"),
    grid: el("grid"),
  };

  vm.createContext(context);
  vm.runInContext(readFileSync(join(__dirname, "../../viewer/saved-work.js"), "utf8"), context);
  context.downloadWork = (text, name, type) => downloads.push({ text, name, type });
  return {
    context,
    el,
    win,
    downloads,
    copied,
    fireStorage(key) {
      for (const cb of windowEvents.storage || []) cb({ key });
    },
  };
}

test("shortlist controller renders safely with textContent, exports JSON/Markdown and syncs across storage events", async () => {
  const { context, el, win, downloads, copied, fireStorage } = createSavedWorkHarness({
    albums: [{
      id: "100",
      seller: "one",
      title: "<img src=x onerror=alert(1)> Wool Coat",
      price: 420,
      thumb: "",
      album_url: "https://one.x.yupoo.com/albums/100",
      links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7234567890" }],
      history: [],
    }],
  });

  // Open preview, add to shortlist, and save size/colour/note
  context.openPreview("100");
  assert.equal(el("preview-shortlist-fields").hidden, true);
  el("preview-shortlist").fire("click");
  assert.equal(context.state.shortlist.has("100"), true);
  assert.equal(el("preview-shortlist-fields").hidden, false);

  el("preview-shortlist-size").value = "L";
  el("preview-shortlist-colour").value = "Charcoal";
  el("preview-shortlist-note").value = "<script>alert(1)</script>";
  el("preview-shortlist-save").fire("click");
  assert.equal(context.state.shortlist.get("100").note, "<script>alert(1)</script>");

  // Open shortlist dialog and verify DOM uses textContent (no innerHTML property written)
  el("shortlist-toggle").fire("click");
  assert.equal(el("shortlist-dialog").open, true);
  assert.equal(el("shortlist-list").children.length, 1);
  const row = el("shortlist-list").children[0];
  assert.equal(row.innerHTML, undefined);
  assert.equal(row.children[0].children[0].textContent, "<img src=x onerror=alert(1)> Wool Coat");

  // Export JSON and Markdown + copy to clipboard
  el("shortlist-export-json").fire("click");
  el("shortlist-export-md").fire("click");
  assert.equal(downloads.length, 2);
  assert.equal(downloads[0].name, "diogenes-shortlist.json");
  assert.equal(JSON.parse(downloads[0].text).items[0].colour, "Charcoal");
  assert.equal(downloads[1].name, "diogenes-shortlist.md");
  assert.match(downloads[1].text, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);

  el("shortlist-copy-md").fire("click");
  el("shortlist-copy-json").fire("click");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(copied.length, 2);
  assert.match(copied[0], /^# DiogenesLamp Shortlist/);
  assert.equal(JSON.parse(copied[1]).count, 1);

  // Filter grid to shortlist
  el("shortlist-filter-btn").fire("click");
  assert.equal(context.state.view.filters.shortlistOnly, true);
  assert.equal(el("shortlist-dialog").open, false);

  // Cross-tab storage sync updates state.shortlist
  const external = context.updateShortlistItem(new Map(), "100", { size: "M", colour: "Tan", note: "From tab 2" });
  context.writeShortlist(win, external);
  fireStorage(SHORTLIST_STORAGE_KEY);
  assert.equal(context.state.shortlist.get("100").size, "M");
  assert.equal(context.state.shortlist.get("100").colour, "Tan");
});

test("toggleShortlistItem reports full at capacity without mutating or mimicking removal", () => {
  const fullMap = new Map();
  for (let i = 1; i <= SHORTLIST_LIMITS.maxItems; i += 1) {
    fullMap.set(String(i), { id: String(i), size: "", colour: "", note: "", added_at: "" });
  }
  const blocked = toggleShortlistItem(fullMap, "99999");
  assert.equal(blocked.added, false);
  assert.equal(blocked.full, true);
  assert.equal(blocked.shortlist.size, SHORTLIST_LIMITS.maxItems);
  assert.equal(blocked.shortlist.has("99999"), false);

  // Removing an existing entry when at capacity still succeeds cleanly.
  const removed = toggleShortlistItem(fullMap, "1");
  assert.equal(removed.added, false);
  assert.equal(removed.full, false);
  assert.equal(removed.shortlist.size, SHORTLIST_LIMITS.maxItems - 1);
  assert.equal(removed.shortlist.has("1"), false);
});

test("app.js toggleShortlist reports capacity limit without writing storage or announcing removal", () => {
  const appSource = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  const match = appSource.match(/\nfunction toggleShortlist\([\s\S]*?\n\}/);
  assert.ok(match, "app.js no longer declares toggleShortlist");

  const fullMap = new Map();
  for (let i = 1; i <= SHORTLIST_LIMITS.maxItems; i += 1) {
    fullMap.set(String(i), { id: String(i), size: "", colour: "", note: "", added_at: "" });
  }
  let writes = 0;
  const statuses = [];
  const context = {
    SHORTLIST_LIMITS,
    toggleShortlistItem,
    window: {},
    state: { shortlist: fullMap, albums: [], view: { filters: { shortlistOnly: false } } },
    writeShortlist() { writes += 1; return true; },
    savedDataError() { throw new Error("unexpected savedDataError"); },
    updateShortlistCount() {},
    syncAllShortlistCards() {},
    applyFilters() {},
    syncShortlistUI() {},
    shortlistLabel: v => v ? "Remove from shortlist" : "Add to shortlist",
    actionStatus(msg) { statuses.push(msg); },
  };
  vm.createContext(context);
  vm.runInContext(match[0], context);

  assert.equal(context.toggleShortlist("99999"), false);
  assert.equal(writes, 0);
  assert.equal(context.state.shortlist.size, SHORTLIST_LIMITS.maxItems);
  assert.equal(statuses.length, 1);
  assert.match(statuses[0], /Shortlist is full/);
  assert.doesNotMatch(statuses[0], /Removed from shortlist/);
});

test("aliased shortlist entries resolve chains, cycles, filters, backup/restore and modal status", async () => {
  // 1. inheritShortlistAliases resolves chains and moves only into an absent target:
  // the highest older ID moves, the others and explicit canonical entries stay, and
  // cycles are left alone, so no saved field is dropped.
  let list = new Map();
  list = updateShortlistItem(list, "100", { size: "M", colour: "Navy", note: "Earlier" }, "2026-11-20T00:00:00Z");
  list = updateShortlistItem(list, "150", { size: "L", colour: "Black", note: "Later" }, "2026-11-21T00:00:00Z");
  list = updateShortlistItem(list, "500", { size: "42", colour: "White", note: "Unchanged" }, "2026-11-22T00:00:00Z");
  const inherited = inheritShortlistAliases(list, { 100: "200", 150: "200", 200: "250" });
  assert.equal(inherited.changed, true);
  assert.deepEqual([...inherited.shortlist.keys()], ["100", "250", "500"]);
  assert.equal(inherited.shortlist.get("250").note, "Later");
  assert.deepEqual(
    [inherited.shortlist.get("100").size, inherited.shortlist.get("100").colour, inherited.shortlist.get("100").note],
    ["M", "Navy", "Earlier"],
  );
  assert.equal(inheritShortlistAliases(inherited.shortlist, { 100: "200", 200: "250" }).changed, false);
  // 2 listings merged into one target: the other's size, colour and note survive.
  let pair = updateShortlistItem(new Map(), "100", { size: "S", colour: "Red", note: "Earlier" });
  pair = updateShortlistItem(pair, "150", { size: "L", colour: "", note: "Later" });
  const paired = inheritShortlistAliases(pair, { 100: "200", 150: "200" }).shortlist;
  assert.equal(paired.get("200").note, "Later");
  assert.equal(paired.get("100").colour, "Red");
  // Removing the canonical album also drops the older entries that resolve to it,
  // or the next refresh would move one back in.
  const siblings = new Map([
    ["200", { id: "200", size: "", colour: "", note: "Canonical", added_at: "" }],
    ["100", { id: "100", size: "", colour: "", note: "Old copy", added_at: "" }],
    ["300", { id: "300", size: "", colour: "", note: "Other", added_at: "" }],
  ]);
  assert.deepEqual([...toggleShortlistItem(siblings, "200", undefined, undefined, { 100: "200" }).shortlist.keys()], ["300"]);
  assert.deepEqual([...removeShortlistItem(siblings, "200", { 100: "200" }).keys()], ["300"]);
  assert.deepEqual([...removeShortlistItem(siblings, "100", { 100: "200" }).keys()], ["200", "300"]);

  const explicitWins = inheritShortlistAliases(
    updateShortlistItem(list, "250", { size: "XL", colour: "Grey", note: "Explicit" }),
    { 100: "200", 150: "200", 200: "250" },
  );
  assert.equal(explicitWins.changed, false);
  assert.equal(explicitWins.shortlist.get("250").note, "Explicit");
  assert.deepEqual([...explicitWins.shortlist.keys()].sort(), ["100", "150", "250", "500"]);

  // Cycle guard: entries on or leading into a cycle stay untouched.
  const loneCycle = new Map([["100", { id: "100", size: "M", colour: "", note: "Lone", added_at: "" }]]);
  const loneRes = inheritShortlistAliases(loneCycle, { 100: "200", 200: "100" });
  assert.equal(loneRes.changed, false);
  assert.deepEqual([...loneRes.shortlist.keys()], ["100"]);

  let multiCycle = updateShortlistItem(new Map(), "50", { size: "S", colour: "", note: "Stem" });
  multiCycle = updateShortlistItem(multiCycle, "100", { size: "M", colour: "", note: "Mid" });
  multiCycle = updateShortlistItem(multiCycle, "200", { size: "L", colour: "", note: "Top" });
  const cycleRes = inheritShortlistAliases(multiCycle, { 50: "100", 100: "200", 200: "100" });
  assert.equal(cycleRes.changed, false);
  assert.deepEqual([...cycleRes.shortlist.keys()], ["50", "100", "200"]);

  // Prototype keys on aliases object are ignored via Object.hasOwn.
  const protoList = new Map([["toString", { id: "toString", size: "", colour: "", note: "", added_at: "" }]]);
  assert.equal(inheritShortlistAliases(protoList, {}).changed, false);

  // 2. selectCatalogue shortlistOnly matches canonical album through alias chains.
  const aliasedShortlist = new Map([["100", { id: "100", size: "L", colour: "", note: "", added_at: "" }]]);
  const catalogue = {
    albums: [
      { id: "200", seller: "one", title: "Canonical Coat", published_ms: 2 },
      { id: "300", seller: "one", title: "Other Tee", published_ms: 1 },
    ],
    favorites: new Set(),
    shortlist: aliasedShortlist,
    albumAliases: { 100: "150", 150: "200" },
    bannedKeys: new Set(),
  };
  assert.deepEqual(
    selectCatalogue(createViewState({ shortlistOnly: true }), catalogue).filtered.map(a => a.id),
    ["200"],
  );

  // 3. mergeShortlistBackup resolves aliases before counting additions or consuming capacity.
  const canonicalExisting = new Map([["200", { id: "200", size: "XL", colour: "", note: "Existing", added_at: "" }]]);
  const merged = mergeShortlistBackup(
    canonicalExisting,
    {
      version: 1,
      items: [
        { id: "100", size: "S", colour: "Red", note: "Aliased duplicate" },
        { id: "300", size: "M", colour: "Blue", note: "Restored" },
      ],
    },
    { 100: "200" },
  );
  assert.equal(merged.added, 1);
  assert.deepEqual([...merged.shortlist.keys()], ["200", "300"]);
  assert.equal(merged.shortlist.get("200").note, "Existing");
  assert.equal(merged.shortlist.get("300").note, "Restored");

  // 4. Controller integration via shared harness: aliased row opens preview without filter reset,
  // cross-tab storage events inherit aliases, backup/restore resolves aliases, modal status is visible.
  let applyCount = 0;
  const canonical = {
    id: "200",
    seller: "one",
    title: "Canonical Wool Jacket",
    price: 300,
    thumb: "",
    album_url: "https://one.x.yupoo.com/albums/200",
    links: [],
    history: [],
    published_ms: 2000,
  };
  const { context, el, win, downloads, fireStorage } = createSavedWorkHarness({
    albums: [canonical],
    albumAliases: { 100: "200" },
    shortlist: new Map([["100", { id: "100", size: "L", colour: "Black", note: "Aliased", added_at: "2026-11-24T00:00:00Z" }]]),
    viewFilters: { search: "jacket" },
    prefs: {},
    onApplyFilters(ctx) {
      applyCount += 1;
      ctx.state.filtered = ctx.selectCatalogue(ctx.state.view, ctx.state).filtered;
    },
    onSavedDataError(msg) { throw new Error(msg); },
  });

  // Initial refreshSavedState inherited 100 -> 200 cleanly.
  assert.equal(context.state.shortlist.has("200"), true);
  assert.equal(context.state.shortlist.has("100"), false);

  // Cross-tab storage event writing aliased ID 100 inherits it to canonical 200.
  const crossTab = context.updateShortlistItem(new Map(), "100", { size: "M", colour: "Olive", note: "From tab 2" });
  context.writeShortlist(win, crossTab);
  fireStorage(SHORTLIST_STORAGE_KEY);
  assert.equal(context.state.shortlist.has("200"), true);
  assert.equal(context.state.shortlist.has("100"), false);
  assert.equal(context.state.shortlist.get("200").note, "From tab 2");
  // ...in memory only: writing it back would let 2 tabs with opposite alias maps
  // rewrite each other's shortlist on every storage event.
  assert.deepEqual([...readShortlist(win).keys()], ["100"]);

  // Clicking an unmigrated aliased shortlist row opens canonical 200 without resetting filters.
  context.state.shortlist = new Map([["100", { id: "100", size: "L", colour: "Black", note: "Aliased", added_at: "" }]]);
  el("shortlist-toggle").fire("click");
  const titleBtn = el("shortlist-list").children[0].children[0].children[0];
  const beforeApply = applyCount;
  titleBtn.fire("click");
  assert.equal(applyCount, beforeApply, "clicking visible aliased shortlist item must not reset filters");
  assert.equal(el("album-preview").open, true);
  assert.equal(el("preview-title").textContent, "Canonical Wool Jacket");

  // Modal status renders inside #preview-action-status while preview is open, then clears on close.
  context.actionStatus("Choose a shopping agent under Links and prices to open purchase links with 'a'.");
  assert.equal(el("preview-action-status").hidden, false);
  assert.match(el("preview-action-status").textContent, /Choose a shopping agent/);
  assert.equal(el("action-status").hidden, true);
  el("album-preview").close();
  assert.equal(el("preview-action-status").hidden, true);

  // Backup includes shortlist and resolves aliased metadata; restore deduplicates aliased IDs.
  el("export-favs").fire("click");
  assert.equal(downloads.length, 1);
  const backupObj = JSON.parse(downloads[0].text);
  assert.equal(backupObj.shortlist.items.length, 1);
  assert.equal(backupObj.shortlist.items[0].id, "100");
  assert.deepEqual(backupObj.unresolved_ids, []);
  assert.equal(backupObj.albums[0].id, "200");

  // Importing backup when canonical 200 already exists adds 0 shortlist items.
  context.state.shortlist = new Map([["200", { id: "200", size: "XL", colour: "Grey", note: "Keep", added_at: "" }]]);
  const importInput = el("import-backup");
  importInput.files = [{ size: downloads[0].text.length, async text() { return downloads[0].text; } }];
  importInput.fire("change");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(context.state.shortlist.get("200").note, "Keep");
  assert.match(el("action-status").textContent, /^Imported 0 saved fields\./);

  // Importing backup into empty shortlist restores 100 as canonical 200.
  context.state.shortlist = new Map();
  importInput.files = [{ size: downloads[0].text.length, async text() { return downloads[0].text; } }];
  importInput.fire("change");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(context.state.shortlist.has("200"), true);
  assert.equal(context.state.shortlist.get("200").note, "Aliased");
  assert.match(el("action-status").textContent, /1 shortlist items/);
});

test("a card is shortlisted when an older aliased entry resolves to it, and its toggle removes that entry", () => {
  const { shortlistHolds, shortlistIds } = require("../../viewer/shortlist.js");
  const aliases = { 100: "150", 150: "200", 300: "400", 400: "300" };
  const older = new Map([["100", { id: "100", size: "L", colour: "", note: "Old ID", added_at: "" }]]);
  assert.equal(shortlistHolds(older, "200", aliases), true);
  assert.equal(shortlistHolds(older, "100", aliases), true);
  assert.equal(shortlistHolds(older, "200", null), false);
  assert.equal(shortlistHolds(older, "999", aliases), false);
  // A cycle stays as it is, so it is not read as held by another ID.
  const cycled = new Map([["300", { id: "300", size: "", colour: "", note: "", added_at: "" }]]);
  assert.equal(shortlistHolds(cycled, "400", aliases), false);
  const held = shortlistIds(older, aliases);
  assert.deepEqual([...held].sort(), ["100", "200"]);
  assert.deepEqual([...shortlistIds(cycled, aliases)], ["300"]);
  assert.deepEqual([...shortlistIds(older, null)], ["100"]);

  // Pressing the canonical card removes the older entry instead of adding a second one.
  const toggled = toggleShortlistItem(older, "200", undefined, undefined, aliases);
  assert.equal(toggled.added, false);
  assert.equal(toggled.full, false);
  assert.deepEqual([...toggled.shortlist.keys()], []);

  // The card's button reads the same state.
  const appSource = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  const match = appSource.match(/\nfunction syncCardShortlist\([\s\S]*?\n\}/);
  assert.ok(match, "app.js no longer declares syncCardShortlist");
  const attrs = {};
  const button = { getAttribute: k => attrs[k] ?? null, setAttribute(k, v) { attrs[k] = String(v); } };
  const context = {
    setIfChanged(target, k, v) { target.setAttribute(k, v); },
    shortlistLabel: v => v ? "Remove from shortlist" : "Add to shortlist",
  };
  vm.createContext(context);
  vm.runInContext(match[0], context);
  const card = { querySelector: () => button };
  context.syncCardShortlist(card, held.has("200"));
  assert.equal(attrs["aria-pressed"], "true");
  assert.equal(attrs["aria-label"], "Remove from shortlist");
  context.syncCardShortlist(card, held.has("999"));
  assert.equal(attrs["aria-pressed"], "false");
  assert.equal(attrs["aria-label"], "Add to shortlist");
});

test("refreshing cached cards walks shortlist keys independently of the card count", () => {
  const source = readFileSync(join(__dirname, "../../viewer/app.js"), "utf8");
  const { shortlistHolds, shortlistIds } = require("../../viewer/shortlist.js");
  let walks = 0;
  class CountedMap extends Map {
    keys() { walks++; return super.keys(); }
  }
  const shortlist = new CountedMap([["100", {}]]);
  const cardCache = new Map();
  for (let i = 200; i < 232; i++) {
    const attributes = {};
    const button = { attributes };
    cardCache.set("shop\u0000" + i, { querySelector: () => button });
  }
  const context = vm.createContext({
    shortlistHolds, shortlistIds, state: { shortlist, albumAliases: { 100: "200" } }, cardCache,
    setIfChanged(button, key, value) { button.attributes[key] = value; },
  });
  for (const name of ["shortlistLabel", "syncCardShortlist", "syncAllShortlistCards"]) {
    const match = source.match(new RegExp("\\nfunction " + name + "\\([\\s\\S]*?\\n\\}"));
    assert.ok(match, name);
    vm.runInContext(match[0], context);
  }
  context.syncAllShortlistCards();
  assert.equal(cardCache.get("shop\u0000200").querySelector().attributes["aria-pressed"], "true");
  assert.equal(cardCache.get("shop\u0000201").querySelector().attributes["aria-pressed"], "false");
  assert.ok(walks <= 2, `shortlist keys traversed ${walks} times for ${cardCache.size} cards`);
});

test("a backup merged at the 5,000 cap reports how many items it skipped, and the import says so", async () => {
  const full = new Map();
  for (let i = 1; i < SHORTLIST_LIMITS.maxItems; i += 1) {
    full.set(String(i), { id: String(i), size: "", colour: "", note: "", added_at: "" });
  }
  const items = [{ id: "90001" }, { id: "90002" }, { id: "90003" }, { id: "1" }];
  const merged = mergeShortlistBackup(full, { version: 1, items });
  assert.equal(merged.added, 1);
  assert.equal(merged.skipped, 2);
  assert.equal(mergeShortlistBackup(new Map(), { version: 1, items }).skipped, 0);
  assert.equal(mergeShortlistBackup(full, null).skipped, 0);

  const { context, el } = createSavedWorkHarness({ shortlist: full });
  const text = JSON.stringify({ format: "diogeneslamp", version: 1, entries: [], albums: [], shortlist: { version: 1, items } });
  const input = el("import-backup");
  input.files = [{ size: text.length, async text() { return text; } }];
  input.fire("change");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(context.state.shortlist.size, SHORTLIST_LIMITS.maxItems);
  assert.match(el("action-status").textContent, /2 shortlist items were not added: the shortlist is full \(5,000 items\)/);

  // A shortlist that cannot be saved after the saved fields were imported says both.
  const errors = [];
  const failing = createSavedWorkHarness({ onSavedDataError: msg => errors.push(msg) });
  failing.context.writeShortlist = () => false;
  const failInput = failing.el("import-backup");
  failInput.files = [{ size: text.length, async text() { return text; } }];
  failInput.fire("change");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(errors.length, 1);
  assert.match(errors[0], /^Imported 0 saved fields, but the shortlist could not be saved/);
});

test("a photo is sent to lamp serve, its matches are tagged and shown, and a refusal says why", async () => {
  const album = id => ({ id, seller: "one", title: `Album ${id}`, thumb: "", album_url: `https://one.x.yupoo.com/albums/${id}`, links: [], history: [] });
  const errors = [];
  const { context, el } = createSavedWorkHarness({ albums: [album("11"), album("12")], onSavedDataError: msg => errors.push(msg) });
  const sent = [];
  let reply = { ok: true, async json() { return { matches: [{ id: "99", distance: 0 }, { id: "12", distance: 3 }] }; } };
  context.fetch = async (url, init) => { sent.push({ url, init }); return reply; };
  const input = el("find-photo");
  const choose = async file => {
    input.files = [file];
    input.value = "C:\\fakepath\\" + file.name;
    input.fire("change");
    await new Promise(resolve => setImmediate(resolve));
  };
  const shoe = { name: "shoe.v2.png", type: "image/png", size: 5 };

  await choose(shoe);
  assert.deepEqual(sent.map(s => [s.url, s.init.method, s.init.headers["Content-Type"], s.init.body]),
    [["/find-photo", "POST", "image/png", shoe]]);
  assert.deepEqual(context.userStore.get("tags", "12"), ["photo:shoe.v2"]);
  assert.ok(!context.userStore.get("tags", "11"));
  assert.equal(el("tag-filter").value, "photo:shoe.v2");
  assert.equal(el("action-status").textContent, "1 loaded album has a cover like the photo; 1 tagged photo:shoe.v2. Closest: Album 12 (3/64 differences). A similar cover can be a different item.");
  assert.equal(input.value, "");

  for (let i = 0; i < 20; i++) context.userStore.set("tags", "11", [...(context.userStore.get("tags", "11") || []), `t${i}`]);
  reply = { ok: true, async json() { return { matches: [{ id: "11", distance: 8 }] }; } };
  await choose({ ...shoe, name: "boot.jpg", type: "image/jpeg" });
  assert.equal(el("action-status").textContent, "1 loaded album has a cover like the photo; 0 tagged photo:boot, 1 not: they already carry 20 tags. Closest: Album 11 (8/64 differences). A similar cover can be a different item.");
  assert.equal(el("tag-filter").value, "photo:shoe.v2");
  reply = { ok: true, async json() { return { matches: [] }; } };
  await choose({ ...shoe, type: "image/webp" });
  assert.equal(el("action-status").textContent, "No loaded album has a cover like the photo.");
  assert.equal(sent.length, 3);

  reply = { ok: false, status: 400, statusText: "cannot fingerprint the image: it is a blank or single-colour picture" };
  await choose(shoe);
  reply = { ok: false, status: 403, statusText: "" };
  await choose(shoe);
  context.fetch = async () => { throw new TypeError("Failed to fetch"); };
  await choose(shoe);
  await choose({ ...shoe, type: "image/gif" });
  await choose({ ...shoe, size: 8 * 1024 * 1024 + 1 });
  input.files = [];
  input.fire("change");
  assert.deepEqual(errors, [
    "Photo search failed: cannot fingerprint the image: it is a blank or single-colour picture.",
    "Photo search failed: 403.",
    "Photo search needs the viewer opened by lamp serve.",
    "Choose a JPEG, PNG or WebP photo.",
    "The photo exceeds 8 MiB.",
  ]);
  assert.equal(sent.length, 5);
});

test("a photo search shows it is running, keeps only the latest photo's reply and refuses a reply that is not a report", async () => {
  const album = id => ({ id, seller: "one", title: `Album ${id}`, thumb: "", album_url: `https://one.x.yupoo.com/albums/${id}`, links: [], history: [] });
  const errors = [];
  const { context, el } = createSavedWorkHarness({ albums: [album("11"), { ...album("12"), title: " " }], onSavedDataError: msg => errors.push(msg) });
  const report = ids => ({ ok: true, async json() { return { matches: ids.map(id => ({ id, distance: id === "12" ? 1 : 5 })) }; } });
  const pending = [];
  const shown = [];
  context.fetch = (url, init) => {
    shown.push(el("action-status").textContent);
    return new Promise(resolve => pending.push(resolve));
  };
  const input = el("find-photo");
  const choose = name => {
    input.files = [{ name, type: "image/png", size: 5 }];
    input.fire("change");
  };
  const settle = () => new Promise(resolve => setImmediate(resolve));

  choose("a.png");
  choose("b.png");
  await settle();
  assert.deepEqual(shown, ["Searching for covers like the photo.", "Searching for covers like the photo."]);
  pending[1](report(["11", "12"]));
  await settle();
  pending[0](report(["12"]));
  await settle();
  assert.equal(el("tag-filter").value, "photo:b");
  assert.equal(el("action-status").textContent, "2 loaded albums have a cover like the photo; 2 tagged photo:b. Closest: Album 12 (1/64 differences), then 5/64. A similar cover can be a different item.");
  assert.deepEqual(context.userStore.get("tags", "12"), ["photo:b"]);

  choose("c.png");
  choose("d.png");
  await settle();
  pending[3]({ ok: true, async json() { throw new SyntaxError("Unexpected token '<'"); } });
  pending[2]({ ok: false, status: 500, statusText: "cannot read the catalogue" });
  await settle();
  choose("e.png");
  await settle();
  pending[4]({ ok: true, async json() { return {}; } });
  await settle();
  assert.deepEqual(errors, [
    "Photo search needs the viewer opened by lamp serve.",
    "Photo search needs the viewer opened by lamp serve.",
  ]);
  assert.equal(el("tag-filter").value, "photo:b");
});

test("a failed photo search leaves no running status, an older reply keeps the newer file's name and a new search clears the old error", async () => {
  const album = id => ({ id, seller: "one", title: `Album ${id}`, thumb: "", album_url: `https://one.x.yupoo.com/albums/${id}`, links: [], history: [] });
  let note = null;
  const { context, el, win } = createSavedWorkHarness({
    albums: [album("11")],
    onSavedDataError: msg => { note.textContent = msg; note.hidden = false; },
  });
  note = el("persistence-note");
  note.hidden = true;
  const pending = [];
  context.fetch = () => new Promise(resolve => pending.push(resolve));
  const input = el("find-photo");
  const choose = name => {
    input.files = [{ name, type: "image/png", size: 5 }];
    input.value = "C:\\fakepath\\" + name;
    input.fire("change");
  };
  const settle = () => new Promise(resolve => setImmediate(resolve));

  choose("blank.png");
  await settle();
  pending[0]({ ok: false, status: 400, statusText: "cannot fingerprint the image: it is a blank or single-colour picture" });
  await settle();
  assert.equal(note.textContent, "Photo search failed: cannot fingerprint the image: it is a blank or single-colour picture.");
  assert.equal(el("action-status").textContent, "");

  choose("a.png");
  choose("b.png");
  await settle();
  pending[1]({ ok: false, status: 500, statusText: "cannot read the catalogue" });
  await settle();
  assert.equal(input.value, "C:\\fakepath\\b.png");
  assert.equal(el("action-status").textContent, "Searching for covers like the photo.");
  pending[2]({ ok: true, async json() { return { matches: [{ id: "11", distance: 0 }] }; } });
  await settle();
  assert.equal(input.value, "");
  assert.equal(note.hidden, true);
  assert.equal(el("action-status").textContent, "1 loaded album has a cover like the photo; 1 tagged photo:b. Closest: Album 11 (0/64 differences). A similar cover can be a different item.");

  // Another action's warning stays, even one with the text a photo search's storage failure shows.
  note.textContent = "Shortlist could not be saved. Browser storage may be full or blocked.";
  note.hidden = false;
  choose("c.png");
  await settle();
  assert.equal(note.hidden, false);
  pending[3]({ ok: true, async json() { return { matches: [] }; } });
  await settle();
  const setItem = win.localStorage.setItem;
  win.localStorage.setItem = () => { throw new Error("QuotaExceededError"); };
  choose("d.png");
  await settle();
  pending[4]({ ok: true, async json() { return { matches: [{ id: "11", distance: 0 }] }; } });
  await settle();
  win.localStorage.setItem = setItem;
  assert.equal(note.textContent, "Storage write failed.");
  note.hidden = false;
  choose("e.png");
  await settle();
  assert.equal(note.hidden, false);
  pending[5]({ ok: true, async json() { return { matches: [] }; } });
  await settle();

  // A refusal before the search starts leaves another action's status alone.
  el("action-status").textContent = "Imported 2 rows.";
  input.files = [{ name: "f.gif", type: "image/gif", size: 5 }];
  input.fire("change");
  await settle();
  assert.equal(el("action-status").textContent, "Imported 2 rows.");
  assert.equal(note.textContent, "Choose a JPEG, PNG or WebP photo.");
});
