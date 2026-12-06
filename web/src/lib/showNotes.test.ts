// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  MAX_BLOCKS,
  MAX_INPUT,
  blocksFromText,
  blocksFromTree,
  decodeEntities,
  linkify,
  looksLikeHtml,
  safeHref,
  showNotes,
} from './showNotes.ts';
import { darknet, invisible } from './showNotes.fixtures.ts';
import { readFileSync } from 'node:fs';
import { episodeHref, episodeLink, hasTokenQuery, TOKEN_PARAMS } from './episodeLink.ts';

// Nodes shaped as the DOM gives them: element names upper-cased.
const el = (name, attrs = {}, children = []) => ({
  nodeType: 1,
  nodeName: name.toUpperCase(),
  nodeValue: null,
  childNodes: children,
  getAttribute: (n) => attrs[n] ?? null,
});
const txt = (value) => ({ nodeType: 3, nodeName: '#text', nodeValue: value, childNodes: [] });
const body = (...children) => el('body', {}, children);
const p = (...children) => el('p', {}, children);
const a = (href, ...children) => el('a', { href }, children);
const strong = (text) => el('strong', {}, [txt(text)]);
const br = () => el('br');

const T = (text) => ({ text });
const L = (text, href) => ({ text, href });
const P = (...parts) => ({ kind: 'p', parts });

test('looksLikeHtml wants a complete tag', () => {
  for (const s of ['a < b', 'x<y', '<3', 'a > b']) assert.equal(looksLikeHtml(s), false, s);
  for (const s of ['<p>a</p>', 'a<br/>b', '</p>', '<a href="x">y</a>']) assert.equal(looksLikeHtml(s), true, s);
});

test('decodeEntities without a DOM decodes a fixed subset', () => {
  assert.equal(decodeEntities('a &amp; b &lt;c&gt; &quot;d&quot; &#39;e&apos; f&nbsp;g'), 'a & b <c> "d" \'e\' f g');
  assert.equal(decodeEntities('caf&#233; caf&#xE9;'), 'café café');
  for (const s of ['&#0;', '&#xD800;', '&#x110000;', '&foo;']) assert.equal(decodeEntities(s), s);
});

test('blocksFromText splits on blank lines and links bare URLs', () => {
  assert.deepEqual(blocksFromText('one\ntwo\n\nthree\n  \n\nfour'), [P(T('one two')), P(T('three')), P(T('four'))]);
  assert.deepEqual(blocksFromText('See https://x.org/a.'), [P(T('See '), L('https://x.org/a', 'https://x.org/a'), T('.'))]);
  assert.deepEqual(blocksFromText('(see https://x.org/a)'), [P(T('(see '), L('https://x.org/a', 'https://x.org/a'), T(')'))]);
  const wiki = 'https://en.wikipedia.org/wiki/Foo_(bar)';
  assert.deepEqual(blocksFromText(wiki), [P(L(wiki, wiki))]);
  assert.deepEqual(blocksFromText('javascript:alert(1)'), [P(T('javascript:alert(1)'))]);
});

test('showNotes keeps paragraphs of plain text with entities and stray <', () => {
  assert.deepEqual(showNotes('Tom &amp; Jerry\n\nx<y'), [P(T('Tom & Jerry')), P(T('x<y'))]);
  assert.deepEqual(showNotes('   '), []);
  assert.deepEqual(showNotes(null), []);
});

test('safeHref keeps absolute http(s) only', () => {
  assert.equal(safeHref(' https://Example.COM '), 'https://example.com/');
  assert.equal(safeHref('http://x.org/a?b=1'), 'http://x.org/a?b=1');
  for (const s of ['javascript:alert(1)', 'data:text/html,x', 'mailto:a@b.c', '/relative', '//host/x', '', null]) {
    assert.equal(safeHref(s), null, String(s));
  }
});

test('linkify', () => {
  assert.deepEqual(linkify('a https://x.org b http://y.org'), [
    T('a '), L('https://x.org', 'https://x.org/'), T(' b '), L('http://y.org', 'http://y.org/'),
  ]);
  assert.deepEqual(linkify('no links'), [T('no links')]);
});

test('the input is cut outside tags and entities', () => {
  const pad = 'x'.repeat(MAX_INPUT - 5);
  assert.deepEqual(showNotes(`${pad}<a href="https://x.org">y</a>`), [P(T(pad))]);
  const plain = 'y'.repeat(MAX_INPUT - 3);
  assert.deepEqual(showNotes(`${plain}&amp; more`), [P(T(plain))]);
});

test('br: one is a space, two end the paragraph', () => {
  assert.deepEqual(blocksFromTree(body(p(txt('a'), br(), txt('b')))), [P(T('a b'))]);
  assert.deepEqual(blocksFromTree(body(p(txt('a'), br(), br(), txt('b')))), [P(T('a')), P(T('b'))]);
  assert.deepEqual(
    blocksFromTree(body(p(txt('a'), br(), txt(' '), br(), txt(' b')))),
    [P(T('a')), P(T('b'))],
  );
});

test('containers: headings and list items', () => {
  assert.deepEqual(
    blocksFromTree(body(el('h3', {}, [txt('Links: '), a('https://x.org', txt('X'))]))),
    [{ kind: 'h', parts: [T('Links: '), L('X', 'https://x.org/')] }],
  );
  assert.deepEqual(
    blocksFromTree(body(el('ul', {}, [el('li', {}, [txt('a'), br(), br(), txt('b')]), el('li', {}, [p(txt('c'))])]))),
    [{ kind: 'li', parts: [T('a b')] }, { kind: 'li', parts: [T('c')] }],
  );
  assert.deepEqual(
    blocksFromTree(body(el('h3', {}, [txt('x'), br(), br(), txt('y')]))),
    [{ kind: 'h', parts: [T('x y')] }],
  );
  assert.deepEqual(
    blocksFromTree(body(el('ul', {}, [el('li', {}, [txt('outer'), el('ul', {}, [el('li', {}, [txt('inner')])])])]))),
    [{ kind: 'li', parts: [T('outer inner')] }],
  );
});

test('anchors', () => {
  assert.deepEqual(blocksFromTree(body(p(a('https://x.org/a')))), [P(L('https://x.org/a', 'https://x.org/a'))]);
  assert.deepEqual(blocksFromTree(body(p(a('javascript:alert(1)', txt('click'))))), [P(T('click'))]);
  assert.deepEqual(
    blocksFromTree(body(p(a('https://x.org', txt('one')), txt(' '), a('https://y.org', txt('two'))))),
    [P(L('one', 'https://x.org/'), T(' '), L('two', 'https://y.org/'))],
  );
  assert.deepEqual(
    blocksFromTree(body(p(a('https://x.org', txt('go '), el('button', {}, [txt('Buy')]), strong('now'))))),
    [P(L('go now', 'https://x.org/'))],
  );
});

test('skipped elements, spacers and non-breaking spaces', () => {
  assert.deepEqual(
    blocksFromTree(body(el('script', {}, [txt('x()')]), el('style', {}, [txt('p{}')]), p(txt('kept')),
      el('select', {}, [el('option', {}, [txt('one')])]))),
    [P(T('kept'))],
  );
  assert.deepEqual(blocksFromTree(body(p(txt(' ')), p(txt('a  b')))), [P(T('a b'))]);
});

test('text around blocks and blank lines inside text nodes', () => {
  assert.deepEqual(blocksFromTree(body(txt('before'), p(txt('inside')), txt('after'))), [
    P(T('before')), P(T('inside')), P(T('after')),
  ]);
  assert.deepEqual(blocksFromTree(body(txt('one\n\ntwo\n \n\n\nthree'))), [P(T('one')), P(T('two')), P(T('three'))]);
});

test('a table gives one block per cell', () => {
  const row = el('tr', {}, [el('td', {}, [txt('left')]), el('td', {}, [txt('right')])]);
  assert.deepEqual(blocksFromTree(body(el('table', {}, [el('tbody', {}, [row])]))), [P(T('left')), P(T('right'))]);
});

test(`at most ${MAX_BLOCKS} blocks`, () => {
  const many = Array.from({ length: MAX_BLOCKS + 1 }, (_, i) => p(txt(`n${i + 1}`)));
  const blocks = blocksFromTree(body(...many));
  assert.equal(blocks.length, MAX_BLOCKS);
  assert.deepEqual(blocks.at(-1), P(T(`n${MAX_BLOCKS}`)));
  const text = Array.from({ length: MAX_BLOCKS + 1 }, (_, i) => `n${i}`).join('\n\n');
  assert.equal(blocksFromText(text).length, MAX_BLOCKS);
});

// The trees the HTML parser builds for the two fixtures' raw descriptions.
const darknetTree = () => {
  const sup = 'Support for this show comes from ';
  return body(
    p(txt("S1REN breaks into some of the most secure places in the U.S., and companies pay her to do it. But sometimes the doors she opens lead to things she wishes she'd never seen.")),
    p(txt("S1REN's Personal Site: "), a('https://SirenSecurity.io/', strong('SirenSecurity.io'))),
    p(txt("S1REN's Discord Server: "), a('https://discord.gg/BMe2zaNYDh', strong('discord.gg/BMe2zaNYDh'))),
    p(br()),
    el('h3', {}, [txt('Sponsors')]),
    p(
      txt(sup), a('https://ramp.com/darknet', strong('Ramp')),
      txt('. Ramp is a financial operations platform bringing spending visibility and control to AI. With Ramp, you can see spending across AI providers and set real-time controls and guardrails by team and model. Stop guessing where your AI spend is going. Get started with Ramp. Learn more at '),
      a('https://ramp.com/darknet', strong('ramp.com/darknet')), txt('.'), br(), br(),
      txt(sup), a('https://threatlocker.com/Darknet', strong('ThreatLocker')),
      txt('. ThreatLocker is a Zero Trust Platform that gives organizations control over what can run and what users and devices can access. It combines prevention with real time detection and automated response, helping security teams stop unauthorized activity and quickly contain compromised machines. Learn how ThreatLocker can strengthen your defenses at '),
      a('https://threatlocker.com/Darknet', strong('threatlocker.com/Darknet')), txt('.'), br(), br(),
      txt(sup), a('https://tracebit.com/darknet', strong('Tracebit')),
      txt('. Tracebit specializes in deception technology, designed to make your environment fight back against AI agents. Planting decoys across your cloud, fake credentials and secrets that nothing legitimate ever touches, the tools incorporate "digital bombs" designed to trip up, delay and disrupt AI hackers. Read the research at '),
      a('https://tracebit.com/darknet', strong('tracebit.com/darknet')), txt('.'),
    ),
    p(a('https://darknetdiaries.com/sponsors/', strong('View all active sponsors.')), br(), br()),
    el('h3', {}, [txt('Sources')]),
    p(txt('Full list of sources on the show page: '), a('https://darknetdiaries.com/episode/183/', strong('https://darknetdiaries.com/episode/183/'))),
  );
};

const invisibleTree = () => {
  const i = (text) => el('i', {}, [txt(text)]);
  return body(
    p(
      txt('In the 1990s, a new pack of trading cards landed in shops across America. But the cards didn\'t have basketball stars or Star Wars characters. They featured generals, fighter jets, and politicians – all drawn from a real war that was still being fought. Producer '),
      a('https://www.ramtinarablouei.com/', txt('Ramtin Arablouei')),
      txt(' (co-creator of the NPR show, '),
      a('https://www.npr.org/podcasts/510333/throughline', i('Throughline')),
      txt(') tells the story of the Desert Storm trading cards, and how entertainment, patriotism, and 24 hour news came together to change how we consume war.'),
    ),
    p(
      a('https://99pi.org/100', i('A History of the United States in 100 Objects')), txt(' is a production of '),
      a('https://99percentinvisible.org', txt('99% Invisible')), txt(' and '),
      a('https://www.bbcstudios.com/', txt('BBC Studios')), txt('.'),
    ),
    txt('\n'),
    p(),
    p(
      txt('Subscribe to SiriusXM Podcasts+ to listen to new episodes of 99% Invisible ad-free and a whole week early. '),
      br(), br(),
      txt('Start a free trial now on Apple Podcasts or by visiting '),
      a('http://siriusxm.com/podcastsplus.', txt('siriusxm.com/podcastsplus')), txt('. '),
    ),
    p(),
    br(),
    txt(' '),
    p(
      txt('Hosted by Simplecast, an AdsWizz company. See '), a('https://pcm.adswizz.com', txt('pcm.adswizz.com')),
      txt(' for information about our collection and use of personal data for advertising.'),
    ),
  );
};

test('the Darknet Diaries fixture', () => {
  assert.deepEqual(blocksFromTree(darknetTree()), darknet.expected);
});

test('the 99% Invisible fixture', () => {
  assert.deepEqual(blocksFromTree(invisibleTree()), invisible.expected);
});

test('episodeHref round-trips both URLs', () => {
  const podcast = 'https://feeds.example.com/show.xml?x=1&y=2';
  const episode = 'https://media.example.com/ep.mp3?a=b&c=d#t=10';
  const href = episodeHref(podcast, episode);
  assert.ok(href.startsWith('/discover/episode?'));
  const params = new URL(href, 'http://rpodder.test').searchParams;
  assert.equal(params.get('podcast'), podcast);
  assert.equal(params.get('url'), episode);
});

test('hasTokenQuery reads only the query', () => {
  assert.equal(hasTokenQuery('https://cdn.example.com/a.mp3?token=abc'), true);
  assert.equal(hasTokenQuery('https://cdn.example.com/a.mp3?x=1&API_KEY=z'), true);
  assert.equal(hasTokenQuery('https://cdn.example.com/a.mp3?ref=feed'), false);
  assert.equal(hasTokenQuery('https://cdn.example.com/7057/c0abbff3-ae98-4e23-a389-5ee0fd824f51/ep.mp3'), false);
});

test('episodeLink leaves tokened and missing episode URLs unlinked', () => {
  const feed = 'https://feeds.example.com/show.xml';
  assert.equal(episodeLink(feed, 'https://cdn.example.com/ep.mp3?token=abc'), null);
  assert.equal(episodeLink(feed, ''), null);
  assert.equal(episodeLink(feed, null), null);
  // A History row whose action stored no podcast URL keeps its fallback.
  assert.equal(episodeLink('', 'https://cdn.example.com/ep.mp3'), null);
  assert.equal(episodeLink(feed, 'https://cdn.example.com/ep.mp3'), episodeHref(feed, 'https://cdn.example.com/ep.mp3'));
});

test('safeHref refuses links with credentials', () => {
  assert.equal(safeHref('http://user:pass@example.com/x'), null);
  assert.equal(safeHref('https://user@example.com/'), null);
  assert.equal(safeHref('https://example.com/@user'), 'https://example.com/@user');
});

test('TOKEN_PARAMS is the server list', () => {
  // The Rust list, read from its source: a name added there must be added here.
  const rust = readFileSync(new URL('../../../crates/rpodder-core/src/privacy.rs', import.meta.url), 'utf8');
  const block = rust.match(/const TOKEN_PARAMS: \[&str; (\d+)\] = \[([^\]]*)\]/);
  assert.ok(block, 'TOKEN_PARAMS not found in privacy.rs');
  const names = [...block[2].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.equal(names.length, Number(block[1]));
  assert.deepEqual(TOKEN_PARAMS, names);
});

test('link labels keep a space across br and block children', () => {
  const blocks = blocksFromTree(body(p(
    a('https://example.com/x', txt('one'), el('br'), txt('two')),
    txt(' and '),
    a('https://example.com/y', el('div', {}, [txt('three')]), el('div', {}, [txt('four')])),
  )));
  assert.deepEqual(blocks, [{ kind: 'p', parts: [
    { text: 'one two', href: 'https://example.com/x' },
    { text: ' and ' },
    { text: 'three four', href: 'https://example.com/y' },
  ] }]);
});
