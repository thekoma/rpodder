// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  durationMatches, segmentsApply, shouldPoll, mismatchKnown, shouldAskCopy, visibleSegments, segmentAt, markerBoxes, summary, statusLabel,
  statusLed,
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
  // A mismatch with no copy answer yet: the player is about to ask.
  assert.deepEqual(statusLabel(resp('done'), false), {
    text: 'Matching markers…', title: 'Checking this copy against the analysed one',
  });
  assert.deepEqual(statusLabel(resp('learning'), false), {
    text: 'Matching markers…', title: 'Checking this copy against the analysed one',
  });
  assert.deepEqual(statusLabel(resp('done'), false, false, true), {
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

const copy = (status, reason = null) => ({ status, reason });

test('shouldPoll', () => {
  for (const s of ['queued', 'running', 'learning']) assert.equal(shouldPoll(resp(s)), true);
  for (const s of ['done', 'failed', 'unsupported', 'disabled']) assert.equal(shouldPoll(resp(s)), false);
  assert.equal(shouldPoll(resp('done', { copy: copy('pending') })), true);
  assert.equal(shouldPoll(resp('done', { copy: copy('unavailable', 'busy') })), true);
  assert.equal(shouldPoll(resp('done', { copy: copy('unavailable', 'failed') })), false);
  assert.equal(shouldPoll(resp('done', { copy: copy('matched') })), false);
  assert.equal(shouldPoll(resp('done', { copy: null })), false);
});

test('mismatchKnown truth table', () => {
  assert.equal(mismatchKnown(null, 130), false);
  assert.equal(mismatchKnown(resp('done'), 130), true);
  assert.equal(mismatchKnown(resp('learning'), 130), true);
  assert.equal(mismatchKnown(resp('done'), 100), false);
  assert.equal(mismatchKnown(resp('done'), 0), false);
  assert.equal(mismatchKnown(resp('done', { analysed_duration_ms: null }), 130), false);
  for (const s of ['queued', 'running', 'failed', 'unsupported', 'disabled']) {
    assert.equal(mismatchKnown(resp(s), 130), false);
  }
});

test('shouldAskCopy truth table', () => {
  assert.equal(shouldAskCopy(resp('done', { copy: null }), 130, false), true);
  assert.equal(shouldAskCopy(resp('done', { copy: null }), 130, true), false);
  assert.equal(shouldAskCopy(resp('done', { copy: null }), 100, false), false);
  assert.equal(shouldAskCopy(resp('done', { copy: copy('pending') }), 130, false), false);
  assert.equal(shouldAskCopy(resp('queued', { copy: null }), 130, false), false);
  assert.equal(shouldAskCopy(null, 130, false), false);
});

test('statusLabel for copies', () => {
  const l = (c, stopped = false, st = 'done') => statusLabel(resp(st, { copy: c }), false, stopped);
  assert.deepEqual(l(copy('pending')), {
    text: 'Matching markers…', title: 'This copy has different ads; matching it to the analysed one',
  });
  assert.deepEqual(l(copy('pending'), true), {
    text: 'Markers hidden', title: 'Matching this copy is taking long; reopen the episode to try again',
  });
  assert.deepEqual(l(copy('pending'), false, 'learning'), {
    text: 'Matching markers…', title: 'This copy has different ads; matching it to the analysed one',
  });
  const titles = {
    same_copy: "This player measures this file's length differently",
    different_copy: 'The server got a different copy than this player',
    rejected_url: "The server couldn't use this player's copy",
    not_aligned: "This copy doesn't match the analysed one",
    daily_cap: "Today's analysis limit is reached",
    busy: 'Too many requests; trying again',
    failed: 'This copy differs from the analysed one',
  };
  for (const [reason, title] of Object.entries(titles)) {
    assert.deepEqual(l(copy('unavailable', reason)), { text: 'Markers hidden', title });
  }
  assert.equal(l(copy('unavailable', null)).title, 'This copy differs from the analysed one');
  const segs = [seg('intro', 0, 1)];
  assert.deepEqual(statusLabel(resp('done', { segments: segs, copy: copy('matched') }), true), {
    text: '1 intro marked', title: 'Recurring segments found by audio analysis, matched to this copy',
  });
  assert.deepEqual(statusLabel(resp('done', { copy: copy('pending') }), true), {
    text: 'No segments', title: 'No recurring jingles or ads found',
  });
});

test('statusLed: working, hidden, error, or none', () => {
  const withCopy = (status, reason = null) => resp('done', { copy: copy(status, reason) });
  assert.equal(statusLed(null, null), null);
  assert.equal(statusLed(resp('disabled'), null), null);
  assert.equal(statusLed(resp('queued'), null), 'working');
  assert.equal(statusLed(resp('running'), null), 'working');
  assert.equal(statusLed(resp('failed'), null), 'error');
  assert.equal(statusLed(resp('unsupported'), null), 'error');
  // Ready, empty or still learning: no LED; the markers (or their absence) speak.
  assert.equal(statusLed(resp('done'), true), null);
  assert.equal(statusLed(resp('learning'), true), null);
  assert.equal(statusLed(resp('done'), null), null);
  // A mismatch: checking, matching, retrying a full queue, or hidden.
  assert.equal(statusLed(resp('done'), false), 'working');
  assert.equal(statusLed(resp('learning'), false), 'working');
  assert.equal(statusLed(withCopy('pending'), false), 'working');
  assert.equal(statusLed(withCopy('pending'), false, true), 'hidden');
  assert.equal(statusLed(withCopy('unavailable', 'busy'), false), 'working');
  assert.equal(statusLed(withCopy('unavailable', 'different_copy'), false), 'hidden');
  assert.equal(statusLed(withCopy('matched'), true), null);
  // Asked, but the answer carried no copy: nothing more will come.
  assert.equal(statusLed(resp('done'), false, false, true), 'hidden');
});

// A response for a cache entry (`cache_entry: true`) refers to the file the server holds: its `copy` says
// whether the segments apply, whatever length the browser measures (VBR MP3 estimates differ).
const cached = (copy, extra = {}) => resp('done', { cache_entry: true, copy, segments: [seg('ad', 1000, 5000)], ...extra });
const matched = { status: 'matched', reason: null };
const pendingCopy = { status: 'pending', reason: null };
const notAligned = { status: 'unavailable', reason: 'not_aligned' };

test('segmentsApply: without cache_entry it is durationMatches', () => {
  assert.equal(segmentsApply(null, 100), null);
  assert.equal(segmentsApply(resp('done'), 100), true);
  assert.equal(segmentsApply(resp('done'), 130), false);
  assert.equal(segmentsApply(resp('done'), 0), null);
  assert.equal(segmentsApply(resp('done', { copy: matched }), 130), false);
});

test('segmentsApply: a cache entry bypasses the length check and follows its copy status', () => {
  assert.equal(segmentsApply(cached(matched), 130), true);
  assert.equal(segmentsApply(cached(matched), 0), true);
  assert.equal(segmentsApply(cached(pendingCopy), 100), false);
  assert.equal(segmentsApply(cached(notAligned), 100), false);
  // No copy at all: back to the length check.
  assert.equal(segmentsApply(cached(null), 100), true);
  assert.equal(segmentsApply(cached(null), 130), false);
});

test('visibleSegments and mismatchKnown follow a cache entry', () => {
  assert.equal(visibleSegments(cached(matched), 130).length, 1);
  assert.deepEqual(visibleSegments(cached(pendingCopy), 100), []);
  assert.equal(mismatchKnown(cached(matched), 130), false);
  // A known mismatch with a copy answer never asks the server about the copy.
  assert.equal(shouldAskCopy(cached(notAligned), 100, false), false);
});

test('statusLabel and statusLed for a cache entry', () => {
  const label = (r) => statusLabel(r, segmentsApply(r, 130));
  const led = (r) => statusLed(r, segmentsApply(r, 130));
  assert.equal(label(cached(matched)).text, '1 ad marked');
  assert.equal(led(cached(matched)), null);
  assert.equal(label(cached(pendingCopy, { segments: [] })).text, 'Matching markers…');
  assert.equal(led(cached(pendingCopy, { segments: [] })), 'working');
  assert.equal(label(cached(notAligned, { segments: [] })).text, 'Markers hidden');
  assert.equal(led(cached(notAligned, { segments: [] })), 'hidden');
  // The episode itself is still being analysed.
  assert.equal(label(cached(pendingCopy, { status: 'queued', segments: [] })).text, 'Analysing…');
});
