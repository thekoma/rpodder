// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { adsPerHour, barParts, bucketLabel, bucketTitle, formatDay, formatHours, phoneMonthLabels } from './listening.ts';

const bucket = (start, listened, ad) => ({ start, listened_seconds: listened, ad_seconds: ad });

test('formatDay reads the date as a UTC day', () => {
  assert.equal(formatDay('2026-12-02'), '2 Dec 2026');
  assert.equal(formatDay('2026-03-01'), '1 Mar 2026');
});

test('formatHours rounds down and pads minutes', () => {
  assert.equal(formatHours(0), '0 h');
  assert.equal(formatHours(30), '<1 m');
  assert.equal(formatHours(1500), '25 m');
  assert.equal(formatHours(11_100), '3 h 05 m');
  assert.equal(formatHours(33_900), '9 h 25 m');
  assert.equal(formatHours(1_483_200), '412 h');
});

test('adsPerHour divides by browser time', () => {
  assert.equal(adsPerHour(100, 0), '—');
  assert.equal(adsPerHour(0, 3600), 'none skipped');
  assert.equal(adsPerHour(11_100, 345_600), '1 m 56 s');
  assert.equal(adsPerHour(120, 36_000), '12 s');
  assert.equal(adsPerHour(1, 36_000), '<1 s');
});

test('bucketLabel thins day labels and marks the year on months', () => {
  assert.equal(bucketLabel('2026-11-03', 'day', 0, 30), '3');
  assert.equal(bucketLabel('2026-11-04', 'day', 1, 30), '');
  assert.equal(bucketLabel('2026-11-08', 'day', 5, 30), '8');
  assert.equal(bucketLabel('2026-12-02', 'day', 29, 30), '2');
  assert.equal(bucketLabel('2026-01-01', 'month', 0, 12), 'Jan ’26');
  assert.equal(bucketLabel('2026-02-01', 'month', 1, 12), 'Feb');
  assert.equal(bucketLabel('2025-10-01', 'month', 0, 15), 'Oct ’25');
  assert.equal(bucketLabel('2026-01-01', 'month', 3, 15), 'Jan ’26');
  assert.equal(bucketLabel('2025-01-01', 'year', 1, 3), '2025');
});

/** `count` month starts from `first` (`YYYY-MM`), as the server sends them. */
const months = (first, count) => Array.from({ length: count }, (_, i) => {
  const d = new Date(`${first}-01T00:00:00Z`);
  d.setUTCMonth(d.getUTCMonth() + i);
  return d.toISOString().slice(0, 10);
});
const marks = (shown) => shown.map((s) => (s ? 'x' : '.')).join('');

test('phoneMonthLabels keeps every year label and never two side by side', () => {
  assert.equal(marks(phoneMonthLabels(months('2026-01', 12))), 'xxxxxxxxxxxx');
  // Nov ’25 … Dec ’26: Jan ’26 falls on an even index.
  assert.equal(marks(phoneMonthLabels(months('2025-11', 14))), 'x.x.x.x.x.x.x.');
  // Dec ’24 first: it gives way to Jan ’25, and Jan ’26 shows on an odd index.
  assert.equal(marks(phoneMonthLabels(months('2024-12', 14))), '.x.x.x.x.x.x.x');
  // Feb ’25 first: Dec ’25 stays blank so it doesn't touch Jan ’26.
  assert.equal(marks(phoneMonthLabels(months('2025-02', 15))), 'x.x.x.x.x..x.x.');
});

test('bucketTitle names the bucket and its figures', () => {
  assert.equal(
    bucketTitle(bucket('2026-12-02', 3900, 180), 'day'),
    '2 Dec 2026: 1 h 05 m listened, 3 m of ads skipped',
  );
  assert.equal(bucketTitle(bucket('2026-01-01', 0, 0), 'month'), 'January 2026: nothing listened');
  assert.equal(bucketTitle(bucket('2025-01-01', 7200, 0), 'year'), '2025: 2 h 00 m listened');
});

test('barParts scales to the largest bucket and keeps small parts visible', () => {
  assert.deepEqual(barParts(bucket('2026-01-01', 3600, 0), 7200, 200), { listenedPx: 100, adPx: 0 });
  assert.deepEqual(barParts(bucket('2026-01-01', 5000, 2200), 7200, 200), { listenedPx: 139, adPx: 61 });
  assert.deepEqual(barParts(bucket('2026-01-01', 1, 1), 7200, 200), { listenedPx: 1, adPx: 1 });
  assert.deepEqual(barParts(bucket('2026-01-01', 7199, 1), 7200, 200), { listenedPx: 199, adPx: 1 });
  assert.deepEqual(barParts(bucket('2026-01-01', 10, 5), 0, 200), { listenedPx: 0, adPx: 0 });
});
