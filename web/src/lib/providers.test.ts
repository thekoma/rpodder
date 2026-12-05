// @ts-nocheck -- run by `node --test` (native type stripping); not part of the Vite bundle or svelte-check.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  configToForm, formToConfig, fieldErrors, healthText, skippedLines, timeAgo, replacedBuiltinName, resolveOutcome,
  drawerTags, highlight, moreCount, monogram, footerText, appendPage, markSubscribed, matchSummary,
} from './providers.ts';

const field = (key, kind, extra = {}) => ({ key, label: key, kind, required: false, help: null, default: null, options: [], ...extra });

const FIELDS = [
  field('email', 'text', { required: true }),
  field('token', 'secret', { required: true }),
  field('channels', 'text_list'),
  field('max', 'number'),
  field('shorts', 'bool'),
  field('quality', 'select', { options: [{ value: 'best', label: 'Best' }, { value: 'small', label: 'Smallest' }] }),
];
const CONFIG = { email: 'a@b.c', token: null, channels: ['a'], max: 5, shorts: true, quality: 'best' };

test('configToForm turns a secret into "" and a text_list into lines', () => {
  const form = configToForm(FIELDS, { ...CONFIG, channels: ['a', 'b'] });
  assert.equal(form.token, '');
  assert.equal(form.channels, 'a\nb');
  assert.equal(form.email, 'a@b.c');
  assert.equal(form.max, '5');
  assert.equal(form.shorts, true);
  assert.equal(form.quality, 'best');
});

test('configToForm gives empty values for unset keys', () => {
  const form = configToForm(FIELDS, { email: null, token: null, channels: null, max: null, shorts: null, quality: null });
  assert.deepEqual(form, { email: '', token: '', channels: '', max: '', shorts: false, quality: '' });
});

test('formToConfig of an untouched form, with a stored secret, is {}', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = configToForm(FIELDS, CONFIG);
  assert.deepEqual(formToConfig(FIELDS, form, original), {});
});

test('formToConfig sends a typed secret', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = { ...original, token: 'x' };
  assert.deepEqual(formToConfig(FIELDS, form, original), { token: 'x' });
});

test('formToConfig splits a text_list on newlines, trimmed, without empty lines', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = { ...original, channels: ' a \n\n b ' };
  assert.deepEqual(formToConfig(FIELDS, form, original), { channels: ['a', 'b'] });
});

test('formToConfig of an emptied number is null', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = { ...original, max: '' };
  assert.deepEqual(formToConfig(FIELDS, form, original), { max: null });
});

test('formToConfig compares values, not their spelling', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = { ...original, channels: ' a \n', max: '5.0' };
  assert.deepEqual(formToConfig(FIELDS, form, original), {});
});

test('formToConfig sends changed numbers, booleans, selects and an emptied text', () => {
  const original = configToForm(FIELDS, CONFIG);
  const form = { ...original, max: '12', shorts: false, quality: 'small', email: '' };
  assert.deepEqual(formToConfig(FIELDS, form, original), { max: 12, shorts: false, quality: 'small', email: null });
});

test('healthText: labels per status, message after a colon', () => {
  assert.equal(healthText('ok', null), 'OK');
  assert.equal(healthText('auth', 'invalid credentials'), 'Credentials rejected: invalid credentials');
  assert.equal(healthText('limited', null), 'Rate limited');
  assert.equal(healthText('blocked', null), 'Blocked');
  assert.equal(healthText('timeout', null), 'Timed out');
  assert.equal(healthText('crashed', 'exit 1'), 'Plugin crashed: exit 1');
  assert.equal(healthText('bad_request', 'HTTP 502'), 'Error: HTTP 502');
});

test('skippedLines: one line per count above zero, singular and plural', () => {
  assert.deepEqual(skippedLines(null), []);
  const report = { podcasts: 63, podcasts_invalid: 1, episodes_new: 12, episodes_adopted: 0, episodes_skipped_no_media: 2, episodes_skipped_foreign: 3 };
  assert.deepEqual(skippedLines(report), [
    { count: 3, text: 'episodes skipped: another podcast already has them' },
    { count: 2, text: 'episodes skipped: no audio' },
    { count: 1, text: 'podcast skipped: invalid id' },
  ]);
  assert.deepEqual(skippedLines({ ...report, podcasts_invalid: 0, episodes_skipped_no_media: 0, episodes_skipped_foreign: 1 }), [
    { count: 1, text: 'episode skipped: another podcast already has them' },
  ]);
});

test('timeAgo: minutes, hours and days', () => {
  const now = Date.parse('2026-12-03T12:00:00Z');
  assert.equal(timeAgo('2026-12-03T11:59:30Z', now), 'just now');
  assert.equal(timeAgo('2026-12-03T11:58:00Z', now), '2 min ago');
  assert.equal(timeAgo('2026-12-03T11:00:00Z', now), '1 h ago');
  assert.equal(timeAgo('2026-12-02T12:00:00Z', now), '1 day ago');
  assert.equal(timeAgo('2026-11-29T12:00:00Z', now), '4 days ago');
  assert.equal(timeAgo('not a date', now), '—');
});

test('replacedBuiltinName reads the name from the 409 message', () => {
  assert.equal(
    replacedBuiltinName('this plugin replaces the built-in Il Post; settings the new plugin does not declare are deleted'),
    'Il Post',
  );
  assert.equal(replacedBuiltinName('something else'), null);
});

test('fieldErrors gives each field its own problem of an invalid_value', () => {
  const message = 'max: must be a number; email: at most 200 characters';
  assert.deepEqual(fieldErrors('invalid_value', ['max', 'email'], message), {
    max: 'must be a number',
    email: 'at most 200 characters',
  });
});

test('fieldErrors says each missing field needs a value', () => {
  assert.deepEqual(fieldErrors('missing_config', ['email', 'token'], 'needs a value: email, token'), {
    email: 'Needs a value',
    token: 'Needs a value',
  });
});

test('fieldErrors keeps a message it cannot split whole', () => {
  assert.deepEqual(fieldErrors('invalid_value', ['max'], 'something else'), { max: 'something else' });
});

test('a multi-line secret is a secret: empty in the form, sent verbatim only when typed', () => {
  const fields = [field('cookies', 'secret', { multiline: true })];
  const form = configToForm(fields, { cookies: null });
  assert.equal(form.cookies, '');
  assert.deepEqual(formToConfig(fields, form, form), {});
  const cookies = '# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tx\n';
  assert.deepEqual(formToConfig(fields, { cookies }, form), { cookies });
});

test('resolveOutcome: a 200 is the plugin feed to subscribe to', () => {
  const body = { feed_url: 'https://r.example/feeds/ytdlp/UC1.xml', provider: 'YouTube' };
  assert.deepEqual(resolveOutcome(200, undefined, body), { kind: 'added', feedUrl: body.feed_url, provider: 'YouTube' });
  assert.deepEqual(resolveOutcome(200, undefined, { ...body, feed_url: '' }), { kind: 'error', message: "Couldn't add the address, try again." });
  assert.deepEqual(resolveOutcome(200), { kind: 'error', message: "Couldn't add the address, try again." });
});

test('resolveOutcome: no plugin, or a page the plugin turns down, falls back to RSS', () => {
  assert.deepEqual(resolveOutcome(404, 'no_provider'), { kind: 'not_mine' });
  assert.deepEqual(resolveOutcome(422, 'not_resolvable'), { kind: 'not_mine' });
});

test('resolveOutcome: every other answer is a message and nothing is subscribed', () => {
  const message = (status, code) => {
    const o = resolveOutcome(status, code);
    assert.equal(o.kind, 'error');
    return o.message;
  };
  assert.equal(message(409, 'provider_full'), 'This plugin already holds as many podcasts as it can.');
  assert.equal(message(429, 'rate_limited'), 'Too many attempts, try again in a while.');
  assert.equal(message(502, 'provider_unavailable'), 'The plugin for this address is not available right now.');
  assert.equal(message(503, 'cache_off'), 'Episodes from this plugin need the episode cache, which is off.');
  assert.equal(message(504), 'The server did not answer in time. The channel may have been added: try again.');
  assert.equal(message(0), 'The server did not answer in time. The channel may have been added: try again.');
  // A 404 without rpodder's code (a proxy's) and a 503 without cache_off are generic failures.
  assert.equal(message(404), "Couldn't add the address, try again.");
  assert.equal(message(503), "Couldn't add the address, try again.");
  assert.equal(message(500, 'internal'), "Couldn't add the address, try again.");
});

// --- /providers cards ---

const joined = parts => parts.map(p => p.text).join('');

test('drawerTags opens a drawer where the letter changes, the first row against prevLetter', () => {
  const rows = [{ letter: 'A' }, { letter: 'A' }, { letter: 'B' }];
  assert.deepEqual(drawerTags(rows, null), [true, false, true]);
  assert.deepEqual(drawerTags(rows, 'A'), [false, false, true]);
  assert.deepEqual(drawerTags([], 'A'), []);
});

test('highlight leaves the text plain without a match or a query', () => {
  assert.deepEqual(highlight('The Daily', 'zzz'), [{ text: 'The Daily', hit: false }]);
  assert.deepEqual(highlight('The Daily', ''), [{ text: 'The Daily', hit: false }]);
});

test('highlight marks the first match ignoring case, and the parts join back', () => {
  assert.deepEqual(highlight('The Daily', 'daily'), [{ text: 'The ', hit: false }, { text: 'Daily', hit: true }]);
  const parts = highlight('TieniMi Cortina', 'tienimi');
  assert.deepEqual(parts[0], { text: 'TieniMi', hit: true });
  assert.equal(joined(parts), 'TieniMi Cortina');
  assert.equal(joined(highlight('a b a', 'b')), 'a b a');
});

test('highlight gives one plain part when lowercasing changes the length', () => {
  assert.deepEqual(highlight('İstanbul', 'ist'), [{ text: 'İstanbul', hit: false }]);
});

test('moreCount never goes below zero', () => {
  assert.equal(moreCount(81, 7), 74);
  assert.equal(moreCount(81, 3), 78);
  assert.equal(moreCount(2, 7), 0);
});

test('monogram is the filing letter of the name', () => {
  assert.equal(monogram('YouTube'), 'Y');
  assert.equal(monogram('il post'), 'I');
  assert.equal(monogram('ytdlp-2'), 'Y');
  assert.equal(monogram('9 to 5'), '#');
});

test('footerText counts from the start, or names the range after a letter', () => {
  assert.equal(footerText(0, 20, 81), '20 of 81');
  assert.equal(footerText(0, 40, 81), '40 of 81');
  assert.equal(footerText(0, 81, 81), '81 of 81');
  assert.equal(footerText(40, 20, 81), '41–60 of 81');
  assert.equal(footerText(60, 21, 81), '61–81 of 81');
});

test('appendPage drops rows already listed', () => {
  const rows = [{ url: 'a' }, { url: 'b' }];
  assert.deepEqual(appendPage(rows, [{ url: 'b' }, { url: 'c' }]), [{ url: 'a' }, { url: 'b' }, { url: 'c' }]);
  assert.deepEqual(rows, [{ url: 'a' }, { url: 'b' }]);
});

test('markSubscribed returns a new array and leaves the input alone', () => {
  const rows = [{ url: 'a', subscribed: false }, { url: 'b', subscribed: false }];
  const out = markSubscribed(rows, 'b');
  assert.deepEqual(out, [{ url: 'a', subscribed: false }, { url: 'b', subscribed: true }]);
  assert.equal(rows[1].subscribed, false);
  assert.notEqual(out, rows);
  assert.deepEqual(markSubscribed([], 'a'), []);
  assert.deepEqual(markSubscribed(rows, 'zzz'), rows);
});

test('matchSummary waits for every shown card, then sums', () => {
  assert.equal(matchSummary('', ['a'], { a: 3 }), null);
  assert.equal(matchSummary('x', ['a', 'b'], { a: 3, b: 'pending' }), null);
  assert.equal(matchSummary('x', ['a', 'b'], { a: 3 }), null);
  assert.equal(matchSummary('tienimi', ['a', 'b'], { a: 4, b: 0 }), '4 podcasts match “tienimi”');
  assert.equal(matchSummary('x', ['a'], { a: 1 }), '1 podcast matches “x”');
  assert.equal(matchSummary('x', ['a', 'b'], { a: 2, b: 'failed' }), '2 podcasts match “x”');
  assert.equal(matchSummary('x', ['a'], { a: 2, gone: 'pending' }), '2 podcasts match “x”');
});
