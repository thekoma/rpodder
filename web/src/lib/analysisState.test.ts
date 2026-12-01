// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { rowMark, menuItems, requestToast, shouldRefresh } from './analysisState.ts';

const clock = iso => `T(${iso})`;
const an = (state, extra = {}) => ({ state, analysable: true, ...extra });
const okBody = (result, queued, deferred = null) => ({ ok: true, body: { result, queued, deferred } });

test('rowMark: every state', () => {
  assert.equal(rowMark(undefined), null);
  assert.equal(rowMark(an('none')), null);
  assert.deepEqual(rowMark(an('queued')), { kind: 'working', label: 'Queued for analysis' });
  assert.deepEqual(rowMark(an('running')), { kind: 'working', label: 'Analysing' });
  assert.deepEqual(rowMark(an('waiting', { reason: 'user_cap', resumes_at: 'X' }), clock),
    { kind: 'waiting', label: 'Waiting: your daily analysis budget is used up. Resumes at T(X)' });
  assert.deepEqual(rowMark(an('waiting', { reason: 'instance_cap', resumes_at: 'X' }), clock),
    { kind: 'waiting', label: "Waiting: the server's daily download budget is used up. Resumes at T(X)" });
  assert.deepEqual(rowMark(an('waiting', { reason: 'odd', resumes_at: 'X' }), clock),
    { kind: 'waiting', label: 'Waiting for the daily download budget. Resumes at T(X)' });
  assert.equal(rowMark(an('waiting'), clock).label, 'Waiting for the daily download budget.');
  assert.deepEqual(rowMark(an('learning', { segments: 1 })), {
    kind: 'segments', count: 1, learning: true,
    label: 'Learning this podcast: segments appear once 3 episodes are analysed',
  });
  assert.deepEqual(rowMark(an('done', { segments: 3 })), { kind: 'segments', count: 3, learning: false, label: '3 recurring segments found' });
  assert.equal(rowMark(an('done', { segments: 1 })).label, '1 recurring segment found');
  assert.equal(rowMark(an('done', { segments: 0 })).label, 'Analysed: no recurring segments');
  assert.equal(rowMark(an('done')).count, 0);
  assert.equal(rowMark(an('failed', { reason: 'http_404' })).label, 'Analysis failed (http_404)');
  assert.equal(rowMark(an('failed')).label, 'Analysis failed');
  assert.deepEqual(rowMark(an('unsupported')), { kind: 'error', label: "This episode can't be analysed" });
});

test('menuItems: the Analyse item', () => {
  assert.deepEqual(menuItems(an('none'), false, false).analyse, { label: 'Analyse', enabled: true });
  assert.deepEqual(menuItems(an('none', { analysable: false }), false, false).analyse, { label: "Can't analyse", enabled: false });
  for (const s of ['queued', 'running', 'waiting']) {
    assert.deepEqual(menuItems(an(s), false, false).analyse, { label: 'Analysing…', enabled: false });
  }
  for (const s of ['done', 'learning']) {
    assert.deepEqual(menuItems(an(s), false, false).analyse, { label: 'Analysed', enabled: false });
  }
  for (const s of ['failed', 'unsupported']) {
    assert.deepEqual(menuItems(an(s), false, false).analyse, { label: "Can't analyse", enabled: false });
  }
});

test('menuItems: the next-5 item needs newer dated episodes and stays enabled otherwise', () => {
  assert.equal(menuItems(an('none'), false, true).analyseNext, null);
  assert.equal(menuItems(an('none'), true, false).analyseNext, null);
  const item = { label: 'Analyse this and the next 5', enabled: true };
  assert.deepEqual(menuItems(an('none'), true, true).analyseNext, item);
  assert.deepEqual(menuItems(an('done'), true, true).analyseNext, item);
  assert.deepEqual(menuItems(an('none', { analysable: false }), true, true).analyseNext, item);
});

test('requestToast: failures', () => {
  assert.deepEqual(requestToast({ ok: false, status: 403 }, undefined), { text: 'Subscribe to this podcast to request analysis', error: true });
  assert.deepEqual(requestToast({ ok: false, status: 429 }, undefined), { text: 'You already have 20 episodes waiting for analysis', error: true });
  for (const status of [0, 400, 404, 500]) {
    assert.deepEqual(requestToast({ ok: false, status }, undefined), { text: "Couldn't request the analysis", error: true });
  }
});

test('requestToast: unsupported and already', () => {
  assert.deepEqual(requestToast(okBody('unsupported', 0), an('none', { analysable: false })), { text: "This episode can't be analysed", error: true });
  assert.deepEqual(requestToast(okBody('already', 0), an('done')), { text: 'Already analysed', error: false });
  assert.deepEqual(requestToast(okBody('already', 0), an('learning')), { text: 'Already analysed', error: false });
  assert.deepEqual(requestToast(okBody('already', 0), an('failed')), { text: 'Analysis of this episode failed earlier', error: true });
  assert.deepEqual(requestToast(okBody('already', 0), an('unsupported')), { text: "This episode can't be analysed", error: true });
  assert.deepEqual(requestToast(okBody('already', 0), an('none', { analysable: false })), { text: "This episode can't be analysed", error: true });
  assert.deepEqual(requestToast(okBody('already', 0), an('queued')), { text: 'Already in the analysis queue', error: false });
  assert.deepEqual(requestToast(okBody('already', 0), undefined), { text: 'Already in the analysis queue', error: false });
});

test('requestToast: queued', () => {
  const inst = { reason: 'instance_cap', resumes_at: 'X' };
  const user = { reason: 'user_cap', resumes_at: 'X' };
  assert.deepEqual(requestToast(okBody('queued', 1, inst), an('waiting'), clock),
    { text: "Queued for after T(X): the server's daily download budget is used up", error: false });
  assert.deepEqual(requestToast(okBody('queued', 1, user), an('waiting'), clock),
    { text: 'Queued for after T(X): your daily analysis budget is used up', error: false });
  assert.deepEqual(requestToast(okBody('queued', 3), an('unsupported')), { text: "This episode can't be analysed; 3 newer episodes requested", error: false });
  assert.equal(requestToast(okBody('queued', 1), an('none', { analysable: false })).text, "This episode can't be analysed; 1 newer episode requested");
  assert.deepEqual(requestToast(okBody('queued', 1), an('queued')), { text: 'Analysis requested', error: false });
  assert.deepEqual(requestToast(okBody('queued', 6), an('queued')), { text: 'Analysis requested for 6 episodes', error: false });
});

test('shouldRefresh', () => {
  assert.equal(shouldRefresh([]), false);
  assert.equal(shouldRefresh([{}, { analysis: an('done') }, { analysis: an('waiting') }]), false);
  assert.equal(shouldRefresh([{}, { analysis: an('queued') }]), true);
  assert.equal(shouldRefresh([{ analysis: an('running') }]), true);
});
