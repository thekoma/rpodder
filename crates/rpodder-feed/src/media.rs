//! Media (enclosure) downloads, for audio analysis and other byte relays.
//!
//! Unlike [`crate::FeedFetcher`], a [`MediaFetcher`] streams: it returns the
//! response as soon as the headers arrive and leaves reading the body to the
//! caller. It has no total timeout (an hour of audio on a slow link takes a
//! while), only connect and per-read timeouts, and it never decompresses, so
//! the bytes counted are the bytes on the wire. The same SSRF rules as feed
//! fetches apply: the first URL, every redirect hop and every DNS answer must
//! be public unless private addresses are allowed.

use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, header};

use crate::fetcher::{
    FetchError, PublicResolver, check_target, check_url, private_addresses_allowed,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;

/// The marker the resolver puts in its error for a host with no public address.
const NO_PUBLIC_ADDRESS: &str = "has no public address";

/// User-Agent of the audio-analysis bot. It names no user or instance, and
/// points publishers at the page that explains how to opt out.
pub fn analysis_user_agent() -> String {
    concat!(
        "rpodder-skipbot/",
        env!("CARGO_PKG_VERSION"),
        " (+https://github.com/thekoma/rpodder/blob/main/docs/bot.md)"
    )
    .to_string()
}

/// User-Agent of downloads made for a listener (the episode cache): the same
/// one as feed fetches, since a person asked to play the episode.
pub fn listener_user_agent() -> String {
    concat!(
        "rpodder/",
        env!("CARGO_PKG_VERSION"),
        " (+https://github.com/thekoma/rpodder)"
    )
    .to_string()
}

/// Streaming GET of media files with the SSRF checks of feed fetches.
#[derive(Clone)]
pub struct MediaFetcher {
    client: Client,
    allow_private: bool,
}

impl MediaFetcher {
    /// A fetcher that follows the global [`crate::allow_private_addresses`]
    /// setting, like [`crate::FeedFetcher`].
    pub fn new(user_agent: &str) -> Self {
        Self::with_private(user_agent, private_addresses_allowed())
    }

    /// A fetcher that may (or may not) reach non-public addresses, whatever
    /// the global setting.
    pub fn with_private(user_agent: &str, allow_private: bool) -> Self {
        let redirect = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            match check_target(attempt.url(), allow_private) {
                Ok(()) => attempt.follow(),
                Err(e) => attempt.error(e),
            }
        });
        let mut builder = Client::builder()
            .user_agent(user_agent)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .no_gzip()
            .no_brotli()
            .redirect(redirect);
        if !allow_private {
            // A proxy would resolve host names itself, past the resolver.
            builder = builder.no_proxy().dns_resolver(Arc::new(PublicResolver));
        }
        Self {
            client: builder.build().expect("failed to build HTTP client"),
            allow_private,
        }
    }

    /// GET `url` and return the response once its status is 2xx, with the
    /// body unread. A target that is not allowed is `Forbidden`, a non-2xx
    /// status is `Status`, and other failures are `Http` (without the URL).
    pub async fn get(&self, url: &str) -> Result<reqwest::Response, FetchError> {
        check_url(url, self.allow_private)?;
        self.send_checked(url).await
    }

    /// The final URL `url` leads to: the first-URL check, then a `HEAD`
    /// through the same client (same per-hop checks and redirect limit). A 2xx
    /// gives the URL the response came from, any other status is `Status`.
    /// There is no ranged-GET fallback: a host that refuses `HEAD` is `Status`.
    pub async fn resolve(&self, url: &str) -> Result<String, FetchError> {
        check_url(url, self.allow_private)?;
        let response = self
            .client
            .head(url)
            .send()
            .await
            .map_err(classify_send_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
        }
        Ok(response.url().to_string())
    }

    /// [`Self::get`] after the first-URL check.
    async fn send_checked(&self, url: &str) -> Result<reqwest::Response, FetchError> {
        let response = self
            .client
            .get(url)
            .header(header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(classify_send_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
        }
        Ok(response)
    }
}

/// A refused redirect hop or a host name with no public address is
/// `Forbidden`; anything else is `Http`, stripped of its URL so it can be
/// logged.
fn classify_send_error(e: reqwest::Error) -> FetchError {
    let mut source = std::error::Error::source(&e);
    while let Some(err) = source {
        let refused = matches!(
            err.downcast_ref::<FetchError>(),
            Some(FetchError::Forbidden(_))
        );
        if refused || err.to_string().contains(NO_PUBLIC_ADDRESS) {
            return FetchError::Forbidden("non-public address".into());
        }
        source = err.source();
    }
    FetchError::Http(e.without_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    /// gzip("hello"): a client that decompressed would return 5 bytes.
    const GZIP_BODY: &[u8] = &[
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xcb, 0x48, 0xcd, 0xc9, 0xc9,
        0x07, 0x00, 0x86, 0xa6, 0x10, 0x36, 0x05, 0x00, 0x00, 0x00,
    ];

    /// Read one request head (up to the blank line).
    async fn read_head(sock: &mut tokio::net::TcpStream) -> String {
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            match sock.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => head.extend_from_slice(&buf[..n]),
            }
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    /// Serve one response (`head` + `body`) and return its URL and the
    /// request head received.
    async fn serve_once(head: String, body: Vec<u8>) -> (String, oneshot::Receiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let request = read_head(&mut sock).await;
            let _ = tx.send(request);
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock.write_all(&body).await;
        });
        (format!("http://{addr}/episode.mp3"), rx)
    }

    fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }

    #[tokio::test]
    async fn media_get_sends_identity_and_ua() {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: audio/mpeg\r\ncontent-encoding: gzip\r\n\
             content-length: {}\r\n\r\n",
            GZIP_BODY.len()
        );
        let (url, request) = serve_once(head, GZIP_BODY.to_vec()).await;
        let fetcher = MediaFetcher::with_private(&analysis_user_agent(), true);

        let response = fetcher.get(&url).await.expect("served");
        let body = response.bytes().await.expect("body");
        assert_eq!(&body[..], GZIP_BODY, "the body must not be decompressed");

        let request = request.await.unwrap();
        assert_eq!(
            header_value(&request, "accept-encoding"),
            Some("identity"),
            "{request}"
        );
        let ua = header_value(&request, "user-agent").unwrap_or_default();
        assert!(ua.starts_with("rpodder-skipbot/"), "{ua}");
        assert!(ua.contains("docs/bot.md"), "{ua}");
    }

    #[test]
    fn listener_ua_names_the_project() {
        let ua = listener_user_agent();
        assert_eq!(
            ua,
            format!(
                "rpodder/{} (+https://github.com/thekoma/rpodder)",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert!(!ua.contains("skipbot"), "{ua}");
    }

    /// Serve a 302 to `location` and return its URL.
    async fn redirect_to(location: &str) -> String {
        let head =
            format!("HTTP/1.1 302 Found\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n");
        serve_once(head, Vec::new()).await.0
    }

    #[tokio::test]
    async fn media_redirect_to_private_is_forbidden() {
        let strict = MediaFetcher::with_private("test", false);

        // IP-literal targets are refused before any request.
        for url in [
            "http://127.0.0.1:1/a.mp3",
            "http://[::1]:1/a.mp3",
            "http://10.0.0.1/a.mp3",
            "http://169.254.169.254/latest/meta-data/",
            "file:///etc/passwd",
        ] {
            let result = strict.get(url).await;
            assert!(matches!(result, Err(FetchError::Forbidden(_))), "{url}");
        }

        // A redirect hop to a private address: the loopback redirector is
        // reached directly (as a public host would pass the first check).
        for target in ["http://127.0.0.1:1/a.mp3", "http://10.255.255.1/a.mp3"] {
            let result = strict.send_checked(&redirect_to(target).await).await;
            assert!(
                matches!(result, Err(FetchError::Forbidden(_))),
                "{target}: {:?}",
                result.err()
            );
        }

        // A host name that resolves only to loopback.
        let result = strict.get("http://localhost:1/a.mp3").await;
        assert!(
            matches!(result, Err(FetchError::Forbidden(_))),
            "{:?}",
            result.err()
        );

        // Allowed when private targets are allowed.
        let open = MediaFetcher::with_private("test", true);
        let (target, _) = serve_once(
            "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n".into(),
            b"ok".to_vec(),
        )
        .await;
        assert!(open.get(&redirect_to(&target).await).await.is_ok());
    }

    #[tokio::test]
    async fn media_non_2xx_is_status() {
        let fetcher = MediaFetcher::with_private("test", true);
        for code in [404u16, 503] {
            let head = format!("HTTP/1.1 {code} Nope\r\ncontent-length: 0\r\n\r\n");
            let (url, _) = serve_once(head, Vec::new()).await;
            let result = fetcher.get(&url).await;
            assert!(
                matches!(result, Err(FetchError::Status(c)) if c == code),
                "{code}: {:?}",
                result.err()
            );
        }
    }

    /// Serve `n` requests on one listener: the first is a 302 to `/final.mp3`,
    /// the others answer 200 (or `last_status`). Returns the base address and the
    /// request lines received.
    async fn serve_redirect_then(
        last_status: u16,
    ) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let tx = tx.clone();
                tokio::spawn(async move {
                    let request = read_head(&mut sock).await;
                    let line = request.lines().next().unwrap_or_default().to_string();
                    let head = if line.contains("/start.mp3") {
                        "HTTP/1.1 302 Found\r\nlocation: /final.mp3\r\ncontent-length: 0\r\n\r\n"
                            .to_string()
                    } else {
                        format!("HTTP/1.1 {last_status} X\r\ncontent-length: 0\r\n\r\n")
                    };
                    let _ = tx.send(line);
                    let _ = sock.write_all(head.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn media_resolve_returns_the_final_url() {
        let fetcher = MediaFetcher::with_private("test", true);
        let (base, mut seen) = serve_redirect_then(200).await;
        let url = fetcher
            .resolve(&format!("{base}/start.mp3"))
            .await
            .expect("resolved");
        assert_eq!(url, format!("{base}/final.mp3"));
        assert!(seen.recv().await.unwrap().starts_with("HEAD /start.mp3"));
        assert!(seen.recv().await.unwrap().starts_with("HEAD /final.mp3"));

        let (base, _) = serve_redirect_then(405).await;
        let result = fetcher.resolve(&format!("{base}/start.mp3")).await;
        assert!(
            matches!(result, Err(FetchError::Status(405))),
            "{:?}",
            result.err()
        );

        let strict = MediaFetcher::with_private("test", false);
        let result = strict.resolve("http://127.0.0.1:1/a.mp3").await;
        assert!(matches!(result, Err(FetchError::Forbidden(_))));
    }
}
