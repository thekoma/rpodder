//! S3 object storage for the episode cache: path-style requests
//! (`<endpoint>/<bucket>/<key>`) signed with AWS Signature Version 4 over
//! reqwest, and presigned GET URLs for the browser. No SDK.
//!
//! Errors and logs never carry URLs, object keys or credentials.

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{Method, StatusCode, header};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tracing::warn;

use super::store::Presence;
use crate::features::TestOutcome;
use crate::features::probe::http_outcome;

/// shortcut: presigned URLs last 360 minutes.
pub const PRESIGN_SECONDS: i64 = 6 * 3600;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// A request is tried at most this many times (once more after a 5xx or a
/// network error).
const ATTEMPTS: u32 = 2;
const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";
const SIGNED_HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";
const DEFAULT_REGION: &str = "us-east-1";

/// Connection settings, from `RPODDER_CACHE_S3_*`.
pub struct S3Config {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
}

/// A bucket reached path-style through one endpoint.
pub struct S3Store {
    client: reqwest::Client,
    /// `scheme://host[:port]`.
    origin: String,
    /// `host[:port]`, as the Host header carries it (no default port).
    host: String,
    /// Decoded path segments before the key: the endpoint's own path, then
    /// the bucket.
    prefix: Vec<String>,
    /// `<endpoint>/<bucket>`, for the admin card.
    location: String,
    region: String,
    access_key: String,
    secret_key: String,
}

impl std::fmt::Debug for S3Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Store")
            .field("location", &self.location)
            .finish_non_exhaustive()
    }
}

/// A local file to upload, with the type to store it under.
#[derive(Clone, Copy)]
struct Upload<'a> {
    path: &'a Path,
    mime: &'a str,
}

/// One attempt's outcome: final, or worth one more try.
enum Step<T> {
    Done(anyhow::Result<T>),
    Retry(anyhow::Error),
}

/// Why a request got no response: a network error (worth a retry), or a
/// local one (opening the upload).
enum SendError {
    Network(anyhow::Error),
    Local(anyhow::Error),
}

impl SendError {
    fn step<T>(self) -> Step<T> {
        match self {
            SendError::Network(e) => Step::Retry(e),
            SendError::Local(e) => Step::Done(Err(e)),
        }
    }
}

impl S3Store {
    /// Check the settings and build the client. The endpoint must be an
    /// `http` or `https` URL without credentials, query or fragment.
    pub fn new(cfg: S3Config) -> anyhow::Result<Self> {
        let endpoint = cfg.endpoint.trim();
        let url = reqwest::Url::parse(endpoint).map_err(|_| anyhow!("invalid S3 endpoint"))?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("the S3 endpoint must be an http or https URL");
        }
        if !url.username().is_empty() || url.password().is_some() {
            bail!("the S3 endpoint must not carry credentials");
        }
        if url.query().is_some() || url.fragment().is_some() {
            bail!("the S3 endpoint must not have a query or fragment");
        }
        let host_name = url
            .host_str()
            .ok_or_else(|| anyhow!("the S3 endpoint has no host"))?;
        let host = match url.port() {
            Some(port) => format!("{host_name}:{port}"),
            None => host_name.to_string(),
        };
        let bucket = cfg.bucket.trim();
        if bucket.is_empty() || bucket.contains('/') {
            bail!("invalid S3 bucket name");
        }
        if cfg.access_key.is_empty() || cfg.secret_key.is_empty() {
            bail!("the S3 access key and secret key are required");
        }
        let mut prefix: Vec<String> = url
            .path_segments()
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .map(|s| {
                urlencoding::decode(s)
                    .map(|d| d.into_owned())
                    .unwrap_or_else(|_| s.to_string())
            })
            .collect();
        prefix.push(bucket.to_string());
        let region = match cfg.region.trim() {
            "" => DEFAULT_REGION.to_string(),
            r => r.to_string(),
        };
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .no_gzip()
            .no_brotli()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("S3 client")?;
        Ok(Self {
            client,
            origin: format!("{}://{host}", url.scheme()),
            host,
            prefix,
            location: format!("{}/{bucket}", endpoint.trim_end_matches('/')),
            region,
            access_key: cfg.access_key,
            secret_key: cfg.secret_key,
        })
    }

    /// `<endpoint>/<bucket>`.
    pub fn location(&self) -> String {
        self.location.clone()
    }

    /// PUT the file at `path` under `key`, streamed with its Content-Length.
    pub async fn put_file(&self, key: &str, path: &Path, mime: &str) -> anyhow::Result<()> {
        let upload = Upload { path, mime };
        retry(|| async move {
            let response = match self.send(Method::PUT, key, Some(upload)).await {
                Ok(r) => r,
                Err(e) => return e.step(),
            };
            match response.status() {
                s if s.is_success() => Step::Done(Ok(())),
                s => status_step("PUT", s),
            }
        })
        .await
    }

    /// HEAD `key`: 2xx is `Present`, 404 `Absent`, anything else (after the
    /// retry) `Unknown`.
    pub async fn head(&self, key: &str) -> Presence {
        let status = retry(|| async move {
            match self.send(Method::HEAD, key, None).await {
                Ok(r) if r.status().is_server_error() => status_step("HEAD", r.status()),
                Ok(r) => Step::Done(Ok(r.status())),
                Err(e) => e.step(),
            }
        })
        .await;
        match status {
            Ok(s) if s.is_success() => Presence::Present,
            Ok(StatusCode::NOT_FOUND) => Presence::Absent,
            Ok(s) => {
                warn!(status = s.as_u16(), "cache: S3 HEAD refused");
                Presence::Unknown
            }
            Err(e) => {
                warn!(error = format!("{e:#}"), "cache: S3 HEAD failed");
                Presence::Unknown
            }
        }
    }

    /// DELETE `key`. A missing object (404) is not an error.
    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        retry(|| async move {
            let response = match self.send(Method::DELETE, key, None).await {
                Ok(r) => r,
                Err(e) => return e.step(),
            };
            match response.status() {
                s if s.is_success() || s == StatusCode::NOT_FOUND => Step::Done(Ok(())),
                s => status_step("DELETE", s),
            }
        })
        .await
    }

    /// GET `key` into a new file at `path`. On failure no file is left.
    pub async fn get_to_file(&self, key: &str, path: &Path) -> anyhow::Result<()> {
        let result = retry(|| async move {
            let response = match self.send(Method::GET, key, None).await {
                Ok(r) => r,
                Err(e) => return e.step(),
            };
            let status = response.status();
            if !status.is_success() {
                return status_step("GET", status);
            }
            write_body(response, path).await
        })
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(path).await;
        }
        result
    }

    /// GET `key` into memory: `Ok(None)` on 404, `Err` past `max` bytes or
    /// on any other failure (a 5xx or a broken body is retried once).
    pub async fn get_bytes(&self, key: &str, max: u64) -> anyhow::Result<Option<Vec<u8>>> {
        retry(|| async move {
            let response = match self.send(Method::GET, key, None).await {
                Ok(r) => r,
                Err(e) => return e.step(),
            };
            let status = response.status();
            if status == StatusCode::NOT_FOUND {
                return Step::Done(Ok(None));
            }
            if !status.is_success() {
                return status_step("GET", status);
            }
            match read_capped(response, max).await {
                Step::Done(body) => Step::Done(body.map(Some)),
                Step::Retry(e) => Step::Retry(e),
            }
        })
        .await
    }

    /// A presigned GET of `key`, valid for [`PRESIGN_SECONDS`] from `now`,
    /// signed for the endpoint's host. Returns the URL and its expiry.
    pub fn presign_get(&self, key: &str, now: DateTime<Utc>) -> (String, DateTime<Utc>) {
        let uri = self.canonical_uri(key);
        let (amz_date, date) = sign_dates(now);
        let scope = scope(&date, &self.region);
        let credential = format!("{}/{scope}", self.access_key);
        let expires = PRESIGN_SECONDS.to_string();
        let query = canonical_query(&[
            ("X-Amz-Algorithm", ALGORITHM),
            ("X-Amz-Credential", &credential),
            ("X-Amz-Date", &amz_date),
            ("X-Amz-Expires", &expires),
            ("X-Amz-SignedHeaders", "host"),
        ]);
        let request = canonical_request(
            "GET",
            &uri,
            &query,
            &[("host", &self.host)],
            "host",
            UNSIGNED_PAYLOAD,
        );
        let signature = signature(&self.secret_key, &amz_date, &date, &self.region, &request);
        let url = format!("{}{uri}?{query}&X-Amz-Signature={signature}", self.origin);
        (url, now + chrono::Duration::seconds(PRESIGN_SECONDS))
    }

    /// The Server status Test: write one byte to a temp file in `tmp_dir`,
    /// PUT it under `episodes/.rpodder-probe-<uuid>` (the cache's own
    /// prefix, so a policy scoped to it passes exactly when the cache works)
    /// and DELETE it, once each with no retry, then remove the temp file
    /// whatever happened. The cache needs both PutObject and DeleteObject, so
    /// a refused DELETE is `rejected`.
    pub(crate) async fn probe(&self, tmp_dir: &Path) -> TestOutcome {
        let file = crate::features::probe::temp_file(tmp_dir);
        let key = format!("episodes/.rpodder-probe-{}", uuid::Uuid::now_v7());
        let outcome = self.probe_object(tmp_dir, &file, &key).await;
        let _ = tokio::fs::remove_file(&file).await;
        outcome
    }

    async fn probe_object(&self, tmp_dir: &Path, file: &Path, key: &str) -> TestOutcome {
        let written = async {
            tokio::fs::create_dir_all(tmp_dir).await?;
            tokio::fs::write(file, b"x").await
        };
        if written.await.is_err() {
            return TestOutcome::Rejected;
        }
        let upload = Upload {
            path: file,
            mime: "application/octet-stream",
        };
        // 401/403 are `rejected`, a 5xx `unreachable`, a 3xx (no redirect is
        // followed) or another 4xx `misconfigured`.
        match self.send(Method::PUT, key, Some(upload)).await {
            Ok(r) => {
                if let Some(refused) = http_outcome(r.status(), true) {
                    return refused;
                }
            }
            Err(e) => return probe_send_error(&e),
        }
        match self.send(Method::DELETE, key, None).await {
            Ok(r) if r.status() == StatusCode::NOT_FOUND => TestOutcome::Ok,
            Ok(r) => http_outcome(r.status(), true).unwrap_or(TestOutcome::Ok),
            Err(e) => probe_send_error(&e),
        }
    }

    /// `/<prefix…>/<key…>`, each segment encoded on its own.
    fn canonical_uri(&self, key: &str) -> String {
        let mut uri = String::new();
        for segment in self.prefix.iter().map(String::as_str).chain(key.split('/')) {
            uri.push('/');
            uri.push_str(&uri_encode(segment));
        }
        uri
    }

    /// One signed request. Errors never carry the URL.
    async fn send(
        &self,
        method: Method,
        key: &str,
        upload: Option<Upload<'_>>,
    ) -> Result<reqwest::Response, SendError> {
        let uri = self.canonical_uri(key);
        let (amz_date, date) = sign_dates(Utc::now());
        let request = canonical_request(
            method.as_str(),
            &uri,
            "",
            &[
                ("host", &self.host),
                ("x-amz-content-sha256", UNSIGNED_PAYLOAD),
                ("x-amz-date", &amz_date),
            ],
            SIGNED_HEADERS,
            UNSIGNED_PAYLOAD,
        );
        let signature = signature(&self.secret_key, &amz_date, &date, &self.region, &request);
        let authorization = format!(
            "{ALGORITHM} Credential={}/{}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}",
            self.access_key,
            scope(&date, &self.region)
        );
        let mut builder = self
            .client
            .request(method.clone(), format!("{}{uri}", self.origin))
            .header(header::AUTHORIZATION, authorization)
            .header("x-amz-content-sha256", UNSIGNED_PAYLOAD)
            .header("x-amz-date", amz_date);
        if let Some(upload) = upload {
            let file = match tokio::fs::File::open(upload.path).await {
                Ok(f) => f,
                Err(e) => return Err(SendError::Local(anyhow!(e).context("S3 PUT: open file"))),
            };
            let len = match file.metadata().await {
                Ok(m) => m.len(),
                Err(e) => return Err(SendError::Local(anyhow!(e).context("S3 PUT: read file"))),
            };
            builder = builder
                .header(header::CONTENT_LENGTH, len)
                .header(header::CONTENT_TYPE, upload.mime)
                .body(reqwest::Body::from(file));
        }
        builder
            .send()
            .await
            .map_err(|e| SendError::Network(network_error(method.as_str(), e)))
    }
}

/// Run `once` up to [`ATTEMPTS`] times while it asks for a retry; the last
/// retry's error is the result.
async fn retry<T, Fut>(mut once: impl FnMut() -> Fut) -> anyhow::Result<T>
where
    Fut: Future<Output = Step<T>>,
{
    let mut attempt = 1;
    loop {
        match once().await {
            Step::Done(result) => return result,
            Step::Retry(e) if attempt >= ATTEMPTS => return Err(e),
            Step::Retry(_) => attempt += 1,
        }
    }
}

/// A probe's request without a response: the network is `unreachable`, a
/// local file error `rejected`.
fn probe_send_error(e: &SendError) -> TestOutcome {
    match e {
        SendError::Network(_) => TestOutcome::Unreachable,
        SendError::Local(_) => TestOutcome::Rejected,
    }
}

/// A non-success status: a 5xx is worth a retry, anything else is final.
fn status_step<T>(op: &str, status: StatusCode) -> Step<T> {
    let e = anyhow!("S3 {op}: status {}", status.as_u16());
    if status.is_server_error() {
        Step::Retry(e)
    } else {
        Step::Done(Err(e))
    }
}

fn network_error(op: &str, e: reqwest::Error) -> anyhow::Error {
    anyhow!(e.without_url()).context(format!("S3 {op}: network error"))
}

/// Stream the body into a new file at `path`. A body read error is a
/// `Retry`, a write error is final.
async fn write_body(mut response: reqwest::Response, path: &Path) -> Step<()> {
    let mut file = match tokio::fs::File::create(path).await {
        Ok(f) => f,
        Err(e) => return Step::Done(Err(anyhow!(e).context("S3 GET: create file"))),
    };
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(e) = file.write_all(&chunk).await {
                    return Step::Done(Err(anyhow!(e).context("S3 GET: write file")));
                }
            }
            Ok(None) => break,
            Err(e) => return Step::Retry(network_error("GET", e)),
        }
    }
    match file.flush().await {
        Ok(()) => Step::Done(Ok(())),
        Err(e) => Step::Done(Err(anyhow!(e).context("S3 GET: write file"))),
    }
}

/// Read the body into memory, failing past `max` bytes. A body read error
/// is a `Retry`.
async fn read_capped(mut response: reqwest::Response, max: u64) -> Step<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > max) {
        return Step::Done(Err(anyhow!("S3 GET: object larger than {max} bytes")));
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if (body.len() + chunk.len()) as u64 > max {
                    return Step::Done(Err(anyhow!("S3 GET: object larger than {max} bytes")));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Step::Done(Ok(body)),
            Err(e) => return Step::Retry(network_error("GET", e)),
        }
    }
}

/// `(YYYYMMDDTHHMMSSZ, YYYYMMDD)`.
fn sign_dates(now: DateTime<Utc>) -> (String, String) {
    (
        now.format("%Y%m%dT%H%M%SZ").to_string(),
        now.format("%Y%m%d").to_string(),
    )
}

fn scope(date: &str, region: &str) -> String {
    format!("{date}/{region}/s3/aws4_request")
}

/// RFC 3986 encoding as SigV4 wants it: unreserved characters kept, every
/// other byte as `%XX` (uppercase).
fn uri_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Names and values encoded, sorted by name (then value), joined with `&`.
fn canonical_query(params: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (uri_encode(k), uri_encode(v)))
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// `headers` are lowercase names, already sorted.
fn canonical_request(
    method: &str,
    uri: &str,
    query: &str,
    headers: &[(&str, &str)],
    signed_headers: &str,
    payload_hash: &str,
) -> String {
    let canonical_headers: String = headers
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect();
    format!("{method}\n{uri}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}")
}

/// The hex signature of `canonical_request`.
fn signature(
    secret: &str,
    amz_date: &str,
    date: &str,
    region: &str,
    canonical_request: &str,
) -> String {
    let string_to_sign = format!(
        "{ALGORITHM}\n{amz_date}\n{}\n{}",
        scope(date, region),
        hex(&Sha256::digest(canonical_request.as_bytes()))
    );
    let key = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let key = hmac_sha256(&key, region.as_bytes());
    let key = hmac_sha256(&key, b"s3");
    let key = hmac_sha256(&key, b"aws4_request");
    hex(&hmac_sha256(&key, string_to_sign.as_bytes()))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Also the S3 stub of the Server status tests (`tests/features.rs`) and of
/// the cache download tests (`tests/episode_cache.rs`).
#[cfg(test)]
pub(crate) mod tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::{DefaultBodyLimit, State};
    use axum::http::{HeaderMap, Uri};
    use axum::response::{IntoResponse, Response};
    use chrono::TimeZone;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    pub(crate) const AK: &str = "AKIDFAKETEST0001";
    pub(crate) const SK: &str = "fake/Secret+Key=0001";
    pub(crate) const REGION: &str = "eu-south-1";
    pub(crate) const BUCKET: &str = "cache-test";

    /// SigV4 written again from the AWS documentation (and the presign.py
    /// that was checked against rustfs), sharing no code with the module.
    mod indep {
        use hmac::{Hmac, KeyInit, Mac};
        use sha2::{Digest, Sha256};

        fn mac(key: &[u8], msg: &str) -> Vec<u8> {
            let mut m = Hmac::<Sha256>::new_from_slice(key).unwrap();
            m.update(msg.as_bytes());
            m.finalize().into_bytes().to_vec()
        }

        fn to_hex(bytes: &[u8]) -> String {
            let mut s = String::new();
            for b in bytes {
                s += &format!("{b:02x}");
            }
            s
        }

        pub fn sha256_hex(s: &str) -> String {
            to_hex(&Sha256::digest(s.as_bytes()))
        }

        /// Python's `urllib.parse.quote(s, safe=safe)`.
        pub fn quote(s: &str, safe: &str) -> String {
            let mut out = String::new();
            for &b in s.as_bytes() {
                let c = b as char;
                if c.is_ascii_alphanumeric() || "_.-~".contains(c) || safe.contains(c) {
                    out.push(c);
                } else {
                    out += &format!("%{b:02X}");
                }
            }
            out
        }

        pub fn sign(sk: &str, date: &str, region: &str, string_to_sign: &str) -> String {
            let k = mac(format!("AWS4{sk}").as_bytes(), date);
            let k = mac(&k, region);
            let k = mac(&k, "s3");
            let k = mac(&k, "aws4_request");
            to_hex(&mac(&k, string_to_sign))
        }

        pub fn string_to_sign(amz_date: &str, scope: &str, canonical: &str) -> String {
            ["AWS4-HMAC-SHA256", amz_date, scope, &sha256_hex(canonical)].join("\n")
        }

        /// presign.py, with the date given.
        #[allow(clippy::too_many_arguments)]
        pub fn presign(
            scheme: &str,
            host: &str,
            bucket: &str,
            key: &str,
            expires: i64,
            ak: &str,
            sk: &str,
            region: &str,
            amz_date: &str,
        ) -> String {
            let date = &amz_date[..8];
            let scope = format!("{date}/{region}/s3/aws4_request");
            let path = format!("/{bucket}/{}", quote(key, "/~"));
            let mut query = [
                ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_string()),
                ("X-Amz-Credential", format!("{ak}/{scope}")),
                ("X-Amz-Date", amz_date.to_string()),
                ("X-Amz-Expires", expires.to_string()),
                ("X-Amz-SignedHeaders", "host".to_string()),
            ];
            query.sort();
            let canonical_query = query
                .iter()
                .map(|(k, v)| format!("{}={}", quote(k, "~"), quote(v, "~")))
                .collect::<Vec<_>>()
                .join("&");
            let canonical = [
                "GET",
                &path,
                &canonical_query,
                &format!("host:{host}\n"),
                "host",
                "UNSIGNED-PAYLOAD",
            ]
            .join("\n");
            let signature = sign(
                sk,
                date,
                region,
                &string_to_sign(amz_date, &scope, &canonical),
            );
            format!("{scheme}://{host}{path}?{canonical_query}&X-Amz-Signature={signature}")
        }
    }

    /// An in-memory S3 that checks every signature with [`indep`].
    #[derive(Clone, Default)]
    pub(crate) struct Fake(Arc<Mutex<FakeState>>);

    #[derive(Default)]
    pub(crate) struct FakeState {
        /// Path → (body, content type).
        pub(crate) objects: HashMap<String, (Vec<u8>, String)>,
        pub(crate) seen: Vec<(Method, String)>,
        /// Statuses answered to the next requests, before any check.
        pub(crate) fail: VecDeque<u16>,
        pub(crate) bad_auth: usize,
    }

    impl Fake {
        pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
            self.0.lock().unwrap()
        }

        pub(crate) fn fail_next(&self, codes: &[u16]) {
            self.state().fail.extend(codes);
        }

        pub(crate) fn count(&self, method: Method) -> usize {
            self.state()
                .seen
                .iter()
                .filter(|(m, _)| *m == method)
                .count()
        }
    }

    fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }

    /// Header auth: Authorization over host, x-amz-content-sha256, x-amz-date.
    fn verify_header(method: &Method, uri: &Uri, headers: &HeaderMap) -> bool {
        let Some(auth) = header(headers, "authorization").strip_prefix("AWS4-HMAC-SHA256 ") else {
            return false;
        };
        let fields: HashMap<&str, &str> =
            auth.split(", ").filter_map(|f| f.split_once('=')).collect();
        let amz_date = header(headers, "x-amz-date");
        let scope = format!(
            "{}/{REGION}/s3/aws4_request",
            amz_date.get(..8).unwrap_or("")
        );
        if fields.get("Credential") != Some(&format!("{AK}/{scope}").as_str())
            || fields.get("SignedHeaders") != Some(&"host;x-amz-content-sha256;x-amz-date")
            || header(headers, "x-amz-content-sha256") != "UNSIGNED-PAYLOAD"
        {
            return false;
        }
        let canonical = format!(
            "{}\n{}\n\nhost:{}\nx-amz-content-sha256:UNSIGNED-PAYLOAD\nx-amz-date:{amz_date}\n\n\
             host;x-amz-content-sha256;x-amz-date\nUNSIGNED-PAYLOAD",
            method.as_str(),
            uri.path(),
            header(headers, "host"),
        );
        let expected = indep::sign(
            SK,
            &amz_date[..8],
            REGION,
            &indep::string_to_sign(amz_date, &scope, &canonical),
        );
        fields.get("Signature") == Some(&expected.as_str())
    }

    /// Query auth (presigned GET), including the expiry.
    fn verify_query(method: &Method, uri: &Uri, query: &str, headers: &HeaderMap) -> bool {
        let mut signature = None;
        let mut rest = Vec::new();
        for pair in query.split('&') {
            match pair.strip_prefix("X-Amz-Signature=") {
                Some(s) => signature = Some(s.to_string()),
                None => rest.push(pair),
            }
        }
        rest.sort();
        let params: HashMap<&str, String> = rest
            .iter()
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k, urlencoding::decode(v).unwrap().into_owned()))
            .collect();
        let (Some(signature), Some(amz_date), Some(expires)) = (
            signature,
            params.get("X-Amz-Date"),
            params.get("X-Amz-Expires"),
        ) else {
            return false;
        };
        let signed_at = chrono::NaiveDateTime::parse_from_str(amz_date, "%Y%m%dT%H%M%SZ")
            .unwrap()
            .and_utc();
        let expires: i64 = expires.parse().unwrap();
        if Utc::now() > signed_at + chrono::Duration::seconds(expires) {
            return false;
        }
        let scope = format!("{}/{REGION}/s3/aws4_request", &amz_date[..8]);
        if params.get("X-Amz-Credential") != Some(&format!("{AK}/{scope}"))
            || params.get("X-Amz-SignedHeaders").map(String::as_str) != Some("host")
        {
            return false;
        }
        let canonical = format!(
            "{}\n{}\n{}\nhost:{}\n\nhost\nUNSIGNED-PAYLOAD",
            method.as_str(),
            uri.path(),
            rest.join("&"),
            header(headers, "host"),
        );
        let expected = indep::sign(
            SK,
            &amz_date[..8],
            REGION,
            &indep::string_to_sign(amz_date, &scope, &canonical),
        );
        signature == expected
    }

    async fn fake_s3(
        State(fake): State<Fake>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let mut st = fake.state();
        st.seen.push((method.clone(), uri.path().to_string()));
        if let Some(code) = st.fail.pop_front() {
            return StatusCode::from_u16(code).unwrap().into_response();
        }
        let authorized = match uri.query() {
            Some(q) => verify_query(&method, &uri, q, &headers),
            None => verify_header(&method, &uri, &headers),
        };
        if !authorized {
            st.bad_auth += 1;
            return StatusCode::FORBIDDEN.into_response();
        }
        let path = uri.path().to_string();
        match method {
            Method::PUT => {
                let declared: Option<usize> = header(&headers, "content-length").parse().ok();
                if declared != Some(body.len()) {
                    return StatusCode::LENGTH_REQUIRED.into_response();
                }
                let mime = header(&headers, "content-type").to_string();
                st.objects.insert(path, (body.to_vec(), mime));
                StatusCode::OK.into_response()
            }
            Method::HEAD if st.objects.contains_key(&path) => StatusCode::OK.into_response(),
            Method::GET => match st.objects.get(&path) {
                Some((bytes, _)) => bytes.clone().into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
            Method::DELETE => match st.objects.remove(&path) {
                Some(_) => StatusCode::NO_CONTENT.into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    pub(crate) async fn start_fake() -> (String, Fake) {
        let fake = Fake::default();
        let app = Router::new()
            .fallback(fake_s3)
            .with_state(fake.clone())
            .layer(DefaultBodyLimit::disable());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, fake)
    }

    fn config(endpoint: &str) -> S3Config {
        S3Config {
            endpoint: endpoint.into(),
            bucket: BUCKET.into(),
            region: REGION.into(),
            access_key: AK.into(),
            secret_key: SK.into(),
        }
    }

    fn store(endpoint: &str) -> S3Store {
        S3Store::new(config(endpoint)).unwrap()
    }

    /// A temp dir under the system one, removed on drop.
    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("rpodder-s3-{}", uuid::Uuid::now_v7()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn audio(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// Nothing secret or locating in an error.
    fn assert_clean(e: &anyhow::Error, base: &str, key: &str) {
        let text = format!("{e:#} {e:?}");
        for secret in [AK, SK, base, key, "127.0.0.1"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    const KEY: &str = "episodes/0190a0b2-7c3e-7000-8000-000000000001.mp3";

    #[tokio::test]
    async fn s3_put_head_get_delete() {
        let (base, fake) = start_fake().await;
        let s3 = store(&base);
        let dir = TestDir::new();
        let body = audio(300_000);
        let src = dir.file("upload", &body);

        assert_eq!(s3.head(KEY).await, Presence::Absent);
        s3.put_file(KEY, &src, "audio/mpeg").await.unwrap();
        assert!(src.exists(), "the upload source is left in place");
        {
            let st = fake.state();
            let (stored, mime) = &st.objects[&format!("/{BUCKET}/{KEY}")];
            assert_eq!(stored, &body);
            assert_eq!(mime, "audio/mpeg");
        }
        assert_eq!(s3.head(KEY).await, Presence::Present);

        let out = dir.0.join("download");
        s3.get_to_file(KEY, &out).await.unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), body);

        let missing = "episodes/missing.mp3";
        let lost = dir.0.join("lost");
        let err = s3.get_to_file(missing, &lost).await.unwrap_err();
        assert!(!lost.exists(), "no file left after a failed GET");
        assert_clean(&err, &base, missing);

        s3.delete(KEY).await.expect("204");
        assert_eq!(s3.head(KEY).await, Presence::Absent);
        s3.delete(KEY).await.expect("404 is Ok");
        assert_eq!(fake.state().bad_auth, 0, "every request verified");
    }

    #[tokio::test]
    async fn s3_get_bytes_reads_caps_and_misses() {
        let (base, fake) = start_fake().await;
        let s3 = store(&base);
        let dir = TestDir::new();
        let key = "images/abc-600.jpg";
        let body = audio(5_000);
        s3.put_file(key, &dir.file("upload", &body), "image/jpeg")
            .await
            .unwrap();

        assert_eq!(s3.get_bytes(key, 5_000).await.unwrap(), Some(body));
        let err = s3.get_bytes(key, 4_999).await.unwrap_err();
        assert_clean(&err, &base, key);
        assert_eq!(
            s3.get_bytes("images/missing-600.jpg", 10).await.unwrap(),
            None
        );

        fake.fail_next(&[503]);
        assert!(s3.get_bytes(key, 5_000).await.unwrap().is_some(), "retried");
        fake.fail_next(&[403]);
        assert!(s3.get_bytes(key, 5_000).await.is_err());
        assert_eq!(fake.state().bad_auth, 0);
    }

    #[tokio::test]
    async fn s3_retries_once_after_a_5xx() {
        let (base, fake) = start_fake().await;
        let s3 = store(&base);
        let dir = TestDir::new();
        let body = audio(200_000);
        let src = dir.file("upload", &body);

        fake.fail_next(&[500]);
        s3.put_file(KEY, &src, "audio/mpeg").await.unwrap();
        assert_eq!(fake.count(Method::PUT), 2);
        assert_eq!(
            fake.state().objects[&format!("/{BUCKET}/{KEY}")].0,
            body,
            "the file is reopened for the retry"
        );

        fake.fail_next(&[503]);
        let out = dir.0.join("download");
        s3.get_to_file(KEY, &out).await.unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), body);
        assert_eq!(fake.count(Method::GET), 2);

        fake.fail_next(&[500, 500]);
        assert_eq!(s3.head(KEY).await, Presence::Unknown);
        assert_eq!(fake.count(Method::HEAD), 2);

        fake.fail_next(&[403]);
        assert_eq!(s3.head(KEY).await, Presence::Unknown, "no retry on 403");
        assert_eq!(fake.count(Method::HEAD), 3);

        fake.fail_next(&[500, 500]);
        let err = s3.delete(KEY).await.unwrap_err();
        assert_eq!(fake.count(Method::DELETE), 2);
        assert!(format!("{err:#}").contains("500"), "{err:#}");
        assert_clean(&err, &base, KEY);

        fake.fail_next(&[500, 500]);
        let err = s3.put_file(KEY, &src, "audio/mpeg").await.unwrap_err();
        assert_clean(&err, &base, KEY);
        assert_eq!(fake.count(Method::PUT), 4);

        let err = s3
            .put_file(KEY, &dir.0.join("missing"), "audio/mpeg")
            .await
            .unwrap_err();
        assert_clean(&err, &base, KEY);
        assert_eq!(fake.count(Method::PUT), 4, "a local error is not retried");
        assert_eq!(fake.state().bad_auth, 0);
    }

    #[tokio::test]
    async fn s3_retries_once_after_a_network_error() {
        // First connection: dropped after the request head. Second: 200.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for n in 0.. {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                if n > 0 {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                        .await;
                }
            }
        });
        assert_eq!(store(&base).head(KEY).await, Presence::Present);

        // Nothing listens: both attempts fail.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let s3 = store(&base);
        assert_eq!(s3.head(KEY).await, Presence::Unknown);
        let err = s3.delete(KEY).await.unwrap_err();
        assert_clean(&err, &base, KEY);
    }

    #[tokio::test]
    async fn s3_probe_puts_and_deletes_once() {
        let (base, fake) = start_fake().await;
        let s3 = store(&base);
        let dir = TestDir::new();
        let tmp = dir.0.join("tmp");

        assert_eq!(s3.probe(&tmp).await, TestOutcome::Ok);
        assert_eq!(fake.count(Method::PUT), 1);
        assert_eq!(fake.count(Method::DELETE), 1);
        {
            let st = fake.state();
            assert!(st.objects.is_empty(), "the probe object is deleted");
            let (_, path) = &st.seen[0];
            assert!(
                path.starts_with(&format!("/{BUCKET}/episodes/.rpodder-probe-")),
                "{path}"
            );
            assert_eq!(st.bad_auth, 0);
        }
        let left = std::fs::read_dir(&tmp).unwrap().count();
        assert_eq!(left, 0, "the temp file is removed");

        // A refused PUT removes the temp file too. The status branches are
        // covered through the Test endpoint in tests/features.rs (12c).
        fake.fail_next(&[403]);
        assert_eq!(s3.probe(&tmp).await, TestOutcome::Rejected);
        assert_eq!(fake.count(Method::PUT), 2, "no retry");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);

        // A temp dir that cannot be created: rejected, with no request.
        let blocked = dir.file("blocked", b"a file, not a directory");
        let seen = fake.state().seen.len();
        assert_eq!(s3.probe(&blocked.join("tmp")).await, TestOutcome::Rejected);
        assert_eq!(fake.state().seen.len(), seen);

        // Nothing listens.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gone = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        assert_eq!(store(&gone).probe(&tmp).await, TestOutcome::Unreachable);
    }

    #[tokio::test]
    async fn s3_presigned_url_matches_an_independent_signature() {
        let now = Utc.with_ymd_and_hms(2026, 12, 2, 10, 20, 30).unwrap();
        let s3 = store("https://s3.example.test:8443");
        let (url, expires_at) = s3.presign_get(KEY, now);
        assert_eq!(expires_at, now + chrono::Duration::hours(6));

        let parsed = reqwest::Url::parse(&url).unwrap();
        assert_eq!(parsed.host_str(), Some("s3.example.test"));
        assert_eq!(parsed.port(), Some(8443));
        assert_eq!(parsed.path(), format!("/{BUCKET}/{KEY}"));
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        assert_eq!(params["X-Amz-Algorithm"], "AWS4-HMAC-SHA256");
        assert_eq!(
            params["X-Amz-Credential"],
            format!("{AK}/20261202/{REGION}/s3/aws4_request")
        );
        assert_eq!(params["X-Amz-Date"], "20261202T102030Z");
        assert_eq!(params["X-Amz-Expires"], "21600");
        assert_eq!(params["X-Amz-SignedHeaders"], "host");
        let signature = &params["X-Amz-Signature"];
        assert_eq!(signature.len(), 64);
        assert!(signature.bytes().all(|b| b.is_ascii_hexdigit()));

        let expected = indep::presign(
            "https",
            "s3.example.test:8443",
            BUCKET,
            KEY,
            21600,
            AK,
            SK,
            REGION,
            "20261202T102030Z",
        );
        assert_eq!(url, expected);

        // A default port is not part of the signed host; odd key characters
        // are encoded as presign.py encodes them.
        let s3 = store("https://s3.example.test:443/");
        let odd = "episodes/a b+c~d.mp3";
        let (url, _) = s3.presign_get(odd, now);
        let expected = indep::presign(
            "https",
            "s3.example.test",
            BUCKET,
            odd,
            21600,
            AK,
            SK,
            REGION,
            "20261202T102030Z",
        );
        assert_eq!(url, expected);
    }

    #[tokio::test]
    async fn s3_presigned_url_is_accepted() {
        let (base, fake) = start_fake().await;
        let s3 = store(&base);
        let dir = TestDir::new();
        s3.put_file(KEY, &dir.file("upload", b"0123456789"), "audio/mpeg")
            .await
            .unwrap();

        let (url, _) = s3.presign_get(KEY, Utc::now());
        let response = reqwest::get(&url).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(&response.bytes().await.unwrap()[..], b"0123456789");

        // Expired, and tampered: refused.
        let (old, _) = s3.presign_get(KEY, Utc::now() - chrono::Duration::hours(7));
        assert_eq!(reqwest::get(&old).await.unwrap().status(), 403);
        let tampered = url.replace("X-Amz-Expires=21600", "X-Amz-Expires=99999");
        assert_eq!(reqwest::get(&tampered).await.unwrap().status(), 403);
        assert_eq!(fake.state().bad_auth, 2);
    }

    #[test]
    fn sigv4_matches_the_aws_presign_example() {
        // docs.aws.amazon.com/AmazonS3/latest/API/sigv4-query-string-auth.html
        let query = canonical_query(&[
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256"),
            (
                "X-Amz-Credential",
                "AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request",
            ),
            ("X-Amz-Date", "20130524T000000Z"),
            ("X-Amz-Expires", "86400"),
            ("X-Amz-SignedHeaders", "host"),
        ]);
        let request = canonical_request(
            "GET",
            "/test.txt",
            &query,
            &[("host", "examplebucket.s3.amazonaws.com")],
            "host",
            UNSIGNED_PAYLOAD,
        );
        assert_eq!(
            signature(
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                "20130524T000000Z",
                "20130524",
                "us-east-1",
                &request
            ),
            "aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );
    }

    #[test]
    fn sigv4_matches_the_aws_header_example() {
        // docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let request = canonical_request(
            "GET",
            "/test.txt",
            "",
            &[
                ("host", "examplebucket.s3.amazonaws.com"),
                ("range", "bytes=0-9"),
                ("x-amz-content-sha256", empty),
                ("x-amz-date", "20130524T000000Z"),
            ],
            "host;range;x-amz-content-sha256;x-amz-date",
            empty,
        );
        assert_eq!(
            hex(&Sha256::digest(request.as_bytes())),
            "7344ae5b7ee6c3e7e6b0fe0640412a37625d1fbfff95c48bbb2dc43964946972"
        );
        assert_eq!(
            signature(
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                "20130524T000000Z",
                "20130524",
                "us-east-1",
                &request
            ),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn uri_encoding_is_per_segment() {
        assert_eq!(uri_encode("aZ09-._~"), "aZ09-._~");
        assert_eq!(uri_encode("a b/+é"), "a%20b%2F%2B%C3%A9");
        let s3 = store("http://minio.local:9000/s3/");
        assert_eq!(
            s3.canonical_uri("episodes/a b.mp3"),
            "/s3/cache-test/episodes/a%20b.mp3"
        );
        assert_eq!(s3.location(), "http://minio.local:9000/s3/cache-test");
        assert_eq!(s3.host, "minio.local:9000");
        assert_eq!(
            canonical_query(&[("b", "2"), ("a", "x/y"), ("a", "1")]),
            "a=1&a=x%2Fy&b=2"
        );
    }

    #[test]
    fn settings_are_checked() {
        let bad = |f: &dyn Fn(&mut S3Config)| {
            let mut cfg = config("https://s3.example.test");
            f(&mut cfg);
            let err = S3Store::new(cfg).unwrap_err();
            let text = format!("{err:#}");
            assert!(!text.contains(SK) && !text.contains("hunter2"), "{text}");
        };
        bad(&|c| c.endpoint = "not a url".into());
        bad(&|c| c.endpoint = "ftp://s3.example.test".into());
        bad(&|c| c.endpoint = "https://user:hunter2@s3.example.test".into());
        bad(&|c| c.endpoint = "https://s3.example.test/?x=1".into());
        bad(&|c| c.bucket = String::new());
        bad(&|c| c.bucket = "a/b".into());
        bad(&|c| c.access_key = String::new());
        bad(&|c| c.secret_key = String::new());

        let mut cfg = config("https://s3.example.test");
        cfg.region = " ".into();
        let s3 = S3Store::new(cfg).unwrap();
        assert_eq!(s3.region, "us-east-1");
        let debug = format!("{s3:?}");
        assert!(!debug.contains(SK) && !debug.contains(AK), "{debug}");
    }
}
