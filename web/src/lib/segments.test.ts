// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  durationMatches, shouldPoll, skipNote, visibleSegments, segmentAt, markerBoxes, summary, statusLabel,
} from './segments.ts';

const seg = (kind, start_ms, end_ms) => ({ id: `${kind}${start_ms}`, start_ms, end_ms, kind, confidence: 0.9 });
const resp = (status, extra = {}) => ({
  status, reason: null, analysed_duration_ms: 100_000, algo_version: 1, segments: [], ...extra,
});

test('durationMatches: tolerance edges and null cases', () => {
  assert.equal(durationMatches(100, 100_000), true);
  assert.equal(durationMatches(102, 100_000), true);
  assert.equal(durationMatches(98, 100_000), true);
  assert.equal(durationMatches(102.01, 100_000), false);
  assert.equal(durationMatches(97.9, 100_000), false);
  assert.equal(durationMatches(0, 100_000), null);
  assert.equal(durationMatches(NaN, 100_000), null);
  assert.equal(durationMatches(Infinity, 100_000), null);
  assert.equal(durationMatches(100, null), null);
});

test('visibleSegments hides markers unless durations match', () => {
  const s = [seg('intro', 0, 10_000)];
  const r = resp('done', { segments: s });
  assert.deepEqual(visibleSegments(r, 100), s);
  assert.deepEqual(visibleSegments(r, 130), []);
  assert.deepEqual(visibleSegments(r, 0), []);
  assert.deepEqual(visibleSegments(null, 100), []);
  assert.deepEqual(visibleSegments(resp('done', { segments: s, analysed_duration_ms: null }), 100), []);
});

test('segmentAt is start-inclusive and end-exclusive', () => {
  const s = [seg('intro', 1000, 5000), seg('ad', 5000, 8000)];
  assert.equal(segmentAt(s, 0.999), null);
  assert.equal(segmentAt(s, 1).kind, 'intro');
  assert.equal(segmentAt(s, 4.999).kind, 'intro');
  assert.equal(segmentAt(s, 5).kind, 'ad');
  assert.equal(segmentAt(s, 8), null);
  assert.equal(segmentAt([], 3), null);
});

test('markerBoxes gives percentages clamped to 0..100', () => {
  const boxes = markerBoxes([seg('intro', 0, 10_000), seg('outro', 90_000, 120_000)], 100);
  assert.deepEqual(boxes, [
    { left: 0, width: 10, kind: 'intro' },
    { left: 90, width: 10, kind: 'outro' },
  ]);
  assert.deepEqual(markerBoxes([seg('ad', 0, 1000)], 0), []);
  assert.deepEqual(markerBoxes([seg('ad', 0, 1000)], -5), []);
});

test('summary grammar', () => {
  assert.equal(summary([]), '');
  assert.equal(summary([seg('intro', 0, 1)]), '1 intro marked');
  assert.equal(summary([seg('ad', 0, 1), seg('ad', 2, 3)]), '2 ads marked');
  assert.equal(summary([seg('outro', 0, 1), seg('intro', 2, 3)]), '1 intro and 1 outro marked');
  assert.equal(
    summary([seg('ad', 0, 1), seg('intro', 0, 1), seg('outro', 0, 1), seg('ad', 2, 3)]),
    '1 intro, 1 outro and 2 ads marked',
  );
  assert.equal(
    summary([seg('unknown', 0, 1), seg('unknown', 2, 3), seg('ad', 0, 1)]),
    '1 ad and 2 other segments marked',
  );
});

test('statusLabel for every status', () => {
  assert.equal(statusLabel(null, null), null);
  assert.equal(statusLabel(resp('disabled'), null), null);
  for (const st of ['queued', 'running']) {
    assert.deepEqual(statusLabel(resp(st), null), { text: 'Analysing…', title: 'This episode is being analysed' });
  }
  assert.deepEqual(statusLabel(resp('learning'), null), {
    text: 'Learning this podcast', title: 'Segments appear once 3 episodes are analysed',
  });
  assert.equal(statusLabel(resp('done'), null), null);
  assert.deepEqual(statusLabel(resp('done'), false), {
    text: 'Markers hidden', title: 'This copy differs from the analysed one',
  });
  assert.deepEqual(statusLabel(resp('done', { segments: [seg('intro', 0, 1)] }), true), {
    text: '1 intro marked', title: 'Recurring segments found by audio analysis',
  });
  assert.deepEqual(statusLabel(resp('done'), true), {
    text: 'No segments', title: 'No recurring jingles or ads found',
  });
});

test('statusLabel for failures maps reasons to titles', () => {
  const t = (status, reason) => statusLabel(resp(status, { reason }), null);
  assert.equal(t('unsupported', 'not_subscribed').text, 'Analysis unavailable');
  assert.equal(t('unsupported', 'not_subscribed').title, 'Subscribe to analyse this podcast');
  for (const r of ['not_audio', 'unsupported_format', 'unsupported_codec']) {
    assert.equal(t('unsupported', r).title, 'Format not supported');
  }
  assert.equal(t('failed', 'http_404').title, "Couldn't analyse this episode");
  assert.equal(t('failed', null).title, "Couldn't analyse this episode");
});

test('shouldPoll', () => {
  for (const s of ['queued', 'running', 'learning']) assert.equal(shouldPoll(s), true);
  for (const s of ['done', 'failed', 'unsupported', 'disabled']) assert.equal(shouldPoll(s), false);
});

test('skipNote explains why a segment is not skipped', () => {
  assert.equal(skipNote(seg('ad', 0, 1), true), '');
  assert.equal(skipNote(seg('ad', 0, 1), false), 'Not skipped');
  assert.equal(skipNote({ ...seg('ad', 0, 1), suppressed: true }, false), 'Not skipped (reported)');
  assert.equal(skipNote({ ...seg('ad', 0, 1), reported_by_me: true }, false), 'Not skipped (reported)');
});
