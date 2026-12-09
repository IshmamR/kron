// Whether a newer Kron is out: asked of GitHub's releases on start, for the
// user to download, with the AppImage or installer that replaces this one.
// Nothing is sent but the request: no ID, no usage.

use std::time::Duration;

use gpui_kit::{App, AppContext, Task};
use serde::Deserialize;

use crate::llm;

const LATEST_RELEASE: &str = "https://api.github.com/repos/IshmamR/kron/releases/latest";
/// GitHub refuses a request without one.
const USER_AGENT: &str = concat!("Kron/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(15);

/// A release newer than the running one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "0.2.0".
    pub version: String,
    /// Its page, with the downloads.
    pub page: String,
}

/// The latest release, if it's newer than this one. `None` too when GitHub
/// couldn't be asked: there's nothing to tell the user then.
pub fn newer_release(cx: &App) -> Task<Option<Release>> {
    let Some(asked) = llm::on_runtime(latest(), cx) else {
        return Task::ready(None);
    };
    cx.background_spawn(async move {
        match asked.await {
            Ok(Ok(Some(latest))) => newer(env!("CARGO_PKG_VERSION"), latest),
            Ok(Ok(None)) => None,
            Ok(Err(error)) => {
                eprintln!("update: couldn't ask GitHub for the latest release: {error}");
                None
            }
            Err(error) => {
                eprintln!("update: the check stopped: {error}");
                None
            }
        }
    })
}

#[derive(Debug, Deserialize)]
struct Latest {
    tag_name: String,
    html_url: String,
}

/// `None`: nothing has been released yet.
async fn latest() -> Result<Option<Latest>, reqwest::Error> {
    let response = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()?
        .get(LATEST_RELEASE)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    response.error_for_status()?.json().await.map(Some)
}

/// `latest` as a release to offer, if its tag ("v0.2.0") is a later version
/// than `running`.
fn newer(running: &str, latest: Latest) -> Option<Release> {
    let version = latest.tag_name.trim_start_matches('v');
    (parts(version)? > parts(running)?).then(|| Release {
        version: version.to_owned(),
        page: latest.html_url,
    })
}

/// "0.10.2" as [0, 10, 2], compared number by number: as text, "0.10"
/// comes before "0.9". `None` for a pre-release ("0.2.0-beta") or anything
/// else that isn't a plain version.
fn parts(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latest(tag: &str) -> Latest {
        Latest {
            tag_name: tag.to_owned(),
            html_url: format!("https://github.com/IshmamR/kron/releases/tag/{tag}"),
        }
    }

    #[test]
    fn only_a_later_version_is_offered() {
        assert_eq!(
            newer("0.9.0", latest("v0.10.0")).map(|release| release.version),
            Some("0.10.0".to_owned()),
            "numbers are compared as numbers"
        );
        assert_eq!(newer("0.10.0", latest("v0.10.0")), None);
        assert_eq!(newer("0.10.0", latest("v0.9.3")), None);
        assert_eq!(newer("0.1.0", latest("v0.2.0-beta")), None);
        assert_eq!(newer("0.1.0", latest("nightly")), None);
    }
}
