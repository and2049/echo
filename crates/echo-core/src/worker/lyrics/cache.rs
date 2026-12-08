//! Lyrics answers on disk, one JSON file per lookup, "this track has none" included.

use crate::models::Lyrics;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

/// Lyrics do not change, so a found answer is good for this long.
const FOUND_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A "none" may only mean nobody has transcribed the track yet, so it is asked again sooner.
const NONE_LIFETIME: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, PartialEq)]
pub(super) enum Cached {
    Fresh(Option<Lyrics>),
    Stale(Option<Lyrics>),
    Missing,
}

impl Cached {
    /// Lyrics found earlier, however old: still the right words when the source cannot be
    /// reached. An old "none" is never reused this way, or an outage would read as no lyrics.
    fn found(self) -> Option<Lyrics> {
        match self {
            Self::Fresh(answer) | Self::Stale(answer) => answer,
            Self::Missing => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    found: Option<Lyrics>,
}

pub(super) fn dir() -> PathBuf {
    crate::config::echo_config_root().join("lyrics")
}

pub(super) fn read(path: &Path) -> Cached {
    let Some(stored) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Stored>(&text).ok())
    else {
        return Cached::Missing;
    };
    let lifetime = if stored.found.is_some() {
        FOUND_LIFETIME
    } else {
        NONE_LIFETIME
    };
    let fresh = std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < lifetime);
    if fresh {
        Cached::Fresh(stored.found)
    } else {
        Cached::Stale(stored.found)
    }
}

pub(super) fn write(path: &Path, answer: &Option<Lyrics>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(&Stored {
        found: answer.clone(),
    }) {
        let _ = std::fs::write(path, text);
    }
}

/// Answers from the file at `path` while it is fresh. Otherwise asks `lookup` and stores what
/// it says; when it fails, lyrics found earlier stand in and the file is left as it was, so a
/// failure is never remembered as "none".
pub(super) async fn through(
    path: &Path,
    lookup: impl Future<Output = Result<Option<Lyrics>>>,
) -> Result<Option<Lyrics>> {
    let cached = read(path);
    if let Cached::Fresh(answer) = cached {
        return Ok(answer);
    }
    match lookup.await {
        Ok(answer) => {
            write(path, &answer);
            Ok(answer)
        }
        Err(err) => cached.found().map(Some).ok_or(err),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use anyhow::anyhow;

    /// A cache directory of the test's own, removed when it goes out of scope.
    pub(in super::super) struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("echo-lyrics-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn lyrics(text: &str) -> Option<Lyrics> {
        Some(Lyrics::unsynced(text.lines()))
    }

    fn age(path: &Path, age: Duration) {
        let modified = std::time::SystemTime::now() - age;
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn found_lyrics_outlive_a_none_and_both_go_stale() {
        let dir = TempDir::new("lifetimes");
        let path = dir.0.join("nested").join("answer.json");
        assert_eq!(read(&path), Cached::Missing);

        write(&path, &lyrics("words"));
        assert_eq!(read(&path), Cached::Fresh(lyrics("words")));
        age(&path, NONE_LIFETIME + MINUTE);
        assert_eq!(read(&path), Cached::Fresh(lyrics("words")));
        age(&path, FOUND_LIFETIME + MINUTE);
        assert_eq!(read(&path), Cached::Stale(lyrics("words")));

        write(&path, &None);
        assert_eq!(read(&path), Cached::Fresh(None));
        age(&path, NONE_LIFETIME + MINUTE);
        assert_eq!(read(&path), Cached::Stale(None));

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(read(&path), Cached::Missing);
    }

    #[tokio::test]
    async fn a_fresh_answer_is_not_asked_for_again() {
        let dir = TempDir::new("fresh");
        let path = dir.0.join("answer.json");
        for answer in [lyrics("words"), None] {
            write(&path, &answer);
            let asked = through(&path, async { panic!("asked despite a fresh answer") }).await;
            assert_eq!(asked.unwrap(), answer);
        }
    }

    #[tokio::test]
    async fn a_stale_or_missing_answer_is_replaced_by_what_the_lookup_says() {
        let dir = TempDir::new("replace");
        let path = dir.0.join("answer.json");
        let asked = through(&path, async { Ok(None) }).await;
        assert_eq!(asked.unwrap(), None);
        assert_eq!(read(&path), Cached::Fresh(None));

        age(&path, NONE_LIFETIME + MINUTE);
        let asked = through(&path, async { Ok(lyrics("new")) }).await;
        assert_eq!(asked.unwrap(), lyrics("new"));
        assert_eq!(read(&path), Cached::Fresh(lyrics("new")));
    }

    #[tokio::test]
    async fn a_failed_lookup_reuses_old_lyrics_but_never_an_old_none_and_stores_nothing() {
        let dir = TempDir::new("failure");
        let path = dir.0.join("answer.json");
        let fail = || async { Err(anyhow!("unreachable")) };

        assert!(through(&path, fail()).await.is_err());
        assert_eq!(read(&path), Cached::Missing);

        write(&path, &lyrics("old"));
        age(&path, FOUND_LIFETIME + MINUTE);
        assert_eq!(through(&path, fail()).await.unwrap(), lyrics("old"));
        assert_eq!(read(&path), Cached::Stale(lyrics("old")));

        write(&path, &None);
        age(&path, NONE_LIFETIME + MINUTE);
        assert!(through(&path, fail()).await.is_err());
        assert_eq!(read(&path), Cached::Stale(None));
    }
}
