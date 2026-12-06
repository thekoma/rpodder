#!/usr/bin/env python3
"""
Mock RSS server for rpodder integration tests.

Endpoints:
  /feed/static   — Always returns the same 2-episode RSS feed.
                   Supports ETag: returns 304 on second request.
  /feed/dynamic  — Returns a feed with N+1 episodes each request
                   (starts with 1, then 2, then 3...).
  /feed/player   — 3-episode feed for the web player: a playable WAV, a 404
                   enclosure, and an item with only a <link> page.
  /feed/repaired — item "rep-1" with only a <link> page until /feed/repaired/fix,
                   then with an <enclosure> too; item "rep-2" only ever has a
                   <link> (text post). Mimics what 2026.10.1-2026.10.2 stored.
  /media/tone.wav    — 180 s playable WAV (440 Hz tone), supports Range;
                       /media/tone-<anything>.wav serves the same WAV.
  /media/missing.mp3 — 404.
  /feed/jingle-a — 4 episodes (ep1 oldest) of 150 s, sharing an intro, an outro
                   and an ad (ep1-3; ep4 has the "spot2" clip instead). For the
                   audio-analysis E2E (tests/docker/tests/12_segments.sh).
  /feed/jingle-b, /feed/jingle-c — one episode each, carrying only "spot2".
  /media/jingle-<feed>-<n>.wav — 8 kHz mono 16-bit WAV, 150 s, supports Range.
  /feed/jingle-req — 6 episodes (ep1 oldest) of 150 s for 13_analysis_requests.sh.
  /feed/preroll-a — 3 episodes [pre-roll][ident][programme]; /feed/preroll-b — 3
                   episodes, ep1 with the shared pre-roll spot mid-roll (14_preroll.sh).
  /feed/jingle-dai — 3 episodes with their own intro and outro (no clip shared
                   with a-c), for the dynamic-ad copy E2E. ep1 has a 20 s clip
                   spliced in at 60 s (170 s). /media/jingle-dai-<n>.wav answers
                   302 to /cdn/dai/<n>/a.wav, which serves episode n (WAV,
                   supports Range and HEAD).
  /dai/switch    — /cdn/dai/1/a.wav now serves ep1 without that clip and with a
                   25 s clip spliced in at 100 s (175 s), like a host that changes
                   its ads. Answers {"switched": true, "duration_ms": 175000}.
                   /reset undoes it.
  /logo.png      — 800×800 PNG of noise (counted as "logo"); /feed/static's
                   channel and first item point at it.
  /logo-broken   — always 429 with an HTML body (counted as "logo_broken").
  /feed/broken-logo — one episode; the channel <itunes:image> is /logo-broken.
  /feed/image-later — one episode with no item image until POST /image-later/on;
                   from then on the same item carries an <itunes:image> at
                   /logo.png. /reset turns it back off. (Image cache E2E,
                   tests/docker/tests/23_images.sh.)
  /stats         — JSON counters: how many times each feed was fetched
                   and how many 304s were returned.
  /reset         — Reset counters and dynamic state.

Environment:
  MOCK_PUBLIC_URL — base URL written into /feed/player enclosures, i.e. the
                    address a browser uses to reach this server
                    (default: http://host.docker.internal:8888).
  MOCK_INTERNAL_URL — base URL written into /feed/jingle-* enclosures, i.e. the
                    address the rpodder container uses to reach this server
                    (default: http://mock-rss:8888).

Usage:
  python3 mock-rss.py [port]     (default: 8888)
"""

import io
import json
import math
import os
import random
import re
import struct
import sys
import threading
import wave
import zlib
from array import array
from datetime import datetime, timezone
from email.utils import format_datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# Global state
state = {
    "dynamic_episode_count": 1,
    "repaired_fixed": False,
    "dai_switched": False,
    "image_later": False,
    "stats": {
        "static_fetched": 0,
        "static_304": 0,
        "dynamic_fetched": 0,
        "jingle_media": 0,
        "dai_media": 0,
        "logo": 0,
        "logo_broken": 0,
    },
}

# The server is threaded (a browser streams audio while the backend fetches
# feeds), so every access to `state` holds this lock.
state_lock = threading.Lock()

STATIC_ETAG = '"static-feed-v1"'
PUBLIC_URL = os.environ.get("MOCK_PUBLIC_URL", "http://host.docker.internal:8888").rstrip("/")
INTERNAL_URL = os.environ.get("MOCK_INTERNAL_URL", "http://mock-rss:8888").rstrip("/")
TONE_SECONDS = 180

# --- Jingle fixtures (audio analysis) --------------------------------------
# Same structure and timings as rpodder-audio's testkit (bytes differ).
# 8 kHz mono 16-bit WAV, 150 s. The programme is seeded random tones
# (200-2000 Hz, a new tone every 250 ms, light noise), one seed per episode.
# Shared clips are fixed melodies of 300 ms notes; each clip's stated length
# INCLUDES 0.4 s of digital silence before and after.
JINGLE_RATE = 8000
JINGLE_SECONDS = 150.0
CLIP_SILENCE = 0.4
CLIP_SECONDS = {
    "intro": 12.0,
    "outro": 10.0,
    "ad": 20.0,
    "spot2": 16.0,
    "dai_intro": 12.0,
    "dai_outro": 10.0,
    "dai_spot": 25.0,
    "dai_unique": 20.0,
    # jingle-req and preroll-* have clips of their own: with a single other
    # podcast being enough for an ad, anything shared with feed a would turn
    # a's intro into an ad.
    "req_intro": 12.0,
    "req_outro": 10.0,
    "req_ad": 20.0,
    "req_spot2": 16.0,
    "pre_spot": 16.0,
    "pre_unique": 16.0,
    "pre_ident": 10.0,
}
CLIP_SEEDS = {
    "intro": 1001,
    "outro": 1002,
    "ad": 1003,
    "spot2": 1004,
    "dai_intro": 1011,
    "dai_outro": 1012,
    "dai_spot": 1013,
    "dai_unique": 1014,
    "req_intro": 1021,
    "req_outro": 1022,
    "req_ad": 1023,
    "req_spot2": 1024,
    "pre_spot": 1031,
    "pre_unique": 1032,
    "pre_ident": 1033,
}
# Layout per (feed, episode):
#   feed a, ep k: leading silence 0.1+0.1k s, then intro [lead, lead+12];
#                 outro [139.6, 149.6] then 0.4 s of silence;
#                 ad at 40/52/31 s (ep1-3, 20 s long: 40-60, 52-72, 31-51);
#                 ep4: spot2 at 80-96 s, no ad.
#   feed b: spot2 at 30-46 s (programme seed 2001)
#   feed c: spot2 at 50-66 s (programme seed 2002)
#   feed req, ep 1-6 (analysis on request): like feed a but with its own clips
#                 (req_intro, req_outro, req_ad, req_spot2); 150 s (2.4 MB, over
#                 the 1 MiB per-user cap of the E2E run); req_ad at 40/52/31 s in
#                 ep1-3, req_spot2 at 80 s in ep4, req_ad at 45 s and 60 s in
#                 ep5 and ep6.
#   feed preroll-a, ep 1-3: [pre-roll 0-16 s][2.5 s silence][ident 18.5-28.5 s]
#                 [programme]. No
#                 intro or outro. ep1-2's pre-roll is the clip pre_spot, which
#                 preroll-b carries mid-roll (cross evidence). ep3's pre-roll is
#                 pre_unique (nothing else has it): the slot is learned from
#                 ep1-2. The ident (pre_ident) is shared by the three episodes.
#   feed preroll-b, ep 1-3: ep1 has pre_spot at 60-76 s (programme seed 511);
#                 ep2-3 are programme only (seeds 512, 513), so the feed has the
#                 3 episodes analysis needs.
#   feed dai, ep k: like feed a without the ad, with the clips dai_intro and
#                 dai_outro (shared by its three episodes only). "splice" inserts
#                 a clip (the file gets longer): ep1 has dai_unique after 60 s
#                 (170 s). The host-side switch (/dai/switch) serves ep1 without
#                 it and with dai_spot after 100 s (175 s).
JINGLE_EPISODES = {
    ("a", 1): {"seed": 101, "lead": 0.2, "ad": 40.0},
    ("a", 2): {"seed": 102, "lead": 0.3, "ad": 52.0},
    ("a", 3): {"seed": 103, "lead": 0.4, "ad": 31.0},
    ("a", 4): {"seed": 104, "lead": 0.5, "spot2": 80.0},
    ("b", 1): {"seed": 2001, "spot2": 30.0},
    ("c", 1): {"seed": 2002, "spot2": 50.0},
    ("dai", 1): {"seed": 301, "lead": 0.2, "clips": "dai", "splice": ("dai_unique", 60.0)},
    ("dai", 2): {"seed": 302, "lead": 0.2, "clips": "dai"},
    ("dai", 3): {"seed": 303, "lead": 0.2, "clips": "dai"},
    ("req", 1): {"seed": 401, "lead": 0.2, "clips": "req", "ad": 40.0},
    ("req", 2): {"seed": 402, "lead": 0.3, "clips": "req", "ad": 52.0},
    ("req", 3): {"seed": 403, "lead": 0.4, "clips": "req", "ad": 31.0},
    ("req", 4): {"seed": 404, "lead": 0.5, "clips": "req", "spot2": 80.0},
    ("req", 5): {"seed": 405, "lead": 0.3, "clips": "req", "ad": 45.0},
    ("req", 6): {"seed": 406, "lead": 0.4, "clips": "req", "ad": 60.0},
    ("preroll-a", 1): {"seed": 501, "gaps": [(16.0, 2.5)], "puts": [("pre_spot", 0.0), ("pre_ident", 18.5)]},
    ("preroll-a", 2): {"seed": 502, "gaps": [(16.0, 2.5)], "puts": [("pre_spot", 0.0), ("pre_ident", 18.5)]},
    ("preroll-a", 3): {"seed": 503, "gaps": [(16.0, 2.5)], "puts": [("pre_unique", 0.0), ("pre_ident", 18.5)]},
    ("preroll-b", 1): {"seed": 511, "puts": [("pre_spot", 60.0)]},
    ("preroll-b", 2): {"seed": 512},
    ("preroll-b", 3): {"seed": 513},
}
JINGLE_FEED_TITLES = {"a": "Jingle A", "b": "Jingle B", "c": "Jingle C", "dai": "Jingle DAI", "req": "Jingle Requests",
    "preroll-a": "Preroll A", "preroll-b": "Preroll B"}
JINGLE_FEED_EPISODES = {"a": 4, "b": 1, "c": 1, "dai": 3, "req": 6, "preroll-a": 3, "preroll-b": 3}
DAI_SWITCH_SPLICE = ("dai_spot", 100.0)
DAI_SWITCH_SECONDS = 175
_jingle_cache = {}
_jingle_lock = threading.Lock()


def _clip_samples(name):
    """Silence + a fixed melody of 300 ms notes + silence."""
    rng = random.Random(CLIP_SEEDS[name])
    total = int(CLIP_SECONDS[name] * JINGLE_RATE)
    pad = int(CLIP_SILENCE * JINGLE_RATE)
    note = int(0.3 * JINGLE_RATE)
    out = array("h", bytes(2 * total))
    pos = pad
    while pos < total - pad:
        freq = rng.randint(300, 1800)
        n = min(note, total - pad - pos)
        for i in range(n):
            out[pos + i] = int(9000 * math.sin(2 * math.pi * freq * i / JINGLE_RATE))
        pos += n
    return out


def _wav_bytes(samples):
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(JINGLE_RATE)
        w.writeframes(struct.pack("<%dh" % len(samples), *samples))
    return buf.getvalue()


def make_jingle_wav(feed, n, splice=None):
    """`splice` replaces the episode's own splice: (clip name, at seconds) or None."""
    spec = JINGLE_EPISODES[(feed, n)]
    total = int(JINGLE_SECONDS * JINGLE_RATE)
    rng = random.Random(spec["seed"])
    block = int(0.25 * JINGLE_RATE)
    out = array("h", bytes(2 * total))
    for start in range(0, total, block):
        freq = rng.randint(200, 2000)
        for i in range(min(block, total - start)):
            tone = 8000 * math.sin(2 * math.pi * freq * i / JINGLE_RATE)
            out[start + i] = int(tone + rng.randint(-300, 300))

    def put(name, at):
        clip = _clip_samples(name)
        base = int(at * JINGLE_RATE)
        out[base : base + len(clip)] = clip

    if "lead" in spec:
        lead = spec["lead"]
        out[0 : int(lead * JINGLE_RATE)] = array("h", bytes(2 * int(lead * JINGLE_RATE)))
        prefix = spec["clips"] + "_" if "clips" in spec else ""
        put(prefix + "intro", lead)
        put(prefix + "outro", JINGLE_SECONDS - 0.4 - CLIP_SECONDS[prefix + "outro"])
        tail = int((JINGLE_SECONDS - 0.4) * JINGLE_RATE)
        out[tail:total] = array("h", bytes(2 * (total - tail)))
    prefix = spec["clips"] + "_" if "clips" in spec and spec["clips"] != "dai" else ""
    if "ad" in spec:
        put(prefix + "ad", spec["ad"])
    if "spot2" in spec:
        put(prefix + "spot2", spec["spot2"])
    for at, length in spec.get("gaps", []):
        base = int(at * JINGLE_RATE)
        n = int(length * JINGLE_RATE)
        out[base : base + n] = array("h", bytes(2 * n))
    for name, at in spec.get("puts", []):
        put(name, at)
    splice = splice or spec.get("splice")
    if splice:
        clip = _clip_samples(splice[0])
        at = int(splice[1] * JINGLE_RATE)
        out = out[:at] + clip + out[at:]
    return _wav_bytes(out)


def jingle_wav(feed, n):
    key = (feed, n)
    with _jingle_lock:
        if key not in _jingle_cache:
            _jingle_cache[key] = make_jingle_wav(feed, n)
        return _jingle_cache[key]


def dai_wav(n, switched):
    """Episode n of feed dai as the CDN serves it; the switch changes only ep1."""
    if not (switched and n == 1):
        return jingle_wav("dai", n)
    key = ("dai", n, "switched")
    with _jingle_lock:
        if key not in _jingle_cache:
            _jingle_cache[key] = make_jingle_wav("dai", n, splice=DAI_SWITCH_SPLICE)
        return _jingle_cache[key]


def make_jingle_feed(feed):
    items = []
    for n in range(1, JINGLE_FEED_EPISODES[feed] + 1):
        pub = format_datetime(datetime(2026, 6, n, 10, 0, 0, tzinfo=timezone.utc))
        url = f"{INTERNAL_URL}/media/jingle-{feed}-{n}.wav"
        items.append(
            f"""    <item>
      <title>{JINGLE_FEED_TITLES[feed]} ep{n}</title>
      <description>Synthetic audio with shared jingles</description>
      <guid>jingle-{feed}-{n}</guid>
      <pubDate>{pub}</pubDate>
      <itunes:duration>{int(JINGLE_SECONDS)}</itunes:duration>
      <enclosure url="{url}" type="audio/wav" length="{int(JINGLE_SECONDS * JINGLE_RATE) * 2 + 44}"/>
    </item>"""
        )
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
<channel>
  <title>{JINGLE_FEED_TITLES[feed]}</title>
  <link>{INTERNAL_URL}</link>
  <description>Mock feed for audio analysis</description>
  <language>en</language>
{chr(10).join(items)}
</channel>
</rss>"""


def make_tone_wav(seconds=TONE_SECONDS, rate=8000, freq=440):
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(1)
        w.setframerate(rate)
        w.writeframes(
            bytes(
                128 + int(60 * math.sin(2 * math.pi * freq * i / rate))
                for i in range(seconds * rate)
            )
        )
    return buf.getvalue()


TONE_WAV = make_tone_wav()


def make_noise_png(width=800, height=800, seed=7):
    """An RGB PNG of seeded noise: big enough that the image cache resizes it."""
    rng = random.Random(seed)
    raw = bytearray()
    for _ in range(height):
        raw.append(0)  # filter: none
        raw.extend(rng.getrandbits(8) for _ in range(width * 3))

    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
            + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b""))


LOGO_PNG = make_noise_png()
LOGO_URL = f"{INTERNAL_URL}/logo.png"
LOGO_BROKEN_URL = f"{INTERNAL_URL}/logo-broken"


def make_episode(n, prefix="static", image=None):
    # feed-rs keeps an item's <itunes:image> only beside an iTunes title or summary.
    item_image = f"""
      <itunes:title>Episode {n}</itunes:title>
      <itunes:image href="{image}"/>""" if image else ""
    return f"""    <item>
      <title>Episode {n}</title>{item_image}
      <description>Description for episode {n}</description>
      <guid>{prefix}-ep-{n}</guid>
      <pubDate>Mon, {n:02d} Mar 2026 10:00:00 +0000</pubDate>
      <enclosure url="http://host.docker.internal:8888/audio/{prefix}-ep{n}.mp3"
                 type="audio/mpeg" length="1234567"/>
    </item>"""


def make_feed(title, episodes_xml, image=None):
    channel_image = f"""
  <itunes:image href="{image}"/>""" if image else ""
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
<channel>
  <title>{title}</title>{channel_image}
  <link>http://host.docker.internal:8888</link>
  <description>Mock feed for testing</description>
  <language>en</language>
{episodes_xml}
</channel>
</rss>"""


def make_player_feed():
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
<channel>
  <title>Player Feed</title>
  <link>{PUBLIC_URL}</link>
  <description>Mock feed for the web player</description>
  <language>en</language>
    <item>
      <title>Player ep1</title>
      <description>A real, playable tone</description>
      <guid>player-ep-1</guid>
      <pubDate>Wed, 03 Jun 2026 10:00:00 +0000</pubDate>
      <itunes:duration>{TONE_SECONDS}</itunes:duration>
      <enclosure url="{PUBLIC_URL}/media/tone.wav" type="audio/wav" length="{len(TONE_WAV)}"/>
    </item>
    <item>
      <title>Player ep2</title>
      <description>Enclosure that returns 404</description>
      <guid>player-ep-2</guid>
      <pubDate>Tue, 02 Jun 2026 10:00:00 +0000</pubDate>
      <enclosure url="{PUBLIC_URL}/media/missing.mp3" type="audio/mpeg" length="1234"/>
    </item>
    <item>
      <title>Player ep3</title>
      <description>No enclosure, only a web page</description>
      <guid>player-ep-3</guid>
      <pubDate>Mon, 01 Jun 2026 10:00:00 +0000</pubDate>
      <link>{PUBLIC_URL}/page/ep3</link>
    </item>
</channel>
</rss>"""


def make_repaired_feed(fixed):
    enclosure = (
        f'<enclosure url="{PUBLIC_URL}/audio/rep1.mp3" type="audio/mpeg" length="100"/>'
        if fixed
        else ""
    )
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0">
<channel>
  <title>Repaired Feed</title>
  <link>{PUBLIC_URL}</link>
  <description>Enclosure missed, then found</description>
    <item>
      <title>Rep ep1</title>
      <guid>rep-1</guid>
      <pubDate>Wed, 03 Jun 2026 10:00:00 +0000</pubDate>
      <link>{PUBLIC_URL}/page/rep1</link>
      {enclosure}
    </item>
    <item>
      <title>Rep ep2</title>
      <guid>rep-2</guid>
      <pubDate>Tue, 02 Jun 2026 10:00:00 +0000</pubDate>
      <link>{PUBLIC_URL}/page/rep2</link>
    </item>
</channel>
</rss>"""


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        # Suppress default logging
        pass

    def do_GET(self):
        if self.path == "/feed/static":
            self.handle_static()
        elif self.path == "/feed/dynamic":
            self.handle_dynamic()
        elif self.path == "/feed/player":
            body = make_player_feed().encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/rss+xml")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/feed/repaired":
            with state_lock:
                fixed = state["repaired_fixed"]
            body = make_repaired_feed(fixed).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/rss+xml")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/feed/repaired/fix":
            with state_lock:
                state["repaired_fixed"] = True
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b'{"status":"fixed"}')
        elif (m := re.fullmatch(r"/feed/jingle-(a|b|c|dai|req)", self.path)):
            self.handle_jingle_feed(m.group(1))
        elif (m := re.fullmatch(r"/feed/(preroll-a|preroll-b)", self.path)):
            self.handle_jingle_feed(m.group(1))
        elif self.path == "/dai/switch" or re.fullmatch(
            r"/(media/jingle-dai-|cdn/dai/)(\d+)(\.wav|/a\.wav)", self.path
        ):
            self.handle_dai(head=False)
        elif (m := re.fullmatch(r"/media/jingle-(a|b|c|req|preroll-a|preroll-b)-(\d+)\.wav", self.path)) and (
            m.group(1), int(m.group(2))
        ) in JINGLE_EPISODES:
            self.handle_jingle_media(m.group(1), int(m.group(2)))
        elif re.fullmatch(r"/media/tone(-[\w.-]+)?\.wav", self.path):
            self.handle_tone()
        elif self.path == "/logo.png":
            with state_lock:
                state["stats"]["logo"] += 1
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(LOGO_PNG)))
            self.end_headers()
            self.wfile.write(LOGO_PNG)
        elif self.path == "/logo-broken":
            with state_lock:
                state["stats"]["logo_broken"] += 1
            body = b"<html><body>Too many requests</body></html>"
            self.send_response(429)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/feed/broken-logo":
            body = make_feed("Broken Logo Podcast", make_episode(1, "broken"), image=LOGO_BROKEN_URL)
            self.send_feed(body)
        elif self.path == "/feed/image-later":
            with state_lock:
                on = state["image_later"]
            body = make_feed("Image Later Podcast", make_episode(1, "later", image=LOGO_URL if on else None))
            self.send_feed(body)
        elif self.path == "/stats":
            self.handle_stats()
        elif self.path == "/reset":
            self.handle_reset()
        elif self.path.startswith("/audio/"):
            # Fake audio file
            self.send_response(200)
            self.send_header("Content-Type", "audio/mpeg")
            self.end_headers()
            self.wfile.write(b"\x00" * 100)
        else:
            self.send_error(404)

    def do_POST(self):
        if self.path == "/image-later/on":
            with state_lock:
                state["image_later"] = True
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"image_later":true}')
        else:
            self.send_error(404)

    def send_feed(self, body):
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/rss+xml")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_HEAD(self):
        # Only the dai routes answer HEAD (rpodder resolves the final URL of an
        # enclosure with it); every other path keeps the default 501.
        if re.fullmatch(r"/(media/jingle-dai-|cdn/dai/)(\d+)(\.wav|/a\.wav)", self.path):
            self.handle_dai(head=True)
        else:
            self.send_error(501)

    def handle_dai(self, head):
        if self.path == "/dai/switch":
            with state_lock:
                state["dai_switched"] = True
            body = json.dumps({"switched": True, "duration_ms": DAI_SWITCH_SECONDS * 1000}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        m = re.fullmatch(r"/(media/jingle-dai-|cdn/dai/)(\d+)(?:\.wav|/a\.wav)", self.path)
        n = int(m.group(2))
        if ("dai", n) not in JINGLE_EPISODES:
            self.send_error(404)
            return
        if m.group(1) == "media/jingle-dai-":
            self.send_response(302)
            self.send_header("Location", f"/cdn/dai/{n}/a.wav")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        # Count the GETs that start at byte 0 (a download), not HEADs or seeks:
        # 16_episode_cache.sh checks that the cache causes no new download.
        r = re.match(r"bytes=(\d*)-", self.headers.get("Range", ""))
        with state_lock:
            switched = state["dai_switched"]
            if not head and (not r or r.group(1) in ("", "0")):
                state["stats"]["dai_media"] += 1
        self.serve_wav(dai_wav(n, switched), head=head)

    def handle_tone(self):
        self.serve_wav(TONE_WAV)

    def handle_jingle_media(self, feed, n):
        data = jingle_wav(feed, n)
        # Count full fetches only: a Range request that does not start at
        # byte 0 is a seek, not another analysis pass.
        m = re.match(r"bytes=(\d*)-", self.headers.get("Range", ""))
        if not m or m.group(1) in ("", "0"):
            with state_lock:
                state["stats"]["jingle_media"] += 1
        self.serve_wav(data)

    def handle_jingle_feed(self, feed):
        body = make_jingle_feed(feed).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/rss+xml")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def serve_wav(self, data, head=False):
        size = len(data)
        start, end = 0, size - 1
        m = re.match(r"bytes=(\d*)-(\d*)$", self.headers.get("Range", ""))
        if m and (m.group(1) or m.group(2)):
            if m.group(1):
                start = int(m.group(1))
                end = min(int(m.group(2)), size - 1) if m.group(2) else size - 1
            else:
                start = max(size - int(m.group(2)), 0)
            if start > end or start >= size:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.end_headers()
                return
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        else:
            self.send_response(200)
        self.send_header("Content-Type", "audio/wav")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(end - start + 1))
        self.end_headers()
        if head:
            return
        try:
            self.wfile.write(data[start : end + 1])
        except (BrokenPipeError, ConnectionResetError):
            pass

    def handle_static(self):
        # Check If-None-Match for conditional GET
        if_none_match = self.headers.get("If-None-Match", "")
        if if_none_match == STATIC_ETAG:
            with state_lock:
                state["stats"]["static_304"] += 1
            self.send_response(304)
            self.send_header("ETag", STATIC_ETAG)
            self.end_headers()
            return

        with state_lock:
            state["stats"]["static_fetched"] += 1
        episodes = make_episode(1, image=LOGO_URL) + "\n" + make_episode(2)
        body = make_feed("Static Test Podcast", episodes, image=LOGO_URL)

        self.send_response(200)
        self.send_header("Content-Type", "application/rss+xml")
        self.send_header("ETag", STATIC_ETAG)
        self.end_headers()
        self.wfile.write(body.encode())

    def handle_dynamic(self):
        with state_lock:
            state["stats"]["dynamic_fetched"] += 1
            n = state["dynamic_episode_count"]
            # Increment for next request
            state["dynamic_episode_count"] += 1
        episodes = "\n".join(make_episode(i, "dynamic") for i in range(1, n + 1))
        body = make_feed("Dynamic Test Podcast", episodes)

        self.send_response(200)
        self.send_header("Content-Type", "application/rss+xml")
        self.end_headers()
        self.wfile.write(body.encode())

    def handle_stats(self):
        with state_lock:
            data = {**state["stats"], "dynamic_episode_count": state["dynamic_episode_count"]}
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(data).encode())

    def handle_reset(self):
        with state_lock:
            state["dynamic_episode_count"] = 1
            state["repaired_fixed"] = False
            state["dai_switched"] = False
            state["image_later"] = False
            state["stats"] = {
                "static_fetched": 0,
                "static_304": 0,
                "dynamic_fetched": 0,
                "jingle_media": 0,
                "dai_media": 0,
                "logo": 0,
                "logo_broken": 0,
            }
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"status":"reset"}')


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8888
    server = ThreadingHTTPServer(("0.0.0.0", port), MockHandler)
    print(f"Mock RSS server on :{port}", flush=True)
    server.serve_forever()
