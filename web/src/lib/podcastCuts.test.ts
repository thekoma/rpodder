// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cutTime, sharePct, mapWidthPct, cutBoxes } from './podcastCuts.ts';

const both = { jingles: true, ads: true };
const cut = (start_ms, end_ms, kind, extra = {}) => ({
  start_ms,
  end_ms,
  kind,
  reported_by_me: false,
  suppressed: false,
  ...extra,
});

test('cutTime: seconds, minutes and seconds, hours and minutes', () => {
  assert.equal(cutTime(0), '0 s');
  assert.equal(cutTime(46_000), '46 s');
  assert.equal(cutTime(64_000), '1 m 04 s');
  assert.equal(cutTime(2_086_000), '34 m 46 s');
  assert.equal(cutTime(7_500_000), '2 h 05 m');
});

test('sharePct: one decimal, a floor for tiny shares, null without audio', () => {
  assert.equal(sharePct(2_086_000, 43_380_000), '4.8 %');
  assert.equal(sharePct(0, 1000), '0 %');
  assert.equal(sharePct(10, 1_000_000), '<0.1 %');
  assert.equal(sharePct(700, 1_000_000), '0.1 %');
  assert.equal(sharePct(5, 0), null);
});

test('mapWidthPct: true scale against the longest, clamped to 1.5..100', () => {
  assert.equal(mapWidthPct(3600, 7200), 50);
  assert.equal(mapWidthPct(60, 7200), 1.5);
  assert.equal(mapWidthPct(7200, 7200), 100);
  assert.equal(mapWidthPct(100, 0), 100);
});

test('cutBoxes: position, width and style of each cut', () => {
  assert.deepEqual(
    cutBoxes({ duration_ms: 100_000, cuts: [cut(0, 5_000, 'intro'), cut(30_000, 60_000, 'ad')] }, 0, both),
    [
      { left: 0, width: 5, style: 'jingle' },
      { left: 30, width: 30, style: 'ad' },
    ],
  );
});

test('cutBoxes: the feed duration stands in for a missing analysed one', () => {
  assert.deepEqual(cutBoxes({ duration_ms: null, cuts: [cut(10_000, 20_000, 'ad')] }, 200_000, both), [
    { left: 5, width: 5, style: 'ad' },
  ]);
});

test('cutBoxes: a cut past the end is clipped or dropped', () => {
  const map = { duration_ms: 100_000, cuts: [cut(90_000, 120_000, 'ad'), cut(120_000, 130_000, 'ad')] };
  assert.deepEqual(cutBoxes(map, 0, both), [{ left: 90, width: 10, style: 'ad' }]);
});

test('cutBoxes: kept cuts, reported ones and outros', () => {
  const one = (c, prefs = both) => cutBoxes({ duration_ms: 100_000, cuts: [c] }, 0, prefs)[0].style;
  assert.equal(one(cut(0, 5_000, 'ad'), { jingles: true, ads: false }), 'kept');
  assert.equal(one(cut(0, 5_000, 'intro', { reported_by_me: true })), 'kept');
  assert.equal(one(cut(0, 5_000, 'outro')), 'jingle');
});

test('cutBoxes: nothing to draw without a map or a length', () => {
  assert.deepEqual(cutBoxes(undefined, 100_000, both), []);
  assert.deepEqual(cutBoxes({ duration_ms: 0, cuts: [cut(0, 5_000, 'ad')] }, 0, both), []);
  assert.deepEqual(cutBoxes({ duration_ms: null, cuts: [cut(0, 5_000, 'ad')] }, 0, both), []);
});
