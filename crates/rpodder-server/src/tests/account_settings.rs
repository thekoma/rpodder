//! The account settings route, as the web player stores its skip
//! preferences there (docs/specs/player-phase-b.md): `set` merges keys one at
//! a time and `remove` drops a per-podcast key, so the podcast follows the
//! account setting again.

use serde_json::json;

use super::TestApp;

const ACCOUNT: &str = "/api/2/settings/alice/account.json";

#[tokio::test]
async fn podcast_skip_keys_round_trip() {
    let app = TestApp::new().await;
    let alice = app.create_user("alice").await;

    let (status, body) = app
        .post_json(
            &alice.cookie,
            ACCOUNT,
            json!({"set": {"rpodder_skip_ads": true, "rpodder_skip_ads:P": false}}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = app.get(&alice.cookie, ACCOUNT).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"rpodder_skip_ads": true, "rpodder_skip_ads:P": false})
    );

    let (status, body) = app
        .post_json(
            &alice.cookie,
            ACCOUNT,
            json!({"set": {}, "remove": ["rpodder_skip_ads:P"]}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = app.get(&alice.cookie, ACCOUNT).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"rpodder_skip_ads": true}));
}
