//! Decode, resize and encode on generated fixtures
//! (docs/specs/image-cache.md, "Verification criteria → Unit").

use super::*;
use image::codecs::gif::GifEncoder;
use image::codecs::png::{CompressionType, FilterType};
use image::codecs::webp::WebPEncoder;
use image::{Delay, Frame, ImageEncoder, ImageFormat, Rgba, RgbaImage};

fn png(img: &DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn rgba(w: u32, h: u32, alpha: u8) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| {
        Rgba([(x % 256) as u8, (y % 256) as u8, 90, alpha])
    }))
}

fn jpeg(img: &DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.to_rgb8()
        .write_with_encoder(JpegEncoder::new_with_quality(&mut out, 90))
        .unwrap();
    out
}

fn decoded(bytes: &[u8]) -> DynamicImage {
    image::load_from_memory(bytes).unwrap()
}

fn sizes(v: &Variants) -> ((u32, u32), (u32, u32)) {
    let (s, l) = (decoded(&v.small), decoded(&v.large));
    ((s.width(), s.height()), (l.width(), l.height()))
}

#[test]
fn real_alpha_gives_png_at_both_widths() {
    let mut img = rgba(1000, 500, 255);
    if let DynamicImage::ImageRgba8(buf) = &mut img {
        buf.put_pixel(10, 10, Rgba([0, 0, 0, 0]));
        for x in 0..1000 {
            buf.put_pixel(x, 250, Rgba([0, 0, 0, 10]));
        }
    }
    let v = encode_variants(png(&img)).unwrap();
    assert_eq!(v.ext, "png");
    assert_eq!(v.mime(), "image/png");
    assert_eq!(sizes(&v), ((160, 80), (600, 300)));
}

#[test]
fn opaque_alpha_gives_jpeg() {
    let v = encode_variants(png(&rgba(1000, 500, 255))).unwrap();
    assert_eq!(v.ext, "jpg");
    assert_eq!(&v.small[..2], &[0xFF, 0xD8]);
    assert_eq!(sizes(&v), ((160, 80), (600, 300)));
}

#[test]
fn small_jpeg_is_never_upscaled() {
    let v = encode_variants(jpeg(&rgba(300, 300, 255))).unwrap();
    assert_eq!(v.ext, "jpg");
    assert_eq!(sizes(&v), ((160, 160), (300, 300)));
    let tiny = encode_variants(jpeg(&rgba(100, 50, 255))).unwrap();
    assert_eq!(sizes(&tiny), ((100, 50), (100, 50)));
}

#[test]
fn animated_gif_uses_its_first_frame() {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        let red = RgbaImage::from_pixel(40, 20, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(40, 20, Rgba([0, 0, 255, 255]));
        enc.encode_frames(vec![
            Frame::from_parts(red, 0, 0, Delay::from_numer_denom_ms(100, 1)),
            Frame::from_parts(blue, 0, 0, Delay::from_numer_denom_ms(100, 1)),
        ])
        .unwrap();
    }
    let v = encode_variants(out).unwrap();
    let px = decoded(&v.large).to_rgb8().get_pixel(20, 10).0;
    assert!(px[0] > 200 && px[2] < 60, "first frame is red: {px:?}");
}

/// One lossless WebP frame's `VP8L` chunk, from the crate's own encoder.
fn vp8l_chunk(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    // RIFF(4) size(4) WEBP(4), then the chunk.
    out[12..].to_vec()
}

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut c = tag.to_vec();
    c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    c.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// A two-frame animated WebP (red, then blue), assembled from VP8L frames.
fn animated_webp(w: u32, h: u32) -> Vec<u8> {
    let mut vp8x = vec![0x02 | 0x10, 0, 0, 0]; // animation + alpha
    vp8x.extend_from_slice(&u24(w - 1));
    vp8x.extend_from_slice(&u24(h - 1));
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &vp8x));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for color in [Rgba([255, 0, 0, 255]), Rgba([0, 0, 255, 255])] {
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(0));
        anmf.extend_from_slice(&u24(w - 1));
        anmf.extend_from_slice(&u24(h - 1));
        anmf.extend_from_slice(&u24(100));
        anmf.push(0);
        anmf.extend(vp8l_chunk(&RgbaImage::from_pixel(w, h, color)));
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

/// The pinned `image-webp` decodes an animated WebP to its first frame.
#[test]
fn animated_webp_uses_its_first_frame() {
    let v = encode_variants(animated_webp(40, 20)).expect("decodable");
    let px = decoded(&v.large).to_rgb8().get_pixel(20, 10).0;
    assert!(px[0] > 200 && px[2] < 60, "first frame is red: {px:?}");
}

fn png_fast(img: &DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    let enc = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter);
    img.write_with_encoder(enc).unwrap();
    out
}

#[test]
fn size_limits() {
    let edge = DynamicImage::ImageLuma8(image::GrayImage::new(4096, 4096));
    let v = encode_variants(png_fast(&edge)).expect("4096×4096 decodes");
    assert_eq!(sizes(&v), ((160, 160), (600, 600)));
    let over = DynamicImage::ImageLuma8(image::GrayImage::new(4097, 1));
    assert_eq!(
        encode_variants(png_fast(&over)).unwrap_err(),
        ImageError::TooLarge
    );
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A PNG whose header claims 10000×10000, with almost no data behind it.
#[test]
fn huge_header_is_refused_before_allocating() {
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend_from_slice(&10_000u32.to_be_bytes());
    ihdr.extend_from_slice(&10_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(&ihdr);
    out.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    // A stored zlib stream of a few bytes, far short of 10000 rows.
    let idat: Vec<u8> = b"IDAT"
        .iter()
        .copied()
        .chain([
            0x78, 0x01, 0x01, 0x01, 0x00, 0xFE, 0xFF, 0x00, 0x00, 0x01, 0x00, 0x01,
        ])
        .collect();
    out.extend_from_slice(&((idat.len() - 4) as u32).to_be_bytes());
    out.extend_from_slice(&idat);
    out.extend_from_slice(&crc32(&idat).to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&crc32(b"IEND").to_be_bytes());
    assert_eq!(encode_variants(out).unwrap_err(), ImageError::TooLarge);
}

/// A JPEG with an APP1 Exif segment holding Orientation = `orientation`.
fn jpeg_with_orientation(img: &DynamicImage, orientation: u16) -> Vec<u8> {
    let plain = jpeg(img);
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(tiff);
    let mut out = plain[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend(app1);
    out.extend_from_slice(&plain[2..]);
    out
}

#[test]
fn exif_orientation_is_applied() {
    let v = encode_variants(jpeg_with_orientation(&rgba(400, 200, 255), 6)).unwrap();
    assert_eq!(sizes(&v), ((80, 160), (200, 400)), "rotated 90°");
}

#[test]
fn svg_and_html_are_unsupported() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    assert_eq!(
        encode_variants(svg.to_vec()).unwrap_err(),
        ImageError::Unsupported
    );
    assert_eq!(
        encode_variants(b"<!doctype html><p>429".to_vec()).unwrap_err(),
        ImageError::Unsupported
    );
}

#[test]
fn error_codes_and_backoff() {
    assert_eq!(ImageError::Status(429).code(), "http_429");
    assert_eq!(ImageError::Status(503).code(), "http_5xx");
    assert_eq!(ImageError::Status(404).code(), "http_4xx");
    let minutes = |e: ImageError| {
        (1..=5)
            .map(|a| e.backoff(a).num_minutes())
            .collect::<Vec<_>>()
    };
    assert_eq!(minutes(ImageError::Status(429)), [5, 15, 60, 360, 360]);
    assert_eq!(minutes(ImageError::Timeout), [5, 15, 60, 360, 360]);
    assert_eq!(
        minutes(ImageError::Unsupported),
        [360, 1440, 4320, 4320, 4320]
    );
    assert_eq!(
        minutes(ImageError::Status(404)),
        [360, 1440, 4320, 4320, 4320]
    );
    assert_eq!(ImageError::Internal.backoff(0).num_minutes(), 360);
}

#[test]
fn content_type_is_only_a_hint() {
    for page in [
        "text/html",
        "text/plain; charset=utf-8",
        "application/json",
        "Application/XML",
        "application/xhtml+xml",
    ] {
        assert!(error_page(page), "{page}");
    }
    for image in [
        "image/png",
        "application/octet-stream",
        "binary/octet-stream",
        "",
    ] {
        assert!(!error_page(image), "{image}");
    }
}
