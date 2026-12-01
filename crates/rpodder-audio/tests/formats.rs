//! Real codecs and containers, from committed fixtures (20 s tone sequences, 32 kbps mono; see
//! `fixtures/README.md`), always read through an unseekable `Read`-only source in small pieces, as
//! a download would deliver them.

use std::io::{Cursor, Read};
use std::sync::atomic::AtomicBool;

use rpodder_audio::{AnalyzeError, DecodeLimits, Fingerprinted, fingerprint_stream};

const MP3: &[u8] = include_bytes!("fixtures/tones.mp3");
const M4A_FASTSTART: &[u8] = include_bytes!("fixtures/tones_faststart.m4a");
const M4A_MOOV_AT_END: &[u8] = include_bytes!("fixtures/tones_moov_end.m4a");

/// Expected duration of every fixture, ms.
const FIXTURE_MS: i64 = 20_000;
/// Encoder padding and priming tolerance, ms.
const TOLERANCE_MS: i64 = 150;
/// Size of the artwork in the large-tag test.
const LARGE_ARTWORK_BYTES: usize = 1_200_000;

/// Hands out at most 4 KiB per read and offers no `Seek`.
struct Trickle(Cursor<Vec<u8>>);

impl Read for Trickle {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let len = buf.len().min(4096);
        self.0.read(&mut buf[..len])
    }
}

fn analyse(bytes: Vec<u8>, mime: &str, ext: &str) -> Result<Fingerprinted, AnalyzeError> {
    let limits = DecodeLimits {
        max_seconds: 21_600,
    };
    fingerprint_stream(
        Trickle(Cursor::new(bytes)),
        Some(mime),
        Some(ext),
        &limits,
        &AtomicBool::new(false),
    )
}

fn assert_fixture_decoded(result: Result<Fingerprinted, AnalyzeError>) {
    let fp = result.expect("decodes");
    assert!(
        (fp.duration_ms - FIXTURE_MS).abs() <= TOLERANCE_MS,
        "duration {}",
        fp.duration_ms
    );
    assert!(!fp.fingerprint.is_empty());
    assert_eq!(fp.decode_errors, 0);
}

#[test]
fn mp3_decodes_unseekable() {
    assert_fixture_decoded(analyse(MP3.to_vec(), "audio/mpeg", "mp3"));
}

/// An ID3v2 size field: 4 bytes of 7 bits each.
fn syncsafe(n: usize) -> [u8; 4] {
    let n = u32::try_from(n).expect("tag fits");
    [
        (n >> 21) as u8 & 0x7f,
        (n >> 14) as u8 & 0x7f,
        (n >> 7) as u8 & 0x7f,
        n as u8 & 0x7f,
    ]
}

/// An ID3v2.4 tag holding one `APIC` frame with `artwork_len` bytes of picture data.
fn id3v24_with_artwork(artwork_len: usize) -> Vec<u8> {
    let mut body = vec![0x00]; // ISO-8859-1
    body.extend_from_slice(b"image/jpeg\0");
    body.push(0x03); // front cover
    body.push(0x00); // empty description
    body.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0]);
    // No 0xFF bytes after the JPEG marker, so nothing in the picture resembles an MPEG sync word.
    body.extend((0..artwork_len - 4).map(|i| (i % 251) as u8));
    let mut frame = b"APIC".to_vec();
    frame.extend_from_slice(&syncsafe(body.len()));
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&body);
    let mut tag = b"ID3".to_vec();
    tag.extend_from_slice(&[4, 0, 0]);
    tag.extend_from_slice(&syncsafe(frame.len()));
    tag.extend_from_slice(&frame);
    tag
}

#[test]
fn mp3_with_large_id3v2_tag() {
    let mut bytes = id3v24_with_artwork(LARGE_ARTWORK_BYTES);
    assert!(bytes.len() > LARGE_ARTWORK_BYTES);
    bytes.extend_from_slice(MP3);
    assert_fixture_decoded(analyse(bytes, "audio/mpeg", "mp3"));
}

#[test]
fn m4a_faststart_decodes() {
    assert_fixture_decoded(analyse(M4A_FASTSTART.to_vec(), "audio/mp4", "m4a"));
}

#[test]
fn m4a_moov_at_end_is_unsupported() {
    let result = analyse(M4A_MOOV_AT_END.to_vec(), "audio/mp4", "m4a");
    assert!(
        matches!(result, Err(AnalyzeError::UnsupportedFormat)),
        "{result:?}"
    );
}
