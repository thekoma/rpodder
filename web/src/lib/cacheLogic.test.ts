// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CACHE_GIVE_UP_MS, SILENT_MP3, cacheErrorText, cacheSwitchPatch, cacheWarningText, formatSize, mediaDurationFor, mediaErrorAction,
  needsRefresh, nextPollMs, progressPercent, progressText, recoveryContinues, usageFraction,
} from './cacheLogic.ts';

const MIB = 2 ** 20;
const GIB = 2 ** 30;

test('progressText: a percentage with a total, floored', () => {
  assert.equal(progressText({ received: 12_000_000, total: 36_355_497 }), 'Preparing the episode · 33%');
  assert.equal(progressText({ received: 1, total: 100 }), 'Preparing the episode · 1%');
});

test('progressText: the percentage stays below 100 until the file is stored', () => {
  assert.equal(progressText({ received: 100, total: 100 }), 'Preparing the episode · 99%');
  assert.equal(progressText({ received: 250, total: 100 }), 'Preparing the episode · 99%');
});

test('progressText: megabytes without a total', () => {
  assert.equal(progressText({ received: 12 * MIB, total: null }), 'Preparing the episode · 12 MB');
  assert.equal(progressText({ received: 1.6 * MIB, total: null }), 'Preparing the episode · 2 MB');
  // A total of 0 is no total.
  assert.equal(progressText({ received: 3 * MIB, total: 0 }), 'Preparing the episode · 3 MB');
});

test('progressText: nothing received yet (queued) says only that it is preparing', () => {
  assert.equal(progressText({ received: 0, total: null }), 'Preparing the episode');
  assert.equal(progressText({ received: 0, total: 36_355_497 }), 'Preparing the episode');
});

test('needsRefresh: only a ready view whose URL expires within 2 minutes', () => {
  const now = Date.parse('2026-12-02T12:00:00Z');
  const ready = (expires_at) => ({ state: 'ready', id: 'e', url: 'https://s3/x', expires_at, match: 'identical' });
  assert.equal(needsRefresh(ready(null), now), false);
  assert.equal(needsRefresh(ready('2026-12-02T12:02:00Z'), now), true);
  assert.equal(needsRefresh(ready('2026-12-02T12:02:00.001Z'), now), false);
  assert.equal(needsRefresh(ready('2026-12-02T11:59:00Z'), now), true);
  assert.equal(needsRefresh(ready('2026-12-02T18:00:00Z'), now), false);
  assert.equal(needsRefresh(ready('not a date'), now), false);
  assert.equal(needsRefresh({ state: 'preparing', id: 'e', received: 0, total: null }, now), false);
  assert.equal(needsRefresh({ state: 'off' }, now), false);
  assert.equal(needsRefresh(null, now), false);
});

test('nextPollMs: every second for the first 30 s, then every 3 s', () => {
  assert.equal(nextPollMs(0), 1000);
  assert.equal(nextPollMs(29_999), 1000);
  assert.equal(nextPollMs(30_000), 3000);
  assert.equal(nextPollMs(10 * 60_000), 3000);
});

test('CACHE_GIVE_UP_MS is 20 minutes', () => {
  assert.equal(CACHE_GIVE_UP_MS, 20 * 60_000);
});

test('SILENT_MP3 is an MPEG-1 Layer III data URI', () => {
  const prefix = 'data:audio/mpeg;base64,';
  assert.ok(SILENT_MP3.startsWith(prefix));
  const bytes = Buffer.from(SILENT_MP3.slice(prefix.length), 'base64');
  // Three frames of 104/105 bytes (32 kbit/s at 44.1 kHz), each starting with the MPEG-1 Layer III sync 0xFFFB.
  assert.equal(bytes.length, 313);
  for (const at of [0, 104, 209]) {
    assert.equal(bytes[at], 0xff, `frame sync at ${at}`);
    assert.equal(bytes[at + 1], 0xfb, `MPEG-1 Layer III at ${at}`);
  }
});

test('progressPercent: the ring value with a total, null (indeterminate) without', () => {
  assert.equal(progressPercent({ received: 12_000_000, total: 36_355_497 }), 33);
  assert.equal(progressPercent({ received: 0, total: 100 }), 0);
  assert.equal(progressPercent({ received: 100, total: 100 }), 99);
  assert.equal(progressPercent({ received: 5, total: null }), null);
  assert.equal(progressPercent({ received: 5, total: 0 }), null);
});

test('cacheErrorText: a reason for each failure, and a fallback', () => {
  assert.match(cacheErrorText('busy'), /too many/i);
  assert.match(cacheErrorText('too_large'), /too large/i);
  assert.match(cacheErrorText('download'), /download/i);
  assert.match(cacheErrorText('store'), /store/i);
  assert.match(cacheErrorText('timeout'), /too long/i);
  assert.ok(cacheErrorText('something new').length > 0);
});

test('formatSize: MB under a GB, GB with one decimal above', () => {
  assert.equal(formatSize(0), '0 MB');
  assert.equal(formatSize(5 * MIB), '5 MB');
  assert.equal(formatSize(1023 * MIB), '1023 MB');
  assert.equal(formatSize(GIB), '1 GB');
  assert.equal(formatSize(12.44 * GIB), '12.4 GB');
  assert.equal(formatSize(20 * GIB), '20 GB');
  assert.equal(formatSize(250.6 * GIB), '251 GB');
});

test('usageFraction: clamped to 0..1, 0 without a limit', () => {
  assert.equal(usageFraction(5, 10), 0.5);
  assert.equal(usageFraction(15, 10), 1);
  assert.equal(usageFraction(-1, 10), 0);
  assert.equal(usageFraction(5, 0), 0);
});

test('cacheWarningText: count, size, date and reason', () => {
  const w = { at: '2026-12-02T10:00:00Z', deleted: 3, freed_bytes: 2.5 * GIB, reason: 'max_gb', still_low: false };
  assert.equal(cacheWarningText(w, '2 Dec 2026'),
    'Deleted 3 episodes (2.5 GB) on 2 Dec 2026 because the size limit was exceeded.');
  assert.equal(cacheWarningText({ ...w, deleted: 1, freed_bytes: 300 * MIB, reason: 'low_space', still_low: true }, '2 Dec 2026'),
    'Deleted 1 episode (300 MB) on 2 Dec 2026 because the disk was almost full, and the disk is still almost full.');
});

test('mediaDurationFor: the element length only when it plays the episode file', () => {
  assert.equal(mediaDurationFor(1800.5, true, 1790), 1800.5);
  // The silent unlock clip (or no source) is not the episode: the feed length, or nothing.
  assert.equal(mediaDurationFor(0.078, false, 1790), 1790);
  assert.equal(mediaDurationFor(0.078, false, null), null);
  assert.equal(mediaDurationFor(0.078, false, undefined), null);
  // Metadata not loaded yet.
  assert.equal(mediaDurationFor(NaN, true, 1790), 1790);
  assert.equal(mediaDurationFor(Infinity, true, null), null);
  assert.equal(mediaDurationFor(0, true, 1790), 1790);
});

test('mediaErrorAction: what a media error does', () => {
  const base = { cacheId: 'e1', restoredIdle: false, wantPlay: true };
  // Not a cached file: the error row, as without the cache.
  assert.equal(mediaErrorAction({ ...base, cacheId: null }), 'fail');
  // A cached file while playing (or about to): ask the cache again; its answer decides.
  assert.equal(mediaErrorAction(base), 'recover');
  // A restore that was never played never downloads: back to the publisher's file, paused.
  assert.equal(mediaErrorAction({ ...base, restoredIdle: true, wantPlay: false }), 'publisher');
  // Play was pressed after the restore: that is playing.
  assert.equal(mediaErrorAction({ ...base, restoredIdle: true, wantPlay: true }), 'recover');
});

test('recoveryContinues: the answers that keep the episode going after a media error', () => {
  // First recovery: the cache's file again, or the publisher's when the cache is off.
  assert.equal(recoveryContinues({ state: 'ready', id: 'e1' }, null), true);
  assert.equal(recoveryContinues({ state: 'preparing', id: 'e1' }, null), true);
  assert.equal(recoveryContinues({ state: 'off' }, null), true);
  for (const view of [{ state: 'failed', id: 'e1' }, { state: 'none' }, { state: 'busy' }, null, undefined]) {
    assert.equal(recoveryContinues(view, null), false, JSON.stringify(view));
  }
  // The entry already failed after a recovery: the same entry again is the error row, off still plays on.
  assert.equal(recoveryContinues({ state: 'off' }, 'e1'), true);
  assert.equal(recoveryContinues({ state: 'ready', id: 'e1' }, 'e1'), false);
  assert.equal(recoveryContinues({ state: 'preparing', id: 'e1' }, 'e1'), false);
  assert.equal(recoveryContinues({ state: 'ready', id: 'e2' }, 'e1'), true);
});

test('cacheSwitchPatch: null when the choice is the configuration, else 1 or 0', () => {
  assert.equal(cacheSwitchPatch(true, 1), null);
  assert.equal(cacheSwitchPatch(false, 1), 0);
  assert.equal(cacheSwitchPatch(true, 0), 1);
  assert.equal(cacheSwitchPatch(false, 0), null);
});
