//! A plugin's icon, parsed once when the plugin registers and served by
//! `GET /api/2/me/providers/{id}/icon` (docs/specs/providers-tessere.md).

use rpodder_provider_sdk::{Describe, parse_icon};
use sha2::{Digest, Sha256};
use tracing::warn;

/// No `Debug`: it holds the image bytes.
pub struct ProviderIcon {
    /// `image/png` or `image/webp`.
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    /// The first 16 hex characters of the sha256 of `bytes`: the `?v=` of
    /// the icon's URL, which changes with the bytes.
    pub version: String,
}

impl ProviderIcon {
    /// None when the plugin declares no icon, or one that `parse_icon`
    /// refuses; the refusal is logged without the data.
    pub fn from_describe(describe: &Describe) -> Option<Self> {
        let data_uri = describe.icon.as_deref()?;
        match parse_icon(data_uri) {
            Ok(icon) => {
                let version = Sha256::digest(&icon.bytes)[..8]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                Some(Self {
                    content_type: icon.content_type,
                    bytes: icon.bytes,
                    version,
                })
            }
            Err(problem) => {
                warn!(provider = %describe.id, "provider icon ignored: {problem}");
                None
            }
        }
    }
}

/// The icon's URL for the web. Provider ids are `[a-z0-9-]`, so the id goes
/// into the path as is.
pub fn icon_url(id: &str, icon: &ProviderIcon) -> String {
    format!("/api/2/me/providers/{id}/icon?v={}", icon.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    fn describe(icon: Option<&str>) -> Describe {
        Describe {
            id: "fake".to_owned(),
            name: "Fake".to_owned(),
            version: "1".to_owned(),
            icon: icon.map(str::to_owned),
            ..Describe::default()
        }
    }

    #[test]
    fn a_valid_icon_gets_a_version() {
        let icon = ProviderIcon::from_describe(&describe(Some(PNG))).expect("parsed");
        assert_eq!(icon.content_type, "image/png");
        assert_eq!(icon.version.len(), 16);
        assert!(icon.version.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            icon_url("fake", &icon),
            format!("/api/2/me/providers/fake/icon?v={}", icon.version)
        );
    }

    #[test]
    fn a_missing_or_invalid_icon_gives_none() {
        assert!(ProviderIcon::from_describe(&describe(None)).is_none());
        assert!(
            ProviderIcon::from_describe(&describe(Some("data:image/png;base64,!!!"))).is_none()
        );
    }
}
