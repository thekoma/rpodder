// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ago, attentionLabel, requirementGlyph } from './features.ts';

test('attentionLabel: singular and plural', () => {
  assert.equal(attentionLabel(1), '1 feature needs attention');
  assert.equal(attentionLabel(2), '2 features need attention');
  assert.equal(attentionLabel(0), '0 features need attention');
});

test('requirementGlyph: met wins, null is unknown', () => {
  assert.equal(requirementGlyph({ kind: 'needs', met: true }, true), 'met');
  assert.equal(requirementGlyph({ kind: 'better_with', met: true }, false), 'met');
  assert.equal(requirementGlyph({ kind: 'needs', met: null }, true), 'unknown');
});

test('requirementGlyph: an unmet need blocks only a configured feature', () => {
  assert.equal(requirementGlyph({ kind: 'needs', met: false }, true), 'blocking');
  assert.equal(requirementGlyph({ kind: 'needs', met: false }, false), 'missing');
});

test('requirementGlyph: an unmet "better with" never blocks', () => {
  assert.equal(requirementGlyph({ kind: 'better_with', met: false }, true), 'missing');
  assert.equal(requirementGlyph({ kind: 'better_with', met: false }, false), 'missing');
});

const NOW = new Date('2026-12-04T12:00:00Z');
const before = (ms: number) => new Date(NOW.getTime() - ms).toISOString();
const MIN = 60_000;
const H = 60 * MIN;
const D = 24 * H;

test('ago: each bucket, floored', () => {
  assert.equal(ago(before(0), NOW), 'just now');
  assert.equal(ago(before(59_999), NOW), 'just now');
  assert.equal(ago(before(MIN), NOW), '1 min ago');
  assert.equal(ago(before(59 * MIN + 59_000), NOW), '59 min ago');
  assert.equal(ago(before(H), NOW), '1 h ago');
  assert.equal(ago(before(23 * H + 59 * MIN), NOW), '23 h ago');
  assert.equal(ago(before(D), NOW), '1 day ago');
  assert.equal(ago(before(2 * D - 1), NOW), '1 day ago');
  assert.equal(ago(before(2 * D), NOW), '2 days ago');
  assert.equal(ago(before(9 * D + 5 * H), NOW), '9 days ago');
});

test('ago: a time in the future or garbage reads "just now"', () => {
  assert.equal(ago(new Date(NOW.getTime() + 5 * MIN).toISOString(), NOW), 'just now');
  assert.equal(ago('not a date', NOW), 'just now');
});
