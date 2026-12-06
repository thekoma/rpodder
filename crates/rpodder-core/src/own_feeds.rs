//! Own feed URLs: the RSS feeds rpodder serves for provider podcasts at
//! `{RPODDER_BASE_URL}/feeds/{provider}/{external_id}.xml`
//! (docs/specs/provider-plugins.md, "rpodder: own feed URLs"), and own media
//! URLs, `{RPODDER_BASE_URL}/feeds/{provider}/{external_id}/media/{episode}`,
//! for episodes rpodder fetches through the plugin
//! (docs/specs/provider-media.md, "Own media URLs").
//!
//! The canonical URL of a provider podcast marks it for the code that has a
//! URL and no podcast id: the privacy heuristics, `podcast_key` and the feed
//! updater guard tell, without a query, whether a URL is an own feed URL.
//! Access checks never rely on the URL's shape: they resolve the podcast and
//! check its provider by id.

use std::fmt;
use std::sync::OnceLock;

use ::url::Url;
use percent_encoding::percent_decode_str;

use crate::url::normalize_url;

/// `RPODDER_BASE_URL`, parsed, with any trailing empty path segment removed.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedBase {
    base: Url,
}

impl FeedBase {
    /// None when `base_url` is empty, does not parse, is not http(s), or has
    /// a query or fragment.
    pub fn new(base_url: &str) -> Option<Self> {
        let trimmed = base_url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut base = Url::parse(trimmed).ok()?;
        if !matches!(base.scheme(), "http" | "https")
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return None;
        }
        // "http://h/rp/" and "http://h/rp" are the same base.
        let path = base.path().trim_end_matches('/').to_string();
        base.set_path(if path.is_empty() { "/" } else { &path });
        Some(Self { base })
    }

    /// `normalize_url` of base + "/feeds/{provider}/{external_id}.xml". Each
    /// segment is percent-encoded by `Url::path_segments_mut`.
    pub fn feed_url(&self, provider: &str, external_id: &str) -> String {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments
                .pop_if_empty()
                .extend(["feeds", provider, &format!("{external_id}.xml")]);
        }
        normalize_url(url.as_str())
    }

    /// Some((provider, external_id)) when `url`, after `normalize_url`, has
    /// the base's scheme, host and port, and its path is the base's path
    /// followed by exactly `feeds/<provider>/<segment>.xml`, with a non-empty
    /// provider and segment. Both are percent-decoded (invalid UTF-8 gives
    /// None). Query and fragment are ignored.
    pub fn parse(&self, url: &str) -> Option<(String, String)> {
        let url = Url::parse(&normalize_url(url)).ok()?;
        let &[feeds, provider, file] = self.tail(&url)?.as_slice() else {
            return None;
        };
        if feeds != "feeds" {
            return None;
        }
        let provider = decode(provider)?;
        let external_id = decode(file.strip_suffix(".xml")?)?;
        if provider.is_empty() || external_id.is_empty() {
            return None;
        }
        Some((provider, external_id))
    }

    /// `parse`, then `feed_url` of the result: the stored form, without the
    /// token.
    pub fn canonical(&self, url: &str) -> Option<String> {
        let (provider, external_id) = self.parse(url)?;
        Some(self.feed_url(&provider, &external_id))
    }

    /// `normalize_url` of base + "/feeds/{provider}/{podcast}/media/{episode}",
    /// each segment percent-encoded. `podcast` is the raw external id,
    /// without the `.xml` of feed URLs.
    pub fn media_url(&self, provider: &str, podcast: &str, episode: &str) -> String {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments
                .pop_if_empty()
                .extend(["feeds", provider, podcast, "media", episode]);
        }
        normalize_url(url.as_str())
    }

    /// base + "/feeds/{provider}/{podcast}/media/", with the trailing slash:
    /// the prefix every media URL of that podcast starts with (rebase).
    pub fn media_prefix(&self, provider: &str, podcast: &str) -> String {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments
                .pop_if_empty()
                .extend(["feeds", provider, podcast, "media", ""]);
        }
        url.to_string()
    }

    /// Some((provider, podcast, episode)) when `url`, after `normalize_url`,
    /// has the base's origin and its path is the base's path followed by
    /// exactly `feeds/<provider>/<podcast>/media/<episode>`, each part
    /// non-empty and percent-decoded. Query and fragment are ignored.
    pub fn parse_media(&self, url: &str) -> Option<(String, String, String)> {
        let url = Url::parse(&normalize_url(url)).ok()?;
        let &[feeds, provider, podcast, media, episode] = self.tail(&url)?.as_slice() else {
            return None;
        };
        if feeds != "feeds" || media != "media" {
            return None;
        }
        let (provider, podcast, episode) = (decode(provider)?, decode(podcast)?, decode(episode)?);
        if provider.is_empty() || podcast.is_empty() || episode.is_empty() {
            return None;
        }
        Some((provider, podcast, episode))
    }

    /// `parse_media`, then `media_url` of the result: the stored form,
    /// without the token.
    pub fn canonical_media(&self, url: &str) -> Option<String> {
        let (provider, podcast, episode) = self.parse_media(url)?;
        Some(self.media_url(&provider, &podcast, &episode))
    }

    /// The base without a trailing '/', e.g. "https://rp.example.com" or
    /// "https://h/rp" (the same text as `Display`).
    pub fn as_str(&self) -> &str {
        let s = self.base.as_str();
        s.strip_suffix('/').unwrap_or(s)
    }

    /// True when `url` parses and has the base's scheme, host and port, and
    /// its path equals the base path or starts with the base path followed
    /// by '/'. A base path of "/" matches every path on that origin. Parsed,
    /// so `https://rp.example.com.evil.net/x` never matches.
    pub fn serves(&self, url: &str) -> bool {
        Url::parse(url)
            .ok()
            .is_some_and(|u| self.tail(&u).is_some())
    }

    /// The path segments of `url` after the base's own, when `url` has the
    /// base's scheme, host and port and starts with the base's path.
    fn tail<'u>(&self, url: &'u Url) -> Option<Vec<&'u str>> {
        if url.scheme() != self.base.scheme()
            || url.host_str() != self.base.host_str()
            || url.port_or_known_default() != self.base.port_or_known_default()
        {
            return None;
        }
        let base = self.base_segments();
        let segments: Vec<&str> = url.path_segments()?.collect();
        if segments.len() < base.len() || segments[..base.len()] != base[..] {
            return None;
        }
        Some(segments[base.len()..].to_vec())
    }

    /// The base's path segments; none for the root path.
    fn base_segments(&self) -> Vec<&str> {
        if self.base.path() == "/" {
            return Vec::new();
        }
        self.base
            .path_segments()
            .map(Iterator::collect)
            .unwrap_or_default()
    }
}

/// The base as configured, without a trailing slash: `http://h` or
/// `http://h/rp`, the form `base_of_feed_url` gives.
impl fmt::Display for FeedBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.base.as_str();
        f.write_str(s.strip_suffix('/').unwrap_or(s))
    }
}

fn decode(segment: &str) -> Option<String> {
    percent_decode_str(segment)
        .decode_utf8()
        .ok()
        .map(|s| s.into_owned())
}

/// Process-wide, set once: `main` sets it from `RPODDER_BASE_URL` before it
/// dispatches any subcommand, `TestApp` to `http://rpodder.test`.
static FEED_BASE: OnceLock<Option<FeedBase>> = OnceLock::new();

/// Sets the process-wide feed base. A second call is ignored (every test
/// passes the same value).
pub fn set_feed_base(base: Option<FeedBase>) {
    let _ = FEED_BASE.set(base);
}

/// None until set, or when `RPODDER_BASE_URL` is empty.
pub fn feed_base() -> Option<&'static FeedBase> {
    FEED_BASE.get()?.as_ref()
}

/// `feed_base().and_then(|b| b.parse(url))`.
pub fn parse_own_feed(url: &str) -> Option<(String, String)> {
    feed_base()?.parse(url)
}

/// `feed_base().and_then(|b| b.parse_media(url))`.
pub fn parse_own_media(url: &str) -> Option<(String, String, String)> {
    feed_base()?.parse_media(url)
}

/// The `token` query parameter of an own feed URL; None for any other URL or
/// without one.
pub fn own_feed_token(url: &str) -> Option<String> {
    own_feed_token_with(feed_base(), url)
}

/// [`own_feed_token`] against an explicit base.
pub fn own_feed_token_with(base: Option<&FeedBase>, url: &str) -> Option<String> {
    base?.parse(url)?;
    let parsed = Url::parse(&normalize_url(url)).ok()?;
    parsed
        .query_pairs()
        .find(|(key, _)| key == "token")
        .map(|(_, value)| value.into_owned())
}

/// The startup guard's check (docs/specs/provider-plugins.md, "Startup
/// guard"): Ok when `stored` is None, or when `base` is Some and
/// `base.parse(stored)` is Some. The error names the base the stored URL was
/// built with, never the URL itself.
pub fn check_feed_base(base: Option<&FeedBase>, stored: Option<&str>) -> Result<(), String> {
    let Some(stored) = stored else {
        return Ok(());
    };
    if base.is_some_and(|b| b.parse(stored).is_some()) {
        return Ok(());
    }
    let old = base_of_feed_url(stored).unwrap_or_else(|| "another address".to_string());
    let now = match base {
        Some(b) => format!("is now {b}"),
        None => "is empty or invalid".to_string(),
    };
    Err(format!(
        "rpodder cannot start: provider podcasts were created for {old}, but RPODDER_BASE_URL \
         {now}. Their feed URLs would no longer be recognised as private, so they could appear \
         in the public directory. To fix it, either set RPODDER_BASE_URL back to {old}, or move \
         the provider feeds to the new address with \"rpodder providers rebase\" (stop rpodder \
         first; podcast apps must add the feeds again). See docs/src/admin-guide/providers.md."
    ))
}

/// The base a stored own feed URL was built with: the URL with its last
/// three path segments (`feeds`, provider, `<id>.xml`) and any query
/// removed, without a trailing slash. None when the path does not end in
/// that shape.
pub fn base_of_feed_url(stored: &str) -> Option<String> {
    let mut url = Url::parse(stored).ok()?;
    let segments: Vec<String> = url.path_segments()?.map(str::to_owned).collect();
    let [.., feeds, provider, file] = segments.as_slice() else {
        return None;
    };
    if feeds != "feeds"
        || provider.is_empty()
        || file.strip_suffix(".xml").is_none_or(str::is_empty)
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut().ok()?.pop().pop().pop();
    let s = url.to_string();
    Some(s.strip_suffix('/').map(str::to_owned).unwrap_or(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(s: &str) -> FeedBase {
        FeedBase::new(s).unwrap()
    }

    #[test]
    fn as_str_and_serves() {
        let rp = base("https://rp.example.com/rp/");
        assert_eq!(rp.as_str(), "https://rp.example.com/rp");
        assert_eq!(base("http://h:3005").as_str(), "http://h:3005");
        assert!(rp.serves("https://rp.example.com/rp"));
        assert!(rp.serves("https://rp.example.com/rp/api/2/images/x?u=1"));
        assert!(rp.serves("https://RP.example.com:443/rp/x"));
        assert!(!rp.serves("https://rp.example.com/rpx/x"), "sibling path");
        assert!(!rp.serves("https://rp.example.com/x"));
        assert!(!rp.serves("http://rp.example.com/rp/x"), "other scheme");
        assert!(
            !rp.serves("https://rp.example.com.evil.net/rp/x"),
            "near-miss host"
        );
        assert!(!rp.serves("not a url"));
        let root = base("http://host.docker.internal:3005");
        assert!(root.serves("http://host.docker.internal:3005/anything.png"));
        assert!(
            !root.serves("http://host.docker.internal:30051/x"),
            "near-miss port"
        );
    }

    #[test]
    fn new_refuses_what_cannot_be_a_base() {
        for bad in [
            "",
            "  ",
            "not a url",
            "ftp://h",
            "http://h/?q",
            "http://h/#f",
        ] {
            assert_eq!(FeedBase::new(bad), None, "{bad:?}");
        }
        let with_slash = base("http://h/rp/");
        let without = base("http://h/rp");
        assert_eq!(with_slash, without);
        assert_eq!(
            with_slash.feed_url("p", "1"),
            without.feed_url("p", "1"),
            "a trailing slash builds the same URLs"
        );
        assert_eq!(without.feed_url("p", "1"), "http://h/rp/feeds/p/1.xml");
        assert_eq!(
            base("http://h").feed_url("p", "1"),
            "http://h/feeds/p/1.xml"
        );
        assert_eq!(
            base("http://h/").feed_url("p", "1"),
            "http://h/feeds/p/1.xml"
        );
        assert_eq!(base("http://h/rp/").to_string(), "http://h/rp");
        assert_eq!(base("http://h/").to_string(), "http://h");
    }

    #[test]
    fn feed_url_and_parse_round_trip() {
        let long = "x".repeat(128);
        for b in [base("http://h"), base("https://h:8443/rp")] {
            for id in ["123", "a b", "ä/ö?#%", long.as_str()] {
                let url = b.feed_url("ilpost", id);
                assert_eq!(
                    b.parse(&url),
                    Some(("ilpost".to_string(), id.to_string())),
                    "{url}"
                );
                assert_eq!(b.canonical(&url).as_deref(), Some(url.as_str()));
            }
        }
        assert_eq!(
            base("http://h").feed_url("ilpost", "a b"),
            "http://h/feeds/ilpost/a%20b.xml"
        );
        assert_eq!(
            base("http://h").feed_url("p", "ä/ö?#%"),
            "http://h/feeds/p/%C3%A4%2F%C3%B6%3F%23%25.xml"
        );
    }

    #[test]
    fn parse_checks_origin_and_shape() {
        let b = base("http://h");
        assert_eq!(
            b.parse("HTTP://H:80/feeds/p/1.xml"),
            Some(("p".to_string(), "1".to_string()))
        );
        assert_eq!(
            b.parse("http://h/feeds/p/1.xml?token=abc#x"),
            Some(("p".to_string(), "1".to_string())),
            "query and fragment are ignored"
        );
        for other in [
            "http://other/feeds/p/1.xml",
            "https://h/feeds/p/1.xml",
            "http://h:8080/feeds/p/1.xml",
            "http://h/x/feeds/p/1.xml",
            "http://h/feeds/p/1.xml/extra",
            "http://h/feeds/p/1",
            "http://h/feeds/p/.xml",
            "http://h/feeds//1.xml",
            "http://h/rss/p/1.xml",
            "http://h/feeds/p/%FF.xml",
            "not a url",
        ] {
            assert_eq!(b.parse(other), None, "{other}");
        }
        let rp = base("http://h/rp");
        assert!(rp.parse("http://h/rp/feeds/p/1.xml").is_some());
        assert_eq!(rp.parse("http://h/feeds/p/1.xml"), None);
    }

    #[test]
    fn canonical_drops_the_token() {
        let b = base("http://h");
        assert_eq!(
            b.canonical("http://h/feeds/p/1.xml?token=abc").as_deref(),
            Some("http://h/feeds/p/1.xml")
        );
        assert_eq!(b.canonical("http://other/feeds/p/1.xml"), None);
    }

    #[test]
    fn own_feed_token_reads_only_own_urls() {
        let b = base("http://h");
        assert_eq!(
            own_feed_token_with(Some(&b), "http://h/feeds/p/1.xml?token=abc").as_deref(),
            Some("abc")
        );
        assert_eq!(
            own_feed_token_with(Some(&b), "http://h/feeds/p/1.xml"),
            None
        );
        assert_eq!(
            own_feed_token_with(Some(&b), "http://other/feed.xml?token=abc"),
            None
        );
        assert_eq!(
            own_feed_token_with(None, "http://h/feeds/p/1.xml?token=abc"),
            None
        );
    }

    #[test]
    fn check_feed_base_rules() {
        let b = base("http://h/rp");
        let stored = b.feed_url("p", "1");
        assert_eq!(check_feed_base(None, None), Ok(()));
        assert_eq!(check_feed_base(Some(&b), None), Ok(()));
        assert_eq!(check_feed_base(Some(&b), Some(&stored)), Ok(()));

        let tokened = format!("{stored}?token=secret-token");
        let other = base("http://other.test");
        for (base, now) in [
            (None, "is empty or invalid"),
            (Some(&other), "is now http://other.test"),
        ] {
            let err = check_feed_base(base, Some(&tokened)).unwrap_err();
            assert!(err.contains("created for http://h/rp,"), "{err}");
            assert!(err.contains(now), "{err}");
            assert!(err.contains("rpodder providers rebase"), "{err}");
            assert!(!err.contains("secret-token"), "{err}");
            assert!(!err.contains("/feeds/"), "{err}");
        }
    }

    #[test]
    fn base_of_feed_url_strips_the_feed_path() {
        assert_eq!(
            base_of_feed_url("http://h/rp/feeds/p/1.xml?token=x").as_deref(),
            Some("http://h/rp")
        );
        assert_eq!(
            base_of_feed_url("http://h/feeds/p/1.xml").as_deref(),
            Some("http://h")
        );
        assert_eq!(
            base_of_feed_url("https://h:8443/feeds/p/1.xml").as_deref(),
            Some("https://h:8443")
        );
        assert_eq!(base_of_feed_url("http://h/other/1.xml"), None);
        assert_eq!(base_of_feed_url("http://h/feeds/p/1.rss"), None);
        assert_eq!(base_of_feed_url("not a url"), None);
    }

    #[test]
    fn media_url_round_trip() {
        let long = "x".repeat(128);
        for b in [base("http://h"), base("https://h:8443/rp")] {
            for id in ["123", "a b", "ä/ö?#%", long.as_str()] {
                let url = b.media_url("ytdlp", id, id);
                assert_eq!(
                    b.parse_media(&url),
                    Some(("ytdlp".to_string(), id.to_string(), id.to_string())),
                    "{url}"
                );
                assert_eq!(b.canonical_media(&url).as_deref(), Some(url.as_str()));
                assert!(url.starts_with(&b.media_prefix("ytdlp", id)), "{url}");
            }
        }
        assert_eq!(
            base("http://h").media_url("ytdlp", "UC1", "v/1"),
            "http://h/feeds/ytdlp/UC1/media/v%2F1"
        );
        assert_eq!(
            base("http://h/rp").media_prefix("ytdlp", "UC1"),
            "http://h/rp/feeds/ytdlp/UC1/media/"
        );
    }

    #[test]
    fn media_parse_refusals() {
        let b = base("http://h");
        for other in [
            "http://other/feeds/p/1/media/e",
            "https://h/feeds/p/1/media/e",
            "http://h/feeds/p/1/media",
            "http://h/feeds/p/1/media/e/extra",
            "http://h/feeds/p/1/other/e",
            "http://h/rss/p/1/media/e",
            "http://h/feeds//1/media/e",
            "http://h/feeds/p//media/e",
            "http://h/feeds/p/1/media/%FF",
            "not a url",
        ] {
            assert_eq!(b.parse_media(other), None, "{other}");
        }
        let rp = base("http://h/rp");
        assert!(rp.parse_media("http://h/rp/feeds/p/1/media/e").is_some());
        assert_eq!(rp.parse_media("http://h/feeds/p/1/media/e"), None);
    }

    #[test]
    fn media_trailing_slash() {
        let b = base("http://h");
        assert_eq!(
            b.parse_media("http://h/feeds/p/1/media/e/"),
            b.parse_media("http://h/feeds/p/1/media/e")
        );
        assert!(b.parse_media("http://h/feeds/p/1/media/e/").is_some());
    }

    #[test]
    fn canonical_media_drops_token() {
        let b = base("http://h");
        assert_eq!(
            b.canonical_media("http://h/feeds/p/1/media/e?token=abc")
                .as_deref(),
            Some("http://h/feeds/p/1/media/e")
        );
        assert_eq!(b.canonical_media("http://h/feeds/p/1.xml"), None);
    }

    #[test]
    fn feed_and_media_urls_do_not_cross() {
        let b = base("http://h");
        assert_eq!(b.parse(&b.media_url("p", "1", "e")), None);
        assert_eq!(b.parse_media(&b.feed_url("p", "1")), None);
    }
}
