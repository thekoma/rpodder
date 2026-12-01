// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mergePrefs, acceptRead, ownerChanged, effective, SKIP_KEYS } from './skipPrefsLogic.ts';

test('a missing key means true', () => {
  assert.deepEqual(mergePrefs({}), { jingles: true, ads: true });
});

test('stored booleans are used, anything else counts as missing', () => {
  assert.deepEqual(mergePrefs({ [SKIP_KEYS.jingles]: false }), { jingles: false, ads: true });
  assert.deepEqual(mergePrefs({ [SKIP_KEYS.ads]: false, [SKIP_KEYS.jingles]: true }), { jingles: true, ads: false });
  assert.deepEqual(mergePrefs({ [SKIP_KEYS.jingles]: 'no', [SKIP_KEYS.ads]: null }), { jingles: true, ads: true });
});

test('a read from before a write is stale', () => {
  assert.equal(acceptRead(3, 3), true);
  assert.equal(acceptRead(3, 4), false);
  assert.equal(acceptRead(3, 3, 1), false);
  assert.equal(acceptRead(3, 3, 0), true);
});

test('a different account resets the preferences', () => {
  assert.equal(ownerChanged(null, 'a'), true);
  assert.equal(ownerChanged('a', 'a'), false);
  assert.equal(ownerChanged('a', 'b'), true);
});

test('nothing is enabled until the preferences are loaded', () => {
  assert.deepEqual(effective({ jingles: true, ads: true }, false), { jingles: false, ads: false });
  assert.deepEqual(effective({ jingles: true, ads: false }, true), { jingles: true, ads: false });
});
