// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { secondsByKind, reportOnToastChange, takeReport } from './skipReport.ts';

const seg = (kind, s, e) => ({ id: `${kind}${s}`, kind, start_ms: s * 1000, end_ms: e * 1000, confidence: 0.9 });

test('one ad', () => {
  assert.deepEqual(secondsByKind([seg('ad', 100, 115)], 100, 114), [{ kind: 'ad', seconds: 14 }]);
});

test('an intro and an ad chain, in first-appearance order', () => {
  const chain = [seg('intro', 0, 8), seg('ad', 8, 20), seg('ad', 20.5, 30)];
  assert.deepEqual(secondsByKind(chain, 0, 29), [
    { kind: 'intro', seconds: 8 },
    { kind: 'ad', seconds: 21 },
  ]);
});

test('a jump that starts inside a segment counts only the remainder', () => {
  assert.deepEqual(secondsByKind([seg('ad', 100, 130)], 110, 129), [{ kind: 'ad', seconds: 19 }]);
});

test('a finishing skip counts up to the duration', () => {
  assert.deepEqual(secondsByKind([seg('outro', 2900, 2999)], 2900, 3000), [{ kind: 'outro', seconds: 99 }]);
});

test('a kind under 1 s is dropped, and unknown is left out', () => {
  assert.deepEqual(secondsByKind([seg('ad', 10, 10.4)], 10, 20), []);
  assert.deepEqual(secondsByKind([seg('unknown', 10, 30), seg('ad', 40, 50)], 0, 100), [{ kind: 'ad', seconds: 10 }]);
});

test('non-finite or empty ranges give nothing', () => {
  assert.deepEqual(secondsByKind([seg('ad', 10, 30)], 10, NaN), []);
  assert.deepEqual(secondsByKind([seg('ad', 10, 30)], 10, 0), []);
  assert.deepEqual(secondsByKind([seg('ad', 10, 30)], NaN, 30), []);
  assert.deepEqual(secondsByKind([seg('ad', 10, 30)], 20, 20), []);
});

test('reportOnToastChange: replace or close sends, Undo and no toast do not', () => {
  const report = { podcast: 'p', episode: 'e', skipped: [{ kind: 'ad', seconds: 15 }] };
  assert.equal(reportOnToastChange({ report }, false), report);
  assert.equal(reportOnToastChange({ report }, true), null);
  assert.equal(reportOnToastChange(null, false), null);
  assert.equal(reportOnToastChange({ report: null }, false), null);
});

test('takeReport on null', () => {
  assert.deepEqual(takeReport(null), { toast: null, send: null });
});

test('hide the tab, then dismiss: one report in total', () => {
  const report = { podcast: 'p', episode: 'e', skipped: [{ kind: 'ad', seconds: 15 }] };
  const toast = { id: 1, report };
  const hidden = takeReport(toast);
  assert.equal(hidden.send, report);
  assert.equal(hidden.toast.report, null);
  assert.equal(reportOnToastChange(hidden.toast, false), null);
});

test('Undo after takeReport sends nothing more', () => {
  const report = { podcast: 'p', episode: 'e', skipped: [{ kind: 'ad', seconds: 15 }] };
  const hidden = takeReport({ id: 1, report });
  assert.equal(reportOnToastChange(hidden.toast, true), null);
});
