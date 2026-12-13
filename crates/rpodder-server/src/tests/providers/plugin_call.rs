//! `media()` and `resolve()` on a fresh process of an external plugin
//! (docs/specs/provider-media.md, "Plugin calls outside the main process"),
//! with `tests/docker/fake-media-provider.sh` copied to a temp providers
//! directory as `install.rs` does.

use std::time::Duration as StdDuration;

use super::*;
use crate::providers::plugin_call::call_provider;

const FAKE_MEDIA_SH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/docker/fake-media-provider.sh"
);
const FILE: &str = "fake-media-provider";
const PAYLOAD: &[u8] = b"RIFF fake media payload";

/// The shell plugin with `edits`, written to `<dir>/<FILE>` through a rename,
/// so a running copy keeps its own file.
fn write_plugin(dir: &Path, edits: &[(&str, &str)]) {
    let mut text = std::fs::read_to_string(FAKE_MEDIA_SH).unwrap();
    for (from, to) in edits {
        assert!(text.contains(from), "{from} not in the script");
        text = text.replace(from, to);
    }
    let tmp = dir.join(".edit");
    std::fs::write(&tmp, text).unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&tmp, dir.join(FILE)).unwrap();
}

/// The plugin loaded from a temp providers directory.
async fn loaded(
    tmp: &TempDir,
    edits: &[(&str, &str)],
) -> (TestApp, std::path::PathBuf, Arc<Entry>) {
    let (app, dir) = app_with_providers_dir(tmp).await;
    write_plugin(&dir, edits);
    app.state.providers.load_dir(&app.state.db).await;
    let entry = app
        .state
        .providers
        .entry("fake-media")
        .await
        .expect("loaded");
    assert!(entry.describe.media);
    assert_eq!(entry.describe.sources, ["fake.test"]);
    (app, dir, entry)
}

fn request(dest: &Path) -> MediaRequest {
    MediaRequest {
        podcast: "p9".into(),
        episode: "p9-e1".into(),
        dest: dest.to_path_buf(),
        max_bytes: Some(1000),
        max_rate: None,
    }
}

fn read_pid(path: &Path) -> i32 {
    std::fs::read_to_string(path)
        .expect("pid file")
        .trim()
        .parse()
        .expect("a pid")
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists; nothing is sent.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Gone, or a zombie (killed, not yet reaped by its parent).
async fn wait_until_dead(pid: i32) {
    for _ in 0..250 {
        let zombie = std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit_once(')')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
        });
        if zombie || !alive(pid) {
            return;
        }
        tokio::time::sleep(StdDuration::from_millis(20)).await;
    }
    panic!("pid {pid} is still running");
}

#[tokio::test]
async fn an_external_plugin_writes_the_media_file_and_resolves() {
    let tmp = TempDir::new();
    let (app, _dir, entry) = loaded(&tmp, &[]).await;
    let providers = &app.state.providers;
    let dest = tmp.0.join("media.bin");

    let call = call_provider(providers, &entry, StdDuration::from_secs(30))
        .await
        .expect("spawned");
    let media = call
        .get()
        .media(&Config::default(), &request(&dest))
        .await
        .unwrap();
    assert_eq!(
        media,
        Media::File {
            mime: "audio/wav".into(),
            size: PAYLOAD.len() as u64
        }
    );
    assert_eq!(std::fs::read(&dest).unwrap(), PAYLOAD);
    drop(call);

    // Every call gets its own process.
    let call = call_provider(providers, &entry, StdDuration::from_secs(30))
        .await
        .unwrap();
    let podcast = call
        .get()
        .resolve(&Config::default(), "https://fake.test/p9")
        .await
        .unwrap();
    assert_eq!(
        (podcast.id.as_str(), podcast.title.as_str()),
        ("p9", "Fake p9")
    );
    let refused = call
        .get()
        .resolve(&Config::default(), "https://fake.test/a/b")
        .await;
    assert!(
        matches!(refused, Err(ProviderError::BadRequest(_))),
        "{refused:?}"
    );
    drop(call);
    providers.unregister("fake-media").await;
}

#[tokio::test]
async fn a_plugin_file_with_another_version_is_incompatible() {
    let tmp = TempDir::new();
    let (app, dir, entry) = loaded(&tmp, &[]).await;
    write_plugin(&dir, &[("\"version\":\"1.0.0\"", "\"version\":\"1.0.1\"")]);

    let call = call_provider(&app.state.providers, &entry, StdDuration::from_secs(30)).await;
    assert!(
        matches!(call, Err(ProviderError::Incompatible(_))),
        "{:?}",
        call.err()
    );
    app.state.providers.unregister("fake-media").await;
}

#[tokio::test]
async fn a_call_past_its_timeout_fails_and_its_process_group_is_killed() {
    let tmp = TempDir::new();
    // `media` starts a child that would run for 10 minutes and never answers.
    let hang = "dest=$(printf '%s' \"$line\" | sed -n 's/.*\"dest\":\"\\([^\"]*\\)\".*/\\1/p')";
    let (app, dir, entry) = loaded(
        &tmp,
        &[(
            hang,
            "echo $$ > call.pid; sleep 600 & echo $! > child.pid; wait; dest=",
        )],
    )
    .await;
    let work = dir.join(".state").join(FILE);
    let dest = tmp.0.join("media.bin");

    let started = std::time::Instant::now();
    let answer = async {
        let call = call_provider(&app.state.providers, &entry, StdDuration::from_secs(1)).await?;
        call.get().media(&Config::default(), &request(&dest)).await
    }
    .await;
    assert!(matches!(answer, Err(ProviderError::Timeout)), "{answer:?}");
    assert!(started.elapsed() < StdDuration::from_secs(20));

    let call_pid = read_pid(&work.join("call.pid"));
    let child_pid = read_pid(&work.join("child.pid"));
    wait_until_dead(child_pid).await;
    wait_until_dead(call_pid).await;
    // The long-lived process is untouched.
    let check = entry.provider.check(&Config::default()).await;
    assert!(check.is_ok(), "{check:?}");
    app.state.providers.unregister("fake-media").await;
}
