//! Listening stats (docs/specs/player-phase-d.md): play actions grouped into
//! listening stretches and the web player's skip counters, summarised per
//! period for `GET /api/2/me/listening`. Pure: the caller passes `today`.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::types::SegmentKind;

/// The web player's device id (web/src/lib/webDevice.ts `WEB_DEVICE_ID`).
pub const WEB_DEVICE: &str = "rpodder-web";
/// 12 hours, as the skip report's limit: longer than any episode.
pub const MAX_STRETCH_SECONDS: i64 = 43_200;
/// An episode counts as finished within this many seconds of its end; a total
/// of this many seconds or less counts as unknown.
pub const FINISHED_SLACK_SECONDS: i64 = 30;
/// All time switches from monthly to yearly buckets past this many months.
pub const MONTHS_BEFORE_YEARLY: u32 = 24;

/// 2005-01-01. Play actions dated before it come from a client clock at zero
/// and are left out.
pub fn earliest_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2005, 1, 1).expect("valid date")
}

/// The earliest play action timestamp read for `from`: that day at 00:00:00
/// UTC, or [`earliest_day`]'s when `from` is `None`.
pub fn lower_bound(from: Option<NaiveDate>) -> DateTime<Utc> {
    from.unwrap_or_else(earliest_day)
        .and_time(NaiveTime::MIN)
        .and_utc()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Days30,
    Year,
    All,
}

impl Period {
    /// `"30d"`, `"year"` or `"all"`.
    pub fn parse(s: &str) -> Option<Period> {
        match s {
            "30d" => Some(Period::Days30),
            "year" => Some(Period::Year),
            "all" => Some(Period::All),
            _ => None,
        }
    }

    /// The first UTC day counted: 30 days with today included, 1 January of
    /// today's year, or `None` for all time.
    pub fn first_day(self, today: NaiveDate) -> Option<NaiveDate> {
        match self {
            Period::Days30 => Some(today - Duration::days(29)),
            Period::Year => NaiveDate::from_ymd_opt(today.year(), 1, 1),
            Period::All => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PodcastRef {
    pub id: Uuid,
    pub title: String,
}

/// One listening stretch: the play actions of one (episode, device, started).
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub podcast: PodcastRef,
    pub episode_id: Uuid,
    /// MIN(timestamp) of the stretch's rows from the lower bound on.
    pub first_at: DateTime<Utc>,
    pub started: Option<i64>,
    /// MAX(position).
    pub position: Option<i64>,
    /// MAX(total).
    pub total: Option<i64>,
    /// The device's `device_id` is [`WEB_DEVICE`].
    pub web: bool,
}

/// One skip counter row, of all time (`summarize` filters by period).
#[derive(Clone, Debug, PartialEq)]
pub struct SkipRow {
    pub podcast: PodcastRef,
    pub day: NaiveDate,
    pub kind: SegmentKind,
    pub seconds: i64,
    pub skips: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListeningData {
    pub stretches: Vec<Stretch>,
    pub skips: Vec<SkipRow>,
}

/// The response of `GET /api/2/me/listening`.
#[derive(Debug, PartialEq, Serialize)]
pub struct Summary {
    pub from: Option<NaiveDate>,
    pub unit: Unit,
    pub buckets: Vec<Bucket>,
    pub totals: Totals,
    pub skips_since: Option<NaiveDate>,
    pub podcasts: Vec<PodcastRow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    Day,
    Month,
    Year,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Bucket {
    pub start: NaiveDate,
    pub listened_seconds: i64,
    pub ad_seconds: i64,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub listened_seconds: i64,
    pub browser_seconds: i64,
    pub ad_seconds: i64,
    pub intro_outro_seconds: i64,
    pub skips: i64,
    pub finished_episodes: i64,
    pub finished_podcasts: i64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct PodcastRow {
    pub id: Uuid,
    pub title: String,
    pub listened_seconds: i64,
    pub browser_seconds: i64,
    pub ad_seconds: i64,
}

/// The total when it is over 30 s; a shorter one is a client placeholder and counts as unknown.
fn known_total(s: &Stretch) -> Option<i64> {
    s.total.filter(|&total| total > FINISHED_SLACK_SECONDS)
}

/// `min(position, known total) − started`, clamped to 0..=12 h; 0 without
/// `started` or `position`, or with a negative `started`.
fn stretch_seconds(s: &Stretch) -> i64 {
    let (Some(started), Some(position)) = (s.started, s.position) else {
        return 0;
    };
    if started < 0 {
        return 0;
    }
    let upper = known_total(s).map_or(position, |total| position.min(total));
    (upper - started).clamp(0, MAX_STRETCH_SECONDS)
}

/// Within 30 s of a known total.
fn is_finished(s: &Stretch) -> bool {
    match (known_total(s), s.position) {
        (Some(total), Some(position)) => position >= total - FINISHED_SLACK_SECONDS,
        _ => false,
    }
}

fn counted_kind(kind: SegmentKind) -> bool {
    matches!(
        kind,
        SegmentKind::Ad | SegmentKind::Intro | SegmentKind::Outro
    )
}

/// The bucket layout of a period: its unit and the first day of each bucket.
struct Layout {
    unit: Unit,
    starts: Vec<NaiveDate>,
}

impl Layout {
    fn new(period: Period, today: NaiveDate, first: Option<NaiveDate>) -> Layout {
        match period {
            Period::Days30 => {
                let from = today - Duration::days(29);
                let starts = (0..30).map(|i| from + Duration::days(i)).collect();
                Layout {
                    unit: Unit::Day,
                    starts,
                }
            }
            Period::Year => Layout {
                unit: Unit::Month,
                starts: (0..12)
                    .filter_map(|i| add_months(today.year(), 1, i))
                    .collect(),
            },
            Period::All => Layout::all_time(today, first),
        }
    }

    fn all_time(today: NaiveDate, first: Option<NaiveDate>) -> Layout {
        let Some(first) = first else {
            return Layout {
                unit: Unit::Month,
                starts: Vec::new(),
            };
        };
        let months = month_index(first, today) + 1;
        if months <= i64::from(MONTHS_BEFORE_YEARLY) {
            let starts = (0..months)
                .filter_map(|i| add_months(first.year(), first.month(), i))
                .collect();
            Layout {
                unit: Unit::Month,
                starts,
            }
        } else {
            let starts = (first.year()..=today.year())
                .filter_map(|y| NaiveDate::from_ymd_opt(y, 1, 1))
                .collect();
            Layout {
                unit: Unit::Year,
                starts,
            }
        }
    }

    /// The index of the bucket holding `date`, if any.
    fn index(&self, date: NaiveDate) -> Option<usize> {
        let first = *self.starts.first()?;
        let i = match self.unit {
            Unit::Day => (date - first).num_days(),
            Unit::Month => month_index(first, date),
            Unit::Year => i64::from(date.year() - first.year()),
        };
        usize::try_from(i).ok().filter(|i| *i < self.starts.len())
    }
}

/// The first day of the month `offset` months after (year, month).
fn add_months(year: i32, month: u32, offset: i64) -> Option<NaiveDate> {
    let zero_based = i64::from(year) * 12 + i64::from(month) - 1 + offset;
    let year = i32::try_from(zero_based.div_euclid(12)).ok()?;
    let month = u32::try_from(zero_based.rem_euclid(12)).ok()? + 1;
    NaiveDate::from_ymd_opt(year, month, 1)
}

/// Whole months from `from`'s month to `to`'s month.
fn month_index(from: NaiveDate, to: NaiveDate) -> i64 {
    i64::from(to.year() - from.year()) * 12 + i64::from(to.month()) - i64::from(from.month())
}

#[derive(Default)]
struct PodcastSums {
    title: String,
    listened: i64,
    browser: i64,
    ad: i64,
}

/// Totals, buckets and per-podcast rows for `period`, with `today` as the
/// last day (docs/specs/player-phase-d.md, "Rules"). Never reads the clock.
pub fn summarize(period: Period, today: NaiveDate, data: ListeningData) -> Summary {
    let from = period.first_day(today);
    let skips: Vec<&SkipRow> = data.skips.iter().filter(|r| counted_kind(r.kind)).collect();
    let skips_since = skips.iter().map(|r| r.day).min();
    let counted: Vec<&SkipRow> = skips
        .into_iter()
        .filter(|r| from.is_none_or(|f| r.day >= f))
        .collect();
    // A client clock ahead of the server counts on today.
    let stretch_day = |s: &Stretch| s.first_at.date_naive().min(today);

    let first = data
        .stretches
        .iter()
        .map(stretch_day)
        .chain(counted.iter().map(|r| r.day.min(today)))
        .min();
    let layout = Layout::new(period, today, first);
    let mut buckets: Vec<Bucket> = layout
        .starts
        .iter()
        .map(|&start| Bucket {
            start,
            listened_seconds: 0,
            ad_seconds: 0,
        })
        .collect();

    let mut totals = Totals::default();
    let mut podcasts: HashMap<Uuid, PodcastSums> = HashMap::new();
    let mut finished_episodes = HashSet::new();
    let mut finished_podcasts = HashSet::new();

    for s in &data.stretches {
        let seconds = stretch_seconds(s);
        let day = stretch_day(s);
        // Browser time from before skips were counted would dilute the ads figures.
        let browser = if s.web && skips_since.is_some_and(|f| day >= f) {
            seconds
        } else {
            0
        };
        totals.listened_seconds += seconds;
        totals.browser_seconds += browser;
        if is_finished(s) {
            finished_episodes.insert(s.episode_id);
            finished_podcasts.insert(s.podcast.id);
        }
        if let Some(i) = layout.index(day) {
            buckets[i].listened_seconds += seconds;
        }
        if seconds > 0 {
            let row = podcasts.entry(s.podcast.id).or_default();
            row.title.clone_from(&s.podcast.title);
            row.listened += seconds;
            row.browser += browser;
        }
    }

    for r in &counted {
        totals.skips += r.skips;
        let row = podcasts.entry(r.podcast.id).or_default();
        row.title.clone_from(&r.podcast.title);
        if r.kind == SegmentKind::Ad {
            totals.ad_seconds += r.seconds;
            row.ad += r.seconds;
            if let Some(i) = layout.index(r.day.min(today)) {
                buckets[i].ad_seconds += r.seconds;
            }
        } else {
            totals.intro_outro_seconds += r.seconds;
        }
    }
    totals.finished_episodes = finished_episodes.len() as i64;
    totals.finished_podcasts = finished_podcasts.len() as i64;

    Summary {
        from,
        unit: layout.unit,
        buckets,
        totals,
        skips_since,
        podcasts: sorted_rows(podcasts),
    }
}

/// A feed not fetched yet has its URL as title (`PodcastRepo::get_or_create_for_url`). The
/// response never carries it: a private feed's URL holds its token.
fn shown_title(title: String) -> String {
    let b = title.as_bytes();
    let is_url = (b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://"))
        || (b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://"));
    if is_url { String::new() } else { title }
}

/// Most listened first, then title (lowercased, Rust string order), then id.
fn sorted_rows(podcasts: HashMap<Uuid, PodcastSums>) -> Vec<PodcastRow> {
    let mut rows: Vec<PodcastRow> = podcasts
        .into_iter()
        .map(|(id, p)| PodcastRow {
            id,
            title: shown_title(p.title),
            listened_seconds: p.listened,
            browser_seconds: p.browser,
            ad_seconds: p.ad,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.listened_seconds
            .cmp(&a.listened_seconds)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn pod(title: &str) -> PodcastRef {
        PodcastRef {
            id: Uuid::now_v7(),
            title: title.to_string(),
        }
    }

    /// A phone stretch of `seconds` (started 0, total 1800) on `day` at noon UTC.
    fn stretch(podcast: &PodcastRef, day: &str, seconds: i64) -> Stretch {
        Stretch {
            podcast: podcast.clone(),
            episode_id: Uuid::now_v7(),
            first_at: d(day).and_hms_opt(12, 0, 0).unwrap().and_utc(),
            started: Some(0),
            position: Some(seconds),
            total: Some(1800),
            web: false,
        }
    }

    fn web(podcast: &PodcastRef, day: &str, seconds: i64) -> Stretch {
        Stretch {
            web: true,
            ..stretch(podcast, day, seconds)
        }
    }

    fn skip(podcast: &PodcastRef, day: &str, kind: SegmentKind, seconds: i64) -> SkipRow {
        SkipRow {
            podcast: podcast.clone(),
            day: d(day),
            kind,
            seconds,
            skips: 1,
        }
    }

    fn data(stretches: Vec<Stretch>, skips: Vec<SkipRow>) -> ListeningData {
        ListeningData { stretches, skips }
    }

    #[test]
    fn stretch_seconds_needs_started_and_clamps() {
        let p = pod("P");
        let base = stretch(&p, "2026-12-02", 0);
        let with = |started: Option<i64>, position: Option<i64>, total: Option<i64>| Stretch {
            started,
            position,
            total,
            ..base.clone()
        };
        assert_eq!(stretch_seconds(&with(None, Some(600), Some(1800))), 0);
        assert_eq!(stretch_seconds(&with(Some(-5), Some(600), Some(1800))), 0);
        assert_eq!(stretch_seconds(&with(Some(700), Some(600), Some(1800))), 0);
        assert_eq!(
            stretch_seconds(&with(Some(0), Some(2000), Some(1800))),
            1800
        );
        assert_eq!(
            stretch_seconds(&with(Some(0), Some(1_000_000_000), None)),
            43_200
        );
        assert_eq!(stretch_seconds(&with(Some(100), Some(400), Some(0))), 300);
        // A placeholder total of 30 s or less caps nothing.
        assert_eq!(stretch_seconds(&with(Some(0), Some(900), Some(10))), 900);
    }

    #[test]
    fn finished_is_within_30_seconds_of_a_known_total() {
        let p = pod("P");
        let base = stretch(&p, "2026-12-02", 0);
        let with = |position: Option<i64>, total: Option<i64>| Stretch {
            position,
            total,
            ..base.clone()
        };
        assert!(is_finished(&with(Some(1770), Some(1800))));
        assert!(!is_finished(&with(Some(1769), Some(1800))));
        assert!(!is_finished(&with(None, Some(1800))));
        assert!(!is_finished(&with(Some(1800), None)));
        assert!(
            !is_finished(&with(Some(10), Some(10))),
            "a 30 s or shorter total never counts"
        );
        assert!(is_finished(&with(Some(1), Some(31))));
    }

    #[test]
    fn buckets_cover_the_period() {
        let today = d("2026-12-02");
        let p = pod("P");

        let s = summarize(Period::Days30, today, ListeningData::default());
        assert_eq!(s.unit, Unit::Day);
        assert_eq!(s.from, Some(d("2026-11-03")));
        assert_eq!(s.buckets.len(), 30);
        assert_eq!(s.buckets[0].start, d("2026-11-03"));
        assert_eq!(s.buckets[29].start, today);

        let s = summarize(Period::Year, today, ListeningData::default());
        assert_eq!(s.unit, Unit::Month);
        assert_eq!(s.from, Some(d("2026-01-01")));
        assert_eq!(s.buckets.len(), 12);
        assert_eq!(s.buckets[0].start, d("2026-01-01"));
        assert_eq!(s.buckets[11].start, d("2026-12-01"));

        let s = summarize(
            Period::All,
            today,
            data(vec![stretch(&p, "2026-09-15", 60)], vec![]),
        );
        assert_eq!((s.unit, s.from), (Unit::Month, None));
        let starts: Vec<_> = s.buckets.iter().map(|b| b.start).collect();
        assert_eq!(
            starts,
            [
                d("2026-09-01"),
                d("2026-10-01"),
                d("2026-11-01"),
                d("2026-12-01")
            ]
        );
        assert_eq!(s.buckets[0].listened_seconds, 60);

        let s = summarize(
            Period::All,
            today,
            data(vec![stretch(&p, "2024-05-01", 60)], vec![]),
        );
        assert_eq!(s.unit, Unit::Year);
        let starts: Vec<_> = s.buckets.iter().map(|b| b.start).collect();
        assert_eq!(starts, [d("2024-01-01"), d("2025-01-01"), d("2026-01-01")]);

        let s = summarize(Period::All, today, ListeningData::default());
        assert_eq!(s.unit, Unit::Month);
        assert!(s.buckets.is_empty());

        // Dates after today are clamped to today.
        let s = summarize(
            Period::Year,
            d("2026-06-15"),
            data(vec![stretch(&p, "2026-09-01", 600)], vec![]),
        );
        assert_eq!(s.buckets[5].listened_seconds, 600);
        assert_eq!(s.buckets[8].listened_seconds, 0);
        let s = summarize(
            Period::All,
            today,
            data(vec![stretch(&p, "2027-01-10", 600)], vec![]),
        );
        assert_eq!(s.buckets.len(), 1);
        assert_eq!(s.buckets[0].start, d("2026-12-01"));
        assert_eq!(s.buckets[0].listened_seconds, 600);
    }

    #[test]
    fn browser_seconds_start_at_the_first_skip_day() {
        let today = d("2026-12-02");
        let p = pod("P");
        let stretches = vec![web(&p, "2026-11-30", 300), web(&p, "2026-12-02", 200)];

        let s = summarize(
            Period::All,
            today,
            data(
                stretches.clone(),
                vec![skip(&p, "2026-12-02", SegmentKind::Ad, 15)],
            ),
        );
        assert_eq!(s.totals.listened_seconds, 500);
        assert_eq!(s.totals.browser_seconds, 200);
        assert_eq!(s.podcasts[0].browser_seconds, 200);
        assert_eq!(s.skips_since, Some(today));

        let s = summarize(Period::All, today, data(stretches, vec![]));
        assert_eq!(s.totals.browser_seconds, 0);
        assert_eq!(s.skips_since, None);
    }

    #[test]
    fn skip_rows_follow_the_period() {
        let today = d("2026-12-02");
        let p = pod("P");
        let s = summarize(
            Period::Days30,
            today,
            data(
                vec![],
                vec![
                    skip(&p, "2026-10-01", SegmentKind::Ad, 40),
                    skip(&p, "2026-12-01", SegmentKind::Intro, 20),
                    skip(&p, "2026-12-05", SegmentKind::Ad, 30),
                    skip(&p, "2026-12-01", SegmentKind::Unknown, 99),
                ],
            ),
        );
        assert_eq!(s.totals.ad_seconds, 30);
        assert_eq!(s.totals.intro_outro_seconds, 20);
        assert_eq!(s.totals.skips, 2);
        assert_eq!(s.skips_since, Some(d("2026-10-01")));
        assert_eq!(s.buckets[29].ad_seconds, 30);
        assert_eq!(s.buckets[28].ad_seconds, 0);
        assert_eq!(s.podcasts.len(), 1);
        assert_eq!(s.podcasts[0].ad_seconds, 30);
    }

    #[test]
    fn finished_counts_distinct_episodes_and_podcasts() {
        let today = d("2026-12-02");
        let (p1, p2) = (pod("P1"), pod("P2"));
        let e1 = stretch(&p1, "2026-12-01", 1800);
        let e1_tablet = Stretch {
            started: Some(900),
            ..e1.clone()
        };
        let s = summarize(
            Period::All,
            today,
            data(
                vec![
                    e1,
                    e1_tablet,
                    stretch(&p1, "2026-12-01", 1790),
                    stretch(&p2, "2026-12-01", 1800),
                    stretch(&p2, "2026-12-01", 100),
                ],
                vec![],
            ),
        );
        assert_eq!(s.totals.finished_episodes, 3);
        assert_eq!(s.totals.finished_podcasts, 2);
    }

    #[test]
    fn podcasts_sort_by_listened_and_keep_skip_only_rows() {
        let today = d("2026-12-02");
        let (a, b, c, dd) = (pod("Alpha"), pod("beta"), pod("Gamma"), pod("delta"));
        let s = summarize(
            Period::All,
            today,
            data(
                vec![
                    stretch(&a, "2026-12-01", 600),
                    stretch(&b, "2026-12-01", 1200),
                    stretch(&dd, "2026-12-01", 600),
                ],
                vec![skip(&c, "2026-12-01", SegmentKind::Ad, 90)],
            ),
        );
        let titles: Vec<_> = s.podcasts.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["beta", "Alpha", "delta", "Gamma"]);
        assert_eq!(s.podcasts[3].listened_seconds, 0);
        assert_eq!(s.podcasts[3].ad_seconds, 90);
    }

    #[test]
    fn a_url_title_is_never_sent() {
        let today = d("2026-12-02");
        let (feed, plain, named) = (
            pod("HTTPS://feeds.example/p?token=x"),
            pod("http://a.example/feed"),
            pod("Httpster"),
        );
        let s = summarize(
            Period::All,
            today,
            data(
                vec![
                    stretch(&feed, "2026-12-01", 300),
                    stretch(&plain, "2026-12-01", 200),
                    stretch(&named, "2026-12-01", 100),
                ],
                vec![],
            ),
        );
        let titles: Vec<_> = s.podcasts.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["", "", "Httpster"]);
        assert_eq!(s.podcasts[0].id, feed.id);
    }

    #[test]
    fn summary_serializes_as_documented() {
        let p = pod("P");
        let s = summarize(
            Period::Days30,
            d("2026-12-02"),
            data(vec![stretch(&p, "2026-12-02", 60)], vec![]),
        );
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["from"], "2026-11-03");
        assert_eq!(json["unit"], "day");
        assert_eq!(json["buckets"][29]["start"], "2026-12-02");
        assert_eq!(json["buckets"][29]["listened_seconds"], 60);
        assert_eq!(json["skips_since"], serde_json::Value::Null);
        assert_eq!(json["podcasts"][0]["id"], p.id.to_string());
        assert_eq!(json["totals"]["listened_seconds"], 60);
    }
}
