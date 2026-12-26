// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const path = require("node:path");

const { normTitle, titleWeight, itemKeys, dupKey, better, bannedTitleKeys,
        registerTitleKeys, collapseDups } =
  require(path.join(__dirname, "..", "..", "viewer", "dedup.js"));

function album(overrides) {
  return {
    id: "1", seller: "s", title: "", links: [],
    updated_at: "2026-08-17T21:00:00+10:00", dup_key: null,
    ...overrides,
  };
}

test("normTitle folds fullwidth, case, punctuation; keeps CJK", () => {
  assert.equal(normTitle("￥450【标准】Model One 样品"), "450标准modelone样品");
  assert.equal(normTitle("  Item-XY!! "), "itemxy");
  assert.equal(normTitle("Ｉｔｅｍ ＸＹ"), "itemxy");
  assert.equal(normTitle(""), "");
  assert.equal(normTitle(null), "");
});

test("itemKeys extracts item ids, ignores shop links", () => {
  assert.deepEqual(
    itemKeys([{ platform: "weidian", url: "https://weidian.com/item.html?itemID=783" }]),
    new Set(["weidian:783"]));
  assert.deepEqual(
    itemKeys([{ platform: "taobao", url: "https://item.taobao.com/item.htm?id=42" }]),
    new Set(["taobao:42"]));
  // shop link (userid only) and bare homepage carry no item identity
  assert.deepEqual(
    itemKeys([{ platform: "weidian", url: "https://weidian.com/?userid=99" },
              { platform: "taobao", url: "https://shop.taobao.com/" }]),
    new Set());
  // shortlinks identify items by path token
  assert.deepEqual(
    itemKeys([{ platform: "other", url: "https://m.tb.cn/h.ABC123" }]),
    new Set(["url:m.tb.cn/h.ABC123"]));
});

test("itemKeys survives fragments and malformed link entries", () => {
  // a stray '#detail' swallowed from album text must not split the key
  assert.deepEqual(
    itemKeys([{ platform: "taobao", url: "https://item.taobao.com/item.htm?id=695#detail" }]),
    new Set(["taobao:695"]));
  // missing/null/non-string urls and unparseable urls are skipped, never thrown
  assert.deepEqual(
    itemKeys([{ platform: "weidian" }, null, { platform: "taobao", url: 42 },
              { platform: "taobao", url: "http://" },
              { platform: "weidian", url: "https://weidian.com/item.html?itemID=7" }]),
    new Set(["weidian:7"]));
});

test("dupKey: single item link wins over title", () => {
  const a = album({
    title: "totally different title",
    links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7" }],
  });
  const b = album({
    title: "another name entirely",
    links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7" }],
  });
  assert.equal(dupKey(a), "i:weidian:7");
  assert.equal(dupKey(a), dupKey(b));
});

test("dupKey: multi-item catalogs and link-less albums fall back to title", () => {
  const catalog = album({
    title: "Summer Batch 12",
    links: [
      { platform: "weidian", url: "https://weidian.com/item.html?itemID=1" },
      { platform: "weidian", url: "https://weidian.com/item.html?itemID=2" },
    ],
  });
  assert.equal(dupKey(catalog), "t:s:summerbatch12");
  assert.equal(dupKey(album({ title: "Summer Batch 12" })), "t:s:summerbatch12");
  assert.equal(dupKey(album({ title: "" })), null);
  assert.equal(dupKey(album({ title: "!!!" })), null);
});

test("dupKey: title keys embed the seller, so titles never match cross-seller", () => {
  const a = album({ seller: "a", title: "Long Product Name ss26 brown" });
  const b = album({ seller: "b", title: "Long Product Name ss26 brown" });
  assert.notEqual(dupKey(a), dupKey(b));
  // item links still match across sellers
  const link = [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7" }];
  assert.equal(dupKey(album({ seller: "a", links: link })),
               dupKey(album({ seller: "b", links: link })));
});

test("dupKey: generic short titles never group; CJK weighs double", () => {
  // dozens of distinct products can share a title like "hat" - must not group
  assert.equal(dupKey(album({ title: "hat" })), null);
  assert.equal(dupKey(album({ title: "Item XY" })), null);
  assert.equal(titleWeight("hat"), 3);
  assert.equal(titleWeight(normTitle("样品4.0标准款")), 12);
  assert.equal(dupKey(album({ title: "样品4.0标准款" })), "t:s:样品40标准款");
});

test("better: more links, then newer updated_at, else keep incumbent", () => {
  const few = album({ links: [] });
  const many = album({
    links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=1" }],
  });
  assert.equal(better(many, few), true);
  assert.equal(better(few, many), false);
  const older = album({ updated_at: "2026-08-01T00:00:00+10:00" });
  const newer = album({ updated_at: "2026-08-17T00:00:00+10:00" });
  assert.equal(better(newer, older), true);
  assert.equal(better(older, newer), false);
  assert.equal(better(album({}), album({})), false);
});

test("title groups: same-seller re-posts collapse, category labels never do", () => {
  const key = "t:a:longproductnamess26brown";
  // a seller posting the same title twice = re-post -> collapses
  const repost = [
    album({ id: "1", seller: "a", dup_key: key }),
    album({ id: "2", seller: "a", dup_key: key }),
  ];
  const { out, counts } = collapseDups(repost);
  assert.equal(out.length, 1);
  assert.equal(counts.get(key), 2);
  // 3+ same-title albums from one seller = category label -> banned
  const catalogish = [
    album({ id: "1", seller: "a", dup_key: key }),
    album({ id: "2", seller: "a", dup_key: key }),
    album({ id: "3", seller: "a", dup_key: key }),
  ];
  assert.deepEqual(bannedTitleKeys(catalogish), new Set([key]));
  assert.equal(collapseDups(catalogish).out.length, 3);
  // item-link keys group across sellers and ignore every title rule
  const itemDups = [
    album({ id: "1", seller: "a", dup_key: "i:weidian:7" }),
    album({ id: "2", seller: "b", dup_key: "i:weidian:7" }),
    album({ id: "3", seller: "a", dup_key: "i:weidian:7" }),
  ];
  assert.equal(collapseDups(itemDups).out.length, 1);
});

test("registerTitleKeys folds batches to the same bans as a full recompute", () => {
  const key = "t:a:autumnjacketcollectionvol1";
  const corpus = [
    album({ id: "1", seller: "a", dup_key: key }),
    album({ id: "2", seller: "a", dup_key: key }),
    album({ id: "3", seller: "a", dup_key: key }),
    album({ id: "4", seller: "b", dup_key: "t:b:someotherspecificproduct" }),
    album({ id: "5", seller: "b", dup_key: null }),
    album({ id: "6", seller: "b", dup_key: "i:weidian:7" }),
  ];
  const counts = new Map();
  const banned = new Set();
  // stream in 2 uneven batches, as concurrent shard loads would
  registerTitleKeys(corpus.slice(0, 2), counts, banned);
  assert.equal(banned.size, 0);
  registerTitleKeys(corpus.slice(2), counts, banned);
  assert.deepEqual(banned, bannedTitleKeys(corpus));
  assert.equal(counts.get(key), 3);
});

test("collapseDups honors a corpus-global banned set over a filtered subset", () => {
  const key = "t:a:autumnjacketcollectionvol1";
  const corpus = [
    album({ id: "1", seller: "a", dup_key: key }),
    album({ id: "2", seller: "a", dup_key: key }),
    album({ id: "3", seller: "a", dup_key: key }),
  ];
  const banned = bannedTitleKeys(corpus);
  // a filtered view (for example, favourites) showing only 2 of the 3: without the
  // global set the pair would collapse and hide a distinct product
  const subset = corpus.slice(0, 2);
  assert.equal(collapseDups(subset, banned).out.length, 2);
  // the local default (subset-scoped) would wrongly collapse - the app
  // must always pass the corpus-global set
  assert.equal(collapseDups(subset).out.length, 1);
});

test("collapseDups keeps first position, swaps in better member, counts", () => {
  const k = "i:weidian:7";
  const a = album({ id: "a", dup_key: k, links: [] });
  const b = album({ id: "b", dup_key: k,
    links: [{ platform: "weidian", url: "https://weidian.com/item.html?itemID=7" }] });
  const solo = album({ id: "solo", dup_key: "t:other" });
  const nokey = album({ id: "nokey", dup_key: null });
  const { out, counts } = collapseDups([a, solo, b, nokey]);
  assert.deepEqual(out.map((x) => x.id), ["b", "solo", "nokey"]);
  assert.equal(counts.get(k), 2);
  assert.equal(counts.get("t:other"), 1);
});

test("marketplace identity comes from the validated host, never the stored label", () => {
  const { marketplaceItem, marketplaceUrl } = require(path.join(__dirname, "..", "..", "viewer", "dedup.js"));
  // a record cannot claim a weidian identity with a link elsewhere
  assert.deepEqual(itemKeys([{ platform: "weidian", url: "https://evil.example/?id=456" }]), new Set());
  assert.deepEqual(itemKeys([{ platform: "weidian", url: "https://item.taobao.com/item.htm?id=456" }]),
    new Set(["taobao:456"]));
  // desktop and mobile 1688 offers are one item; the id lives in the path
  assert.deepEqual(itemKeys([
    { platform: "1688", url: "https://detail.1688.com/offer/691234567890.html?spm=x" },
    { platform: "1688", url: "https://m.1688.com/offer/691234567890.html" }]),
    new Set(["1688:691234567890"]));
  // conflicting repeated ids name nothing
  assert.deepEqual(itemKeys([{ platform: "taobao", url: "https://item.taobao.com/item.htm?id=1&id=2" }]), new Set());
  // ids stay strings beyond the safe-integer range
  assert.deepEqual(marketplaceItem("https://weidian.com/item.html?itemID=98765432109876543210"),
    { platform: "weidian", id: "98765432109876543210" });
  assert.equal(marketplaceItem("https://weidian.com/item.html?itemID=abc"), null);
  assert.equal(marketplaceUrl({ platform: "1688", id: "5" }), "https://detail.1688.com/offer/5.html");
  // the same numeric id on two marketplaces is two items, so no single identity
  assert.equal(dupKey(album({ links: [
    { platform: "taobao", url: "https://item.taobao.com/item.htm?id=5" },
    { platform: "weidian", url: "https://weidian.com/item.html?itemID=5" }] })), null);
});

test("fast-path URL parsing, fastNfkc and dupKey match reference URL/NFKC rules on edge inputs", () => {
  const {fastNfkc, marketplaceItem, SHORTLINK_HOSTS} = require(path.join(__dirname, "..", "..", "viewer", "dedup.js"));
  const refItem = raw => {
    if (typeof raw !== "string") return null;
    let url;
    try { url = new URL(raw); } catch { return null; }
    const h = url.hostname.toLowerCase();
    const isHost = base => h === base || h.endsWith("." + base);
    const platform = isHost("taobao.com") ? "taobao" : isHost("tmall.com") ? "tmall"
      : isHost("weidian.com") ? "weidian" : isHost("1688.com") ? "1688" : null;
    if (!platform) return null;
    const ids = new Set();
    for (const [k, v] of url.searchParams) {
      const kl = k.toLowerCase();
      if (v && (kl === "id" || kl === "itemid")) ids.add(v);
    }
    if (platform === "1688") {
      const offer = /^\/offer\/([0-9]+)\.html$/.exec(url.pathname)?.[1];
      if (offer) ids.add(offer);
    }
    if (ids.size !== 1) return null;
    const id = ids.values().next().value;
    return /^[0-9]{1,24}$/.test(id) ? {platform, id} : null;
  };
  const refKeys = raw => {
    const out = new Set();
    const item = refItem(raw);
    if (item) { out.add(`${item.platform}:${item.id}`); return out; }
    try {
      const url = new URL(raw);
      if (SHORTLINK_HOSTS.includes(url.hostname) && url.pathname.length > 1) out.add(`url:${url.hostname}${url.pathname}`);
    } catch { /* ignore */ }
    return out;
  };
  for (const url of [
    "https://item.taobao.com/item.htm?id=123456",
    "https://item.taobao.com/item.htm?id=123456&spm=a21n57",
    "https://item.taobao.com/item.htm?id=123456&id=123456",
    "https://item.taobao.com/item.htm?id=123456&id=654321",
    "https://item.taobao.com/item.htm?id=123456&%69d=654321",
    "https://ITEM.TAOBAO.COM/item.htm?id=123456",
    "https://user:pass@item.taobao.com/item.htm?id=123456",
    "https://weidian.com/item.html?itemID=7652831688&wfr=c",
    "https://weidian.com/item.html?itemID=7652831688&id=123",
    "https://detail.1688.com/offer/691234567890.html",
    "https://detail.1688.com/offer/691234567890.html?id=123",
    "https://detail.1688.com/offer/1234567890123456789012345.html",
    "https://m.tb.cn/h.ABC123?sm=xyz#frag",
    "https://m.tb.cn/h.abc/def",
    "https://m.tb.cn/h.abc/../def",
    "https://m.tb.cn/h.abc%20def",
    "https://m.tb.cn/.",
    "https://m.tb.cn/..",
    "https://m.tb.cn//h.abc",
    "https://k.youshop10.com/AbCd1234",
    "https://evil-taobao.com/item.htm?id=123",
  ]) {
    assert.deepEqual(marketplaceItem(url), refItem(url), url);
    assert.deepEqual(itemKeys([{url}]), refKeys(url), url);
  }
  for (const s of ["Plain ASCII 123!", "ＡＢＣ", "￥450", "ﬁle", "e\u0301clair", "重磅卫衣"]) {
    assert.equal(fastNfkc(s), s.normalize("NFKC"), s);
    assert.equal(normTitle(s), s.normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ""), s);
  }
  const single = album({links: [{url: "https://item.taobao.com/item.htm?id=42"}]});
  assert.equal(dupKey(single, itemKeys(single.links)), dupKey(single));
});

test("newestListings handles >15-digit IDs, leading zeros, timezone offsets, invalid dates and cached published_ms", () => {
  const {newestListings} = require(path.join(__dirname, "..", "..", "viewer", "dedup.js"));
  const {publishedMs} = require(path.join(__dirname, "..", "..", "viewer", "age.js"));
  const rows = [
    {id: "999999999999999999999998", seller: "a", dup_key: "i:weidian:1", links: [], date_published: "2026-10-07T01:00:00+12:00"},
    {id: "999999999999999999999999", seller: "b", dup_key: "i:weidian:1", links: [], date_published: "2026-10-07T01:00:00+12:00"},
    {id: "9007199254740991", seller: "a", dup_key: "i:weidian:2", links: [], date_published: "2026-05-01"},
    {id: "9007199254740992", seller: "b", dup_key: "i:weidian:2", links: [], date_published: "2026-05-01"},
    {id: "0000000000000001", seller: "a", dup_key: "i:weidian:3", links: [], date_published: "2026-02-31"},
    {id: "2", seller: "b", dup_key: "i:weidian:3", links: [], date_published: "0000-01-01"},
    {id: "100", seller: "a", dup_key: "i:weidian:4", links: [], date_published: "", published_ms: publishedMs({id: "100"})},
    {id: "200", seller: "b", dup_key: "i:weidian:4", links: [], date_published: "", published_ms: publishedMs({id: "200"})},
    {id: "abc", seller: "a", dup_key: "i:weidian:5", links: [], date_published: ""},
    {id: "10", seller: "b", dup_key: "i:weidian:5", links: [], date_published: ""},
  ];
  const res = newestListings(rows);
  assert.deepEqual(res.albums.map(a => a.id), ["999999999999999999999999", "9007199254740992", "2", "200", "abc"]);
  assert.deepEqual(res.aliases, {
    "999999999999999999999998": "999999999999999999999999",
    "9007199254740991": "9007199254740992",
    "0000000000000001": "2",
    "100": "200",
    "10": "abc",
  });
});

test("dupKey stays safe when passed directly to Array.prototype.map", () => {
  const rows = [
    album({ id: "1", seller: "one", links: [{ url: "https://weidian.com/item.html?itemID=7" }] }),
    album({ id: "2", seller: "one", links: [{ url: "https://item.taobao.com/item.htm?id=42" }] }),
    album({ id: "3", seller: "one", title: "Long Product Name ss26 brown", links: [] }),
    album({ id: "4", seller: "one", title: null, links: [] }),
  ];
  assert.deepEqual(rows.map(dupKey), [
    "i:weidian:7",
    "i:taobao:42",
    "t:one:longproductnamess26brown",
    null,
  ]);
});
