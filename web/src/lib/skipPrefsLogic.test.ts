// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  mergePrefs,
  acceptRead,
  ownerChanged,
  effective,
  SKIP_KEYS,
  podcastKey,
  podcastOverrides,
  withOverride,
  prefsFor,
} from './skipPrefsLogic.ts';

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

test('a podcast key is the account key and the podcast id', () => {
  assert.equal(podcastKey('ads', 'P'), 'rpodder_skip_ads:P');
  assert.equal(podcastKey('jingles', 'P'), 'rpodder_skip_jingles:P');
});

test('podcast overrides keep boolean per-podcast keys only', () => {
  assert.deepEqual(
    podcastOverrides({
      'rpodder_skip_ads:P': false,
      'rpodder_skip_jingles:P': true,
      'rpodder_skip_ads:Q': 'no',
      rpodder_skip_ads: true,
      'other:P': false,
      'rpodder_skip_ads:': false,
    }),
    { P: { ads: false, jingles: true } },
  );
  assert.deepEqual(podcastOverrides({}), {});
});

test('withOverride sets and removes a kind without touching its input', () => {
  const start = { P: { ads: false } };
  const frozen = structuredClone(start);
  assert.deepEqual(withOverride(start, 'P', 'jingles', true), { P: { ads: false, jingles: true } });
  assert.deepEqual(withOverride(start, 'Q', 'ads', true), { P: { ads: false }, Q: { ads: true } });
  assert.deepEqual(withOverride({ P: { ads: false, jingles: true } }, 'P', 'ads', undefined), { P: { jingles: true } });
  assert.deepEqual(withOverride(start, 'P', 'ads', undefined), {}, 'an emptied entry is dropped');
  assert.deepEqual(withOverride(start, 'Q', 'ads', undefined), start);
  assert.deepEqual(start, frozen);
});

test('prefsFor lays the podcast overrides over the account', () => {
  const account = { jingles: true, ads: true };
  const o = { P: { ads: false } };
  assert.deepEqual(prefsFor(account, o, 'P'), { jingles: true, ads: false });
  assert.deepEqual(prefsFor({ jingles: false, ads: true }, o, 'P'), { jingles: false, ads: false });
  assert.deepEqual(prefsFor(account, o, null), account);
  assert.deepEqual(prefsFor(account, o, undefined), account);
  assert.deepEqual(prefsFor(account, o, 'unknown'), account);
});
