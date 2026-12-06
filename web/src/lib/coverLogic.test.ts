// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { coverRetryDelays, coverSrc, artworkUrl } from './coverLogic.ts';

const SIGNED = '/api/2/images/0123456789abcdef0123456789abcdef?u=https%3A%2F%2Fcdn.example%2Fa.jpg';
const base = (p: string) => `https://api.example${p}`;
const none = (p: string) => p;

test('coverSrc: small sizes ask the 160 px variant of a cached cover', () => {
  for (const size of ['xs', 'list', 'sm', 'md']) {
    assert.equal(coverSrc(SIGNED, size, none), `${SIGNED}&w=160`, size);
  }
  for (const size of ['panel', 'lg', 'fill']) {
    assert.equal(coverSrc(SIGNED, size, none), SIGNED, size);
  }
});

test('coverSrc: an explicit w= is kept, and an encoded w= inside u is not one', () => {
  assert.equal(coverSrc(`${SIGNED}&w=600`, 'md', none), `${SIGNED}&w=600`);
  const encoded = '/api/2/images/0123456789abcdef0123456789abcdef?u=https%3A%2F%2Fcdn.example%2Fa.jpg%3Fw%3D1';
  assert.equal(coverSrc(encoded, 'md', none), `${encoded}&w=160`);
});

test('coverSrc: a cached cover goes through the API base; anything else is unchanged', () => {
  assert.equal(coverSrc(SIGNED, 'lg', base), `https://api.example${SIGNED}`);
  assert.equal(coverSrc(SIGNED, 'md', base), `https://api.example${SIGNED}&w=160`);
  for (const other of ['https://cdn.example/a.jpg', 'data:image/png;base64,AAAA', '/api/2/me/providers/x/icon?v=1']) {
    assert.equal(coverSrc(other, 'md', base), other);
  }
  assert.equal(coverSrc(null, 'md', base), null);
  assert.equal(coverSrc('', 'md', base), null);
});

test('coverRetryDelays: cached covers wait longer for a cold server', () => {
  assert.deepEqual(coverRetryDelays(SIGNED), [2000, 8000, 30000, 60000]);
  assert.deepEqual(coverRetryDelays('https://cdn.example/a.jpg'), [2000, 8000]);
  assert.deepEqual(coverRetryDelays(null), [2000, 8000]);
});

test('artworkUrl: a relative cover becomes absolute for MediaSession', () => {
  assert.equal(artworkUrl(SIGNED, none, 'https://rpodder.example'), `https://rpodder.example${SIGNED}`);
  assert.equal(artworkUrl(SIGNED, base, 'https://rpodder.example'), `https://api.example${SIGNED}`);
  assert.equal(artworkUrl('https://cdn.example/a.jpg', base, 'https://rpodder.example'), 'https://cdn.example/a.jpg');
  assert.equal(artworkUrl(null, base, 'https://rpodder.example'), null);
});
