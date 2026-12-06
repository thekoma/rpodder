//! The recipes each feature card shows. The Helm values files and the
//! compose override are compiled in from `deploy/`, so the card and the
//! chart CI test the same text. Secret values in Env snippets are always
//! `change-me`; Helm files take secrets from `valueFrom.secretKeyRef`.

use super::Recipe;

/// A file under `deploy/` at the repository root, read at compile time.
macro_rules! deploy_file {
    ($path:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../deploy/", $path))
    };
}

pub(super) const CACHE: &[Recipe] = &[
    Recipe {
        id: "cache-disk",
        label: "Disk volume",
        helm: Some(deploy_file!("helm/rpodder/ci/cache-disk-values.yaml")),
        compose: Some(deploy_file!("compose/cache-disk.yaml")),
        env: "RPODDER_CACHE_BACKEND=disk\n\
              RPODDER_CACHE_MAX_GB=20",
    },
    Recipe {
        id: "cache-s3",
        label: "S3 bucket",
        helm: Some(deploy_file!("helm/rpodder/ci/cache-s3-values.yaml")),
        compose: None,
        env: "RPODDER_CACHE_BACKEND=s3\n\
              RPODDER_CACHE_S3_ENDPOINT=https://s3.example.com\n\
              RPODDER_CACHE_S3_BUCKET=rpodder-cache\n\
              RPODDER_CACHE_S3_REGION=us-east-1\n\
              RPODDER_CACHE_S3_ACCESS_KEY=change-me\n\
              RPODDER_CACHE_S3_SECRET_KEY=change-me",
    },
];

pub(super) const ANALYSIS: &[Recipe] = &[Recipe {
    id: "analysis",
    label: "",
    helm: None,
    compose: None,
    env: "RPODDER_AUDIO_ANALYSIS_ENABLED=true",
}];

pub(super) const SSO: &[Recipe] = &[Recipe {
    id: "sso",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/sso-values.yaml")),
    compose: None,
    env: "RPODDER_BASE_URL=https://podcasts.example.com\n\
          RPODDER_OAUTH_ISSUER_URL=https://auth.example.com/application/o/rpodder/\n\
          RPODDER_OAUTH_CLIENT_ID=rpodder\n\
          RPODDER_OAUTH_CLIENT_SECRET=change-me\n\
          RPODDER_OAUTH_PROVIDER_NAME=SSO",
}];

pub(super) const EMAIL: &[Recipe] = &[Recipe {
    id: "email",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/email-values.yaml")),
    compose: None,
    env: "RPODDER_SMTP_HOST=smtp.example.com\n\
          RPODDER_SMTP_PORT=587\n\
          RPODDER_SMTP_SECURITY=starttls\n\
          RPODDER_SMTP_USER=rpodder\n\
          RPODDER_SMTP_PASSWORD=change-me\n\
          RPODDER_SMTP_FROM=rpodder@example.com",
}];

pub(super) const REGISTRATION: &[Recipe] = &[Recipe {
    id: "registration",
    label: "",
    helm: None,
    compose: None,
    env: "RPODDER_REGISTRATION=open",
}];

pub(super) const DIRECTORY: &[Recipe] = &[Recipe {
    id: "directory",
    label: "",
    helm: None,
    compose: None,
    env: "RPODDER_PUBLIC_DIRECTORY=true",
}];

pub(super) const PODCAST_INDEX: &[Recipe] = &[Recipe {
    id: "podcast-index",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/podcast-index-values.yaml")),
    compose: None,
    env: "RPODDER_PODCASTINDEX_KEY=change-me\n\
          RPODDER_PODCASTINDEX_SECRET=change-me",
}];

/// Only the base URL: the data volume already holds the plugins; the Helm
/// file's comment says when `persistence.plugins` is wanted instead.
pub(super) const PLUGINS: &[Recipe] = &[Recipe {
    id: "plugins",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/plugins-values.yaml")),
    compose: None,
    env: "RPODDER_BASE_URL=https://podcasts.example.com",
}];

pub(super) const METRICS: &[Recipe] = &[Recipe {
    id: "metrics",
    label: "",
    helm: Some(deploy_file!("helm/rpodder/ci/metrics-values.yaml")),
    compose: None,
    env: "RPODDER_METRICS_ENABLED=true",
}];
