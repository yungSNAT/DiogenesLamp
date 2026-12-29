// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

"use strict";

// Experimental: a garment kind read from the album title, so the corpus can
// be browsed by kind across sellers whose own Yupoo categories differ or
// are empty. A keyword table, nothing cleverer: the first kind in table
// order with a token in the title wins, and a title with none is "unsorted"
// rather than guessed. Latin tokens match on word boundaries, CJK tokens
// anywhere. ponytail: precision is unmeasured on real catalogues; the
// filter is labelled experimental and an album's own category filter is
// untouched. Measure precision on a real catalogue before dropping the label.

const KINDS_DEDUP = typeof module !== "undefined" ? require("./dedup.js")
  : { fastNfkc: typeof fastNfkc === "function" ? fastNfkc : /** @param {string} text */ (text) => text.normalize("NFKC") };

/** @typedef {{id: string, label: string, latin: string[], cjk: string[]}} Kind */

/** @type {Kind[]} */
const KINDS = [
  { id: "sets", label: "Sets", latin: ["set", "sets", "tracksuit", "tracksuits", "suit", "suits", "outfit"],
    cjk: ["套装", "两件套", "三件套"] },
  { id: "shoes", label: "Shoes", latin: ["shoe", "shoes", "sneaker", "sneakers", "boot", "boots", "slide",
    "slides", "sandal", "sandals", "loafer", "loafers", "runner", "runners", "trainer", "trainers", "mule",
    "mules", "jordan", "dunk", "dunks", "yeezy", "af1", "sb", "gel", "kayano", "samba", "gazelle", "clog", "clogs"],
    cjk: ["鞋", "靴", "拖鞋", "凉鞋"] },
  { id: "jackets", label: "Jackets and coats", latin: ["jacket", "jackets", "coat", "coats", "parka", "puffer",
    "puffers", "windbreaker", "blazer", "vest", "gilet", "bomber", "trench", "anorak", "down", "fleece", "overshirt"],
    cjk: ["外套", "夹克", "羽绒", "大衣", "风衣", "马甲", "棉服", "冲锋衣"] },
  { id: "hoodies", label: "Hoodies and sweaters", latin: ["hoodie", "hoodies", "hoody", "sweatshirt", "sweatshirts",
    "crewneck", "sweater", "sweaters", "knit", "knitwear", "cardigan", "pullover", "jumper", "zip-up", "zipup"],
    cjk: ["卫衣", "毛衣", "针织", "开衫", "连帽"] },
  { id: "tees", label: "Tees and shirts", latin: ["tee", "tees", "t-shirt", "tshirt", "t-shirts", "shirt", "shirts",
    "polo", "polos", "tank", "jersey", "jerseys", "longsleeve", "long-sleeve"],
    cjk: ["短袖", "t恤", "衬衫", "长袖", "球衣", "背心"] },
  // Shorts before pants: 短裤 and 泳裤 contain 裤, and the specific token must win.
  { id: "shorts", label: "Shorts", latin: ["shorts", "swim", "trunks"], cjk: ["短裤", "泳裤"] },
  { id: "pants", label: "Pants", latin: ["pants", "jeans", "denim", "trousers", "joggers", "sweatpants", "cargo",
    "cargos", "chinos", "leggings", "tights"],
    cjk: ["裤", "牛仔"] },
  { id: "bags", label: "Bags and wallets", latin: ["bag", "bags", "backpack", "backpacks", "tote", "totes", "wallet",
    "wallets", "cardholder", "card holder", "purse", "pouch", "crossbody", "handbag", "duffle", "duffel", "clutch",
    "briefcase", "luggage", "suitcase"],
    cjk: ["包", "钱包", "卡包", "背包", "箱"] },
  { id: "watches", label: "Watches", latin: ["watch", "watches", "chronograph"], cjk: ["手表", "腕表"] },
  { id: "jewellery", label: "Jewellery", latin: ["ring", "rings", "necklace", "necklaces", "bracelet", "bracelets",
    "earring", "earrings", "chain", "chains", "pendant", "brooch", "cufflinks", "jewelry", "jewellery"],
    cjk: ["项链", "手链", "戒指", "耳环", "耳钉", "首饰", "吊坠"] },
  { id: "accessories", label: "Accessories", latin: ["hat", "hats", "cap", "caps", "beanie", "beanies", "belt", "belts",
    "scarf", "scarves", "socks", "glasses", "sunglasses", "eyewear", "gloves", "tie", "ties", "keychain", "bandana",
    "balaclava", "umbrella", "perfume", "airpods", "headphones", "case", "cover"],
    cjk: ["帽", "皮带", "腰带", "围巾", "袜", "眼镜", "墨镜", "手套", "领带", "香水", "耳机"] },
];
const UNSORTED = "unsorted";
const KIND_IDS = [...KINDS.map(kind => kind.id), UNSORTED];

// A part or container named after the thing it serves ("watch strap",
// "shoelaces", "jewellery box") is an accessory, whatever else the title
// says, so these are checked before the table.
/** @type {Kind} */
const PARTS = { id: "accessories", label: "Accessories", latin: ["strap", "straps", "laces", "shoelaces", "insole",
  "insoles", "box", "boxes", "organizer", "organiser", "cleaner", "protector"],
  cjk: ["表带", "鞋带", "鞋垫", "盒", "收纳"] };

/** @param {string} token */
const escapeToken = token => token.replace(/[.*+?^${}()|[\]\\-]/g, "\\$&");

/** @param {Kind} kind */
const latinPattern = kind => new RegExp(
  "(?:^|[^a-z0-9])(?:" + kind.latin.map(escapeToken).join("|") +
  ")(?![a-z0-9])", "i");
const LATIN_PATTERNS = KINDS.map(latinPattern);
const PARTS_PATTERN = latinPattern(PARTS);

/** @param {Kind} kind @param {RegExp} pattern @param {string} text */
const mentions = (kind, pattern, text) => pattern.test(text) || kind.cjk.some(token => text.includes(token));

// A link needs a slash, so a title with none skips the pattern: after the
// scheme, or after the host when there is none, so "https://shoes.example.com"
// names no kind. After a scheme the host is letters and digits in any
// script, so "https://卫衣.example.com" names none either; a link with no
// path ends with its host, so "、卫衣" after it still reads. Blanking keeps
// every other character where it was, for wordRanges.
/** @param {string} lowered an NFKC-normalised, lowercased title */
const withoutLinks = lowered => lowered.includes("/")
  ? lowered.replace(/https?:\/\/[\p{L}\p{M}\p{N}.-]*(?::\d+)?(?:\/\S*)?|(?<![a-z0-9.-])[a-z0-9.-]+\.[a-z]{2,}\/\S*/gu, link => " ".repeat(link.length))
  : lowered;

/**
 * The kind id for a title, "unsorted" when no token matches. Links in the
 * title are ignored, so a shop path never names a kind.
 * @param {string | null | undefined} title
 */
function kindOf(title) {
  const text = withoutLinks(KINDS_DEDUP.fastNfkc(title || "").toLowerCase());
  if (!text.trim()) return UNSORTED;
  if (mentions(PARTS, PARTS_PATTERN, text)) return PARTS.id;
  for (let i = 0; i < KINDS.length; i++) {
    if (mentions(KINDS[i], LATIN_PATTERNS[i], text)) return KINDS[i].id;
  }
  return UNSORTED;
}

// Experimental, like the kinds: the English a buyer types, each word with
// the Chinese a seller writes for it. A word's English and Latin forms in a
// query also find its Chinese tokens, never the reverse, because loose
// Latin title words such as "down" or "sb" must not stand for Chinese ones.
// The Chinese tokens in a title print as an English gloss beside it.
// Colour, fit and material words are filters; for those, the English and
// Latin forms are also read from Latin titles as whole words, where a
// hyphen joins rather than separates ("off-white" names no colour).
// Single Chinese characters are too loose to list: 包 is in 包邮, free
// postage. No brand or model names: aliases for those belong in the
// operator's own data/aliases.json (setOperatorAliases), not in the repository.

/** @typedef {"garment" | "colour" | "fit" | "material"} TableFacet */
/** @typedef {TableFacet | "alias"} Facet */
/** @typedef {{facet: Facet, en: string, latin: string[], cjk: string[]}} Word */
/** @typedef {Word & {facet: TableFacet}} TableWord */

/** @param {TableFacet} facet @param {[string, string[], string[]][]} rows @returns {TableWord[]} */
const wordRows = (facet, rows) => rows.map(([en, latin, cjk]) => ({ facet, en, latin, cjk }));

/** @type {TableWord[]} */
const WORDS = [
  ...wordRows("garment", [
    ["sweatshirt", ["sweatshirts", "hoodie", "hoodies", "hoody", "crewneck"], ["卫衣"]],
    ["sweater", ["sweaters", "jumper", "jumpers", "pullover"], ["毛衣"]],
    ["knit", ["knits", "knitwear", "knitted"], ["针织"]],
    ["cardigan", ["cardigans"], ["开衫"]],
    ["jacket", ["jackets"], ["外套", "夹克"]],
    ["coat", ["coats", "overcoat"], ["大衣"]],
    ["puffer", ["puffers"], ["羽绒服", "面包服"]],
    ["padded jacket", ["padded"], ["棉服", "棉衣"]],
    ["trench coat", ["trench"], ["风衣"]],
    ["windbreaker", ["windbreakers"], ["冲锋衣"]],
    ["vest", ["vests", "gilet"], ["马甲"]],
    ["t-shirt", ["tee", "tees", "t-shirts", "tshirt"], ["t恤"]],
    ["shirt", ["shirts"], ["衬衫", "衬衣"]],
    ["tank top", ["tank", "singlet"], ["背心"]],
    ["jersey", ["jerseys"], ["球衣"]],
    ["dress", ["dresses"], ["连衣裙"]],
    ["skirt", ["skirts"], ["半身裙", "短裙"]],
    ["shorts", [], ["短裤"]],
    ["swim shorts", ["swim", "trunks"], ["泳裤"]],
    ["pants", ["trousers"], ["裤子", "长裤", "休闲裤", "西裤"]],
    ["jeans", ["pants"], ["牛仔裤"]],
    ["sweatpants", ["joggers", "pants"], ["卫裤", "运动裤"]],
    ["cargo pants", ["cargo", "cargos", "pants"], ["工装裤"]],
    ["set", ["sets", "tracksuit", "tracksuits"], ["套装"]],
    ["sneakers", ["sneaker", "trainers", "shoes"], ["运动鞋", "板鞋", "球鞋", "跑鞋"]],
    ["boots", ["boot", "shoes"], ["靴子", "短靴", "马丁靴"]],
    ["slides", ["slide", "slipper", "slippers"], ["拖鞋"]],
    ["sandals", ["sandal"], ["凉鞋"]],
    ["bag", ["bags", "handbag", "handbags"], ["包包", "手提包", "斜挎包", "单肩包"]],
    ["backpack", ["backpacks", "bag", "bags"], ["双肩包", "背包"]],
    ["wallet", ["wallets", "cardholder"], ["钱包", "卡包"]],
    ["cap", ["caps", "hat", "hats"], ["棒球帽", "鸭舌帽"]],
    ["beanie", ["beanies", "hat", "hats"], ["毛线帽", "针织帽"]],
    ["hat", ["hats"], ["帽子"]],
    ["belt", ["belts"], ["皮带", "腰带"]],
    ["scarf", ["scarves"], ["围巾"]],
    ["socks", ["sock"], ["袜子"]],
    ["sunglasses", [], ["墨镜", "太阳镜"]],
    ["watch", ["watches"], ["手表", "腕表"]],
    ["necklace", ["necklaces"], ["项链"]],
    ["bracelet", ["bracelets"], ["手链", "手镯"]],
    ["ring", ["rings"], ["戒指"]],
    ["earrings", ["earring"], ["耳环", "耳钉"]],
    ["hooded", ["hoodie", "hoodies", "hoody"], ["连帽"]],
    ["short sleeve", ["tee", "tees", "t-shirt", "t-shirts", "tshirt", "short-sleeve"], ["短袖"]],
    ["long sleeve", ["longsleeve", "long-sleeve"], ["长袖"]],
  ]),
  ...wordRows("colour", [
    ["black", [], ["黑色", "纯黑", "全黑"]],
    ["white", [], ["白色", "纯白", "全白"]],
    ["grey", ["gray"], ["灰色"]],
    ["red", [], ["红色"]],
    ["blue", [], ["蓝色"]],
    ["navy", [], ["藏青", "深蓝", "海军蓝"]],
    ["green", [], ["绿色"]],
    ["yellow", [], ["黄色"]],
    ["orange", [], ["橙色", "橘色"]],
    ["pink", [], ["粉色", "粉红"]],
    ["purple", [], ["紫色"]],
    ["brown", [], ["棕色", "咖啡色", "褐色"]],
    ["beige", ["cream"], ["米色", "米白", "杏色"]],
    ["khaki", [], ["卡其"]],
    ["silver", [], ["银色"]],
    ["gold", [], ["金色"]],
  ]),
  ...wordRows("fit", [
    ["loose", ["oversized", "oversize", "baggy", "relaxed"], ["宽松"]],
    ["slim", ["slim-fit", "skinny", "fitted"], ["修身", "紧身"]],
    ["straight", ["straight-leg"], ["直筒"]],
    ["wide leg", ["wide-leg"], ["阔腿"]],
    ["cropped", ["crop"], ["短款"]],
    ["drop shoulder", ["drop-shoulder"], ["落肩"]],
  ]),
  ...wordRows("material", [
    ["cotton", [], ["纯棉", "全棉", "棉质"]],
    ["wool", ["woollen", "woolen", "merino"], ["羊毛", "毛呢"]],
    ["cashmere", [], ["羊绒"]],
    ["leather", [], ["真皮", "皮革", "牛皮", "羊皮"]],
    ["suede", [], ["麂皮"]],
    ["denim", [], ["牛仔", "牛仔裤"]],
    ["linen", [], ["亚麻"]],
    ["silk", [], ["真丝", "丝绸", "桑蚕丝"]],
    ["nylon", [], ["尼龙"]],
    ["polyester", [], ["涤纶", "聚酯"]],
    ["down", [], ["羽绒", "羽绒服"]],
    ["fleece", [], ["抓绒", "摇粒绒"]],
  ]),
];

/** @param {Word} word */
const wordForms = word => [word.en, ...word.latin];
/** @type {Map<string, string[]>} */
const WORDS_BY_FORM = new Map();
let LONGEST_FORM = 1;

/** @typedef {{literals: string[], words: readonly string[]}} SearchTerm */

/**
 * A query as terms. A term matches text holding every one of its literals,
 * or a title read as one of its words. Query words that together make a
 * form, such as "wide leg", are one term.
 * @param {string} query
 * @returns {SearchTerm[]}
 */
function searchTerms(query) {
  const parts = query.toLowerCase().split(/\s+/).filter(Boolean);
  /** @type {SearchTerm[]} */
  const terms = [];
  for (let at = 0; at < parts.length;) {
    let size = Math.min(LONGEST_FORM, parts.length - at);
    while (size > 1 && !WORDS_BY_FORM.has(parts.slice(at, at + size).join(" "))) size--;
    const literals = parts.slice(at, at + size);
    terms.push({ literals, words: WORDS_BY_FORM.get(literals.join(" ")) || NO_WORDS });
    at += size;
  }
  return terms;
}

// "down" in a Latin title is as often a direction ("upside down") as the
// filling, so only its Chinese reads as the material.
const TRAIT_BY_FORM = new Map(WORDS.filter(word => word.facet !== "garment")
  .flatMap(word => wordForms(word).filter(form => form !== "down").map(form => [form, word.en])));
/** @param {Iterable<string>} forms */
const wholeWords = forms => new RegExp("(?<![a-z0-9-])(" + [...forms]
  .sort((a, b) => b.length - a.length).map(escapeToken).join("|") + ")(?![a-z0-9-])", "g");
const LATIN_TRAIT = wholeWords(TRAIT_BY_FORM.keys());
const HAN_CHARACTER = /\p{Script=Han}/u;
/** @type {readonly string[]} */
const NO_WORDS = Object.freeze([]);
/** @type {readonly [string, Word[]][]} */
const NO_TOKENS = Object.freeze([]);
// A title is read left to right, taking the longest token at each place,
// so 粉红色 is pink and not red as well. A token that means 2 words, such
// as 牛仔裤 (jeans, denim), is listed under both.
/** @type {Map<string, Word[]>} */
const WORDS_BY_TOKEN = new Map();
/** @type {Map<string, [string, Word[]][]>} */
const TOKENS_BY_FIRST = new Map();
for (const word of WORDS) {
  for (const token of word.cjk) WORDS_BY_TOKEN.set(token, [...WORDS_BY_TOKEN.get(token) || [], word]);
}
for (const entry of [...WORDS_BY_TOKEN].sort((a, b) => b[0].length - a[0].length)) {
  TOKENS_BY_FIRST.set(entry[0][0], [...TOKENS_BY_FIRST.get(entry[0][0]) || [], entry]);
}

// The operator's aliases: brand and model names from data/aliases.json,
// read like the table's words but never a colour, fit or material. A
// title token with a Chinese character is found anywhere, even inside or
// across the table's tokens, so its own index is read at every place; one
// without is a seller code, found only as a whole Latin word. `forms` are
// only typed, like the table's Latin forms.
/** @typedef {Word & {facet: "alias", codes: string[]}} AliasWord */
/** @type {Map<string, [string, AliasWord[]][]>} */
const ALIAS_TOKENS_BY_FIRST = new Map();
/** @type {Map<string, AliasWord[]>} */
const ALIASES_BY_CODE = new Map();
let ALIAS_CODE = /(?!)/g;
/** @type {Word[]} the gloss order: the operator's aliases, then the table */
let GLOSS_ORDER = WORDS;

/** @param {AliasWord[]} aliases */
function indexWords(aliases) {
  WORDS_BY_FORM.clear();
  ALIAS_TOKENS_BY_FIRST.clear();
  ALIASES_BY_CODE.clear();
  GLOSS_ORDER = [...aliases, ...WORDS];
  for (const word of GLOSS_ORDER) {
    for (const form of wordForms(word)) WORDS_BY_FORM.set(form, [...WORDS_BY_FORM.get(form) || [], word.en]);
  }
  LONGEST_FORM = Math.max(...[...WORDS_BY_FORM.keys()].map(form => form.split(" ").length));
  /** @type {Map<string, AliasWord[]>} */
  const byToken = new Map();
  for (const alias of aliases) {
    for (const token of alias.cjk) byToken.set(token, [...byToken.get(token) || [], alias]);
    for (const code of alias.codes) ALIASES_BY_CODE.set(code, [...ALIASES_BY_CODE.get(code) || [], alias]);
  }
  for (const entry of byToken) {
    ALIAS_TOKENS_BY_FIRST.set(entry[0][0], [...ALIAS_TOKENS_BY_FIRST.get(entry[0][0]) || [], entry]);
  }
  ALIAS_CODE = ALIASES_BY_CODE.size ? wholeWords(ALIASES_BY_CODE.keys()) : /(?!)/g;
}
indexWords([]);

/** @param {unknown} value @returns {value is Record<string, unknown>} */
function isRecord(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
/** @param {unknown} value @returns {string} "" unless a string with text */
const aliasText = value => typeof value === "string"
  ? value.normalize("NFKC").toLowerCase().split(/\s+/).filter(Boolean).join(" ") : "";
/** @param {unknown} value @returns {string[] | null} null unless a list of strings with text */
const aliasList = value => {
  if (!Array.isArray(value)) return null;
  const items = value.map(aliasText);
  return items.every(Boolean) ? items : null;
};

/**
 * Replaces the operator's aliases with those in a parsed data/aliases.json,
 * {"version": 1, "aliases": [{"en", "tokens", "forms"?}]}. A file of any
 * other shape throws and changes nothing. A record with a missing or
 * malformed field, or an `en` an earlier record already used, is skipped
 * and counted, so the operator can be told.
 * @param {unknown} file
 * @returns {{loaded: number, skipped: number}}
 */
function setOperatorAliases(file) {
  if (!isRecord(file) || file.version !== 1 || !Array.isArray(file.aliases)) {
    throw new TypeError('not {"version": 1, "aliases": [...]}');
  }
  /** @type {AliasWord[]} */
  const aliases = [];
  const seen = new Set();
  let skipped = 0;
  for (const record of file.aliases) {
    const en = isRecord(record) ? aliasText(record.en) : "";
    const tokens = isRecord(record) ? aliasList(record.tokens) : null;
    const forms = isRecord(record) ? aliasList(record.forms ?? []) : null;
    if (!en || !tokens?.length || !forms || seen.has(en)) {
      skipped++;
      continue;
    }
    seen.add(en);
    const codes = tokens.filter(token => !HAN_CHARACTER.test(token));
    aliases.push({ facet: "alias", en, latin: [...forms, ...codes], codes,
      cjk: tokens.filter(token => HAN_CHARACTER.test(token)) });
  }
  indexWords(aliases);
  return { loaded: aliases.length, skipped };
}

/**
 * Calls `visit` for each token in a title, with its words and where it
 * starts: the table's Chinese tokens, then the aliases' Chinese tokens and
 * seller codes.
 * @param {string} text a lowercased title with its links blanked
 * @param {(words: Word[], at: number, length: number) => void} visit
 */
function eachToken(text, visit) {
  const han = HAN_CHARACTER.test(text);
  if (han) {
    for (let at = 0; at < text.length;) {
      let length = 1;
      for (const [token, words] of TOKENS_BY_FIRST.get(text[at]) || NO_TOKENS) {
        if (text.startsWith(token, at)) { length = token.length; visit(words, at, length); break; }
      }
      at += length;
    }
  }
  if (han && ALIAS_TOKENS_BY_FIRST.size) {
    for (let at = 0; at < text.length; at++) {
      for (const [token, words] of ALIAS_TOKENS_BY_FIRST.get(text[at]) || NO_TOKENS) {
        if (text.startsWith(token, at)) visit(words, at, token.length);
      }
    }
  }
  if (!ALIASES_BY_CODE.size) return;
  for (const match of text.matchAll(ALIAS_CODE)) {
    visit(/** @type {AliasWord[]} */ (ALIASES_BY_CODE.get(match[1])), /** @type {number} */ (match.index), match[1].length);
  }
}

/**
 * Where a lowercased title holds a token read as one of `words`, as
 * [start, end) pairs, so a mark falls on the token the gloss came from.
 * @param {string} lowered @param {ReadonlySet<string>} words
 * @returns {[number, number][]}
 */
function wordRanges(lowered, words) {
  /** @type {[number, number][]} */
  const ranges = [];
  eachToken(withoutLinks(lowered), (found, at, length) => {
    if (found.some(word => words.has(word.en))) ranges.push([at, at + length]);
  });
  return ranges;
}

/**
 * The English words a title carries: `gloss` for its tokens, the
 * operator's aliases first and then table order, and `traits`, the colour,
 * fit and material words read from its Chinese tokens or its Latin words.
 * Shared and frozen when empty, as most titles in a Latin catalogue are.
 * @param {string} lowered an NFKC-normalised, lowercased title
 * @returns {{gloss: readonly string[], traits: readonly string[]}}
 */
function readWords(lowered) {
  const text = withoutLinks(lowered);
  /** @type {Set<Word>} */
  const found = new Set();
  eachToken(text, words => { for (const word of words) found.add(word); });
  const gloss = found.size ? GLOSS_ORDER.filter(word => found.has(word)) : [];
  const traits = new Set(gloss.filter(word => word.facet !== "garment" && word.facet !== "alias").map(word => word.en));
  for (const match of text.matchAll(LATIN_TRAIT)) traits.add(/** @type {string} */ (TRAIT_BY_FORM.get(match[1])));
  return { gloss: gloss.length ? [...new Set(gloss.map(word => word.en))] : NO_WORDS,
    traits: traits.size ? [...traits] : NO_WORDS };
}

if (typeof module !== "undefined") {
  module.exports = { KINDS, KIND_IDS, UNSORTED, kindOf, WORDS, searchTerms, readWords, wordRanges, setOperatorAliases };
}
