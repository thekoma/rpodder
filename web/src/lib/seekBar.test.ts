// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cutState, keyTarget, hoverLabel, valueText, spaceToggles } from './seekBar.ts';

const seg = (kind, s, e, extra = {}) => ({ id: `${kind}${s}`, kind, start_ms: s * 1000, end_ms: e * 1000, confidence: 0.9, ...extra });
const prefs = { jingles: true, ads: true };
const base = (over = {}) => ({ skipped: [], disarmed: new Set(), restoredAt: null, prefs, ...over });

test('cutState: explicit skip is skipped', () => {
  const s = seg('ad', 100, 130);
  assert.equal(cutState(s, base({ skipped: [s.id] })), 'skipped');
});

test('cutState: after Undo (disarmed, not skipped) it is kept', () => {
  const s = seg('ad', 100, 130);
  assert.equal(cutState(s, base({ disarmed: new Set([s.id]) })), 'kept');
});

test('cutState: replayed after a skip is kept', () => {
  const s = seg('ad', 100, 130);
  assert.equal(cutState(s, base({ skipped: [], disarmed: new Set([s.id]) })), 'kept');
});

test('cutState: derived after a restore is skipped', () => {
  const s = seg('ad', 100, 130);
  assert.equal(cutState(s, base({ restoredAt: 200 })), 'skipped');
  assert.equal(cutState(s, base({ restoredAt: 130 })), 'skipped');
  assert.equal(cutState(s, base({ restoredAt: 129 })), 'will-skip');
});

test('cutState: derived but disarmed is kept', () => {
  const s = seg('ad', 100, 130);
  assert.equal(cutState(s, base({ restoredAt: 200, disarmed: new Set([s.id]) })), 'kept');
});

test('cutState: an ineligible kind is kept, even before the restored position', () => {
  assert.equal(cutState(seg('ad', 100, 130), base({ prefs: { jingles: true, ads: false }, restoredAt: 200 })), 'kept');
  assert.equal(cutState(seg('unknown', 100, 130), base({ restoredAt: 200 })), 'kept');
});

test('cutState: reported or suppressed is kept', () => {
  assert.equal(cutState(seg('ad', 100, 130, { reported_by_me: true }), base({ restoredAt: 200 })), 'kept');
  assert.equal(cutState(seg('ad', 100, 130, { suppressed: true }), base()), 'kept');
});

test('cutState: eligible and ahead will skip', () => {
  assert.equal(cutState(seg('intro', 0, 12), base()), 'will-skip');
  assert.equal(cutState(seg('ad', 100, 130), base()), 'will-skip');
});

test('keyTarget: every key and the clamping', () => {
  assert.equal(keyTarget('ArrowLeft', 100, 1000), 95);
  assert.equal(keyTarget('ArrowDown', 100, 1000), 95);
  assert.equal(keyTarget('ArrowRight', 100, 1000), 105);
  assert.equal(keyTarget('ArrowUp', 100, 1000), 105);
  assert.equal(keyTarget('PageDown', 100, 1000), 40);
  assert.equal(keyTarget('PageUp', 100, 1000), 160);
  assert.equal(keyTarget('Home', 100, 1000), 0);
  assert.equal(keyTarget('End', 100, 1000), 1000);
  assert.equal(keyTarget('ArrowLeft', 3, 1000), 0);
  assert.equal(keyTarget('PageDown', 30, 1000), 0);
  assert.equal(keyTarget('ArrowRight', 998, 1000), 1000);
  assert.equal(keyTarget('PageUp', 990, 1000), 1000);
  assert.equal(keyTarget('a', 100, 1000), null);
  assert.equal(keyTarget(' ', 100, 1000), null);
});

test('hoverLabel: the four shapes, with 17 s and 75 s', () => {
  assert.equal(hoverLabel(4919, null, null), '1:21:59');
  assert.equal(hoverLabel(4919, seg('ad', 4919, 4936), 'will-skip'), '1:21:59 · Ad, 17 s · will skip');
  assert.equal(hoverLabel(1860, seg('ad', 1860, 1890), 'skipped'), '31:00 · Ad, 30 s · skipped · click to replay');
  assert.equal(hoverLabel(100, seg('intro', 100, 175), 'kept'), '1:40 · Intro, 1:15 · kept');
  assert.equal(hoverLabel(100, seg('outro', 100, 117), 'kept'), '1:40 · Outro, 17 s · kept');
  assert.equal(hoverLabel(100, seg('unknown', 100, 117), 'kept'), '1:40 · Marked segment, 17 s · kept');
});

test('valueText: with and without a segment', () => {
  assert.equal(valueText(3852, 8952, null), '1:04:12 of 2:29:12');
  assert.equal(valueText(65, 600, seg('ad', 60, 80)), '1:05 of 10:00, in ad');
  assert.equal(valueText(65, 600, seg('intro', 60, 80)), '1:05 of 10:00, in intro');
  assert.equal(valueText(65, 600, seg('outro', 60, 80)), '1:05 of 10:00, in outro');
  assert.equal(valueText(65, 600, seg('unknown', 60, 80)), '1:05 of 10:00, in marked segment');
});

test('spaceToggles: the true case and each condition that makes it false', () => {
  const ok = { key: ' ', repeat: false, isComposing: false, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, targetIsPage: true };
  assert.equal(spaceToggles(ok), true);
  for (const bad of [{ key: 'a' }, { repeat: true }, { isComposing: true }, { ctrlKey: true }, { metaKey: true },
    { altKey: true }, { shiftKey: true }, { targetIsPage: false }]) {
    assert.equal(spaceToggles({ ...ok, ...bad }), false);
  }
});
