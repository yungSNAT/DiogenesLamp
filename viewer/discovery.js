// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

"use strict";

/** @typedef {{id: string, title?: string, title_lc?: string, seller?: string,
 * description?: string, description_lc?: string,
 * links?: import("./dedup.js").PurchaseLink[], search_ids?: string[],
 * search_keys?: string[], gloss?: readonly string[], traits?: readonly string[]}} SearchAlbum */
const SEARCH_DEDUP = typeof module !== "undefined" ? require("./dedup.js")
  : { fastNfkc, itemKeys, marketplaceItem, SHORTLINK_HOSTS };
const SEARCH_AGENTS = typeof module !== "undefined" ? require("./agents.js")
  : { unwrapAgentLink, agentLink, agentFor };
const SEARCH_WORDS = typeof module !== "undefined" ? require("./kinds.js") : { searchTerms, readWords };

/** @param {SearchAlbum} album @param {Set<string>} [precomputedKeys] */
function prepareAlbumSearch(album, precomputedKeys) {
  const keys = precomputedKeys instanceof Set ? [...precomputedKeys] : [...SEARCH_DEDUP.itemKeys(album.links || [])];
  album.title_lc = SEARCH_DEDUP.fastNfkc(album.title || "").toLowerCase();
  ({ gloss: album.gloss, traits: album.traits } = SEARCH_WORDS.readWords(album.title_lc));
  album.description_lc = SEARCH_DEDUP.fastNfkc(album.description || "").toLowerCase();
  album.search_keys = keys;
  album.search_ids = [album.id, ...keys.filter(key => !key.startsWith("url:"))
    .map(key => key.slice(key.indexOf(":") + 1))];
}

// The dedup key a pasted or spreadsheet URL resolves to: an agent link is
// unwrapped first, a marketplace item keys on its platform and id, a
// shortlink on its path. Anything else, including a shop link, is "".
/** @param {string} raw */
function keyForUrl(raw) {
  const unwrapped = SEARCH_AGENTS.unwrapAgentLink(raw);
  const item = SEARCH_DEDUP.marketplaceItem(unwrapped || raw);
  if (item) return `${item.platform}:${item.id}`;
  try {
    const url = new URL(raw);
    if (SEARCH_DEDUP.SHORTLINK_HOSTS.includes(url.hostname) && url.pathname.length > 1) {
      return `url:${url.hostname}${url.pathname}`;
    }
  } catch { /* not a URL */ }
  return "";
}

// Album text carries purchase links without a scheme and the scraper reads
// them; a pasted copy of one gets its scheme back here, but only when the
// host is one the catalogue keys on, so ordinary words with a dot stay a
// text search. Throws like new URL() for anything else.
/** @param {string} text */
function pastedUrl(text) {
  try { return new URL(text); } catch { /* try a scheme-less known host */ }
  if (!/^[a-z0-9.-]+\.[a-z]{2,}(?:[/?]|$)/i.test(text)) throw new TypeError("not a URL");
  const url = new URL("https://" + text);
  const host = url.hostname.toLowerCase();
  const known = host === "yupoo.com" || host.endsWith(".yupoo.com") ||
    SEARCH_DEDUP.SHORTLINK_HOSTS.includes(host) || SEARCH_AGENTS.agentFor(host) !== null ||
    SEARCH_DEDUP.marketplaceItem(url.href) !== null;
  if (!known) throw new TypeError("not a known host");
  return url;
}

/** @param {string} query */
function compileCatalogueSearch(query) {
  const text = SEARCH_DEDUP.fastNfkc(query.trim());
  let exactId = /^\d+$/.test(text) ? text : "";
  let exactKey = "";
  let isUrl = false;
  try {
    const url = pastedUrl(text);
    isUrl = true;
    const host = url.hostname.toLowerCase();
    if (host.endsWith(".yupoo.com") || host === "yupoo.com") {
      exactId = /^\/albums\/(\d+)\/?$/.exec(url.pathname)?.[1] || "";
    } else {
      exactKey = keyForUrl(url.href);
    }
  } catch { /* Ordinary text search. */ }
  // A term also finds a title whose Chinese words kinds.js reads as it.
  const terms = SEARCH_WORDS.searchTerms(text);
  // A number is an item ID, unless the operator's aliases list it as a
  // seller code; then it is also searched as one, after the ID.
  const numberIsCode = !isUrl && exactId !== "" && terms.some(term => term.words.length > 0);
  /** @param {string} within @param {readonly string[]} gloss */
  const hasEveryTerm = (within, gloss) => terms.every(term =>
    term.literals.every(literal => within.includes(literal)) || term.words.some(word => gloss.includes(word)));
  /** @param {SearchAlbum} album */
  function reason(album) {
    if (!text) return "";
    if (exactKey) return album.search_keys?.includes(exactKey) ? "Purchase link" : null;
    if (exactId && (album.search_ids || [album.id]).includes(exactId)) return "Exact item ID";
    if (exactId && !numberIsCode) return null;
    if (isUrl) return null;
    const title = album.title_lc || SEARCH_DEDUP.fastNfkc(album.title || "").toLowerCase();
    const seller = SEARCH_DEDUP.fastNfkc(album.seller || "").toLowerCase();
    const gloss = album.gloss ?? SEARCH_WORDS.readWords(title).gloss;
    if (hasEveryTerm(title, gloss)) return "Title";
    if (hasEveryTerm(title + " " + seller, gloss)) return "Title or seller";
    const description = album.description_lc ?? SEARCH_DEDUP.fastNfkc(album.description || "").toLowerCase();
    if (description && hasEveryTerm(title + "\n" + description, gloss)) return "Description";
    return null;
  }
  /** @param {SearchAlbum} album */
  const matches = album => reason(album) !== null;
  return { reason, matches };
}

/** @param {unknown} value */
function csvCell(value) {
  let text = String(value ?? "");
  if (/^[\s]*[=+@\uFF1D\uFF0B\uFF20\uFF0D-]/.test(text) || /^[\t\r\n]/.test(text)) text = "'" + text;
  return '"' + text.replace(/"/g, '""') + '"';
}

// The chosen agent's link for each of an album's marketplace items, in
// link order; empty when no agent is chosen or no item has a template.
/** @param {Record<string, any>} album @param {string} agentId @returns {string[]} */
function albumAgentLinks(album, agentId) {
  if (!agentId) return [];
  return (album.links || [])
    .map(/** @param {{url?: unknown}} link */ link =>
      SEARCH_AGENTS.agentLink(agentId, SEARCH_DEDUP.marketplaceItem(link?.url)))
    .filter(Boolean);
}

/** @param {Record<string, any>[]} albums @param {string} status @param {string} [agentId] */
function catalogueCsv(albums, status, agentId = "") {
  const rows = [["seller","album_id","title","currency","price","details_checked","album_url",
    "purchase_links","export_status","description","kind","agent_links"]];
  for (const a of albums) rows.push([a.seller,a.id,a.title,"CNY",a.price || "",a.updated_at || "",
    a.album_url,(a.links || []).map(/** @param {{url: string}} link */ link => link.url).join(" "),status,
    a.description || "", a.kind || "", albumAgentLinks(a, agentId).join(" ")]);
  return "\uFEFF" + rows.map(row => row.map(csvCell).join(",")).join("\r\n") + "\r\n";
}

// The delimiter a sheet uses: comma, semicolon or tab, whichever occurs
// most in the first record, counted outside quoted cells so a quoted
// "a,b,c" cannot pass a semicolon sheet off as a comma one.
/** @param {string} body */
function detectDelimiter(body) {
  const counts = { ",": 0, ";": 0, "\t": 0 };
  let quoted = false;
  for (let i = 0; i < body.length; i++) {
    const ch = body[i];
    if (quoted) { if (ch === '"') quoted = body[i + 1] === '"' ? (i++, true) : false; }
    else if (ch === '"') quoted = true;
    else if (ch === "\n" || ch === "\r") break;
    else if (ch in counts) counts[/** @type {keyof typeof counts} */ (ch)] += 1;
  }
  return /** @type {(keyof typeof counts)[]} */ ([",", ";", "\t"])
    .reduce((best, candidate) => counts[candidate] > counts[best] ? candidate : best, ",");
}

// Split delimited text into rows of cells: RFC 4180 quoting, CRLF or LF,
// an optional BOM, and the delimiter read from the first record. A
// community spreadsheet export is the input, so nothing about its columns
// is assumed.
/** @param {string} text @returns {string[][]} */
function parseDelimited(text) {
  const body = text.replace(/^\uFEFF/, "");
  const delimiter = detectDelimiter(body);
  /** @type {string[][]} */
  const rows = [];
  /** @type {string[]} */
  let row = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < body.length; i++) {
    const ch = body[i];
    if (quoted) {
      if (ch === '"') {
        if (body[i + 1] === '"') { cell += '"'; i++; } else quoted = false;
      } else cell += ch;
    } else if (ch === '"' && cell === "") quoted = true;
    else if (ch === delimiter) { row.push(cell); cell = ""; }
    else if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && body[i + 1] === "\n") i++;
      row.push(cell); rows.push(row); row = []; cell = "";
    } else cell += ch;
  }
  if (cell !== "" || row.length) { row.push(cell); rows.push(row); }
  return rows;
}

// A candidate starts at a URL boundary and its host ends at one, so a
// lookalike such as evil-taobao.com never yields its suffix as a match.
const SHEET_URL = /(?<![a-z0-9.@-])(?:https?:\/\/)?(?:[a-z0-9-]+\.)*(?:taobao\.com|tmall\.com|weidian\.com|1688\.com|m\.tb\.cn|k\.youshop10\.com|[a-z0-9-]+buy\.com|cnfans\.com|joyagoo\.com|sugargoo\.com)(?!\.?[a-z0-9-]|@)(?:\/[^\s"'<>]*|\?[^\s"'<>]*)?/gi;

/**
 * Every purchasable item a spreadsheet names, keyed the way albums are:
 * each cell is scanned for marketplace, shortlink and agent URLs, agent
 * links are unwrapped, and the keys come back with the row and URL
 * counts so the operator can see how much of the sheet was usable.
 * @param {string} text
 * @param {number} [maxRows]
 */
function sheetItemKeys(text, maxRows = 100000) {
  const rows = parseDelimited(text);
  if (rows.length > maxRows) throw new Error(`The spreadsheet has more than ${maxRows} rows.`);
  const keys = new Set();
  let urls = 0;
  for (const row of rows) {
    for (const cell of row) {
      for (const match of cell.matchAll(SHEET_URL)) {
        urls++;
        const raw = /^https?:\/\//i.test(match[0]) ? match[0] : "https://" + match[0];
        const key = keyForUrl(raw.replace(/(?<![.,;:!?)\]}>])[.,;:!?)\]}>]+$/, ""));
        if (key) keys.add(key);
      }
    }
  }
  return { keys, rows: rows.length, urls };
}

/**
 * The albums whose item keys a sheet names, and every named key that was
 * found: an album with two links in the sheet counts once, both keys count.
 * @template {{id: string, search_keys?: string[]}} T
 * @param {T[]} albums @param {Set<string>} keys
 */
function matchSheet(albums, keys) {
  const found = new Set();
  /** @type {T[]} */
  const matched = [];
  for (const album of albums) {
    const hits = (album.search_keys || []).filter(key => keys.has(key));
    if (!hits.length) continue;
    matched.push(album);
    for (const key of hits) found.add(key);
  }
  return { matched, found };
}

/** @param {number} value */
function bitCount(value) {
  value -= (value >>> 1) & 0x55555555;
  value = (value & 0x33333333) + ((value >>> 2) & 0x33333333);
  return (((value + (value >>> 4)) & 0x0f0f0f0f) * 0x01010101) >>> 24;
}

const VALID_HASH_RE = /^[0-9a-f]{16}$/;
const UNIFORM_HASH_RE = /^(0{16}|f{16})$/;
const COVER_SCAN_LIMIT = 100000;
const COVER_MAX_DISTANCE = 8;

/** @param {string | undefined} h */
const isValidCoverHash = h =>
  typeof h === "string" && VALID_HASH_RE.test(h) && !UNIFORM_HASH_RE.test(h);

/**
 * Partition all 64 bits of (hi, lo) into 9 disjoint bands (8x7-bit + 1x8-bit).
 * By the pigeonhole principle, any pair with Hamming distance <= 8 must agree
 * on at least one band (0 false negatives).
 * @param {number} hi @param {number} lo @param {number[]} out
 */
function hashBands(hi, lo, out) {
  out[0] = lo & 0x7f;
  out[1] = (lo >>> 7) & 0x7f;
  out[2] = (lo >>> 14) & 0x7f;
  out[3] = (lo >>> 21) & 0x7f;
  out[4] = ((lo >>> 28) | ((hi & 0x7) << 4)) & 0x7f;
  out[5] = (hi >>> 3) & 0x7f;
  out[6] = (hi >>> 10) & 0x7f;
  out[7] = (hi >>> 17) & 0x7f;
  out[8] = (hi >>> 24) & 0xff;
}

/**
 * @typedef {{
 *   length: number,
 *   his: Uint32Array,
 *   los: Uint32Array,
 *   bands: Map<number, number[]>[],
 *   seen: Uint32Array,
 *   stamp: number,
 * }} CoverIndex
 */
/** @type {WeakMap<readonly unknown[], CoverIndex>} */
const coverIndexCache = new WeakMap();

/**
 * @template {{id: string, cover_hash?: string}} T
 * @param {T[]} albums
 * @returns {CoverIndex}
 */
function getCoverIndex(albums) {
  const len = Math.min(albums.length, COVER_SCAN_LIMIT);
  const cached = coverIndexCache.get(albums);
  if (cached && cached.length === len) return cached;
  const his = new Uint32Array(len);
  const los = new Uint32Array(len);
  /** @type {Map<number, number[]>[]} */
  const bands = Array.from({ length: 9 }, () => new Map());
  const keys = new Array(9);
  for (let i = 0; i < len; i++) {
    const h = albums[i].cover_hash;
    if (!isValidCoverHash(h)) continue;
    const hash = /** @type {string} */ (h);
    const hi = Number.parseInt(hash.slice(0, 8), 16) >>> 0;
    const lo = Number.parseInt(hash.slice(8), 16) >>> 0;
    his[i] = hi;
    los[i] = lo;
    hashBands(hi, lo, keys);
    for (let b = 0; b < 9; b++) {
      const map = bands[b];
      const key = keys[b];
      const bucket = map.get(key);
      if (bucket) bucket.push(i);
      else map.set(key, [i]);
    }
  }
  const index = { length: len, his, los, bands, seen: new Uint32Array(len), stamp: 0 };
  coverIndexCache.set(albums, index);
  return index;
}

/**
 * Opt-in visual suggestions only. A dHash measures layout, not product identity.
 * @template {{id: string, cover_hash?: string}} T
 * @param {T[]} albums @param {T} source
 * @param {Set<string>} [dismissed] @param {number} [limit]
 */
function similarCovers(albums, source, dismissed = new Set(), limit = 8) {
  if (!isValidCoverHash(source.cover_hash)) return [];
  const hash = source.cover_hash || "";
  const hi = Number.parseInt(hash.slice(0, 8), 16) >>> 0;
  const lo = Number.parseInt(hash.slice(8), 16) >>> 0;
  const cap = Math.min(20, Math.max(1, limit));
  const index = getCoverIndex(albums);
  if (index.stamp === 0xffffffff) {
    index.seen.fill(0);
    index.stamp = 0;
  }
  const stamp = ++index.stamp;
  const { his, los, bands, seen } = index;
  const keys = new Array(9);
  hashBands(hi, lo, keys);
  /** @type {{album: T, distance: number, idx: number}[]} */
  const matches = [];
  let worstDist = COVER_MAX_DISTANCE;
  for (let b = 0; b < 9; b++) {
    const bucket = bands[b].get(keys[b]);
    if (!bucket) continue;
    for (let j = 0; j < bucket.length; j++) {
      const idx = bucket[j];
      if (seen[idx] === stamp) continue;
      seen[idx] = stamp;
      const dh = bitCount(hi ^ his[idx]);
      if (dh > worstDist) continue;
      const distance = dh + bitCount(lo ^ los[idx]);
      if (distance > worstDist) continue;
      const album = albums[idx];
      if (album.id === source.id || dismissed.has(album.id)) continue;
      if (matches.length === cap) {
        const worst = matches[cap - 1];
        if (distance === worst.distance) {
          const cmp = album.id.localeCompare(worst.album.id);
          if (cmp > 0 || (cmp === 0 && idx > worst.idx)) continue;
        }
      }
      let pos = matches.length;
      while (pos > 0) {
        const prev = matches[pos - 1];
        if (distance > prev.distance) break;
        if (distance === prev.distance) {
          const cmp = album.id.localeCompare(prev.album.id);
          if (cmp > 0 || (cmp === 0 && idx > prev.idx)) break;
        }
        pos--;
      }
      if (matches.length < cap) matches.push({ album, distance, idx });
      for (let k = matches.length - 1; k > pos; k--) matches[k] = matches[k - 1];
      matches[pos] = { album, distance, idx };
      if (matches.length === cap) worstDist = matches[cap - 1].distance;
    }
  }
  return matches.map(({ album, distance }) => ({ album, distance }));
}

/** @param {unknown} raw */
function validCatalogueIndex(raw) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return false;
  const index = /** @type {Record<string, any>} */ (raw);
  if (![undefined, 1].includes(index.schema_version) || !Array.isArray(index.sellers) ||
      !Array.isArray(index.shops) || ![undefined, 1].includes(index.selection_version)) return false;
  const sellers = new Set(), indexed = new Set();
  for (const seller of index.sellers) {
    if (!seller || typeof seller.id !== "string" || !/^[a-z0-9_-]+$/.test(seller.id) ||
        sellers.has(seller.id) || seller.shard !== `catalog/${seller.id}.json` ||
        (seller.preferred !== undefined && typeof seller.preferred !== "boolean")) return false;
    sellers.add(seller.id);
    if (seller.album_ids !== undefined) {
      if (!Array.isArray(seller.album_ids) || seller.album_ids.some(
        /** @param {unknown} id */ id => typeof id !== "string" || !/^[0-9]{1,24}$/.test(id)) ||
          new Set(seller.album_ids).size !== seller.album_ids.length) return false;
      for (const id of seller.album_ids) {
        if (indexed.has(id)) return false;
        indexed.add(id);
      }
    }
    else if (index.selection_version === 1) return false;
  }
  if (index.album_aliases !== undefined) {
    if (!index.album_aliases || typeof index.album_aliases !== "object" || Array.isArray(index.album_aliases)) return false;
    for (const [old, newest] of Object.entries(index.album_aliases)) {
      if (!/^[0-9]{1,24}$/.test(old) || indexed.has(old) ||
          typeof newest !== "string" || !indexed.has(newest)) return false;
    }
  }
  return true;
}

/** @param {unknown} raw @param {{id: string, album_ids?: string[]}} seller
 * @returns {import('./controller-types.js').ViewerAlbum[] | null} */
function admittedCatalogueShard(raw, seller) {
  if (!raw || typeof raw !== "object") return null;
  const shard = /** @type {Record<string, any>} */ (raw);
  if (![undefined, 1].includes(shard.schema_version) || !Array.isArray(shard.albums)) return null;
  if (seller.album_ids === undefined) return validCatalogueShard(raw, seller.id) ? shard.albums : null;
  const ids = new Set();
  for (const album of shard.albums) {
    if (!album || typeof album.id !== "string" || !/^[0-9]{1,24}$/.test(album.id) ||
        ids.has(album.id) || album.seller !== seller.id) return null;
    ids.add(album.id);
  }
  const selected = new Set(seller.album_ids);
  if (selected.size !== seller.album_ids.length || [...selected].some(id => !ids.has(id))) return null;
  const albums = shard.albums.filter(/** @param {any} album */ album => selected.has(album.id));
  return validCatalogueShard({...shard, albums}, seller.id) ? albums : null;
}

// The albums of an indexed shard that the index did not select, each passing
// the checks a selected album passes: other listings of an item the index
// shows once. An older index without album_ids selects in the viewer, which
// keeps every album, so it has none here.
/** @param {unknown} raw @param {{id: string, album_ids?: string[]}} seller
 * @returns {import("./controller-types.js").ListingCopy[]} */
function unselectedShardAlbums(raw, seller) {
  const albums = /** @type {{albums?: unknown}} */ (raw || {}).albums;
  if (seller.album_ids === undefined || !Array.isArray(albums)) return [];
  const selected = new Set(seller.album_ids);
  // Only the fields the preview's list shows are kept, so the whole
  // catalogue's descriptions and histories do not stay in memory.
  return albums.filter(album => album && !selected.has(album.id) && validCatalogueShard({albums: [album]}, seller.id))
    .map(album => ({id: album.id, seller: album.seller, price: album.price, date_published: album.date_published,
      first_seen: album.first_seen, gone_since: album.gone_since, album_url: album.album_url}));
}

// Each shown listing's other listings, by the aliases that map an older
// listing's id to the one shown: shown id -> albums, in the order given.
/**
 * @template {{id: string}} T
 * @param {Record<string, string>} aliases @param {Iterable<T>[]} lists
 * @returns {Map<string, T[]>}
 */
function listingCopies(aliases, lists) {
  /** @type {Map<string, T[]>} */
  const copies = new Map();
  for (const list of lists) {
    for (const album of list) {
      if (!Object.hasOwn(aliases, album.id)) continue;
      const shown = copies.get(aliases[album.id]);
      if (shown) shown.push(album);
      else copies.set(aliases[album.id], [album]);
    }
  }
  return copies;
}

/** @param {{selection_version?: 1, album_aliases?: Record<string, string>}} index
 * @param {{id: string}[]} albums @param {Record<string, string>} derived @param {boolean} complete */
function inheritableAliases(index, albums, derived, complete) {
  const aliases = index.selection_version === 1 ? index.album_aliases || {} : complete ? derived : {};
  const admitted = new Set(albums.map(album => album.id));
  return Object.fromEntries(Object.entries(aliases).filter(([old, target]) =>
    old !== target && !admitted.has(old) && admitted.has(target)));
}

/** @param {unknown} raw @param {string} seller */
function validCatalogueShard(raw, seller) {
  if (!raw || typeof raw !== "object") return false;
  const shard = /** @type {Record<string, any>} */ (raw);
  if (![undefined, 1].includes(shard.schema_version) || !Array.isArray(shard.albums)) return false;
  const ids = new Set();
  const safeURL = /** @param {unknown} value */ value => {
    try {
      if (typeof value !== "string") return false;
      const parsed = new URL(value);
      return parsed.protocol === "https:" && !parsed.username && !parsed.password;
    }
    catch { return false; }
  };
  for (const album of shard.albums) {
    if (!album || typeof album.id !== "string" || !/^\d{1,24}$/.test(album.id) || ids.has(album.id) ||
        album.seller !== seller || typeof album.title !== "string" || !Array.isArray(album.links) ||
        !safeURL(album.album_url) || typeof album.thumb !== "string" ||
        (album.thumb && !/^thumbs\/[a-z0-9_-]+\/[0-9]+\.(jpg|png|webp)$/.test(album.thumb)) ||
        album.links.some(/** @param {any} link */ link => !link || typeof link.platform !== "string" || !safeURL(link.url))) return false;
    if (album.price !== undefined && (typeof album.price !== "number" || !Number.isFinite(album.price) || album.price < 0)) return false;
    if (album.history !== undefined && (!Array.isArray(album.history) || album.history.some(
      /** @param {any} event */ event => !event || typeof event.at !== "string"))) return false;
    if (album.price_evidence?.candidates !== undefined && !Array.isArray(album.price_evidence.candidates)) return false;
    if (album.cover_hash !== undefined && typeof album.cover_hash !== "string") return false;
    if (album.description !== undefined && typeof album.description !== "string") return false;
    if (album.description_truncated !== undefined && typeof album.description_truncated !== "boolean") return false;
    ids.add(album.id);
  }
  return true;
}

if (typeof module !== "undefined") {
  module.exports = { prepareAlbumSearch, keyForUrl, compileCatalogueSearch, csvCell, albumAgentLinks,
    catalogueCsv, parseDelimited, sheetItemKeys, matchSheet,
    similarCovers, validCatalogueShard, validCatalogueIndex, admittedCatalogueShard, inheritableAliases,
    unselectedShardAlbums, listingCopies };
}
