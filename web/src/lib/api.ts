// rpodder API client
import type { SkipReport } from './skipReport';
import { resolveOutcome, type ResolveBody, type ResolveOutcome } from './providers';

const API_BASE = import.meta.env.VITE_API_BASE || '';

/** A path of this API as the browser loads it, for `<img src>` and the like. */
export function apiUrl(path: string): string {
  return `${API_BASE}${path}`;
}

async function request(path: string, options: RequestInit = {}): Promise<Response> {
  const resp = await fetch(`${API_BASE}${path}`, {
    credentials: 'include',
    ...options,
    headers: {
      'Content-Type': 'application/json',
      ...options.headers,
      // Provider feed URLs come back without the user's token: the web UI compares canonical URLs.
      'X-Rpodder-Canonical-Feeds': '1',
    },
  });
  return resp;
}

export interface LoginResult {
  ok: boolean;
  sessionCookie?: string;
}

export async function login(username: string, password: string): Promise<LoginResult> {
  const resp = await fetch(`${API_BASE}/api/2/auth/${username}/login.json`, {
    method: 'POST',
    credentials: 'include',
    headers: {
      'Authorization': 'Basic ' + btoa(`${username}:${password}`),
    },
  });
  return { ok: resp.ok };
}

export async function logout(username: string): Promise<void> {
  await fetch(`${API_BASE}/api/2/auth/${username}/logout.json`, {
    method: 'POST',
    credentials: 'include',
  });
}

export interface Device {
  id: string;
  caption: string;
  type: string;
  subscriptions: number;
}

export async function getDevices(username: string): Promise<Device[]> {
  const resp = await request(`/api/2/devices/${username}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export async function updateDevice(username: string, deviceId: string, caption: string, type: string): Promise<boolean> {
  const resp = await request(`/api/2/devices/${username}/${deviceId}.json`, {
    method: 'POST',
    body: JSON.stringify({ caption, type }),
  });
  return resp.ok;
}

export async function deleteDevice(username: string, deviceId: string): Promise<boolean> {
  const resp = await request(`/api/2/devices/${username}/${deviceId}.json`, {
    method: 'DELETE',
  });
  return resp.ok;
}

export async function getSubscriptions(username: string, device: string): Promise<string[]> {
  const resp = await request(`/subscriptions/${username}/${device}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export async function getAllSubscriptions(username: string): Promise<string[]> {
  const resp = await request(`/subscriptions/${username}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface PodcastInfo {
  url: string;
  title: string;
  description: string;
  website?: string;
  subscribers: number;
  /** The publisher's URL (gpodder field); markup shows `cover_url`. */
  logo_url?: string;
  /** The cached cover (`/api/2/images/…`), or `logo_url` when the image cache is off. */
  cover_url?: string;
  /** Absolute 160 px cover for gpodder clients; absent without `RPODDER_BASE_URL`. */
  scaled_logo_url?: string;
  author?: string;
  language?: string;
  /** Set when a provider plugin publishes the podcast and the caller can read it. */
  provider?: PodcastProvider;
}

/** The plugin behind a provider podcast, as podcast.json and episodes.json name it. */
export interface PodcastProvider {
  id: string;
  name: string;
  /** `/api/2/me/providers/{id}/icon?v=…`, or null for the monogram. */
  icon_url: string | null;
}

export async function getPodcastInfo(url: string): Promise<PodcastInfo | null> {
  try {
    const resp = await request(`/api/2/data/podcast.json?url=${encodeURIComponent(url)}`);
    if (!resp.ok) return null;
    return resp.json();
  } catch {
    return null;
  }
}

export interface EpisodeListItem {
  title: string;
  description?: string;
  released?: string;
  duration?: number;
  mimetype?: string;
  url?: string;
  media?: boolean;
  has_segments?: boolean;
  /** Present for a subscribed, signed-in caller when analysis is on. */
  analysis?: EpisodeAnalysis;
  /** Same condition as `analysis`; absent when the episode has no stored segments. */
  cut_map?: CutMap;
  /** The item's own cover; absent when the feed gives none. */
  cover_url?: string;
}

/** The podcast's cut totals for the caller (reported and suppressed segments left out). */
export interface CutSummary {
  podcast_id: string;
  episodes: number;
  analysed: number;
  analysed_ms: number;
  ad_ms: number;
  intros: number;
  outros: number;
}

export interface EpisodeCut {
  start_ms: number;
  end_ms: number;
  kind: SegmentKind;
  reported_by_me: boolean;
  suppressed: boolean;
}

/** One episode's segments, drawn to scale on its row. */
export interface CutMap {
  /** The analysed file's length; null when the job has none. */
  duration_ms: number | null;
  cuts: EpisodeCut[];
}

export interface PodcastEpisodesResponse {
  podcast: PodcastInfo;
  /** The server is re-reading the feed: ask again shortly for new episodes. */
  refreshing?: boolean;
  /** Same condition as each episode's `analysis`. */
  cut_summary?: CutSummary;
  episodes: EpisodeListItem[];
  total: number;
  page: number;
  per_page: number;
}

export async function getPodcastEpisodes(url: string, page: number = 0): Promise<PodcastEpisodesResponse | null> {
  try {
    const resp = await request(`/api/2/data/podcast/episodes.json?url=${encodeURIComponent(url)}&page=${page}&per_page=30`);
    if (!resp.ok) return null;
    return resp.json();
  } catch {
    return null;
  }
}

export interface HistoryItem {
  podcast_title: string;
  podcast_url: string;
  episode_title: string;
  /** The episode's primary URL, token-free; "" when there is no page to open (tokened feeds). */
  episode_url: string;
  action: string;
  timestamp: string;
  position?: number;
  total?: number;
}

export async function getHistory(username: string, page: number = 0): Promise<HistoryItem[]> {
  const resp = await request(`/api/2/history/${username}.json?page=${page}`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface AdminUser {
  username: string;
  email?: string;
  active: boolean;
  is_admin: boolean;
  devices: number;
  subscriptions: number;
}

export interface MeInfo {
  username: string;
  email?: string;
  is_admin: boolean;
  is_active: boolean;
  /** The instance's episode cache is on; absent on servers without it. */
  episode_cache?: boolean;
  /** Admins only: how many features are in attention or failing (the Status badge). */
  attention?: number;
  /** The user can read at least one provider that has podcasts; absent on servers without providers. */
  providers?: boolean;
}

/** `null` when the server can't answer; throws `ApiError` (401) when the session no longer holds. */
export async function getMe(): Promise<MeInfo | null> {
  let resp: Response;
  try {
    resp = await request('/api/2/me');
  } catch {
    return null;
  }
  if (resp.status === 401 || resp.status === 403) throw new ApiError(resp.status);
  if (!resp.ok) return null;
  return resp.json();
}

export async function getAdminUsers(): Promise<AdminUser[]> {
  const resp = await request('/api/admin/users');
  if (!resp.ok) return [];
  return resp.json();
}

export async function createAdminUser(username: string, password: string, email?: string): Promise<boolean> {
  const resp = await request('/api/admin/users', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username, password, email }),
  });
  return resp.ok;
}

export async function register(username: string, password: string, email?: string): Promise<boolean> {
  const resp = await request('/api/2/register', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username, password, email }),
  });
  return resp.ok;
}

export async function deactivateUser(username: string): Promise<boolean> {
  const resp = await request(`/api/admin/users/${username}/deactivate`, { method: 'POST' });
  return resp.ok;
}

export async function activateUser(username: string): Promise<boolean> {
  const resp = await request(`/api/admin/users/${username}/activate`, { method: 'POST' });
  return resp.ok;
}

export async function setUserRole(username: string, isAdmin: boolean): Promise<boolean> {
  const resp = await request(`/api/admin/users/${username}/role`, {
    method: 'POST',
    body: JSON.stringify({ is_admin: isAdmin }),
  });
  return resp.ok;
}

export async function adminResetPassword(username: string): Promise<{ ok: boolean; message?: string }> {
  const resp = await request(`/api/admin/users/${username}/reset-password`, { method: 'POST' });
  if (!resp.ok) return { ok: false };
  const data = await resp.json();
  return { ok: true, message: data.status || data.error };
}

export async function adminSetPassword(username: string, password: string): Promise<boolean> {
  const resp = await request(`/api/admin/users/${username}/password`, {
    method: 'POST',
    body: JSON.stringify({ password }),
  });
  return resp.ok;
}

export async function changeMyPassword(oldPassword: string | null, newPassword: string): Promise<{ ok: boolean; error?: string }> {
  const body: Record<string, string> = { new_password: newPassword };
  if (oldPassword) body.old_password = oldPassword;
  const resp = await request('/api/2/me/password', {
    method: 'POST',
    body: JSON.stringify(body),
  });
  if (!resp.ok) {
    try {
      const data = await resp.json();
      return { ok: false, error: data.error || 'Failed to change password' };
    } catch {
      return { ok: false, error: 'Failed to change password' };
    }
  }
  return { ok: true };
}

export async function requestPasswordReset(email: string): Promise<boolean> {
  const resp = await fetch(`${API_BASE}/api/2/password-reset`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email }),
  });
  return resp.ok;
}

export async function confirmPasswordReset(token: string, newPassword: string): Promise<boolean> {
  const resp = await fetch(`${API_BASE}/api/2/password-reset/confirm`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ token, new_password: newPassword }),
  });
  return resp.ok;
}

export async function deleteUser(username: string): Promise<boolean> {
  const resp = await request(`/api/admin/users/${username}`, { method: 'DELETE' });
  return resp.ok;
}

export interface AdminStats {
  users: number;
  devices: number;
  subscriptions: number;
  podcasts: number;
  episode_actions: number;
}

export async function getAdminStats(): Promise<AdminStats | null> {
  try {
    const resp = await request('/api/admin/stats');
    if (!resp.ok) return null;
    return resp.json();
  } catch {
    return null;
  }
}

// --- Server status: features, their lamps and their Test (admin only) ---

export type FeatureState = 'off' | 'on' | 'attention' | 'failing';
export type FeatureGroup = 'audio' | 'access' | 'integrations' | 'operations';
export type TestOutcome = 'ok' | 'unreachable' | 'rejected' | 'misconfigured' | 'could_not_check';
export interface FeatureRequirement { kind: 'needs' | 'better_with'; label: string; met: boolean | null }
export interface FeatureRecipe { id: string; label: string; helm: string | null; compose: string | null; env: string }
export interface FeatureTest { available: boolean; last: { outcome: TestOutcome; at: string } | null }
export interface FeatureView {
  id: string; group: FeatureGroup; label: string; summary: string;
  in_build: boolean; configured: boolean; state: FeatureState; reason: string; since: string | null;
  requirements: FeatureRequirement[]; settings: string | null;
  /** null when the feature has no Test */
  test: FeatureTest | null;
  docs: string; recipes: FeatureRecipe[];
  /** The recipe that matches the configuration (the cache's backend), else null */
  current_recipe: string | null;
}
export interface FeaturesResponse { core: { database_path: string | null }; attention: number; features: FeatureView[] }

function isFeaturesResponse(body: unknown): body is FeaturesResponse {
  return isObject(body) && typeof body.attention === 'number' && Array.isArray(body.features) && isObject(body.core);
}

/** `null` when the server can't answer; throws `ApiError` (401/403) like `getMe`. */
export async function getFeatures(): Promise<FeaturesResponse | null> {
  let resp: Response;
  try {
    resp = await request('/api/admin/features');
  } catch {
    return null;
  }
  if (resp.status === 401 || resp.status === 403) throw new ApiError(resp.status);
  if (!resp.ok) return null;
  try {
    const body: unknown = await resp.json();
    return isFeaturesResponse(body) ? body : null;
  } catch {
    return null;
  }
}

export type TestResult =
  | { ok: true; outcome: TestOutcome; at: string; feature: FeatureView }
  | { ok: false; status: number; error: string };

/** Runs a feature's Test. Never throws: a network failure is `{ ok: false, status: 0 }`. */
export async function testFeature(id: string): Promise<TestResult> {
  let resp: Response;
  try {
    resp = await request(`/api/admin/features/${encodeURIComponent(id)}/test`, { method: 'POST' });
  } catch {
    return { ok: false, status: 0, error: 'network' };
  }
  let body: unknown = null;
  try { body = await resp.json(); } catch { /* an empty or non-JSON body */ }
  if (resp.ok && isObject(body) && typeof body.outcome === 'string' && isObject(body.feature)) {
    return { ok: true, outcome: body.outcome as TestOutcome, at: String(body.at), feature: body.feature as unknown as FeatureView };
  }
  const error = isObject(body) && typeof body.error === 'string' ? body.error : `HTTP ${resp.status}`;
  return { ok: false, status: resp.ok ? 500 : resp.status, error };
}

export async function forceUpdateFeeds(): Promise<boolean> {
  const resp = await request('/api/admin/feeds/update', { method: 'POST' });
  return resp.ok;
}

export type FeedRefreshResult =
  | { status: 'updated'; new_episodes: number }
  | { status: 'running' | 'skipped' | 'merged' | 'not_modified' }
  | { status: 'failed'; error?: string };

/** Re-read a feed now (admin). Waits for the server to finish, up to 25 s. */
export async function forceUpdateSingleFeed(url: string): Promise<FeedRefreshResult> {
  const resp = await request(`/api/admin/feeds/update/single?url=${encodeURIComponent(url)}`, { method: 'POST' });
  try {
    const body = await resp.json();
    if (body && typeof body.status === 'string') return body as FeedRefreshResult;
  } catch {
    // fall through
  }
  return { status: 'failed', error: `HTTP ${resp.status}` };
}

export interface SsoInfo {
  enabled: boolean;
  provider_name: string;
  registration: string;
  podcastindex: boolean;
  /** `false` (RPODDER_PUBLIC_DIRECTORY): the directory answers only a logged-in user. */
  public_directory: boolean;
}

const SSO_INFO_FALLBACK: SsoInfo = {
  enabled: false, provider_name: 'SSO', registration: 'open', podcastindex: false, public_directory: true,
};

export async function getSsoInfo(): Promise<SsoInfo> {
  try {
    const resp = await fetch(`${API_BASE}/auth/sso/info`);
    if (!resp.ok) return SSO_INFO_FALLBACK;
    return { ...SSO_INFO_FALLBACK, ...(await resp.json()) };
  } catch {
    return SSO_INFO_FALLBACK;
  }
}

export async function searchPodcasts(query: string): Promise<PodcastInfo[]> {
  const resp = await request(`/search.json?q=${encodeURIComponent(query)}`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface ExternalPodcast {
  title: string;
  url: string;
  description?: string;
  author?: string;
  logo_url?: string;
  language?: string;
  source: string;
}

/** A provider podcast the signed-in user can read that matches a search. */
export interface SearchProviderPodcast {
  /** The canonical feed URL: subscribe and open the podcast page with it. */
  url: string;
  title: string;
  description: string;
  author: string | null;
  logo_url: string | null;
  subscribed: boolean;
}

export interface SearchProvider {
  id: string;
  name: string;
  podcasts: SearchProviderPodcast[];
}

export interface CombinedSearchResult {
  local: PodcastInfo[];
  external: ExternalPodcast[];
  /** Empty unless the browser's session can read a matching provider podcast. */
  providers: SearchProvider[];
}

export async function getTrending(lang?: string, max: number = 20): Promise<ExternalPodcast[]> {
  const params = new URLSearchParams({ max: String(max) });
  if (lang) params.set('lang', lang);
  const resp = await request(`/api/2/trending?${params}`);
  if (!resp.ok) return [];
  return resp.json();
}

export async function searchAll(query: string): Promise<CombinedSearchResult> {
  const resp = await request(`/api/2/search/all?q=${encodeURIComponent(query)}`);
  if (!resp.ok) return { local: [], external: [], providers: [] };
  return resp.json();
}

export async function getToplist(count: number = 50): Promise<PodcastInfo[]> {
  const resp = await request(`/toplist/${count}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface TagInfo {
  tag: string;
  usage: number;
}

export async function getTopTags(count: number = 50): Promise<TagInfo[]> {
  const resp = await request(`/api/2/tags/${count}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export async function getPodcastsForTag(tag: string, count: number = 50): Promise<PodcastInfo[]> {
  const resp = await request(`/api/2/tag/${tag}/${count}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export async function getSuggestions(username: string, count: number = 10): Promise<PodcastInfo[]> {
  const resp = await request(`/suggestions/${count}.json`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface BuildInfo {
  status: string;
  version: string;
  database: string;
  build_tag: string;
  build_sha: string;
}

export async function getBuildInfo(): Promise<BuildInfo | null> {
  try {
    const resp = await request('/api/2/me/build');
    if (!resp.ok) return null;
    return resp.json();
  } catch {
    return null;
  }
}

export interface UpgradeableSub {
  http_url: string;
  https_url: string;
  title: string;
}

export async function getSubscriptionUpgrades(): Promise<UpgradeableSub[]> {
  const resp = await request('/api/2/me/upgrades');
  if (!resp.ok) return [];
  return resp.json();
}

// --- Sync Groups ---

export interface SyncGroupInfo {
  id: string;
  name: string;
  devices: string[];
}

export interface SyncStatus {
  synchronized: string[][];
  'not-synchronized': string[];
  groups: SyncGroupInfo[];
}

export async function getSyncStatus(username: string): Promise<SyncStatus> {
  const resp = await request(`/api/2/sync-devices/${username}.json`);
  if (!resp.ok) return { synchronized: [], 'not-synchronized': [], groups: [] };
  return resp.json();
}

export async function updateSyncStatus(
  username: string,
  synchronize: (string[] | { devices: string[]; name?: string })[],
  stopSynchronize?: string[]
): Promise<boolean> {
  const body: Record<string, unknown> = { synchronize };
  if (stopSynchronize && stopSynchronize.length > 0) {
    body['stop-synchronize'] = stopSynchronize;
  }
  const resp = await request(`/api/2/sync-devices/${username}.json`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
  return resp.ok;
}

export async function renameSyncGroup(groupId: string, name: string): Promise<boolean> {
  const resp = await request(`/api/2/sync-group/${groupId}/rename`, {
    method: 'POST',
    body: JSON.stringify({ name }),
  });
  return resp.ok;
}

export async function uploadSubscriptionChanges(
  username: string,
  device: string,
  add: string[],
  remove: string[]
): Promise<boolean> {
  const resp = await request(`/api/2/subscriptions/${username}/${device}.json`, {
    method: 'POST',
    body: JSON.stringify({ add, remove }),
  });
  return resp.ok;
}

// --- Strict helpers (throw ApiError on any non-2xx; status 0 for network errors) ---

export class ApiError extends Error {
  status: number;
  /** The config keys a 422 is about (`invalid_value`, `missing_config`, `unknown_field`). */
  fields?: string[];
  /** The machine code of a `{"error", "message"}` body, such as `busy` or `replaces_builtin`. */
  code?: string;
  constructor(status: number, message?: string, fields?: string[], code?: string) {
    super(message ?? `HTTP ${status}`);
    this.name = 'ApiError';
    this.status = status;
    this.fields = fields;
    this.code = code;
  }
}

const enc = encodeURIComponent;

/** The error of a non-2xx answer: the body's `message`, `fields` and `error` code when it has them. */
async function errorFrom(resp: Response): Promise<ApiError> {
  let body: unknown = null;
  try {
    body = await resp.json();
  } catch {
    // empty or not JSON: the error is the bare status
  }
  if (!isObject(body) || typeof body.message !== 'string') return new ApiError(resp.status);
  const fields = Array.isArray(body.fields) && body.fields.every(f => typeof f === 'string')
    ? (body.fields as string[])
    : undefined;
  const code = typeof body.error === 'string' ? body.error : undefined;
  return new ApiError(resp.status, body.message, fields, code);
}

async function strictRequest(path: string, options: RequestInit = {}): Promise<Response> {
  let resp: Response;
  try {
    resp = await request(path, options);
  } catch (e) {
    throw new ApiError(0, e instanceof Error ? e.message : 'Network error');
  }
  if (!resp.ok) throw await errorFrom(resp);
  return resp;
}

async function strictJson<T>(path: string, options: RequestInit = {}): Promise<T> {
  const resp = await strictRequest(path, options);
  try {
    return (await resp.json()) as T;
  } catch {
    throw new ApiError(resp.status, 'Invalid JSON response');
  }
}

export async function fetchDevices(username: string): Promise<Device[]> {
  return strictJson<Device[]>(`/api/2/devices/${enc(username)}.json`);
}

export async function fetchSubscriptions(username: string, device: string): Promise<string[]> {
  return strictJson<string[]>(`/subscriptions/${enc(username)}/${enc(device)}.json`);
}

export interface PodcastHolding {
  /** Aliases of one podcast: the URLs its devices subscribed with, plus the one asked about. */
  urls: string[];
  devices: string[];
}

/** The current user's devices per podcast; with `podcast`, only the podcast that URL is an address of. */
export async function fetchPodcastHoldings(podcast?: string): Promise<PodcastHolding[]> {
  const query = podcast ? `?podcast=${encodeURIComponent(podcast)}` : '';
  return strictJson<PodcastHolding[]>(`/api/2/me/holdings${query}`);
}

export async function fetchSyncStatus(username: string): Promise<SyncStatus> {
  return strictJson<SyncStatus>(`/api/2/sync-devices/${enc(username)}.json`);
}

export async function fetchAccountSettings(username: string): Promise<Record<string, unknown>> {
  return strictJson<Record<string, unknown>>(`/api/2/settings/${enc(username)}/account.json`);
}

export async function postAccountSettings(
  username: string,
  set: Record<string, unknown>,
  remove: string[] = [],
): Promise<void> {
  await strictRequest(`/api/2/settings/${enc(username)}/account.json`, {
    method: 'POST',
    body: JSON.stringify({ set, remove }),
  });
}

export async function postSubscriptionChanges(username: string, device: string, add: string[], remove: string[]): Promise<void> {
  await strictRequest(`/api/2/subscriptions/${enc(username)}/${enc(device)}.json`, {
    method: 'POST',
    body: JSON.stringify({ add, remove }),
  });
}

export async function postSyncStatus(
  username: string,
  synchronize: (string[] | { devices: string[]; name?: string })[],
  stopSynchronize?: string[]
): Promise<void> {
  const body: Record<string, unknown> = { synchronize };
  if (stopSynchronize && stopSynchronize.length > 0) body['stop-synchronize'] = stopSynchronize;
  await strictRequest(`/api/2/sync-devices/${enc(username)}.json`, {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export async function postDevice(username: string, deviceId: string, caption: string, type: string): Promise<void> {
  await strictRequest(`/api/2/devices/${enc(username)}/${enc(deviceId)}.json`, {
    method: 'POST',
    body: JSON.stringify({ caption, type }),
  });
}

export interface EpisodeActionOut {
  podcast: string;
  episode: string;
  device?: string;
  action: string;
  timestamp: string;
  started?: number;
  position?: number;
  total?: number;
}

export async function uploadEpisodeActions(
  username: string,
  actions: EpisodeActionOut[],
  opts?: { keepalive?: boolean }
): Promise<void> {
  await strictRequest(`/api/2/episodes/${enc(username)}.json`, {
    method: 'POST',
    body: JSON.stringify({ actions }),
    keepalive: opts?.keepalive ?? false,
  });
}

export interface PlayItem {
  podcast_url: string;
  podcast_title: string | null;
  podcast_logo_url: string | null;
  /** The episode's own cover; absent when the feed gives none. */
  cover_url?: string;
  episode_url: string;
  episode_title: string | null;
  mimetype: string | null;
  position: number;
  total: number | null;
  timestamp: string;
  device: string | null;
}

export async function getInProgress(limit: number): Promise<PlayItem[]> {
  return strictJson<PlayItem[]>(`/api/2/me/in-progress?limit=${enc(String(limit))}`);
}

export async function getPositions(podcastUrl: string): Promise<PlayItem[]> {
  return strictJson<PlayItem[]>(`/api/2/me/positions?podcast=${enc(podcastUrl)}`);
}

// --- Listening stats (History → Listening) ---

export type ListeningPeriod = '30d' | 'year' | 'all';
export type ListeningUnit = 'day' | 'month' | 'year';
export interface ListeningBucket { start: string; listened_seconds: number; ad_seconds: number }
export interface ListeningPodcast {
  id: string;
  title: string;
  listened_seconds: number;
  browser_seconds: number;
  ad_seconds: number;
}
export interface ListeningSummary {
  /** First UTC day counted (`YYYY-MM-DD`), null for all time. */
  from: string | null;
  unit: ListeningUnit;
  buckets: ListeningBucket[];
  totals: {
    listened_seconds: number;
    browser_seconds: number;
    ad_seconds: number;
    intro_outro_seconds: number;
    skips: number;
    finished_episodes: number;
    finished_podcasts: number;
  };
  /** The user's first skip-counter day of all time. */
  skips_since: string | null;
  podcasts: ListeningPodcast[];
}

export async function getListening(period: ListeningPeriod): Promise<ListeningSummary> {
  return strictJson<ListeningSummary>(`/api/2/me/listening?period=${period}`);
}

// --- Recurring-segment analysis ---

export type SegmentKind = 'intro' | 'outro' | 'ad' | 'unknown';
export interface Segment {
  id: string;
  start_ms: number;
  end_ms: number;
  kind: SegmentKind;
  confidence: number;
  reported_by_me?: boolean;
  suppressed?: boolean;
  /** False for ads found only in this player's copy; the server always sends it. */
  reportable?: boolean;
}
export type AnalysisStatus = 'disabled' | 'learning' | 'queued' | 'running' | 'done' | 'failed' | 'unsupported';
export type CopyStatus = 'matched' | 'pending' | 'unavailable';
export interface CopyInfo { status: CopyStatus; reason: string | null }
export interface CopyProbe { url: string; bytes: number | null }
export interface SegmentsResponse {
  status: AnalysisStatus;
  reason: string | null;
  analysed_duration_ms: number | null;
  algo_version: number | null;
  segments: Segment[];
  copy: CopyInfo | null;
  /** Present only when the server used the `cache` entry id: the segments refer to that file. */
  cache_entry?: true;
  /** The podcast's id, the key of its own skip preferences; absent when analysis is off. */
  podcast_id?: string;
}

/** `null` on any failure (404, network, bad session): the player just shows no markers. */
export async function getSegments(
  podcastUrl: string,
  episodeUrl: string,
  durationS = 0,
  probe: CopyProbe | null = null,
  cacheId: string | null = null,
): Promise<SegmentsResponse | null> {
  try {
    let path = `/api/2/me/segments?podcast=${enc(podcastUrl)}&episode=${enc(episodeUrl)}`;
    if (Number.isFinite(durationS) && durationS > 0) {
      path += `&duration_ms=${Math.round(durationS * 1000)}`;
      if (probe) {
        path += `&copy_url=${enc(probe.url)}`;
        if (probe.bytes !== null) path += `&copy_bytes=${probe.bytes}`;
      }
    }
    if (cacheId) path += `&cache=${enc(cacheId)}`;
    const resp = await request(path);
    if (!resp.ok) return null;
    return await resp.json();
  } catch {
    return null;
  }
}

const PROBE_TIMEOUT_MS = 10_000;

/** HEAD the source the player plays and return the final URL it reached; `null` on any failure. */
export async function probeCopy(src: string): Promise<CopyProbe | null> {
  if (typeof location !== 'undefined' && location.protocol === 'https:' && src.startsWith('http:')) return null;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), PROBE_TIMEOUT_MS);
  try {
    const r = await fetch(src, {
      method: 'HEAD', mode: 'cors', credentials: 'omit', redirect: 'follow', cache: 'no-store', signal: ctl.signal,
    });
    if (!r.ok) return null;
    return { url: r.url, bytes: Number(r.headers.get('content-length')) || null };
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

export interface AnalysisAdmin {
  enabled: boolean;
  workers: number;
  daily_cap_bytes: number | null;
  queued: number;
  running: number;
  done: number;
  failed: number;
  unsupported: number;
  intro: number;
  outro: number;
  ad: number;
  unknown: number;
  bytes_today: number;
  recent_errors: { episode_title: string; podcast_title: string; status: string; reason: string; updated_at: string }[];
  recent_reports: {
    episode_title: string;
    podcast_title: string;
    kind: SegmentKind;
    start_ms: number;
    end_ms: number;
    reports: number;
    suppressed: boolean;
    last_report_at: string;
  }[];
}

async function segmentReport(method: 'POST' | 'DELETE', segmentId: string): Promise<boolean> {
  try {
    const resp = await request('/api/2/me/segments/report', { method, body: JSON.stringify({ segment_id: segmentId }) });
    return resp.ok;
  } catch {
    return false;
  }
}

/** "Don't skip this": report a segment as wrong. `false` on any failure. */
export function reportSegment(segmentId: string): Promise<boolean> {
  return segmentReport('POST', segmentId);
}

export function unreportSegment(segmentId: string): Promise<boolean> {
  return segmentReport('DELETE', segmentId);
}

export async function getAnalysisAdmin(): Promise<AnalysisAdmin | null> {
  try {
    const resp = await request('/api/admin/analysis');
    if (!resp.ok) return null;
    return await resp.json();
  } catch {
    return null;
  }
}

async function analysisAction(action: 'reanalyse' | 'purge', key: 'requeued' | 'purged', podcastUrl?: string): Promise<number | null> {
  try {
    const q = podcastUrl ? `?podcast=${enc(podcastUrl)}` : '';
    const resp = await request(`/api/admin/analysis/${action}${q}`, { method: 'POST' });
    if (!resp.ok) return null;
    const body = await resp.json();
    return typeof body[key] === 'number' ? body[key] : null;
  } catch {
    return null;
  }
}

export function reanalyse(podcastUrl?: string): Promise<number | null> {
  return analysisAction('reanalyse', 'requeued', podcastUrl);
}

export function purgeAnalysis(podcastUrl?: string): Promise<number | null> {
  return analysisAction('purge', 'purged', podcastUrl);
}

// --- Analysis on request ---

export type AnalysisState = 'none' | 'queued' | 'running' | 'waiting' | 'learning' | 'done' | 'failed' | 'unsupported';
export interface EpisodeAnalysis {
  state: AnalysisState;
  analysable: boolean;
  segments?: number;
  reason?: string;
  resumes_at?: string;
}
export interface AnalysisRequestResult {
  result: 'queued' | 'already' | 'unsupported';
  queued: number;
  deferred: { reason: 'user_cap' | 'instance_cap'; resumes_at: string } | null;
}
/** A network error is `status: 0`. */
export type AnalysisRequestOutcome = { ok: true; body: AnalysisRequestResult } | { ok: false; status: number };

export async function requestAnalysis(podcast: string, episode: string, following: 0 | 5): Promise<AnalysisRequestOutcome> {
  try {
    const resp = await request('/api/2/me/analysis/requests', {
      method: 'POST',
      body: JSON.stringify({ podcast, episode, following }),
    });
    if (!resp.ok) return { ok: false, status: resp.status };
    return { ok: true, body: await resp.json() };
  } catch {
    return { ok: false, status: 0 };
  }
}

// --- Up next (docs/specs/player-phase-c.md): one list per user, in the server's order ---

export interface UpNextItem {
  episode_id: string;
  podcast_id: string;
  podcast_url: string;
  podcast_title: string;
  podcast_logo_url: string | null;
  /** The episode's own cover; absent when the feed gives none. */
  cover_url?: string;
  episode_url: string;
  title: string;
  duration: number | null;
  released: string | null;
  analysis?: EpisodeAnalysis;
}
export type UpNextResult = 'added' | 'moved' | 'unchanged';
export interface UpNextList {
  items: UpNextItem[];
  max: number;
  result?: UpNextResult;
}

const UP_NEXT = '/api/2/me/up-next';

export async function getUpNext(): Promise<UpNextList> {
  return strictJson<UpNextList>(UP_NEXT);
}

export async function addToUpNext(podcast: string, episode: string, at: 'next' | 'end'): Promise<UpNextList> {
  return strictJson<UpNextList>(UP_NEXT, { method: 'POST', body: JSON.stringify({ podcast, episode, at }) });
}

export async function reorderUpNext(episodeIds: string[]): Promise<UpNextList> {
  return strictJson<UpNextList>(UP_NEXT, { method: 'PUT', body: JSON.stringify({ episode_ids: episodeIds }) });
}

export async function removeFromUpNext(episodeId: string): Promise<UpNextList> {
  return strictJson<UpNextList>(`${UP_NEXT}/${enc(episodeId)}`, { method: 'DELETE' });
}

export async function clearUpNext(): Promise<UpNextList> {
  return strictJson<UpNextList>(UP_NEXT, { method: 'DELETE' });
}

// --- Player: skip counters and episode details ---

/**
 * Reports the seconds skipped in one skip event. Fire and forget: the status is ignored and nothing
 * is retried. It never calls `sessionExpired` (`request` is plain fetch).
 */
export async function reportSkips(r: SkipReport): Promise<void> {
  try {
    await request('/api/2/me/skips', { method: 'POST', keepalive: true, body: JSON.stringify(r) });
  } catch {
    // shortcut: a failed report is not retried
  }
}

export interface EpisodeData {
  title?: string;
  /** The episode's primary URL: the one the episode list shows. */
  url?: string;
  podcast_title?: string;
  podcast_url?: string;
  description?: string | null;
  released?: string | null;
  duration?: number | null;
  filesize?: number | null;
  mimetype?: string | null;
  /** Whether `url` is the audio rather than the episode's web page. */
  media?: boolean;
  /** The item's own cover; absent when the feed gives none. */
  cover_url?: string;
}

/** The episode's description and dates (the mygpo `data/episode.json`); null on any failure. */
export async function getEpisodeData(podcastUrl: string, episodeUrl: string): Promise<EpisodeData | null> {
  try {
    const resp = await request(`/api/2/data/episode.json?podcast=${enc(podcastUrl)}&url=${enc(episodeUrl)}`);
    if (!resp.ok) return null;
    return await resp.json();
  } catch {
    return null;
  }
}

/** The episode, or an ApiError (404 = not in the catalog, or a podcast the caller can't read). */
export function fetchEpisode(podcastUrl: string, episodeUrl: string): Promise<EpisodeData> {
  return strictJson<EpisodeData>(`/api/2/data/episode.json?podcast=${enc(podcastUrl)}&url=${enc(episodeUrl)}`);
}

// --- Shared episode cache ---

export type CacheMatch = 'identical' | 'aligned' | 'unmatched' | 'pending';
export interface CacheReadyView { state: 'ready'; id: string; url: string; expires_at: string | null; match: CacheMatch }
export type CacheView =
  | { state: 'off' }
  | { state: 'none' }
  | CacheReadyView
  | { state: 'preparing'; id: string; received: number; total: number | null }
  | { state: 'failed'; id: string; error: string };

const CACHE_MATCHES: readonly string[] = ['identical', 'aligned', 'unmatched', 'pending'];

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const byteCount = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : null);

/** The disk route is a path of this API: resolve it like every other request, so `<audio>` gets an absolute URL. */
function cacheAudioUrl(url: string): string {
  const full = url.startsWith('/') ? `${API_BASE}${url}` : url;
  try {
    return typeof location === 'undefined' ? full : new URL(full, location.href).toString();
  } catch {
    return full;
  }
}

/** Checks a view from the server; anything that is not one of the documented shapes is `null`. */
function parseCacheView(body: unknown): CacheView | null {
  if (!isObject(body)) return null;
  const state = body.state;
  if (state === 'off' || state === 'none') return { state };
  if (typeof body.id !== 'string' || body.id === '') return null;
  const id = body.id;
  if (state === 'ready') {
    if (typeof body.url !== 'string' || body.url === '') return null;
    const match = typeof body.match === 'string' && CACHE_MATCHES.includes(body.match) ? (body.match as CacheMatch) : 'pending';
    const expires_at = typeof body.expires_at === 'string' ? body.expires_at : null;
    return { state, id, url: cacheAudioUrl(body.url), expires_at, match };
  }
  if (state === 'preparing') return { state, id, received: byteCount(body.received) ?? 0, total: byteCount(body.total) };
  if (state === 'failed') return { state, id, error: typeof body.error === 'string' ? body.error : 'download' };
  return null;
}

async function cacheViewRequest(path: string, options: RequestInit = {}): Promise<CacheView | null> {
  try {
    const resp = await request(path, options);
    if (!resp.ok) return null;
    return parseCacheView(await resp.json());
  } catch {
    return null;
  }
}

/**
 * Ask for the episode's cache entry, starting its download when there is none (POST). A full queue or
 * too many downloads of this user (429, 503) is `busy`; any other failure is `null` (play from the publisher).
 */
export async function prepareCached(podcastUrl: string, episodeUrl: string): Promise<CacheView | { state: 'busy' } | null> {
  try {
    const resp = await request('/api/2/me/cache', {
      method: 'POST',
      body: JSON.stringify({ podcast: podcastUrl, episode: episodeUrl }),
    });
    if (resp.status === 429 || resp.status === 503) return { state: 'busy' };
    if (!resp.ok) return null;
    return parseCacheView(await resp.json());
  } catch {
    return null;
  }
}

/** Look the episode's entry up without starting a download (the restore after a reload). */
export function findCached(podcastUrl: string, episodeUrl: string): Promise<CacheView | null> {
  return cacheViewRequest(`/api/2/me/cache?podcast=${enc(podcastUrl)}&episode=${enc(episodeUrl)}`);
}

/** One entry by id: its progress, or a fresh URL. 404 or any error is `null`. */
export function getCached(id: string): Promise<CacheView | null> {
  return cacheViewRequest(`/api/2/me/cache/${enc(id)}`);
}

// --- Instance settings (admin) ---

export interface SettingField { value: number; config: number; source: 'config' | 'admin'; min: number; max: number }
export interface AdminSettings {
  analysis: Record<string, SettingField>;
  cache: Record<string, SettingField>;
  images: Record<string, SettingField>;
  fixed: Record<string, string | number | boolean>;
}
export type SettingsGroup = 'analysis' | 'cache' | 'images';
/** A name set to `null` goes back to the configuration value. */
export type SettingsPatch = Partial<Record<SettingsGroup, Record<string, number | null>>>;
export type SettingsSaveResult = { ok: true; settings: AdminSettings } | { ok: false; field?: string; error: string };

function isAdminSettings(v: unknown): v is AdminSettings {
  return isObject(v) && isObject(v.analysis) && isObject(v.cache) && isObject(v.images) && isObject(v.fixed);
}

export async function getAdminSettings(): Promise<AdminSettings | null> {
  try {
    const resp = await request('/api/admin/settings');
    if (!resp.ok) return null;
    const body: unknown = await resp.json();
    return isAdminSettings(body) ? body : null;
  } catch {
    return null;
  }
}

/** Saves the changed names. A 400 names the rejected setting in `field` (`group.name`); nothing is saved then. */
export async function putAdminSettings(patch: SettingsPatch): Promise<SettingsSaveResult> {
  let resp: Response;
  try {
    resp = await request('/api/admin/settings', { method: 'PUT', body: JSON.stringify(patch) });
  } catch {
    return { ok: false, error: "Couldn't reach the server." };
  }
  let body: unknown = null;
  try {
    body = await resp.json();
  } catch {
    // no JSON body
  }
  if (resp.ok && isAdminSettings(body)) return { ok: true, settings: body };
  if (resp.status === 400 && isObject(body) && typeof body.error === 'string') {
    return typeof body.field === 'string' ? { ok: false, field: body.field, error: body.error } : { ok: false, error: body.error };
  }
  return { ok: false, error: `Couldn't save the settings (HTTP ${resp.status}).` };
}

export interface AdminCache {
  backend: 'off' | 'disk' | 's3';
  problem: string | null;
  where: string | null;
  entries: number;
  bytes: number;
  preparing: number;
  oldest_used: string | null;
  free_bytes: number | null;
  limits: { retention_days: number; max_bytes: number; low_space_bytes: number };
  warning: { at: string; deleted: number; freed_bytes: number; reason: 'max_gb' | 'low_space'; still_low: boolean } | null;
}

export async function getAdminCache(): Promise<AdminCache | null> {
  try {
    const resp = await request('/api/admin/cache');
    if (!resp.ok) return null;
    const body: unknown = await resp.json();
    return isObject(body) && typeof body.backend === 'string' && isObject(body.limits) ? (body as unknown as AdminCache) : null;
  } catch {
    return null;
  }
}

/** `GET /api/admin/images` (docs/specs/image-cache.md, "Admin card"). */
export interface AdminImages {
  on: boolean;
  /** Why the cache is off: a configuration problem, or null. */
  problem: string | null;
  backend: 'disk' | 's3' | null;
  where: string | null;
  usage: { images: number; bytes: number };
}

export async function getAdminImages(): Promise<AdminImages | null> {
  try {
    const resp = await request('/api/admin/images');
    if (!resp.ok) return null;
    const body: unknown = await resp.json();
    return isObject(body) && typeof body.on === 'boolean' && isObject(body.usage) ? (body as unknown as AdminImages) : null;
  } catch {
    return null;
  }
}

// --- Provider plugins (docs/specs/provider-plugins.md, "HTTP API") ---

export type ProviderFieldKind = 'text' | 'secret' | 'number' | 'bool' | 'select' | 'text_list';
export type ProviderConfigValue = string | number | boolean | string[] | null;

export interface ProviderConfigField {
  key: string;
  label: string;
  kind: ProviderFieldKind;
  required: boolean;
  help?: string | null;
  default?: unknown;
  options?: { value: string; label: string }[];
  /** A `secret` edited in a multi-line field, such as a cookies.txt. */
  multiline?: boolean;
}

export interface ProviderSyncReport {
  podcasts: number;
  podcasts_invalid: number;
  episodes_new: number;
  episodes_adopted: number;
  episodes_skipped_no_media: number;
  episodes_skipped_foreign: number;
}

export type ProviderAccess = 'all' | 'users';

export interface AdminProvider {
  id: string;
  /** The id when the plugin is missing. */
  name: string;
  version: string | null;
  origin: 'builtin' | 'file' | 'github' | 'missing';
  repo: string | null;
  installed_tag: string | null;
  latest_tag: string | null;
  update_available: boolean;
  /** The last time the latest release was read. */
  latest_checked_at: string | null;
  /** Null unless the plugin is an external process. */
  process: 'running' | 'down' | null;
  process_message: string | null;
  config_version: number | null;
  enabled: boolean;
  access: ProviderAccess;
  users: string[];
  attention: { reason: string; detail: string | null } | null;
  config_fields: ProviderConfigField[];
  /** One key per schema field; a secret is always null. */
  config: Record<string, ProviderConfigValue>;
  secrets_set: string[];
  health: { status: string; message: string | null; checked_at: string | null } | null;
  syncing: boolean;
  last_sync_at: string | null;
  last_sync_error: string | null;
  last_sync_report: ProviderSyncReport | null;
  podcasts: number;
}

export interface AdminProviders {
  feeds_enabled: boolean;
  dir: string;
  /** Where the active GitHub token comes from; never the token. */
  github_token_source: 'saved' | 'environment' | null;
  /** Whether RPODDER_GITHUB_TOKEN is set. */
  github_token_env: boolean;
  providers: AdminProvider[];
}

export interface CheckFailure {
  /** The plugin id; empty for a check that could not start. */
  id: string;
  code: string;
  message: string;
}

/** The outcome of Check for updates. */
export interface UpdateCheck {
  checked: number;
  updates: number;
  failed: CheckFailure[];
  error: CheckFailure | null;
}

/** A key left out of `config` is unchanged; a secret set to `""` is cleared. */
export interface AdminProviderPatch {
  enabled?: boolean;
  access?: ProviderAccess;
  users?: string[];
  config?: Record<string, ProviderConfigValue>;
}

export interface MyProviderPodcast {
  /** The canonical feed URL: subscribe and open the podcast page with it. */
  url: string;
  /** `url` with the user's token, for podcast apps. */
  feed_url: string;
  title: string;
  description: string;
  author: string | null;
  logo_url: string | null;
  subscribed: boolean;
}

/** One card of /providers: a provider the user can read and its catalogue's summary. */
export interface MyProvider {
  id: string;
  name: string;
  icon_url: string | null;
  /** The card offers "Add from {name}". */
  adds_pages: boolean;
  total: number;
  /** Every podcast of the catalogue the user subscribes to, in catalogue order. */
  followed: MyProviderPodcast[];
  /** Up to 7 cover URLs from the start of the catalogue. */
  strip: string[];
}

export interface ProviderCatalogRow {
  url: string;
  feed_url: string;
  title: string;
  author: string | null;
  logo_url: string | null;
  subscribed: boolean;
  /** The drawer the row is filed under: "#" or A-Z. */
  letter: string;
}

/** A page of one provider's catalogue, in catalogue order. */
export interface ProviderCatalogPage {
  total: number;
  /** Podcasts that match `q` (all of them without it). */
  matched: number;
  offset: number;
  limit: number;
  podcasts: ProviderCatalogRow[];
  /** Where each letter starts in the matched list. */
  letters: { letter: string; offset: number }[];
}

const providerPath = (id: string) => `/api/admin/providers/${enc(id)}`;

export async function getAdminProviders(): Promise<AdminProviders> {
  return strictJson<AdminProviders>('/api/admin/providers');
}

export async function putAdminProvider(id: string, patch: AdminProviderPatch): Promise<AdminProvider> {
  return strictJson<AdminProvider>(providerPath(id), { method: 'PUT', body: JSON.stringify(patch) });
}

export async function syncAdminProvider(id: string): Promise<AdminProvider> {
  return strictJson<AdminProvider>(`${providerPath(id)}/sync`, { method: 'POST' });
}

/** Always sends `accept: true`: the form's risk checkbox is required. */
export async function installAdminProvider(repo: string, replaceBuiltin = false): Promise<AdminProvider> {
  return strictJson<AdminProvider>('/api/admin/providers/install', {
    method: 'POST',
    body: JSON.stringify({ repo, accept: true, replace_builtin: replaceBuiltin }),
  });
}

export async function updateAdminProvider(id: string): Promise<AdminProvider> {
  return strictJson<AdminProvider>(`${providerPath(id)}/update`, { method: 'POST' });
}

export async function deleteAdminProvider(id: string): Promise<void> {
  await strictRequest(providerPath(id), { method: 'DELETE' });
}

/** Reads the latest release of every plugin installed from GitHub now. A 409 has `code === 'busy'`. */
export async function checkProviderUpdates(): Promise<{ check: UpdateCheck; list: AdminProviders }> {
  return strictJson<{ check: UpdateCheck; list: AdminProviders }>('/api/admin/providers/check-updates', {
    method: 'POST',
  });
}

/** `null` removes the saved token, so RPODDER_GITHUB_TOKEN applies again if set. */
export async function putGithubToken(token: string | null): Promise<void> {
  await strictRequest('/api/admin/providers/github-token', { method: 'PUT', body: JSON.stringify({ token }) });
}

export async function getMyProviders(): Promise<MyProvider[]> {
  return strictJson<MyProvider[]>('/api/2/me/providers');
}

export async function getProviderPodcasts(
  id: string,
  p: { offset?: number; limit?: number; q?: string },
): Promise<ProviderCatalogPage> {
  const params = new URLSearchParams();
  if (p.offset) params.set('offset', String(p.offset));
  if (p.limit) params.set('limit', String(p.limit));
  if (p.q) params.set('q', p.q);
  const query = params.toString();
  return strictJson<ProviderCatalogPage>(`/api/2/me/providers/${enc(id)}/podcasts${query ? `?${query}` : ''}`);
}

/**
 * A pasted address turned into a plugin's podcast by the plugin that handles its site. A 401 or 403
 * is thrown, so the caller's session-expired path handles it; every other answer is an outcome.
 */
export async function resolveProviderUrl(url: string): Promise<ResolveOutcome> {
  try {
    const body = await strictJson<ResolveBody>('/api/2/me/providers/resolve', {
      method: 'POST',
      body: JSON.stringify({ url }),
    });
    return resolveOutcome(200, undefined, body);
  } catch (e) {
    if (!(e instanceof ApiError) || e.status === 401 || e.status === 403) throw e;
    return resolveOutcome(e.status, e.code);
  }
}

/** A new feed token: every link with the old one stops working. */
export async function rotateFeedToken(): Promise<{ token: string }> {
  return strictJson<{ token: string }>('/api/2/me/feed-token', { method: 'POST' });
}
