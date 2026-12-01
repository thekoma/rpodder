# Audio fixtures

Used by `tests/formats.rs`. Each file holds the same 20 s tone sequence, so each must decode to
about 20,000 ms. They were generated once and committed; they do not need to be rebuilt.

## Source

`tones.wav` (not committed): a 20 s mono 44.1 kHz 16-bit WAV of 40 sine notes of 0.5 s each.
Note `n` (0..40) has frequency `f = 300 + 200·(n mod 7)` Hz and amplitude 12000.

## Encodings

```sh
ffmpeg -i tones.wav -c:a libmp3lame -b:a 32k tones.mp3
ffmpeg -i tones.wav -c:a aac -b:a 32k -movflags +faststart tones_faststart.m4a
ffmpeg -i tones.wav -c:a aac -b:a 32k tones_moov_end.m4a
```

| File | Container | What the test checks |
|---|---|---|
| `tones.mp3` | MPEG audio, LAME header | Decodes from an unseekable stream; also with a 1.2 MB ID3v2.4 `APIC` tag prepended in the test |
| `tones_faststart.m4a` | MP4, `moov` before `mdat` | Decodes from an unseekable stream |
| `tones_moov_end.m4a` | MP4, `moov` after `mdat` (ffmpeg's default) | `AnalyzeError::UnsupportedFormat`, since a stream cannot seek back to `mdat` |
