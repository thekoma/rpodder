// Episode notes as paragraphs, headings and list items holding plain text and
// http(s) links, read from the feed's HTML by an allowlist: no attribute, style
// or markup of the feed ever reaches the page (docs/specs/episode-details.md).
import { plainText } from './format.ts';

/** A run of text; with `href`, a link. */
export type Inline = { text: string; href?: string };
export type Block = { kind: 'p' | 'h' | 'li'; parts: Inline[] };

/** The part of a DOM node the walk reads, so tests can build trees by hand. */
export interface NodeLike {
  nodeType: number;
  nodeName: string;
  nodeValue: string | null;
  childNodes: ArrayLike<NodeLike>;
  getAttribute?(name: string): string | null;
}

/** Longer descriptions are cut here before parsing. */
export const MAX_INPUT = 100_000;
/** At most this many blocks are returned. */
export const MAX_BLOCKS = 400;

const ELEMENT = 1;
const TEXT = 3;
const BLANK_LINE = /\n[ \t]*\n/;
/** How far back from the cut an unfinished entity is looked for. */
const ENTITY_REACH = 32;

const SKIPPED = new Set([
  'script', 'style', 'template', 'noscript', 'iframe', 'object', 'embed', 'svg', 'math', 'head',
  'title', 'img', 'video', 'audio', 'picture', 'source',
  'form', 'button', 'input', 'label', 'select', 'option', 'textarea',
]);
const BLOCKS = new Set([
  'p', 'div', 'blockquote', 'section', 'article', 'header', 'footer', 'ul', 'ol', 'dl', 'dt', 'dd',
  'table', 'thead', 'tbody', 'tr', 'td', 'th', 'pre', 'figure', 'figcaption', 'address', 'center', 'hr',
]);
const HEADINGS = new Set(['h1', 'h2', 'h3', 'h4', 'h5', 'h6']);

/** True when `raw` holds at least one complete opening or closing tag. */
export function looksLikeHtml(raw: string): boolean {
  return /<\/?[a-z][a-z0-9-]*(\s[^<>]*)?\/?>/i.test(raw);
}

const NAMED: Record<string, string> = {
  amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ',
};

/**
 * Entities decoded. In the browser the browser decodes, through a textarea,
 * whose content never parses as tags; elsewhere (node tests) a fixed subset.
 */
export function decodeEntities(text: string): string {
  if (!text.includes('&')) return text;
  if (typeof DOMParser !== 'undefined') {
    const doc = new DOMParser().parseFromString(
      `<textarea>${text.replace(/<\/textarea/gi, '&lt;/textarea')}</textarea>`,
      'text/html',
    );
    return doc.querySelector('textarea')?.value ?? text;
  }
  return text.replace(/&(#x[0-9a-f]+|#[0-9]+|[a-z]+);/gi, (whole, body: string) => {
    if (body[0] !== '#') return NAMED[body.toLowerCase()] ?? whole;
    const n = body[1] === 'x' || body[1] === 'X' ? parseInt(body.slice(2), 16) : parseInt(body.slice(1), 10);
    const valid = n > 0 && n <= 0x10ffff && !(n >= 0xd800 && n <= 0xdfff);
    return valid ? String.fromCodePoint(n) : whole;
  });
}

/** The URL normalised, when it is absolute http(s) without credentials; null for anything else. */
export function safeHref(raw: string | null | undefined): string | null {
  const value = raw?.trim();
  if (!value) return null;
  try {
    const url = new URL(value);
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return null;
    // A link with credentials in it (http://user:pass@host) stays text.
    if (url.username || url.password) return null;
    return url.href;
  } catch {
    return null;
  }
}

/** Where a bare URL found in text really ends: no trailing punctuation, no unmatched ")". */
function trimUrl(match: string): string {
  let url = match;
  for (;;) {
    const last = url.at(-1);
    if (last && '.,;:!?\'"'.includes(last)) {
      url = url.slice(0, -1);
    } else if (last === ')' && count(url, ')') > count(url, '(')) {
      url = url.slice(0, -1);
    } else {
      return url;
    }
  }
}

function count(s: string, ch: string): number {
  return s.split(ch).length - 1;
}

/** Bare http(s) URLs in `text` become links; the text around them stays as it is. */
export function linkify(text: string): Inline[] {
  const parts: Inline[] = [];
  let rest = 0;
  for (const m of text.matchAll(/https?:\/\/[^\s<>"']+/gi)) {
    const url = trimUrl(m[0]);
    const href = safeHref(url);
    if (!href) continue;
    const start = m.index ?? 0;
    if (start > rest) parts.push({ text: text.slice(rest, start) });
    parts.push({ text: url, href });
    rest = start + url.length;
  }
  if (rest < text.length) parts.push({ text: text.slice(rest) });
  return parts;
}

/** Plain text: one paragraph per blank-line-separated piece, bare URLs linked. */
export function blocksFromText(text: string): Block[] {
  const blocks: Block[] = [];
  for (const piece of text.split(BLANK_LINE)) {
    if (blocks.length >= MAX_BLOCKS) break;
    const clean = piece.replace(/\s+/g, ' ').trim();
    if (clean) blocks.push({ kind: 'p', parts: linkify(clean) });
  }
  return blocks;
}

/**
 * The text of every descendant text node, in document order, skipped subtrees left out. A `br`
 * and the edges of a block, heading or list item give a space, so "one<br>two" reads "one two";
 * the caller collapses and trims the spaces.
 */
function textOf(node: NodeLike): string {
  if (node.nodeType === TEXT) return node.nodeValue ?? '';
  if (node.nodeType !== ELEMENT) return '';
  const name = node.nodeName.toLowerCase();
  if (SKIPPED.has(name)) return '';
  if (name === 'br') return ' ';
  let text = '';
  for (const child of Array.from(node.childNodes)) text += textOf(child);
  return BLOCKS.has(name) || HEADINGS.has(name) || name === 'li' ? ` ${text} ` : text;
}

const isBr = (n: NodeLike) => n.nodeType === ELEMENT && n.nodeName.toLowerCase() === 'br';
const isBlankText = (n: NodeLike) => n.nodeType === TEXT && !/\S/.test(n.nodeValue ?? '');

/**
 * The run of `br` starting at `i`, across whitespace-only text between them:
 * how many, and the index after the last one.
 */
function brRun(children: NodeLike[], i: number): { count: number; next: number } {
  let count = 0;
  let next = i;
  for (let j = i; j < children.length; j++) {
    if (isBr(children[j])) {
      count++;
      next = j + 1;
    } else if (!isBlankText(children[j])) {
      break;
    }
  }
  return { count, next };
}

/** Text parts joined, linked, collapsed and trimmed at the block's edges; empty ones dropped. */
function finish(parts: Inline[]): Inline[] {
  const joined: Inline[] = [];
  for (const part of parts) {
    const last = joined.at(-1);
    if (!part.href && last && !last.href) last.text += part.text;
    else joined.push({ ...part });
  }
  const linked = joined.flatMap((p) => (p.href ? [p] : linkify(p.text)));
  const collapsed = linked.map((p) => (p.href ? p : { text: p.text.replace(/\s+/g, ' ') }));
  const first = collapsed[0];
  if (first && !first.href) collapsed[0] = { text: first.text.trimStart() };
  const lastIndex = collapsed.length - 1;
  const last = collapsed[lastIndex];
  if (last && !last.href) collapsed[lastIndex] = { text: last.text.trimEnd() };
  return collapsed.filter((p) => p.href || p.text !== '');
}

/** The walk of a parsed description; see the spec for each element's rule. */
export function blocksFromTree(root: NodeLike): Block[] {
  const blocks: Block[] = [];
  let kind: Block['kind'] = 'p';
  let parts: Inline[] = [];
  let inContainer = 0;
  const full = () => blocks.length >= MAX_BLOCKS;

  const flush = () => {
    const done = finish(parts);
    if (done.some((p) => p.href || /\S/.test(p.text)) && !full()) blocks.push({ kind, parts: done });
    kind = 'p';
    parts = [];
  };
  const append = (text: string) => parts.push({ text });

  const container = (node: NodeLike, as: 'h' | 'li') => {
    if (inContainer > 0) {
      append(' ');
      walk(node);
      append(' ');
      return;
    }
    flush();
    kind = as;
    inContainer++;
    walk(node);
    inContainer--;
    flush();
  };

  const text = (value: string) => {
    if (inContainer > 0) {
      append(value);
      return;
    }
    const pieces = value.split(BLANK_LINE);
    pieces.forEach((piece, n) => {
      if (n > 0) flush();
      append(piece);
    });
  };

  /** Visits `children[i]`; returns the index of the next child to visit. */
  const visit = (children: NodeLike[], i: number): number => {
    const node = children[i];
    if (node.nodeType === TEXT) {
      text(node.nodeValue ?? '');
      return i + 1;
    }
    if (node.nodeType !== ELEMENT) return i + 1;
    const name = node.nodeName.toLowerCase();
    if (SKIPPED.has(name)) return i + 1;
    if (name === 'br') {
      const run = brRun(children, i);
      if (run.count > 1 && inContainer === 0) flush();
      else append(' ');
      return run.next;
    }
    if (name === 'a') {
      const href = safeHref(node.getAttribute?.('href'));
      if (href) {
        const label = textOf(node).replace(/\s+/g, ' ').trim();
        parts.push({ text: label || href, href });
      } else {
        walk(node);
      }
      return i + 1;
    }
    if (HEADINGS.has(name)) {
      container(node, 'h');
      return i + 1;
    }
    if (name === 'li') {
      container(node, 'li');
      return i + 1;
    }
    if (BLOCKS.has(name)) {
      if (inContainer > 0) {
        append(' ');
        walk(node);
        append(' ');
      } else {
        flush();
        walk(node);
        flush();
      }
      return i + 1;
    }
    walk(node);
    return i + 1;
  };

  function walk(node: NodeLike) {
    const children = Array.from(node.childNodes);
    for (let i = 0; i < children.length && !full(); ) i = visit(children, i);
  }

  walk(root);
  flush();
  return blocks;
}

/** Cut to `MAX_INPUT`, never inside a tag or an entity. */
function cut(raw: string): string {
  if (raw.length <= MAX_INPUT) return raw;
  let s = raw.slice(0, MAX_INPUT);
  const lt = s.lastIndexOf('<');
  if (lt > s.lastIndexOf('>')) s = s.slice(0, lt);
  const amp = s.lastIndexOf('&');
  if (amp > s.lastIndexOf(';') && amp >= s.length - ENTITY_REACH) s = s.slice(0, amp);
  return s;
}

/** A feed description as blocks; [] for an empty one. */
export function showNotes(raw: string | null | undefined): Block[] {
  if (!raw || !/\S/.test(raw)) return [];
  const input = cut(raw);
  if (!looksLikeHtml(input)) return blocksFromText(decodeEntities(input));
  if (typeof DOMParser === 'undefined') return blocksFromText(plainText(input));
  return blocksFromTree(new DOMParser().parseFromString(input, 'text/html').body);
}
