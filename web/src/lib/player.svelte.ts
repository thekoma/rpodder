// Persistent web audio player with gpodder position sync.
import { browser } from '$app/env';
import { SvelteSet } from 'svelte/reactivity';
import {
  apiUrl, findCached, getCached, getPositions, getSegments, prepareCached, probeCopy, reportSkips, uploadEpisodeActions,
  type CacheReadyView, type CacheView, type CopyProbe, type PlayItem, type Segment, type SegmentsResponse,
} from './api';
import { artworkUrl } from './coverLogic';
import { auth, isAuthError, onSessionEnd, sessionExpired } from './auth.svelte';
import {
  CACHE_GIVE_UP_MS, CACHE_HEARTBEAT_MS, SILENT_MP3, mediaDurationFor, mediaErrorAction, needsRefresh, nextPollMs, recoveryContinues,
} from './cacheLogic';
import { localGet, localSet, podcastPositions } from './positions';
import {
  buildPlayAction,
  chooseSource,
  effectiveTotal,
  isFinished,
  isoNow,
  localTimestamp,
  isSafeMediaUrl,
  normalizeUrl,
  pickResume,
  remoteAccepted,
  RESTORE_REWIND_S,
  restorePlan,
  resumeAt,
  sameUser,
  shouldUpload,
  type KnownPosition,
} from './playerLogic';
import { POLL_MAX_MS, POLL_MS, segmentsApply, shouldAskCopy, shouldPoll, visibleSegments } from './segments';
import { END_SLACK_S, chain as skipChain, decide, eligible as eligibleSeg } from './skipScheduler';
import { effectivePrefs, loadSkipPrefs } from './skipPrefs.svelte';
import { reportOnToastChange, secondsByKind, takeReport, type SkipReport } from './skipReport';
import { WEB_DEVICE_ID, clearWebSettingsCache, ensureWebDevice, getWebSettingsCached } from './webDevice';
import { takeStarted, upNext } from './upNext.svelte';
import { advanceTarget, toPlayerEpisode } from './upNextLogic';
import type { UpNextItem } from './api';

export interface PlayerEpisode {
  url: string;
  title: string;
  podcastUrl: string;
  podcastTitle: string;
  imageUrl?: string | null;
  duration?: number | null;
}

export const REPORT_INTERVAL_MS = 300_000;
export const LOCAL_SAVE_MS = 5_000;
export const SEEK_SETTLE_MS = 3_000;
export const REMOTE_STALE_MS = 120_000;
// Longest muted wait for the settings/positions reads; the reads themselves are not aborted.
export const POSITIONING_TIMEOUT_MS = 3_000;

function timer(ms: number): { done: Promise<'timeout'>; cancel: () => void } {
  let id: ReturnType<typeof setTimeout> | undefined;
  const done = new Promise<'timeout'>(resolve => { id = setTimeout(() => resolve('timeout'), ms); });
  return { done, cancel: () => clearTimeout(id) };
}

type Lookup = { sync: boolean; positions: Map<string, KnownPosition>; remoteKnown: boolean } | 'stale';
type RemoteRead = { item: PlayItem | null } | 'failed' | 'stale';

const TAB_ID = Math.random().toString(36).slice(2) + Date.now().toString(36);

function reportInterval(): number {
  try {
    const v = Number(localStorage.getItem('rpodder_player_report_interval_ms'));
    if (Number.isFinite(v) && v > 0) return Math.max(5000, v);
  } catch {
    // ignore
  }
  return REPORT_INTERVAL_MS;
}

type PlayerError = 'secure-version-failed' | 'load' | null;

// The episode to bring back after a page reload; one entry per account, removed when the player is closed.
function lastKey(username: string): string {
  return `rpodder_player_last_${username.toLowerCase()}`;
}

const VOLUME_KEY = 'rpodder_player_volume';

// The listener's volume, kept in this browser.
function savedVolume(): { volume: number; muted: boolean } {
  try {
    const v = JSON.parse(localStorage.getItem(VOLUME_KEY) ?? 'null');
    if (v && typeof v.volume === 'number' && v.volume >= 0 && v.volume <= 1) {
      return { volume: v.volume, muted: v.muted === true };
    }
  } catch {
    // ignore
  }
  return { volume: 1, muted: false };
}

const initialVolume = savedVolume();

class Player {
  episode = $state<PlayerEpisode | null>(null);
  playing = $state(false);
  position = $state(0);
  duration = $state(0);
  // The <audio> element's own duration (0 until metadata); `duration` may still hold the feed's value.
  mediaDuration = $state(0);
  analysis = $state<SegmentsResponse | null>(null);
  /** Copy matching was still pending when POLL_MAX_MS passed; nothing rechecks until the episode is reopened. */
  analysisPollingStopped = $state(false);
  // The most recent automatic or offered skip; kept after the toast goes so Undo stays reachable.
  lastSkip = $state<{ chain: Segment[]; from: number; wasPlaying: boolean } | null>(null);
  skipOffer = $state<Segment | null>(null);
  toast = $state<{ id: number; chain: Segment[]; finished: boolean; report: SkipReport | null } | null>(null);
  /** Cuts the player skipped itself in this play, in order. */
  skippedIds = $state<string[]>([]);
  /** Ids not to auto-skip again in this play: skipped, undone, replayed or played anyway. */
  disarmed = new SvelteSet<string>();
  /**
   * After a restore: the position the playhead was put back to. Cuts that end before it were skipped
   * before the reload and are drawn as skipped. A listener seek before it lowers it to the target.
   */
  restoredAt = $state<number | null>(null);
  /** From the start of a load until its start position is known (at most POSITIONING_TIMEOUT_MS). */
  loading = $state(false);
  /** The listener closed the bar on this page: Up next does not cue its head again until a reload. */
  closedThisPage = $state(false);
  rate = $state(1);
  volume = $state(initialVolume.volume);
  muted = $state(initialVolume.muted);
  // iOS ignores element.volume (only muting works): the UI hides the slider there.
  volumeAdjustable = $state(true);
  error = $state<PlayerError>(null);
  recent = $state<Record<string, KnownPosition>>({});
  /** The server is downloading the episode into its cache; the play button becomes a progress ring. */
  preparing = $state<{ received: number; total: number | null } | null>(null);
  /** The cache couldn't prepare the episode: a `failed` view's error, `busy` or `timeout`. */
  cacheError = $state<string | null>(null);

  // Episode cache, only with auth.episodeCache. The entry whose file is the source, and its view.
  #cacheId: string | null = null;
  #cacheView: CacheReadyView | null = null;
  // The play intent while no file is loaded yet (silent unlock, the cache's answer, the download).
  #wantPlay = false;
  // Stops a load's cache work (a new load, reset, the publisher escape). Not #gen: toggle() bumps
  // that on every resume, which would stop the heartbeat.
  #cacheGen = 0;
  #cachePollTimer: ReturnType<typeof setTimeout> | null = null;
  #heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  // The entry re-prepared after a media error in this load: a second error of it shows the error row,
  // unless the cache answers `off`.
  #mediaRetried: string | null = null;
  // A restore loaded the publisher's file: the first Play asks the cache instead.
  #cacheOnPlay = false;

  // Plain (non-reactive) state.
  #audio: HTMLAudioElement | null = null;
  #channel: BroadcastChannel | null = null;
  #username: string | null = null;
  #recentOwner: string | null = null;
  #sync = false;
  #remoteKnown = false;
  #lastRemoteRead = 0;
  #segment: { started: number } | null = null;
  #lastUploaded: number | null = null;
  #seekBurstUntil = 0;
  #burstTarget = 0;
  #gen = 0;
  // Only play(), close() and reset() bump this, so pausing and resuming never stop the analysis polling.
  #analysisGen = 0;
  #analysisTimer: ReturnType<typeof setTimeout> | null = null;
  #analysisStarted = 0;
  // Requests are numbered so a slow older response never overwrites a newer one.
  #analysisSeq = 0;
  #analysisApplied = 0;
  // Numbers each polling loop entry; only the newest one schedules a timer.
  #pollSeq = 0;
  // Set once the server was asked to match this copy; from then on every request carries the duration and probe.
  #copyAsked = false;
  /** A request that asked about this copy got an answer with no `copy`: nothing more will come. */
  copyUnanswered = $state(false);
  #probe: Promise<CopyProbe | null> | null = null;
  // Skipping: ids not to auto-skip again in this playback, the previous tick's position, and
  // flags that tell an automatic jump from a listener's seek.
  #prevPos = 0;
  #userSeekPending = false;
  #justPositioned = false;
  #toastId = 0;
  // A restored episode waits paused: its stored position stays as it is until the first real play.
  #restoredIdle = false;
  // The first `playing` of a load took the episode out of Up next (the R5 rule).
  #taken = false;
  #restoreTried = false;
  #src: string | null = null;
  #upgraded = false;
  #ready = false;
  #pendingStart: number | null = null;
  // While true the element may already be playing (muted) but the resume position is not applied yet:
  // no segment, no local save, no upload.
  #positioning = false;
  // Muted while positioning; the listener's volume comes back afterwards.
  #positionMuted = false;
  #localTimer: ReturnType<typeof setInterval> | null = null;
  #reportTimer: ReturnType<typeof setInterval> | null = null;
  #seekTimer: ReturnType<typeof setTimeout> | null = null;

  #stale(gen: number): boolean {
    return gen !== this.#gen || !sameUser(auth.username, this.#username);
  }

  // Early exit of an async step. If no newer operation took over (same generation, so the user
  // changed under us) the player is reset, which also unmutes and ends positioning.
  #bail(gen: number): void {
    if (gen === this.#gen) this.reset();
  }

  #ensureAudio(): HTMLAudioElement {
    if (this.#audio) return this.#audio;
    const a = document.createElement('audio');
    a.preload = 'metadata';
    document.body.appendChild(a);
    this.#audio = a;
    a.volume = 0.5;
    this.volumeAdjustable = a.volume === 0.5;
    this.#applyVolume();

    const current = () => this.#src !== null && a.src === this.#src;

    a.addEventListener('loadedmetadata', () => {
      if (!current()) return;
      this.#ready = true;
      a.playbackRate = this.rate;
      this.#mirrorDuration();
      this.#finishPositioning();
    });
    a.addEventListener('durationchange', () => { if (current()) this.#mirrorDuration(); });
    a.addEventListener('timeupdate', () => {
      if (!current() || !this.#ready || this.#positioning) return;
      this.position = a.currentTime;
      this.#evaluateSkip();
    });
    a.addEventListener('play', () => { if (current()) this.playing = true; });
    a.addEventListener('playing', () => {
      if (!current()) return;
      this.#restoredIdle = false;
      if (!this.#taken && this.#username && this.episode) {
        this.#taken = true;
        takeStarted(this.#username, this.episode.url);
      }
      this.playing = true;
      this.#channel?.postMessage({ type: 'playing', tab: TAB_ID });
      if (!this.#ready || this.#positioning) return;
      this.#openSegment();
      this.#startTimers();
    });
    a.addEventListener('pause', () => {
      if (!current()) return;
      this.playing = false;
      this.#stopTimers();
      if (!this.#ready || this.#positioning) return;
      this.#saveLocal();
      void this.#endSegment();
    });
    a.addEventListener('ended', () => {
      if (!current()) return;
      this.#handleEnded(Math.floor(Number.isFinite(a.duration) ? a.duration : a.currentTime), true);
    });
    a.addEventListener('error', () => {
      if (!current()) return;
      // A cached file that fails (gone from the store, an expired URL, the cache switched off) asks the
      // cache again, and its answer decides (#prepare); a restored one nobody played yet goes back to the
      // publisher's file, so a reload never downloads.
      const action = mediaErrorAction({
        cacheId: this.#cacheId, restoredIdle: this.#restoredIdle, wantPlay: this.#wantPlay,
      });
      if (action === 'recover') this.#recoverCached();
      else if (action === 'publisher') this.#restoredToPublisher();
      else this.#failLoad();
    });

    window.addEventListener('pagehide', () => {
      this.#flushReport();
      if (!this.#ready) return;
      this.#saveLocal();
      void this.#endSegment();
    });
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'hidden') this.#flushReport();
      if (document.visibilityState !== 'hidden' || !this.#ready) return;
      this.#saveLocal();
      if (this.#segment) void this.#upload(this.#segment.started, Math.floor(a.currentTime));
    });

    if (typeof BroadcastChannel !== 'undefined') {
      this.#channel = new BroadcastChannel('rpodder-player');
      this.#channel.onmessage = (ev: MessageEvent) => {
        const msg = ev.data;
        if (!msg || msg.type !== 'playing' || msg.tab === TAB_ID) return;
        if (this.#awaitingFile()) this.#intend(false);
        else if (!a.paused) a.pause();
      };
    }

    if (typeof navigator !== 'undefined' && 'mediaSession' in navigator) {
      const ms = navigator.mediaSession;
      const handlers: [MediaSessionAction, MediaSessionActionHandler][] = [
        // With no file loaded yet (the cache is answering or downloading) they only record the intent.
        ['play', () => { if (this.#awaitingFile()) this.#intend(true); else if (a.paused) this.toggle(); }],
        ['pause', () => { if (this.#awaitingFile()) this.#intend(false); else if (!a.paused) a.pause(); }],
        ['seekbackward', d => this.skip(-(d.seekOffset ?? 15))],
        ['seekforward', d => this.skip(d.seekOffset ?? 30)],
        ['seekto', d => { if (d.seekTime != null) this.seek(d.seekTime); }],
      ];
      for (const [action, handler] of handlers) {
        try { ms.setActionHandler(action, handler); } catch { /* unsupported action */ }
      }
    }
    return a;
  }

  // Today's error row: the source can't be played here.
  #failLoad() {
    this.#stopHeartbeat();
    void this.#endSegment();
    this.#ready = false;
    this.#positioning = false;
    this.#pendingStart = null;
    this.#restoreVolume();
    this.playing = false;
    this.#stopTimers();
    this.error = this.#upgraded ? 'secure-version-failed' : 'load';
  }

  #mirrorDuration() {
    const a = this.#audio;
    if (!a) return;
    const known = Number.isFinite(a.duration) && a.duration > 0;
    const changed = known && a.duration !== this.mediaDuration;
    if (known) this.mediaDuration = a.duration;
    this.duration = known ? a.duration : (this.episode?.duration ?? 0);
    if (changed) this.#maybeAskCopy();
  }

  #clearAnalysis() {
    if (this.#analysisTimer) { clearTimeout(this.#analysisTimer); this.#analysisTimer = null; }
    this.#analysisGen++;
    this.analysis = null;
    this.analysisPollingStopped = false;
    this.#copyAsked = false;
    this.copyUnanswered = false;
    this.#probe = null;
    this.mediaDuration = 0;
    this.disarmed.clear();
    this.skippedIds = [];
    this.#prevPos = 0;
    this.#userSeekPending = false;
    this.#justPositioned = false;
    this.lastSkip = null;
    this.skipOffer = null;
    // A reset follows a change of account, a session end or a stale load: the cookie may no longer
    // be this user's, so that toast's report is dropped, never sent. #load (an episode change by the
    // same user) and close() flush it before they get here.
    this.#setToast(null, { drop: true });
  }

  // Every change of the toast goes through here, so its skip report is sent once, when the toast
  // is replaced or closed without Undo.
  #setToast(next: Player['toast'], opts?: { drop?: boolean }) {
    const send = reportOnToastChange(this.toast, !!opts?.drop);
    this.toast = next;
    if (send) void reportSkips(send);
  }

  // Sends the pending report now (the page is hiding, an episode is closing) and keeps the toast.
  // shortcut: a skip whose Undo comes after the tab was shown again was already counted.
  #flushReport() {
    const { toast, send } = takeReport(this.toast);
    this.toast = toast;
    if (send) void reportSkips(send);
  }

  // `advance` is false when a skip to the end of a paused element calls this directly: an outro
  // skipped while playing reaches the native `ended` event, which advances.
  #handleEnded(endSeconds: number, advance: boolean) {
    this.playing = false;
    this.#stopTimers();
    if (!this.#ready) return;
    this.#saveLocal(endSeconds);
    void this.#endSegment(endSeconds);
    if (advance) void this.#advance();
  }

  // Starts the first playable Up next item that is not the episode that just ended; stops at the end.
  async #advance(): Promise<void> {
    const username = this.#username;
    const ep = advanceTarget(username, upNext, this.episode?.url ?? null);
    if (username && ep) await this.#load(username, ep, { autoplay: true });
  }

  #visibleSegs(): Segment[] {
    return visibleSegments(this.analysis, this.mediaDuration);
  }

  #evaluateSkip() {
    const a = this.#audio;
    if (!a) return;
    const now = a.currentTime;
    const r = this.analysis;
    // DAI guard: the playing copy must have the analysed length (or be the cache entry the segments
    // were matched to), else nothing is skipped.
    if (!r || segmentsApply(r, this.mediaDuration) !== true) {
      this.#prevPos = now;
      this.#userSeekPending = false;
      this.skipOffer = null;
      return;
    }
    const prefs = effectivePrefs(r.podcast_id);
    const d = decide({
      segs: this.#visibleSegs(),
      prev: this.#prevPos,
      now,
      userSeeked: this.#userSeekPending,
      justPositioned: this.#justPositioned,
      durationS: this.duration,
      prefs,
      disarmed: this.disarmed,
    });
    this.#userSeekPending = false;
    this.#prevPos = now;
    // A paused tick never skips, and the positioning flag waits for the first tick while playing.
    const paused = a.paused;
    if (!paused) this.#justPositioned = false;
    if (this.skipOffer && !eligibleSeg(this.skipOffer, prefs)) this.skipOffer = null;
    if (d.action === 'skip') {
      if (!paused) this.#performSkip(d.chain, now, d.to, d.finishes);
    } else if (d.action === 'offer') {
      this.skipOffer = d.segment;
    } else if (this.skipOffer) {
      const ms = now * 1000;
      if (!(this.skipOffer.start_ms <= ms && ms < this.skipOffer.end_ms)) this.skipOffer = null;
    }
  }

  #performSkip(ch: Segment[], from: number, to: number, finishes: boolean) {
    // Commit the bookkeeping only when the jump really happened.
    const wasPlaying = !(this.#audio?.paused ?? true);
    const moved = finishes ? this.#finishFromSkip(from) : this.#autoSkipTo(to);
    if (!moved) return;
    for (const s of ch) this.disarmed.add(s.id);
    this.skippedIds = [...new Set([...this.skippedIds, ...ch.map(s => s.id)])];
    this.lastSkip = { chain: ch, from, wasPlaying };
    this.skipOffer = null;
    const ep = this.episode;
    const skipped = secondsByKind(ch, from, finishes ? this.duration : to);
    const report = ep && skipped.length > 0 ? { podcast: ep.podcastUrl, episode: ep.url, skipped } : null;
    this.#setToast({ id: ++this.#toastId, chain: ch, finished: finishes, report });
    const a = this.#audio;
    try {
      navigator.mediaSession?.setPositionState?.({
        duration: this.duration,
        position: Math.min(a?.currentTime ?? 0, this.duration),
        playbackRate: this.rate,
      });
    } catch {
      // ignore
    }
  }

  // A jump the player makes itself: same path as seek(), but not a listener seek.
  #autoSkipTo(t: number, burst = true): boolean {
    const a = this.#audio;
    if (!a || !this.#ready || this.#positioning) return false;
    const max = Number.isFinite(a.duration) ? a.duration : Infinity;
    const target = Math.max(0, Math.min(t, max));
    if (burst) this.#beginSeekBurst(target);
    a.currentTime = target;
    this.position = target;
    this.#saveLocal(target);
    return true;
  }

  // Move the playhead to the end and let the element fire `pause` and `ended` itself: the pause
  // listener then saves and uploads the finished position. No seek burst, so the play segment is
  // still open when that happens and closes at the duration.
  // A paused element fires neither event and has no open play segment, so there the finished
  // position is saved and uploaded directly.
  #finishFromSkip(from: number): boolean {
    const a = this.#audio;
    if (!a || !Number.isFinite(a.duration)) return false;
    const wasPaused = a.paused;
    if (!this.#autoSkipTo(a.duration, false)) return false;
    if (wasPaused) {
      const end = Math.floor(a.duration);
      this.#handleEnded(end, false);
      void this.#upload(Math.floor(from), end);
    }
    return true;
  }

  /** Re-read the segments now (after a report changed them) and drop an offer that is no longer valid. */
  async refreshAnalysisNow(): Promise<void> {
    const ep = this.episode;
    if (!ep) return;
    const ag = this.#analysisGen;
    const seq = ++this.#analysisSeq;
    const asked = this.#copyAsked;
    const r = await this.#fetchSegments(ep);
    if (ag !== this.#analysisGen || !r || seq <= this.#analysisApplied) return;
    this.#analysisApplied = seq;
    this.analysis = r;
    this.copyUnanswered = asked && r.copy === null;
    this.#maybeAskCopy();
    const offer = this.skipOffer;
    if (offer) {
      const now = r.segments.find(s => s.id === offer.id);
      if (!now || now.reported_by_me || now.suppressed) this.skipOffer = null;
    }
  }

  dismissToast(): void {
    this.#setToast(null);
  }

  /** Undo the last skip: back to where it started. The chain stays disarmed. */
  undoSkip(): void {
    const a = this.#audio;
    const last = this.lastSkip;
    if (!a || !last) return;
    // After a finishing skip the element has ended; only restart it if it was playing then.
    const restart = a.ended && last.wasPlaying;
    // shortcut: an Undo from the popover after the toast closed does not uncount the skip.
    this.#setToast(null, { drop: true });
    const undone = new Set(last.chain.map(s => s.id));
    this.skippedIds = this.skippedIds.filter(id => !undone.has(id));
    this.seek(last.chain[0].start_ms / 1000);
    if (restart) a.play().catch(() => { /* autoplay blocked */ });
  }

  /** Skip the offered segment (and the eligible ones that follow it). */
  skipOffered(): void {
    const seg = this.skipOffer;
    const r = this.analysis;
    if (!seg || !r || segmentsApply(r, this.mediaDuration) !== true) return;
    const ch = skipChain(this.#visibleSegs(), seg, effectivePrefs(r.podcast_id));
    const end = ch[ch.length - 1].end_ms / 1000;
    const finishes = end >= this.duration - END_SLACK_S;
    this.#performSkip(ch, this.position, Math.max(this.position, end - 1), finishes);
  }

  /** Play a segment that would have been skipped. */
  playAnyway(seg: Segment): void {
    this.disarmed.add(seg.id);
    this.skippedIds = this.skippedIds.filter(id => id !== seg.id);
    if (this.skipOffer?.id === seg.id) this.skipOffer = null;
    this.seek(seg.start_ms / 1000);
  }

  /** Once the copy was asked about, every request carries the duration and the probe of the played source. */
  async #fetchSegments(ep: PlayerEpisode): Promise<SegmentsResponse | null> {
    // A cached file asks by entry id: the server answers for that file, so no duration or probe.
    if (this.#cacheId !== null) return getSegments(ep.podcastUrl, ep.url, 0, null, this.#cacheId);
    if (!this.#copyAsked) return getSegments(ep.podcastUrl, ep.url);
    const src = this.#src;
    const probe = src ? await (this.#probe ??= probeCopy(src)) : null;
    return getSegments(ep.podcastUrl, ep.url, this.mediaDuration, probe);
  }

  /** Fires once per load, whichever comes last: the analysis response, the first duration or a revised one. */
  #maybeAskCopy(): boolean {
    // The publisher-copy report never runs for a cached file.
    if (this.#cacheId !== null) return false;
    const ep = this.episode;
    if (!ep || !shouldAskCopy(this.analysis, this.mediaDuration, this.#copyAsked)) return false;
    this.#copyAsked = true;
    if (this.#analysisTimer) { clearTimeout(this.#analysisTimer); this.#analysisTimer = null; }
    void this.#refreshAnalysis(this.#analysisGen, ep, true);
    return true;
  }

  async #refreshAnalysis(ag: number, ep: PlayerEpisode, first: boolean): Promise<void> {
    // A tick that fires while paused reschedules without fetching; the first call always fetches.
    const fetchNow = first || !(this.#audio?.paused ?? true);
    const poll = ++this.#pollSeq;
    let again = true;
    if (fetchNow) {
      const seq = ++this.#analysisSeq;
      const asked = this.#copyAsked;
      const result = await this.#fetchSegments(ep);
      if (ag !== this.#analysisGen) return;
      if (result && seq > this.#analysisApplied) {
        this.#analysisApplied = seq;
        const had = visibleSegments(this.analysis, this.mediaDuration).length > 0;
        this.analysis = result;
        this.copyUnanswered = asked && result.copy === null;
        if (!had && visibleSegments(result, this.mediaDuration).length > 0) {
          // Segments arrived with the playhead possibly already inside one.
          this.#justPositioned = true;
          if (this.playing && this.#ready && !this.#positioning) this.#evaluateSkip();
        }
        // The new request carries on the polling itself.
        if (this.#maybeAskCopy()) return;
      }
      // A newer loop started while this one awaited: it carries on the polling.
      if (poll !== this.#pollSeq) return;
      again = result === null || shouldPoll(result);
    } else if (this.analysis) {
      again = shouldPoll(this.analysis);
    }
    if (!again) return;
    if (Date.now() - this.#analysisStarted >= POLL_MAX_MS) {
      this.analysisPollingStopped = true;
      return;
    }
    this.#analysisTimer = setTimeout(() => {
      this.#analysisTimer = null;
      if (ag === this.#analysisGen) void this.#refreshAnalysis(ag, ep, false);
    }, POLL_MS);
  }

  #mute() {
    const a = this.#audio;
    if (!a) return;
    this.#positionMuted = true;
    // volume is read-only on iOS, muted works everywhere
    a.volume = 0;
    a.muted = true;
  }

  #restoreVolume() {
    const a = this.#audio;
    if (!a || !this.#positionMuted) return;
    this.#positionMuted = false;
    this.#applyVolume();
  }

  // Apply the listener's volume, unless positioning holds the element muted.
  #applyVolume() {
    const a = this.#audio;
    if (!a || this.#positionMuted) return;
    a.volume = this.volume;
    a.muted = this.muted;
  }

  #saveVolume() {
    try {
      localStorage.setItem(VOLUME_KEY, JSON.stringify({ volume: this.volume, muted: this.muted }));
    } catch {
      // ignore
    }
  }

  setVolume(v: number): void {
    if (!Number.isFinite(v)) return;
    this.volume = Math.min(1, Math.max(0, v));
    // Moving the slider up un-mutes, like a hardware volume knob.
    if (this.volume > 0) this.muted = false;
    this.#saveVolume();
    this.#applyVolume();
  }

  toggleMute(): void {
    // Follow what the UI shows: a volume of 0 counts as muted.
    if (this.muted || this.volume === 0) {
      this.muted = false;
      if (this.volume === 0) this.volume = 0.5;
    } else {
      this.muted = true;
    }
    this.#saveVolume();
    this.#applyVolume();
  }

  #openSegment() {
    const a = this.#audio;
    if (a && !this.#segment && Date.now() >= this.#seekBurstUntil) {
      this.#segment = { started: Math.floor(a.currentTime) };
    }
  }

  // Apply the resume position once it is known and metadata is loaded, then unmute.
  #finishPositioning() {
    const a = this.#audio;
    if (!a || !this.#positioning || this.#pendingStart === null || !this.#ready) return;
    const start = this.#pendingStart;
    this.#pendingStart = null;
    if (Math.abs(a.currentTime - start) > 0.5) a.currentTime = start;
    this.position = start;
    this.#justPositioned = true;
    this.#positioning = false;
    this.#restoreVolume();
    if (!a.paused) {
      this.#openSegment();
      this.#startTimers();
    }
  }

  #startTimers() {
    if (!this.#localTimer) this.#localTimer = setInterval(() => this.#saveLocal(), LOCAL_SAVE_MS);
    if (!this.#reportTimer) {
      this.#reportTimer = setInterval(() => {
        const a = this.#audio;
        if (a && this.#segment && this.#ready) void this.#upload(this.#segment.started, Math.floor(a.currentTime));
      }, reportInterval());
    }
  }

  #stopTimers() {
    if (this.#localTimer) { clearInterval(this.#localTimer); this.#localTimer = null; }
    if (this.#reportTimer) { clearInterval(this.#reportTimer); this.#reportTimer = null; }
  }

  #saveLocal(position?: number) {
    const a = this.#audio;
    const ep = this.episode;
    const u = this.#username;
    if (!a || !ep || !u || !this.#ready || this.#positioning) return;
    // A restored episode that was never played keeps its stored position (no rewind on every reload).
    if (position === undefined && this.#restoredIdle) return;
    const pos = Math.floor(position ?? a.currentTime);
    const prev = this.recent[normalizeUrl(ep.url)] ?? localGet(u, ep.url);
    const known: KnownPosition = {
      position: pos,
      total: effectiveTotal(a.duration, ep.duration),
      timestamp: localTimestamp(prev, pos, isoNow()),
      device: WEB_DEVICE_ID,
    };
    localSet(u, ep.url, {
      ...known,
      podcastUrl: ep.podcastUrl,
      podcastTitle: ep.podcastTitle,
      episodeTitle: ep.title,
      imageUrl: ep.imageUrl ?? null,
    });
    this.recent[normalizeUrl(ep.url)] = known;
  }

  #endSegment(position?: number): Promise<void> {
    const seg = this.#segment;
    const a = this.#audio;
    if (!seg || !a) return Promise.resolve();
    this.#segment = null;
    return this.#upload(seg.started, Math.floor(position ?? a.currentTime));
  }

  // Everything is captured synchronously; only the network part is async.
  #upload(started: number, position: number): Promise<void> {
    const a = this.#audio;
    const ep = this.episode;
    const u = this.#username;
    if (!a || !ep || !u) return Promise.resolve();
    const total = effectiveTotal(a.duration, ep.duration);
    if (!shouldUpload({ sync: this.#sync, remoteKnown: this.#remoteKnown, position, total, lastUploaded: this.#lastUploaded })) {
      return Promise.resolve();
    }
    this.#lastUploaded = position;
    const action = buildPlayAction({
      podcastUrl: ep.podcastUrl,
      episodeUrl: ep.url,
      device: WEB_DEVICE_ID,
      started,
      position,
      total: total as number,
      now: new Date(),
    });
    // The keepalive upload goes first so it survives tab close; the server auto-creates the
    // device on upload and ensureWebDevice() afterwards fixes its caption.
    return (async () => {
      try {
        await uploadEpisodeActions(u, [action], { keepalive: true });
      } catch (e) {
        if (this.#lastUploaded === position) this.#lastUploaded = null;
        if (isAuthError(e)) {
          sessionExpired(u);
          return;
        }
        console.warn('Position upload failed', e);
        return;
      }
      ensureWebDevice(u).catch(e => console.warn('Web device setup failed', e));
    })();
  }

  #beginSeekBurst(target: number) {
    const a = this.#audio;
    if (a && this.#segment) void this.#endSegment(Math.floor(a.currentTime));
    this.#burstTarget = target;
    this.#seekBurstUntil = Date.now() + SEEK_SETTLE_MS;
    if (this.#seekTimer) clearTimeout(this.#seekTimer);
    this.#seekTimer = setTimeout(() => {
      this.#seekTimer = null;
      const el = this.#audio;
      if (el && this.#ready && !el.paused && !this.#segment) {
        this.#segment = { started: Math.floor(Math.min(this.#burstTarget, el.currentTime)) };
      }
    }, SEEK_SETTLE_MS);
  }

  #setMediaMetadata(ep: PlayerEpisode | null) {
    if (typeof navigator === 'undefined' || !('mediaSession' in navigator)) return;
    try {
      // A cached cover is relative (/api/2/images/…): made absolute first, as MediaSession and
      // isSafeMediaUrl need; it stays the 600 px variant.
      const artwork = ep ? artworkUrl(ep.imageUrl, apiUrl, location.origin) : null;
      navigator.mediaSession.metadata = ep && typeof MediaMetadata !== 'undefined'
        ? new MediaMetadata({
          title: ep.title,
          artist: ep.podcastTitle,
          artwork: artwork && isSafeMediaUrl(artwork) ? [{ src: artwork }] : [],
        })
        : null;
    } catch {
      // ignore
    }
  }

  // Read the remote position of the loaded episode. Leaves #remoteKnown to the caller.
  async #readRemote(gen: number): Promise<RemoteRead> {
    const ep = this.episode;
    const u = this.#username;
    if (!ep || !u) return 'failed';
    try {
      const items = await getPositions(ep.podcastUrl);
      if (this.#stale(gen)) return 'stale';
      const key = normalizeUrl(ep.url);
      return { item: items.find(i => normalizeUrl(i.episode_url) === key) ?? null };
    } catch (e) {
      if (isAuthError(e)) {
        sessionExpired(u);
        return 'stale';
      }
      return this.#stale(gen) ? 'stale' : 'failed';
    }
  }

  #localKnown(ep: PlayerEpisode): KnownPosition | null {
    const u = this.#username;
    return pickResume(this.recent[normalizeUrl(ep.url)], u ? localGet(u, ep.url) : null);
  }

  // The element's length only while it holds the episode's file (never the silent unlock clip).
  #mediaDuration(ep: PlayerEpisode): number | null {
    const a = this.#audio;
    const playsEpisode = a !== null && this.#src !== null && a.src === this.#src;
    return mediaDurationFor(a ? a.duration : NaN, playsEpisode, ep.duration);
  }

  // Settings, then positions. Sets #sync as soon as the settings are known.
  async #lookup(gen: number, username: string, ep: PlayerEpisode): Promise<Lookup> {
    let sync = false;
    try {
      sync = (await getWebSettingsCached(username)).syncPositions;
    } catch (e) {
      if (isAuthError(e)) { sessionExpired(username); return 'stale'; }
    }
    if (this.#stale(gen)) return 'stale';
    this.#sync = sync;
    try {
      return { sync, ...(await podcastPositions(username, ep.podcastUrl, sync)) };
    } catch {
      return 'stale'; // auth errors only; podcastPositions already called sessionExpired()
    }
  }

  // The account the player works for; a different one starts from a clean player.
  #adoptUser(username: string) {
    if (!sameUser(username, this.#username)) {
      // An account switch on the same page: the new user's Up next may cue again.
      if (this.#username !== null) this.closedThisPage = false;
      this.reset();
      this.#username = username;
    }
    if (!sameUser(username, this.#recentOwner)) {
      this.recent = {};
      this.#recentOwner = username;
    }
  }

  async play(username: string, ep: PlayerEpisode): Promise<void> {
    if (!browser) return;
    if (!isSafeMediaUrl(ep.url)) { this.error = 'load'; return; }
    this.#adoptUser(username);
    // Same episode: toggle, unless its load failed or the cache couldn't prepare it (then retry).
    if (this.episode && !this.error && !this.cacheError && normalizeUrl(ep.url) === normalizeUrl(this.episode.url)) {
      this.toggle();
      return;
    }
    await this.#load(username, ep, { autoplay: true });
  }

  /**
   * Brings the episode of the last session back after a page reload: paused, a few seconds before
   * where it stopped. Runs at most once per page load, and only when nothing is loaded.
   */
  restore(username: string): void {
    if (!browser || this.#restoreTried) return;
    this.#restoreTried = true;
    if (this.episode) return;
    let raw: string | null = null;
    let url: unknown = null;
    try {
      raw = localStorage.getItem(lastKey(username));
      url = raw ? JSON.parse(raw)?.url : null;
    } catch {
      // unreadable storage or a corrupt entry: nothing to restore
    }
    const plan = restorePlan(raw, typeof url === 'string' ? localGet(username, url) : null);
    if (!plan) return;
    this.#adoptUser(username);
    void this.#load(username, plan.ep, { autoplay: false, at: plan.at });
  }

  /** Loads the head of Up next paused, like a restore; it leaves the list when it starts playing. */
  cue(username: string, item: UpNextItem): void {
    if (!browser) return;
    const ep = toPlayerEpisode(item);
    if (!ep) return;
    this.#adoptUser(username);
    void this.#load(username, ep, { autoplay: false, cue: true });
  }

  #clearLast() {
    const u = this.#username;
    if (!u) return;
    try {
      localStorage.removeItem(lastKey(u));
    } catch {
      // ignore
    }
  }

  // The start of a load, once its position is known. A restore rewinds a little, remembers where
  // the playhead was put (so the cuts before it show as skipped) and drops a finished episode.
  // Returns the position the listener left at, or null when the restore ended in a reset.
  // A cue starts a finished episode from 0 (resumeAt returns 0) instead of emptying the bar.
  #begin(ep: PlayerEpisode, pos: KnownPosition | null, autoplay: boolean, cue = false): number | null {
    const duration = ep.duration ?? null;
    if (autoplay) {
      const target = resumeAt(pos, duration);
      this.#startAt(target);
      return target;
    }
    if (!cue && isFinished(pos, duration)) {
      this.#clearLast();
      this.reset();
      return null;
    }
    const target = resumeAt(pos, duration);
    const start = Math.max(0, target - RESTORE_REWIND_S);
    this.restoredAt = start > 0 ? start : null;
    this.#startAt(start);
    return target;
  }

  async #load(username: string, ep: PlayerEpisode, opts: { autoplay: boolean; at?: number; cue?: boolean }): Promise<void> {
    const gen = ++this.#gen;
    this.#ensureAudio();

    // Switching episodes as the same user still counts the old toast's skip.
    this.#flushReport();
    if (this.episode && this.#ready && !this.#positioning) {
      this.#saveLocal();
      void this.#endSegment();
    }
    this.#segment = null;
    this.#stopTimers();
    if (this.#seekTimer) { clearTimeout(this.#seekTimer); this.#seekTimer = null; }
    this.#seekBurstUntil = 0;
    this.#ready = false;
    this.#pendingStart = null;
    this.#restoredIdle = !opts.autoplay;
    // An autoplay load is taken out below, so its `playing` event has nothing left to take.
    this.#taken = opts.autoplay;
    this.restoredAt = null;
    this.loading = true;
    this.#clearCache();
    this.#wantPlay = opts.autoplay;

    this.episode = ep;
    // Removed at the intent, so a slow cache download or a refused autoplay leaves no stale item.
    if (opts.autoplay) takeStarted(username, ep.url);
    try {
      localStorage.setItem(lastKey(username), JSON.stringify(ep));
    } catch {
      // ignore
    }
    void loadSkipPrefs(username);
    this.#clearAnalysis();
    const ag = this.#analysisGen;
    this.#analysisStarted = Date.now();
    // With the cache on, the segments wait for the source (#startAnalysis): a cached file asks by entry id.
    const viaCache = auth.episodeCache;
    if (!viaCache) void this.#refreshAnalysis(ag, ep, true);
    this.error = null;
    this.playing = false;
    this.position = opts.autoplay ? 0 : Math.max(0, (opts.at ?? 0) - RESTORE_REWIND_S);
    this.duration = ep.duration ?? 0;
    this.#lastUploaded = null;
    this.#remoteKnown = false;
    this.#setMediaMetadata(ep);

    // Start playback synchronously, inside the user gesture (WebKit), muted until the
    // resume position is known and applied. A restore only loads, and waits for a press on Play.
    this.#positioning = true;
    if (!viaCache) {
      this.#usePublisher(ep, opts.autoplay);
      this.#cacheOnPlay = !opts.autoplay;
    } else if (opts.autoplay) {
      // Unlock the element in the gesture without contacting the publisher, then ask the cache.
      this.#unlock();
      this.playing = true;
      void this.#prepare(this.#cacheGen, ep, false);
    } else {
      this.#src = null;
      void this.#restoreFromCache(this.#cacheGen, ep);
    }

    // The reads may be slow (cold server): wait at most POSITIONING_TIMEOUT_MS muted, then resume
    // from the local position with uploads blocked, and let the reads finish in the background.
    this.#sync = false;
    const lookup = this.#lookup(gen, username, ep);
    const t = timer(POSITIONING_TIMEOUT_MS);
    const first = await Promise.race([lookup, t.done]);
    t.cancel();
    if (first === 'stale' || this.#stale(gen)) { this.#bail(gen); return; }

    const key = normalizeUrl(ep.url);
    if (first !== 'timeout') {
      this.#remoteKnown = first.remoteKnown;
      if (first.remoteKnown) this.#lastRemoteRead = Date.now();
      this.#begin(ep, pickResume(first.positions.get(key), this.recent[key]), opts.autoplay, opts.cue);
      return;
    }

    const resumedFrom = this.#localKnown(ep);
    const start = this.#begin(ep, resumedFrom, opts.autoplay, opts.cue);
    if (start === null) return;
    const late = await lookup;
    if (late === 'stale' || this.#stale(gen) || !late.remoteKnown) return;
    if (remoteAccepted(late.positions.get(key), resumedFrom, start, this.#mediaDuration(ep))) {
      this.#remoteKnown = true;
      this.#lastRemoteRead = Date.now();
    }
    // else: the remote is newer than where we resumed; uploads stay blocked and the next resume re-reads.
  }

  #startAt(start: number) {
    this.#pendingStart = start;
    this.position = start;
    // Without a file yet (the cache is answering or downloading) the seek bar stays disabled.
    this.loading = this.#src === null;
    this.#finishPositioning();
  }

  // --- Episode cache (auth.episodeCache) ---
  // The source and the start position are independent: #startAt sets the position (today's
  // positioning), the cache sets the source, and #finishPositioning applies both once metadata loads.

  #cacheStale(cg: number): boolean {
    return cg !== this.#cacheGen || !sameUser(auth.username, this.#username);
  }

  // An episode is loaded but has no playable file yet. Only the cache paths get here: today's path
  // sets #src in the same task as the episode.
  #awaitingFile(): boolean {
    return this.episode !== null && this.#src === null;
  }

  // Stops the load's cache work and forgets its entry.
  #clearCache() {
    this.#cacheGen++;
    this.#stopCachePoll();
    this.#stopHeartbeat();
    this.preparing = null;
    this.cacheError = null;
    this.#cacheId = null;
    this.#cacheView = null;
    this.#wantPlay = false;
    this.#mediaRetried = null;
    this.#cacheOnPlay = false;
  }

  #stopCachePoll() {
    if (this.#cachePollTimer) { clearTimeout(this.#cachePollTimer); this.#cachePollTimer = null; }
  }

  #stopHeartbeat() {
    if (this.#heartbeatTimer) { clearInterval(this.#heartbeatTimer); this.#heartbeatTimer = null; }
  }

  // The load's source; with `play`, it starts muted and positioning brings the volume back.
  // `settle`: a cache path showed the intent as playing, so a refused play() shows paused again.
  #assign(src: string, play: boolean, settle = false) {
    const a = this.#audio;
    if (!a) return;
    if (play) this.#mute();
    a.src = src;
    this.#src = a.src;
    a.playbackRate = this.rate;
    if (!play) return;
    const mine = this.#src;
    a.play().catch(() => {
      // autoplay blocked or superseded: stay paused
      if (settle && this.#src === mine && a.paused) this.playing = false;
    });
  }

  #usePublisher(ep: PlayerEpisode, play: boolean, settle = false) {
    const { src, upgraded } = chooseSource(location.protocol, ep.url);
    this.#upgraded = upgraded;
    this.#assign(src, play, settle);
  }

  // Inside a user gesture: play a silent clip, which unlocks the element in WebKit without
  // contacting the publisher. Its events are not the episode's (#src is null), and the element
  // stays muted until positioning ends on the real file.
  #unlock() {
    const a = this.#audio;
    if (!a) return;
    this.#mute();
    this.#src = null;
    a.src = SILENT_MP3;
    a.play().catch(() => { /* the real file's play() may still be allowed */ });
  }

  // Play or Pause while no file is loaded: only the intent changes; Play also unlocks the element.
  #intend(play: boolean) {
    if (!this.#awaitingFile() || this.cacheError !== null || this.error !== null) return;
    if (play && !this.#wantPlay) this.#unlock();
    this.#wantPlay = play;
    this.playing = play;
  }

  #startAnalysis(ep: PlayerEpisode) {
    if (this.#analysisTimer) { clearTimeout(this.#analysisTimer); this.#analysisTimer = null; }
    this.#analysisStarted = Date.now();
    void this.#refreshAnalysis(this.#analysisGen, ep, true);
  }

  // Asks for the episode's entry (POST). After a media error (`recovering`) only an off answer, or a
  // ready or preparing answer for an entry that has not already failed after a recovery (`failed`),
  // helps; anything else is the error row.
  async #prepare(cg: number, ep: PlayerEpisode, recovering: boolean, failed: string | null = null): Promise<void> {
    const view = await prepareCached(ep.podcastUrl, ep.url);
    if (this.#cacheStale(cg)) return;
    if (recovering && !recoveryContinues(view, failed)) {
      this.loading = false;
      this.#failLoad();
      return;
    }
    this.#applyView(cg, ep, view, Date.now());
  }

  // Plays the cache's file, waits for its download, says why it failed, or plays the publisher's file.
  #applyView(cg: number, ep: PlayerEpisode, view: CacheView | { state: 'busy' } | null, since: number) {
    if (view?.state === 'ready' && isSafeMediaUrl(view.url)) { this.#useCached(cg, ep, view); return; }
    if (view?.state === 'preparing') {
      this.preparing = { received: view.received, total: view.total };
      this.#pollCached(cg, ep, view.id, since);
      return;
    }
    if (view?.state === 'failed') { this.#cacheFailed(view.error); return; }
    if (view?.state === 'busy') { this.#cacheFailed('busy'); return; }
    this.#usePublisherForLoad(ep); // off, none, an unusable URL, or no answer
  }

  #pollCached(cg: number, ep: PlayerEpisode, id: string, since: number) {
    this.#stopCachePoll();
    const elapsed = Date.now() - since;
    if (elapsed >= CACHE_GIVE_UP_MS) { this.#cacheFailed('timeout'); return; }
    this.#cachePollTimer = setTimeout(() => {
      this.#cachePollTimer = null;
      void this.#pollOnce(cg, ep, id, since);
    }, nextPollMs(elapsed));
  }

  async #pollOnce(cg: number, ep: PlayerEpisode, id: string, since: number): Promise<void> {
    if (this.#cacheStale(cg)) return;
    const view = await getCached(id);
    if (this.#cacheStale(cg)) return;
    // No answer (a network blip, or the entry is gone): keep waiting until the give-up time.
    if (view === null) { this.#pollCached(cg, ep, id, since); return; }
    this.#applyView(cg, ep, view, since);
  }

  #cacheFailed(code: string) {
    this.#stopCachePoll();
    this.#stopHeartbeat();
    this.preparing = null;
    this.cacheError = code;
    this.playing = false;
  }

  #useCached(cg: number, ep: PlayerEpisode, view: CacheReadyView) {
    this.#stopCachePoll();
    this.preparing = null;
    this.cacheError = null;
    this.#cacheOnPlay = false;
    this.#cacheId = view.id;
    this.#cacheView = view;
    this.#upgraded = false;
    if (!this.#wantPlay) this.playing = false;
    this.#assign(view.url, this.#wantPlay, true);
    this.loading = this.#positioning && this.#pendingStart === null;
    // The markers come by entry id: no publisher-copy report for this file.
    this.#copyAsked = false;
    this.copyUnanswered = false;
    this.#probe = null;
    this.#startAnalysis(ep);
    this.#startHeartbeat(cg);
  }

  // Today's path for this load: the publisher's file, in place of the silent clip.
  #usePublisherForLoad(ep: PlayerEpisode) {
    this.#stopCachePoll();
    this.#stopHeartbeat();
    this.preparing = null;
    this.cacheError = null;
    this.#cacheId = null;
    this.#cacheView = null;
    if (!this.#wantPlay) this.playing = false;
    this.#usePublisher(ep, this.#wantPlay, true);
    this.loading = this.#positioning && this.#pendingStart === null;
    this.#startAnalysis(ep);
  }

  // After a reload: the cached file when the entry is ready, else the publisher's; both paused.
  async #restoreFromCache(cg: number, ep: PlayerEpisode): Promise<void> {
    const view = await findCached(ep.podcastUrl, ep.url);
    if (this.#cacheStale(cg)) return;
    if (view?.state === 'ready' && isSafeMediaUrl(view.url)) { this.#useCached(cg, ep, view); return; }
    // Play was pressed meanwhile and unlocked the element: ask the cache now.
    if (this.#wantPlay) { void this.#prepare(cg, ep, false); return; }
    this.#usePublisherForLoad(ep);
    // shortcut: an episode the cache answers `off` for skips the POST on Play.
    this.#cacheOnPlay = view?.state !== 'off';
  }

  // The first Play after a restore that loaded the publisher's file: unlock, ask the cache, and
  // start where the playhead is (or at the newer remote position).
  #playThroughCache() {
    const a = this.#audio;
    const ep = this.episode;
    if (!a || !ep) return;
    this.#cacheOnPlay = false;
    const settled = this.#ready && !this.#positioning;
    // Null while the load still looks the position up: its own #begin applies it.
    const pausedAt = settled ? a.currentTime : this.#pendingStart;
    this.#ready = false;
    this.#positioning = true;
    this.#pendingStart = null;
    this.loading = true;
    this.#unlock();
    this.#wantPlay = true;
    this.playing = true;
    void this.#prepare(this.#cacheGen, ep, false);
    // Still positioning: like toggle() today, keep the load's generation so its lookup sets #sync.
    if (pausedAt === null) return;
    if (!settled) { this.#startAt(pausedAt); return; }
    const gen = ++this.#gen;
    const needsRemote = this.#sync && (Date.now() - this.#lastRemoteRead > REMOTE_STALE_MS || !this.#remoteKnown);
    if (needsRemote) void this.#resumeFromRemote(gen, pausedAt);
    else this.#startAt(pausedAt);
  }

  #startHeartbeat(cg: number) {
    if (this.#heartbeatTimer) clearInterval(this.#heartbeatTimer);
    this.#heartbeatTimer = setInterval(() => { void this.#heartbeat(cg); }, CACHE_HEARTBEAT_MS);
  }

  // While the cached file plays: look the entry up (the server touches it), and switch to a fresh
  // presigned URL when the current one would expire before the next beat.
  async #heartbeat(cg: number): Promise<void> {
    const a = this.#audio;
    const ep = this.episode;
    const id = this.#cacheId;
    const current = this.#cacheView;
    if (!a || !ep || !id || !current || a.paused || this.#cacheStale(cg)) return;
    const view = await getCached(id);
    if (this.#cacheStale(cg) || this.#cacheId !== id || view?.state !== 'ready' || view.id !== id) return;
    if (!needsRefresh(current, Date.now() + CACHE_HEARTBEAT_MS) || !isSafeMediaUrl(view.url)) return;
    if (this.#src === null || !this.#ready || this.#positioning) return;
    this.#reloadCached(cg, ep, view, a.currentTime, !a.paused);
  }

  // The same entry's file again at `at`, from a fresh URL.
  #reloadCached(cg: number, ep: PlayerEpisode, view: CacheReadyView, at: number, resume: boolean) {
    if (this.#ready && !this.#positioning) {
      this.#saveLocal();
      void this.#endSegment();
    }
    this.#stopTimers();
    this.#ready = false;
    this.#positioning = true;
    this.#pendingStart = null;
    this.#wantPlay = resume;
    this.#useCached(cg, ep, view);
    this.#startAt(at);
  }

  // A media error on the cached file: POST again (it re-checks the stored object), then carry on
  // from where it stopped, playing if it was.
  #recoverCached() {
    const a = this.#audio;
    const ep = this.episode;
    const id = this.#cacheId;
    if (!a || !ep || !id) return;
    const settled = this.#ready && !this.#positioning;
    const at = settled ? a.currentTime : (this.#pendingStart ?? this.position);
    const resume = this.playing || (this.#positioning && this.#wantPlay);
    if (settled) this.#saveLocal();
    void this.#endSegment();
    this.#stopTimers();
    // The second failure of one entry: only an `off` answer still plays on (recoveryContinues).
    const failed = this.#mediaRetried === id ? id : null;
    this.#mediaRetried = id;
    this.#ready = false;
    this.#positioning = true;
    this.#pendingStart = null;
    this.#src = null;
    this.#wantPlay = resume;
    this.playing = resume;
    this.#startAt(at);
    void this.#prepare(this.#cacheGen, ep, true, failed);
  }

  // A media error on a restored cached file nobody played: the publisher's file, still paused, at the
  // same place, and the first Play asks the cache again. No POST until then.
  #restoredToPublisher() {
    const a = this.#audio;
    const ep = this.episode;
    if (!a || !ep) return;
    const at = this.#ready && !this.#positioning ? a.currentTime : this.#pendingStart;
    this.#ready = false;
    this.#positioning = true;
    this.#pendingStart = null;
    this.#usePublisherForLoad(ep);
    this.#cacheOnPlay = true;
    // Null while the load still looks the position up: its own #begin applies it.
    if (at !== null) this.#startAt(at);
  }

  /** The escape while the cache prepares the episode, or after it failed: the publisher's file, now. */
  playFromPublisher(): void {
    const ep = this.episode;
    if (!browser || !ep || !this.#audio || !this.#awaitingFile()) return;
    this.#clearCache();
    this.playing = true;
    this.#usePublisher(ep, true, true);
    this.loading = this.#positioning && this.#pendingStart === null;
    this.#startAnalysis(ep);
  }

  /** "Try again" after the cache couldn't prepare the episode: the same load, playing. */
  retryCache(): void {
    const ep = this.episode;
    const u = this.#username;
    if (!browser || !ep || !u) return;
    void this.#load(u, ep, { autoplay: true });
  }

  toggle(): void {
    const a = this.#audio;
    if (!a || !this.episode) return;
    // No file yet (the cache is answering or downloading): Play and Pause only record the intent.
    if (this.#awaitingFile()) { this.#intend(!this.#wantPlay); return; }
    if (!a.paused) { a.pause(); return; }
    // Restored with the publisher's file: the first Play goes through the cache.
    if (this.#cacheOnPlay && auth.episodeCache) { this.#playThroughCache(); return; }
    if (this.#positioning) {
      // still resolving the start position: just (re)start, muted until it is applied
      this.#mute();
      a.play().catch(() => { /* autoplay blocked */ });
      return;
    }
    if (!this.#ready) return;
    const gen = ++this.#gen;
    const needsRemote = this.#sync && (Date.now() - this.#lastRemoteRead > REMOTE_STALE_MS || !this.#remoteKnown);
    const pausedAt = a.currentTime;
    if (needsRemote) {
      this.#positioning = true;
      this.#mute();
    }
    // play() inside the user gesture (WebKit); the remote check runs in the background.
    a.play().catch(() => { /* autoplay blocked */ });
    if (needsRemote) void this.#resumeFromRemote(gen, pausedAt);
  }

  async #resumeFromRemote(gen: number, pausedAt: number): Promise<void> {
    const ep = this.episode;
    if (!ep) return;
    const resumedFrom = this.#localKnown(ep);
    const read = this.#readRemote(gen);
    const t = timer(POSITIONING_TIMEOUT_MS);
    const first = await Promise.race([read, t.done]);
    t.cancel();
    if (first === 'stale' || this.#stale(gen)) { this.#bail(gen); return; }

    if (first !== 'timeout') {
      let target = pausedAt;
      if (first !== 'failed') {
        this.#remoteKnown = true;
        this.#lastRemoteRead = Date.now();
        if (first.item && pickResume(first.item, resumedFrom) === first.item) {
          target = resumeAt(first.item, this.#mediaDuration(ep));
        }
      } else {
        this.#remoteKnown = false;
      }
      this.#startAt(target);
      return;
    }

    this.#remoteKnown = false;
    this.#startAt(pausedAt);
    const late = await read;
    if (late === 'stale' || late === 'failed' || this.#stale(gen)) return;
    if (remoteAccepted(late.item, resumedFrom, pausedAt, this.#mediaDuration(ep))) {
      this.#remoteKnown = true;
      this.#lastRemoteRead = Date.now();
    }
  }

  seek(seconds: number): void {
    const a = this.#audio;
    if (!a) return;
    if (!this.#ready && this.#positioning && this.#pendingStart !== null) {
      // A restore waiting for metadata: the start moves, nothing is saved.
      const known = Number.isFinite(this.duration) && this.duration > 0 ? this.duration : Infinity;
      const t = Math.max(0, Math.min(seconds, known));
      this.#pendingStart = t;
      this.position = t;
      if (this.restoredAt !== null && t < this.restoredAt) this.restoredAt = t;
      return;
    }
    if (!this.#ready || this.#positioning) return;
    const max = Number.isFinite(a.duration) ? a.duration : Infinity;
    const target = Math.max(0, Math.min(seconds, max));
    if (this.restoredAt !== null && target < this.restoredAt) this.restoredAt = target;
    this.#userSeekPending = true;
    this.#justPositioned = false;
    this.#beginSeekBurst(target);
    a.currentTime = target;
    this.position = target;
    this.#saveLocal(target);
  }

  skip(delta: number): void {
    const a = this.#audio;
    if (!a) return;
    // Without a file the element's time is the silent clip's: move from the start position instead.
    this.seek((this.#awaitingFile() ? this.position : a.currentTime) + delta);
  }

  setRate(r: number): void {
    this.rate = r;
    const a = this.#audio;
    if (a) {
      a.defaultPlaybackRate = r;
      a.playbackRate = r;
    }
  }

  async setSync(username: string, on: boolean): Promise<void> {
    clearWebSettingsCache();
    if (!sameUser(username, this.#username)) return;
    this.#sync = on;
    this.#remoteKnown = false;
    // Only bump the generation when re-reading; bumping it during a load would abandon that play().
    const a = this.#audio;
    if (!on || !a || !this.episode || !this.#ready || this.#positioning) return;
    const gen = ++this.#gen;
    const ep = this.episode;
    const read = await this.#readRemote(gen);
    if (read === 'stale' || read === 'failed' || this.#stale(gen) || this.#positioning) return;
    const newer = !!read.item && pickResume(read.item, this.#localKnown(ep)) === read.item;
    if (newer && a.paused) {
      const target = resumeAt(read.item, this.#mediaDuration(ep));
      a.currentTime = target;
      this.position = target;
    } else if (newer) {
      return; // playing and another device is ahead: no uploads until the next resume re-reads
    }
    this.#remoteKnown = true;
    this.#lastRemoteRead = Date.now();
  }

  async close(opts?: { timeoutMs?: number }): Promise<void> {
    this.closedThisPage = true;
    const timeoutMs = opts?.timeoutMs ?? 3000;
    this.#flushReport();
    this.#clearLast();
    let pending: Promise<void> = Promise.resolve();
    if (this.episode && this.#ready && !this.#positioning) {
      this.#saveLocal();
      pending = this.#endSegment();
    }
    this.reset();
    const t = timer(timeoutMs);
    await Promise.race([pending, t.done]);
    t.cancel();
  }

  reset(): void {
    this.#gen++;
    this.#clearCache();
    this.#stopTimers();
    if (this.#seekTimer) { clearTimeout(this.#seekTimer); this.#seekTimer = null; }
    this.#ready = false;
    this.#src = null;
    this.#pendingStart = null;
    this.#positioning = false;
    this.#segment = null;
    this.#restoredIdle = false;
    this.restoredAt = null;
    this.loading = false;
    this.#restoreVolume();
    const a = this.#audio;
    if (a) {
      a.pause();
      a.removeAttribute('src');
      a.load();
    }
    this.#clearAnalysis();
    this.episode = null;
    this.playing = false;
    this.position = 0;
    this.duration = 0;
    this.error = null;
    this.#username = null;
    this.#sync = false;
    this.#remoteKnown = false;
    this.#lastRemoteRead = 0;
    this.#lastUploaded = null;
    this.#seekBurstUntil = 0;
    clearWebSettingsCache();
    this.#setMediaMetadata(null);
  }

  clearRecent(): void {
    this.recent = {};
    this.#recentOwner = null;
  }
}

export const player = new Player();

onSessionEnd(() => {
  player.reset();
  player.clearRecent();
  player.closedThisPage = false;
});
