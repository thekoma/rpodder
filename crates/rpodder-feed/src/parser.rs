//! Parse RSS/Atom feed XML into rpodder domain types.

use chrono::{DateTime, Utc};

/// Parsed feed data ready to be persisted.
pub struct ParsedFeed {
    pub title: String,
    pub description: String,
    pub link: Option<String>,
    pub language: Option<String>,
    pub logo_url: Option<String>,
    pub author: Option<String>,
    pub categories: Vec<String>,
    pub episodes: Vec<ParsedEpisode>,
}

pub struct ParsedEpisode {
    pub guid: Option<String>,
    pub title: String,
    pub description: String,
    pub link: Option<String>,
    pub media_url: Option<String>,
    pub released: Option<DateTime<Utc>>,
    pub duration: Option<i64>,
    pub filesize: Option<i64>,
    pub mimetype: Option<String>,
    /// The item's own cover (`<itunes:image>`, `<media:thumbnail>`, else an
    /// image `<media:content>` that is not the media itself).
    pub image_url: Option<String>,
}

/// Parse feed XML into structured data.
pub fn parse_feed(xml: &str) -> Result<ParsedFeed, ParseError> {
    let feed = feed_rs::parser::parse(xml.as_bytes()).map_err(ParseError::Parse)?;

    let title = feed.title.map(|t| t.content).unwrap_or_default();

    let description = feed.description.map(|t| t.content).unwrap_or_default();

    let link = feed.links.first().map(|l| l.href.clone());

    let language = feed.language.clone();

    let logo_url = feed
        .logo
        .as_ref()
        .map(|img| img.uri.clone())
        .or_else(|| feed.icon.as_ref().map(|img| img.uri.clone()));

    let author = feed.authors.iter().find_map(|a| a.name.clone());

    let categories: Vec<String> = feed.categories.iter().map(|c| c.term.clone()).collect();

    let episodes: Vec<ParsedEpisode> = feed
        .entries
        .iter()
        .map(|entry| {
            let guid = entry.id.clone();

            let title = entry
                .title
                .as_ref()
                .map(|t| t.content.clone())
                .unwrap_or_default();

            let description = entry
                .summary
                .as_ref()
                .map(|t| t.content.clone())
                .or_else(|| entry.content.as_ref().and_then(|c| c.body.clone()))
                .unwrap_or_default();

            let link = entry.links.first().map(|l| l.href.clone());

            // Find the enclosure (media URL). feed-rs 3 gives an item one media
            // object per source: iTunes tags come first (duration, no URL),
            // the RSS <enclosure> after, so look through all of them.
            // Prefer audio/video: a feed may list an image <media:content> first.
            // (feed-rs drops <enclosure> when an item has <media:content>, so an
            // image-only MediaRSS item still yields the image.)
            let with_url = || {
                entry
                    .media
                    .iter()
                    .flat_map(|m| m.content.iter())
                    .filter(|mc| mc.url.is_some())
            };
            let media_content = with_url()
                .find(|mc| {
                    mc.content_type
                        .as_ref()
                        .is_some_and(|t| matches!(t.ty().as_str(), "audio" | "video"))
                })
                .or_else(|| with_url().next());

            let media_url = media_content
                .and_then(|mc| mc.url.as_ref())
                .map(|u| u.to_string())
                .or_else(|| {
                    // Fallback: look in links for enclosure type
                    entry
                        .links
                        .iter()
                        .find(|l| l.rel.as_deref() == Some("enclosure"))
                        .map(|l| l.href.clone())
                });

            let released = entry.published.or(entry.updated);

            let duration = media_content
                .and_then(|mc| mc.duration)
                .or_else(|| entry.media.iter().find_map(|m| m.duration))
                .map(|d| d.as_secs() as i64);

            let filesize = media_content.and_then(|mc| mc.size).map(|s| s as i64);

            let mimetype = media_content
                .and_then(|mc| mc.content_type.as_ref())
                .map(|m| m.to_string());

            let image_url = item_image(entry, media_url.as_deref());

            ParsedEpisode {
                guid: Some(guid),
                title,
                description,
                link,
                media_url,
                released,
                duration,
                filesize,
                mimetype,
                image_url,
            }
        })
        .collect();

    Ok(ParsedFeed {
        title,
        description,
        link,
        language,
        logo_url,
        author,
        categories,
        episodes,
    })
}

/// The item's cover (docs/specs/image-cache.md, "Parser"): the first http(s)
/// thumbnail in feed-rs order (feed-rs 3 puts `<itunes:image>` there, next to
/// `<media:thumbnail>`), else the first http(s) `image/*` `<media:content>`
/// that is not `media_url`, so an image-only item gets no cover from itself.
fn item_image(entry: &feed_rs::model::Entry, media_url: Option<&str>) -> Option<String> {
    let web = |u: &str| u.starts_with("https://") || u.starts_with("http://");
    let thumbnail = entry
        .media
        .iter()
        .flat_map(|m| m.thumbnails.iter())
        .map(|t| t.image.uri.as_str())
        .find(|u| web(u));
    let content = || {
        entry
            .media
            .iter()
            .flat_map(|m| m.content.iter())
            .filter(|mc| mc.content_type.as_ref().is_some_and(|t| t.ty() == "image"))
            .filter_map(|mc| mc.url.as_ref().map(|u| u.to_string()))
            .find(|u| web(u) && Some(u.as_str()) != media_url)
    };
    thumbnail.map(str::to_string).or_else(content)
}

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("feed parse error: {0}")]
    Parse(feed_rs::parser::ParseFeedError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_enclosure_after_itunes_tags() {
        // Megaphone-style item: iTunes tags before the <enclosure>. feed-rs 3
        // turns them into a media object of their own, with no URL.
        let rss = r#"<?xml version="1.0"?>
        <rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
        <channel><title>Tg</title><description>News</description>
        <itunes:author>la7</itunes:author>
        <item>
          <title>Edition 7:30</title>
          <pubDate>Tue, 13 Oct 2026 06:22:46 -0000</pubDate>
          <itunes:duration>907</itunes:duration>
          <itunes:summary>Morning news</itunes:summary>
          <enclosure url="https://traffic.example/ed.mp3" length="0" type="audio/mpeg"/>
        </item>
        </channel></rss>"#;

        let feed = parse_feed(rss).unwrap();
        let ep = &feed.episodes[0];
        assert_eq!(
            ep.media_url.as_deref(),
            Some("https://traffic.example/ed.mp3")
        );
        assert_eq!(ep.mimetype.as_deref(), Some("audio/mpeg"));
        assert_eq!(ep.duration, Some(907));
    }

    #[test]
    fn prefers_audio_over_an_image_media_content() {
        let rss = r#"<?xml version="1.0"?>
        <rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/">
        <channel><title>Blog</title><description>Posts</description>
        <item>
          <title>Post with audio</title>
          <media:content url="https://blog.example/cover.jpg" type="image/jpeg"/>
          <media:content url="https://blog.example/ep.mp3" type="audio/mpeg"/>
        </item>
        </channel></rss>"#;

        let ep = &parse_feed(rss).unwrap().episodes[0];
        assert_eq!(ep.media_url.as_deref(), Some("https://blog.example/ep.mp3"));
        assert_eq!(ep.mimetype.as_deref(), Some("audio/mpeg"));
    }

    #[test]
    fn parses_rss_pubdate() {
        let rss = r#"<?xml version="1.0"?>
        <rss version="2.0">
        <channel><title>Test Pod</title><description>A test</description>
        <item>
          <title>Episode 1</title>
          <pubDate>Mon, 18 Mar 2026 10:00:00 +0000</pubDate>
          <enclosure url="http://example.com/ep1.mp3" type="audio/mpeg" length="1234"/>
        </item>
        <item>
          <title>Episode 2</title>
          <pubDate>Sun, 17 Mar 2026 09:00:00 +0000</pubDate>
          <enclosure url="http://example.com/ep2.mp3" type="audio/mpeg" length="5678"/>
        </item>
        </channel></rss>"#;

        let feed = parse_feed(rss).unwrap();
        assert_eq!(feed.title, "Test Pod");
        assert_eq!(feed.episodes.len(), 2);
        assert_eq!(feed.episodes[0].title, "Episode 1");
        assert!(
            feed.episodes[0].released.is_some(),
            "Episode 1 should have released date"
        );
        assert!(
            feed.episodes[1].released.is_some(),
            "Episode 2 should have released date"
        );
        // Episode 1 should be newer
        assert!(feed.episodes[0].released.unwrap() > feed.episodes[1].released.unwrap());
    }

    fn item_feed(item: &str) -> ParsedFeed {
        let rss = format!(
            r#"<?xml version="1.0"?>
        <rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
             xmlns:media="http://search.yahoo.com/mrss/">
        <channel><title>Covers</title><description>d</description>
        <itunes:image href="https://cdn.example/show.jpg"/>
        <item><title>One</title>{item}</item>
        </channel></rss>"#
        );
        parse_feed(&rss).unwrap()
    }

    fn cover(item: &str) -> Option<String> {
        item_feed(item).episodes[0].image_url.clone()
    }

    const ENCLOSURE: &str =
        r#"<enclosure url="https://cdn.example/one.mp3" type="audio/mpeg" length="1"/>"#;
    const MEDIA_CONTENT: &str =
        r#"<media:content url="https://cdn.example/one.mp3" type="audio/mpeg"/>"#;

    #[test]
    fn item_cover_from_itunes_image_or_media_thumbnail() {
        assert_eq!(
            cover(&format!(
                r#"<itunes:title>One</itunes:title>
                   <itunes:image href="https://cdn.example/ep.jpg"/>{ENCLOSURE}"#
            ))
            .as_deref(),
            Some("https://cdn.example/ep.jpg")
        );
        assert_eq!(
            cover(&format!(
                r#"{MEDIA_CONTENT}<media:thumbnail url="https://cdn.example/thumb.jpg"/>"#
            ))
            .as_deref(),
            Some("https://cdn.example/thumb.jpg")
        );
        assert_eq!(cover(ENCLOSURE), None, "no item image, no cover");
    }

    /// feed-rs 3 keeps an item's iTunes media object (and so its
    /// `<itunes:image>`) only when it also has an iTunes title, summary or
    /// another field `MediaObject::is_not_empty` counts, and an item-level
    /// `<media:thumbnail>` only beside a `<media:content>`. Pinned so a
    /// feed-rs upgrade that changes either shows up here.
    #[test]
    fn a_bare_itunes_image_is_dropped_by_feed_rs() {
        let bare = format!(r#"<itunes:image href="https://cdn.example/ep.jpg"/>{ENCLOSURE}"#);
        assert_eq!(cover(&bare), None);
        let thumb_beside_enclosure =
            format!(r#"{ENCLOSURE}<media:thumbnail url="https://cdn.example/t.jpg"/>"#);
        assert_eq!(
            cover(&thumb_beside_enclosure),
            None,
            "needs a media:content"
        );
        let with_summary = format!(
            r#"<itunes:summary>s</itunes:summary>
               <itunes:image href="https://cdn.example/ep.jpg"/>{ENCLOSURE}"#
        );
        assert_eq!(
            cover(&with_summary).as_deref(),
            Some("https://cdn.example/ep.jpg")
        );
    }

    /// feed-rs 3 lists the `<itunes:image>` media object before the
    /// `<media:thumbnail>` one when the item names them in that order.
    #[test]
    fn item_with_both_gets_the_first_in_feed_rs_order() {
        let both = format!(
            r#"<itunes:title>One</itunes:title>
               <itunes:image href="https://cdn.example/itunes.jpg"/>
               <media:thumbnail url="https://cdn.example/mrss.jpg"/>{ENCLOSURE}"#
        );
        assert_eq!(
            cover(&both).as_deref(),
            Some("https://cdn.example/itunes.jpg")
        );
    }

    #[test]
    fn image_media_content_only_without_a_thumbnail() {
        let content = r#"<media:content url="https://cdn.example/one.mp3" type="audio/mpeg"/>
               <media:content url="https://cdn.example/art.png" type="image/png"/>"#;
        let feed = item_feed(content);
        assert_eq!(
            feed.episodes[0].media_url.as_deref(),
            Some("https://cdn.example/one.mp3")
        );
        assert_eq!(
            feed.episodes[0].image_url.as_deref(),
            Some("https://cdn.example/art.png")
        );
        let with_thumb =
            format!(r#"{content}<media:thumbnail url="https://cdn.example/thumb.jpg"/>"#);
        assert_eq!(
            cover(&with_thumb).as_deref(),
            Some("https://cdn.example/thumb.jpg")
        );
    }

    #[test]
    fn non_http_item_images_are_ignored() {
        let item = format!(
            r#"<itunes:title>One</itunes:title>
               <itunes:image href="ftp://cdn.example/ep.jpg"/>
               <media:thumbnail url="data:image/png;base64,AAAA"/>
               <media:thumbnail url="https://cdn.example/ok.jpg"/>{MEDIA_CONTENT}"#
        );
        assert_eq!(cover(&item).as_deref(), Some("https://cdn.example/ok.jpg"));
        let none = format!(
            r#"<itunes:title>One</itunes:title>
               <itunes:image href="file:///etc/x.jpg"/>{ENCLOSURE}"#
        );
        assert_eq!(cover(&none), None);
    }

    #[test]
    fn an_image_only_item_gets_no_cover_from_its_own_media() {
        let feed =
            item_feed(r#"<media:content url="https://cdn.example/only.jpg" type="image/jpeg"/>"#);
        let ep = &feed.episodes[0];
        assert_eq!(
            ep.media_url.as_deref(),
            Some("https://cdn.example/only.jpg")
        );
        assert_eq!(ep.image_url, None);
    }

    /// The real-feed check after a parser change (docs/specs/image-cache.md,
    /// "Parser"): `cargo test -p rpodder-feed -- --ignored megaphone --nocapture`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn megaphone_real_feed() {
        let xml = reqwest::get("https://feeds.megaphone.fm/RCS6570791877")
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let feed = parse_feed(&xml).unwrap();
        let with_media = feed
            .episodes
            .iter()
            .filter(|e| e.media_url.is_some())
            .count();
        let with_cover = feed
            .episodes
            .iter()
            .filter(|e| e.image_url.is_some())
            .count();
        let audio = feed
            .episodes
            .iter()
            .filter(|e| {
                e.mimetype
                    .as_deref()
                    .is_some_and(|m| m.starts_with("audio/"))
            })
            .count();
        println!(
            "episodes={} with_media={with_media} audio={audio} with_image_url={with_cover}",
            feed.episodes.len()
        );
        if let Some(first) = feed.episodes.first() {
            let host = |u: &Option<String>| {
                u.as_deref()
                    .and_then(|u| url::Url::parse(u).ok())
                    .and_then(|u| u.host_str().map(str::to_string))
            };
            println!(
                "first: title={:?} media_host={:?} image_host={:?} logo={}",
                first.title,
                host(&first.media_url),
                host(&first.image_url),
                feed.logo_url.is_some()
            );
        }
        assert!(!feed.episodes.is_empty());
        assert_eq!(
            with_media,
            feed.episodes.len(),
            "every item keeps its enclosure"
        );
    }
}
