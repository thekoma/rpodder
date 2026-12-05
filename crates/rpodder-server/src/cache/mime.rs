//! The MIME type a cached file is served with. Never the publisher's raw
//! `Content-Type`: only a fixed set of audio and video types, so a hostile
//! enclosure (`text/html`, `image/svg+xml`) is never served as such from
//! rpodder's origin.

/// Served when nothing better is known.
const OCTET_STREAM: &str = "application/octet-stream";

/// Known `Content-Type` essences and the type they are served as.
const BY_CONTENT_TYPE: &[(&str, &str)] = &[
    ("audio/mpeg", "audio/mpeg"),
    ("audio/mp3", "audio/mpeg"),
    ("audio/mpeg3", "audio/mpeg"),
    ("audio/mpg", "audio/mpeg"),
    ("audio/x-mpeg", "audio/mpeg"),
    ("audio/x-mp3", "audio/mpeg"),
    ("audio/x-mpeg-3", "audio/mpeg"),
    ("audio/mp4", "audio/mp4"),
    ("audio/m4a", "audio/mp4"),
    ("audio/x-m4a", "audio/mp4"),
    ("audio/m4b", "audio/mp4"),
    ("audio/x-m4b", "audio/mp4"),
    ("audio/x-mp4", "audio/mp4"),
    ("audio/aac", "audio/aac"),
    ("audio/aacp", "audio/aac"),
    ("audio/x-aac", "audio/aac"),
    ("audio/ogg", "audio/ogg"),
    ("audio/x-ogg", "audio/ogg"),
    ("audio/vorbis", "audio/ogg"),
    ("audio/opus", "audio/opus"),
    ("audio/wav", "audio/wav"),
    ("audio/wave", "audio/wav"),
    ("audio/x-wav", "audio/wav"),
    ("audio/vnd.wave", "audio/wav"),
    ("audio/x-pn-wav", "audio/wav"),
    ("audio/flac", "audio/flac"),
    ("audio/x-flac", "audio/flac"),
    ("audio/webm", "audio/webm"),
    ("video/mp4", "video/mp4"),
    ("video/m4v", "video/mp4"),
    ("video/x-m4v", "video/mp4"),
    ("video/webm", "video/webm"),
    ("video/quicktime", "video/quicktime"),
];

/// Known file extensions (lowercase) and the type they are served as.
const BY_EXTENSION: &[(&str, &str)] = &[
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("mp4", "video/mp4"),
    ("aac", "audio/aac"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/opus"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("webm", "video/webm"),
    ("weba", "audio/webm"),
    ("mov", "video/quicktime"),
];

/// The type to serve a cached file with: a known audio or video
/// `Content-Type`, else the type of a known extension, else
/// `application/octet-stream`.
pub fn safe_mime(content_type: Option<&str>, ext: &str) -> &'static str {
    let essence = content_type
        .and_then(|ct| ct.split(';').next())
        .map(|e| e.trim().to_ascii_lowercase());
    let by_type = essence
        .as_deref()
        .filter(|e| e.starts_with("audio/") || e.starts_with("video/"))
        .and_then(|e| lookup(BY_CONTENT_TYPE, e));
    by_type
        .or_else(|| lookup(BY_EXTENSION, &ext.to_ascii_lowercase()))
        .unwrap_or(OCTET_STREAM)
}

/// The file extension for a served type: the first known extension with that
/// type, else `bin`. Names the download of a file stored with the default
/// extension (a plugin's).
pub fn ext_for(mime: &str) -> &'static str {
    BY_EXTENSION
        .iter()
        .find(|(_, m)| *m == mime)
        .map_or("bin", |(ext, _)| *ext)
}

fn lookup(table: &[(&str, &'static str)], name: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_and_video_types_are_kept() {
        assert_eq!(safe_mime(Some("audio/mpeg"), "bin"), "audio/mpeg");
        assert_eq!(
            safe_mime(Some("Audio/MPEG; charset=binary"), "bin"),
            "audio/mpeg"
        );
        assert_eq!(safe_mime(Some("audio/x-m4a"), "bin"), "audio/mp4");
        assert_eq!(safe_mime(Some("audio/x-wav"), "mp3"), "audio/wav");
        assert_eq!(safe_mime(Some("video/mp4"), "mp3"), "video/mp4");
        assert_eq!(safe_mime(Some("video/quicktime"), ""), "video/quicktime");
        assert_eq!(safe_mime(Some(" audio/ogg "), ""), "audio/ogg");
    }

    #[test]
    fn hostile_types_are_replaced() {
        assert_eq!(safe_mime(Some("text/html"), "bin"), OCTET_STREAM);
        assert_eq!(safe_mime(Some("image/svg+xml"), "bin"), OCTET_STREAM);
        assert_eq!(safe_mime(Some("text/html"), "wav"), "audio/wav");
        assert_eq!(safe_mime(Some("image/svg+xml"), "mp3"), "audio/mpeg");
        assert_eq!(
            safe_mime(Some("application/javascript"), "js"),
            OCTET_STREAM
        );
    }

    #[test]
    fn extension_decides_without_a_usable_type() {
        assert_eq!(safe_mime(None, "mp3"), "audio/mpeg");
        assert_eq!(safe_mime(None, "M4A"), "audio/mp4");
        assert_eq!(
            safe_mime(Some("application/octet-stream"), "opus"),
            "audio/opus"
        );
        // An audio type outside the set falls back to the extension.
        assert_eq!(safe_mime(Some("audio/x-unknown"), "flac"), "audio/flac");
        assert_eq!(safe_mime(Some("audio/x-unknown"), "bin"), OCTET_STREAM);
        for (ext, mime) in BY_EXTENSION {
            assert_eq!(safe_mime(None, ext), *mime, "{ext}");
        }
    }

    #[test]
    fn ext_for_names_files_stored_without_an_extension() {
        assert_eq!(ext_for("audio/mpeg"), "mp3");
        assert_eq!(ext_for("audio/mp4"), "m4a");
        assert_eq!(ext_for("audio/webm"), "weba");
        assert_eq!(ext_for("audio/opus"), "opus");
        assert_eq!(ext_for(OCTET_STREAM), "bin");
        for (_, mime) in BY_CONTENT_TYPE {
            if mime.starts_with("audio/") {
                assert_ne!(ext_for(mime), "bin", "{mime}");
            }
        }
    }

    #[test]
    fn octet_stream_otherwise() {
        assert_eq!(safe_mime(None, "bin"), OCTET_STREAM);
        assert_eq!(safe_mime(None, ""), OCTET_STREAM);
        assert_eq!(safe_mime(Some(""), "html"), OCTET_STREAM);
        assert_eq!(safe_mime(Some("garbage"), "svg"), OCTET_STREAM);
    }

    #[test]
    fn every_result_is_audio_video_or_octet_stream() {
        for (_, mime) in BY_CONTENT_TYPE.iter().chain(BY_EXTENSION) {
            assert!(
                mime.starts_with("audio/") || mime.starts_with("video/"),
                "{mime}"
            );
        }
    }
}
