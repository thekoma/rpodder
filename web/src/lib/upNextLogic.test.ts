// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  advanceTarget,
  cueTarget,
  dropIndex,
  indexOfUrl,
  itemLabel,
  labelText,
  moveItem,
  movedMessage,
  playableHead,
  resumeInfo,
  toPlayerEpisode,
  totalSeconds,
} from './upNextLogic.ts';

const item = (n, extra = {}) => ({
  episode_id: `0190000${n}-0000-7000-8000-000000000000`,
  podcast_id: 'p',
  podcast_url: 'https://example.com/feed',
  podcast_title: 'Show',
  podcast_logo_url: null,
  episode_url: `https://example.com/ep${n}.mp3`,
  title: `Episode ${n}`,
  duration: 600,
  released: null,
  ...extra,
});
const ready = (items, owner = 'Alice') => ({ owner, state: 'ready', items });

test('moveItem: `to` is the final index', () => {
  assert.deepEqual(moveItem(['a', 'b', 'c'], 0, 1), ['b', 'a', 'c']);
  assert.deepEqual(moveItem(['a', 'b', 'c'], 2, 0), ['c', 'a', 'b']);
  assert.deepEqual(moveItem(['a', 'b', 'c'], 0, 2), ['b', 'c', 'a']);
});

test('moveItem: same place gives an equal copy, and the input is left alone', () => {
  const list = ['a', 'b', 'c'];
  const out = moveItem(list, 1, 1);
  assert.deepEqual(out, list);
  assert.notEqual(out, list);
  moveItem(list, 0, 2);
  assert.deepEqual(list, ['a', 'b', 'c']);
});

test('moveItem: out-of-range indexes are clamped or ignored', () => {
  assert.deepEqual(moveItem(['a', 'b'], 5, 0), ['a', 'b']);
  assert.deepEqual(moveItem(['a', 'b'], 0, 9), ['b', 'a']);
});

test('dropIndex counts the midpoints above the pointer', () => {
  // Item 0 of three lifted; the others' midpoints are at 150 and 250.
  assert.equal(dropIndex([150, 250], 100), 0);
  assert.equal(dropIndex([150, 250], 200), 1);
  assert.equal(dropIndex([150, 250], 300), 2);
  assert.deepEqual(moveItem(['a', 'b', 'c'], 0, dropIndex([150, 250], 200)), ['b', 'a', 'c']);
});

test('dropIndex: a pointer on a midpoint stays above it, and no others gives 0', () => {
  assert.equal(dropIndex([150, 250], 150), 0);
  assert.equal(dropIndex([], 500), 0);
});

test('totalSeconds adds the known durations only', () => {
  assert.equal(totalSeconds([item(1), item(2, { duration: null }), item(3, { duration: 30 })]), 630);
  assert.equal(totalSeconds([]), 0);
});

test('indexOfUrl matches normalised URLs', () => {
  const items = [item(1), item(2)];
  assert.equal(indexOfUrl(items, 'https://EXAMPLE.com/ep2.mp3'), 1);
  assert.equal(indexOfUrl(items, 'https://example.com/ep9.mp3'), -1);
});

test('toPlayerEpisode maps the fields and refuses non-http URLs', () => {
  assert.deepEqual(toPlayerEpisode(item(1, { podcast_logo_url: 'https://example.com/a.png' })), {
    url: 'https://example.com/ep1.mp3',
    title: 'Episode 1',
    podcastUrl: 'https://example.com/feed',
    podcastTitle: 'Show',
    imageUrl: 'https://example.com/a.png',
    duration: 600,
  });
  const bare = toPlayerEpisode(item(1, { duration: null }));
  assert.equal(bare.imageUrl, undefined);
  assert.equal(bare.duration, undefined);
  assert.equal(toPlayerEpisode(item(1, { episode_url: 'javascript:alert(1)' })), null);
  assert.equal(toPlayerEpisode(null), null);
});

test('playableHead skips unplayable items and the excepted URL', () => {
  const bad = item(1, { episode_url: 'ftp://example.com/x' });
  assert.equal(playableHead([bad, item(2), item(3)]).title, 'Episode 2');
  assert.equal(playableHead([item(2), item(3)], 'https://example.com/ep2.mp3').title, 'Episode 3');
  assert.equal(playableHead([item(2)], 'https://example.com/ep2.mp3'), null);
  assert.equal(playableHead([]), null);
});

test('itemLabel follows the analysis state', () => {
  const a = (state, extra = {}) => item(1, { analysis: { state, analysable: true, ...extra } });
  assert.equal(itemLabel(item(1), 0), null);
  assert.deepEqual(itemLabel(a('done', { segments: 3 }), 0), { kind: 'cuts', count: 3 });
  assert.deepEqual(itemLabel(a('done', { segments: 0 }), 0), { kind: 'nocuts' });
  assert.deepEqual(itemLabel(a('done'), 0), { kind: 'nocuts' });
  assert.deepEqual(itemLabel(a('learning'), 0), { kind: 'learning' });
  assert.deepEqual(itemLabel(a('queued'), 0), { kind: 'analysing' });
  assert.deepEqual(itemLabel(a('running'), 0), { kind: 'analysing' });
  assert.deepEqual(itemLabel(a('waiting'), 0), { kind: 'waiting' });
  assert.equal(itemLabel(a('failed'), 0), null);
  assert.equal(itemLabel(a('unsupported'), 0), null);
});

test('itemLabel: "later" only from the 4th item, and only when analysable', () => {
  const none = item(1, { analysis: { state: 'none', analysable: true } });
  const never = item(1, { analysis: { state: 'none', analysable: false } });
  assert.equal(itemLabel(none, 2), null);
  assert.deepEqual(itemLabel(none, 3), { kind: 'later' });
  assert.equal(itemLabel(never, 5), null);
});

test('labelText gives the words of each label', () => {
  assert.equal(labelText({ kind: 'cuts', count: 1 }), '1 cut');
  assert.equal(labelText({ kind: 'cuts', count: 4 }), '4 cuts');
  assert.equal(labelText({ kind: 'nocuts' }), 'no cuts');
  assert.equal(labelText({ kind: 'learning' }), 'learning the podcast');
  assert.equal(labelText({ kind: 'later' }), 'analysed when it is 3rd');
});

test('movedMessage is 1-based', () => {
  assert.equal(movedMessage(2, 5), 'Moved to position 2 of 5');
});

test('resumeInfo: nothing to resume at 0, finished or unknown', () => {
  const pos = (position, total = null) => ({ position, total, timestamp: '2026-12-01T00:00:00Z', device: null });
  assert.equal(resumeInfo(null, 600), null);
  assert.equal(resumeInfo(pos(0), 600), null);
  assert.equal(resumeInfo(pos(590, 600), null), null);
  assert.deepEqual(resumeInfo(pos(150, 600), null), { at: 150, fraction: 0.25 });
  assert.deepEqual(resumeInfo(pos(150), 300), { at: 150, fraction: 0.5 });
  assert.deepEqual(resumeInfo(pos(150), null), { at: 150, fraction: null });
});

test('cueTarget: cues the playable head once per user', () => {
  const list = ready([item(1), item(2)]);
  const base = { username: 'alice', list, playerBusy: false, closed: false, cued: null };
  const target = cueTarget(base);
  assert.equal(target.item.title, 'Episode 1');
  assert.equal(target.key, `alice:${item(1).episode_id}`);
  assert.equal(cueTarget({ ...base, cued: target.key }), null);
  assert.equal(cueTarget({ ...base, username: 'Bob', list: ready([item(1)], 'Bob') }).key, `bob:${item(1).episode_id}`);
});

test('cueTarget: nothing when the player is busy, closed, the list is not ready or not the user\'s', () => {
  const base = { username: 'alice', list: ready([item(1)]), playerBusy: false, closed: false, cued: null };
  assert.equal(cueTarget({ ...base, playerBusy: true }), null);
  assert.equal(cueTarget({ ...base, closed: true }), null);
  assert.equal(cueTarget({ ...base, username: null }), null);
  assert.equal(cueTarget({ ...base, list: { ...base.list, state: 'loading' } }), null);
  assert.equal(cueTarget({ ...base, list: ready([item(1)], 'bob') }), null);
  assert.equal(cueTarget({ ...base, list: ready([]) }), null);
  assert.equal(cueTarget({ ...base, list: ready([item(1, { episode_url: 'data:x' })]) }), null);
});

test('advanceTarget: the next playable item after the ended one', () => {
  const list = ready([item(1), item(2)]);
  assert.equal(advanceTarget('alice', list, 'https://example.com/ep9.mp3').url, 'https://example.com/ep1.mp3');
  // A head the player already holds (a cued head that just ended) is skipped.
  assert.equal(advanceTarget('alice', list, 'https://example.com/ep1.mp3').url, 'https://example.com/ep2.mp3');
});

test('advanceTarget: stops at the end, or when the list is not usable', () => {
  assert.equal(advanceTarget('alice', ready([item(1)]), 'https://example.com/ep1.mp3'), null);
  assert.equal(advanceTarget('alice', ready([]), 'https://example.com/ep1.mp3'), null);
  assert.equal(advanceTarget(null, ready([item(1)]), 'https://example.com/ep9.mp3'), null);
  assert.equal(advanceTarget('alice', ready([item(1)]), null), null);
  assert.equal(advanceTarget('alice', { owner: 'alice', state: 'error', items: [item(1)] }, 'x'), null);
  assert.equal(advanceTarget('alice', ready([item(1)], 'bob'), 'https://example.com/ep9.mp3'), null);
});
