// Whether the docked "Now playing" panel is open (from 1024 px). Kept in this browser.
const KEY = 'rpodder_now_playing_open';

function readOpen(): boolean {
  try {
    return typeof localStorage !== 'undefined' && localStorage.getItem(KEY) === '1';
  } catch {
    return false;
  }
}

/** `open` persists whether or not an episode is playing. */
export const nowPlaying = $state({ open: readOpen() });

export function setNowPlayingOpen(v: boolean): void {
  nowPlaying.open = v;
  try {
    localStorage.setItem(KEY, v ? '1' : '0');
  } catch {
    // ignore
  }
}
