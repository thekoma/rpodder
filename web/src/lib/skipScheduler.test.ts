// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { decide, chain, eligible } from './skipScheduler.ts';

const seg = (id, kind, s, e, extra = {}) => ({ id, kind, start_ms: s * 1000, end_ms: e * 1000, confidence: 0.9, ...extra });
const base = (over = {}) => ({
  segs: [seg('a', 'ad', 100, 130)], prev: 99.8, now: 100.1, userSeeked: false, justPositioned: false,
  durationS: 1000, prefs: { jingles: true, ads: true }, disarmed: new Set(), ...over,
});

test('a natural crossing skips', () => {
  const d = decide(base());
  assert.equal(d.action, 'skip');
  assert.equal(d.finishes, false);
});

test('a step of more than 1.5 s offers', () => {
  assert.equal(decide(base({ prev: 98, now: 100.1 })).action, 'offer');
});

test('a user seek into a segment offers', () => {
  assert.equal(decide(base({ userSeeked: true })).action, 'offer');
});

test('justPositioned inside a segment skips', () => {
  assert.equal(decide(base({ prev: 0, now: 110, justPositioned: true })).action, 'skip');
});

test('a disabled kind gives none', () => {
  assert.equal(decide(base({ prefs: { jingles: true, ads: false } })).action, 'none');
  const intro = [seg('i', 'intro', 0, 12)];
  assert.equal(decide(base({ segs: intro, prev: 0, now: 5, justPositioned: true, prefs: { jingles: false, ads: true } })).action, 'none');
});

test('unknown never skips', () => {
  const segs = [seg('u', 'unknown', 100, 130)];
  assert.equal(decide(base({ segs })).action, 'none');
  assert.equal(decide(base({ segs, justPositioned: true })).action, 'none');
});

test('a disarmed segment gives none', () => {
  assert.equal(decide(base({ disarmed: new Set(['a']) })).action, 'none');
});

test('a reported or suppressed segment gives none', () => {
  assert.equal(decide(base({ segs: [seg('a', 'ad', 100, 130, { reported_by_me: true })] })).action, 'none');
  assert.equal(decide(base({ segs: [seg('a', 'ad', 100, 130, { suppressed: true })] })).action, 'none');
});

test('a merged chain lands 1 s before the last end', () => {
  const segs = [seg('a', 'ad', 100, 130), seg('b', 'ad', 130.5, 150), seg('c', 'ad', 152, 170)];
  const d = decide(base({ segs }));
  assert.equal(d.action, 'skip');
  assert.deepEqual(d.chain.map(s => s.id), ['a', 'b']);
  assert.equal(d.to, 149);
});

test('finishes near the end', () => {
  const segs = [seg('o', 'outro', 980, 999)];
  const d = decide(base({ segs, prev: 979.8, now: 980.1, durationS: 1000 }));
  assert.equal(d.action, 'skip');
  assert.equal(d.finishes, true);
  assert.equal(decide(base({ segs: [seg('a', 'ad', 100, 130)], durationS: 1000 })).finishes, false);
});

test('the target is never before now', () => {
  const segs = [seg('a', 'ad', 100, 100.5)];
  const d = decide(base({ segs, now: 100.2 }));
  assert.equal(d.action, 'skip');
  assert.equal(d.to, 100.2);
});

test('chain skips ineligible neighbours', () => {
  const prefs = { jingles: true, ads: true };
  const a = seg('a', 'ad', 100, 130);
  const u = seg('u', 'unknown', 130.2, 140);
  const b = seg('b', 'ad', 140.2, 150);
  assert.deepEqual(chain([a, u, b], a, prefs).map(s => s.id), ['a']);
  assert.equal(eligible(u, prefs), false);
});

test('an intro starting at 0 skips on its first natural tick', () => {
  const segs = [seg('i', 'intro', 0, 12)];
  const d = decide(base({ segs, prev: 0, now: 0.25 }));
  assert.equal(d.action, 'skip');
  assert.equal(d.to, 11);
  assert.equal(decide(base({ segs, prev: 0, now: 0.25, userSeeked: true })).action, 'offer');
  assert.equal(decide(base({ segs, prev: 0, now: 4 })).action, 'offer');
});
