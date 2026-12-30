//! Song search on YouTube Music, asked directly (no account, no yt-dlp), so it
//! answers in under a second on every platform. Used by the search box and to
//! find the right upload for a Spotify song. YouTube doesn't promise this
//! format, so everything here has a slower way round: see `songs` and
//! `Resolver::fetch`.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    resolver::{Resolver, TrackReq},
    spotify::{http, Track},
    youtube::{thumb, valid_video_id},
};

const ENDPOINT: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
/// The "Songs" filter of the YouTube Music search page.
const ONLY_SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";

/// The search box: YouTube Music, or a regular YouTube search if that doesn't work.
pub async fn songs(resolver: &Arc<Resolver>, query: &str) -> Result<Vec<Track>, String> {
    let query: String = query.trim().chars().take(200).collect();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    match ask(&query).await {
        Ok(found) => return Ok(found),
        Err(e) => eprintln!("[plouk] YouTube Music search failed: {e}"),
    }
    let _ = resolver;
    #[cfg(desktop)]
    let entries = crate::ytdlp::search(resolver, &query).await;
    #[cfg(target_os = "android")]
    let entries = crate::android::search(&query).await;
    #[cfg(target_os = "ios")]
    let entries: Result<Vec<crate::youtube::Entry>, String> = Err("Not supported on this device yet".into());
    let entries = entries.map_err(|e| crate::youtube::friendly(&e, "song"))?;
    Ok(entries.iter().filter(|e| valid_video_id(&e.id)).map(crate::youtube::track).collect())
}

/// The YouTube video that surely is this song, or None when nothing fits well enough.
pub async fn find(want: &TrackReq) -> Option<String> {
    look(want).await.unwrap_or_else(|e| {
        eprintln!("[plouk] YouTube Music search failed: {e}");
        None
    })
}

/// Same, but tells "nothing fits" from "couldn't ask". Playing a song and showing its lyrics both
/// need this, so answers are kept while Plouk runs: YouTube turns away who asks too often.
pub(crate) async fn look(want: &TrackReq) -> Result<Option<String>, String> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Default::default);
    let key = format!("{}\n{}\n{}\n{}", want.title, want.artist, want.duration_ms, want.explicit);
    if let Some(id) = KNOWN.lock().unwrap().get(&key) {
        return Ok(id.clone());
    }
    let artist = want.artist.split(',').next().unwrap_or(&want.artist).trim();
    let found = ask(&format!("{artist} {}", want.title)).await?;
    let id = best(&found, want).and_then(|t| t.yt_id.clone());
    let mut known = KNOWN.lock().unwrap();
    if known.len() > 2000 {
        known.clear();
    }
    known.insert(key, id.clone());
    Ok(id)
}

async fn ask(query: &str) -> Result<Vec<Track>, String> {
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20260101.01.00", "hl": "en" } },
        "query": query,
        "params": ONLY_SONGS,
    });
    let res = http()
        .post(ENDPOINT)
        .header("Origin", "https://music.youtube.com")
        .timeout(Duration::from_secs(12))
        .json(&body)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let page: Value = res.json().await.map_err(|e| e.to_string())?;
    parse(&page)
}

// ------------------------------------------------------------------ reading the answer

fn parse(page: &Value) -> Result<Vec<Track>, String> {
    let mut rows = Vec::new();
    collect(&page["contents"], &mut rows);
    let songs: Vec<Track> = rows.iter().filter_map(|r| song(r)).collect();
    // Rows that can't be read mean the format changed; no rows at all just means no results.
    if songs.is_empty() && (!rows.is_empty() || page["contents"].is_null()) {
        return Err("unexpected answer".into());
    }
    Ok(songs)
}

fn collect<'a>(v: &'a Value, rows: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "musicResponsiveListItemRenderer" {
                    rows.push(inner);
                } else {
                    collect(inner, rows);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|inner| collect(inner, rows)),
        _ => {}
    }
}

fn song(row: &Value) -> Option<Track> {
    let id = row["playlistItemData"]["videoId"].as_str().filter(|id| valid_video_id(id))?;
    let column = |i: usize| -> Option<String> {
        let runs = row["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"].as_array()?;
        Some(runs.iter().filter_map(|r| r["text"].as_str()).collect())
    };
    let title = column(0).filter(|t| !t.is_empty())?;
    // "Queen & David Bowie • Hot Space • 4:09"
    let about = column(1)?;
    let mut parts: Vec<&str> = about.split(" • ").collect();
    let secs = parts.last().and_then(|p| clock(p));
    if secs.is_some() {
        parts.pop();
    }
    let artist = parts.first().filter(|a| !a.is_empty())?.replace(" & ", ", ");
    let art = row["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"]
        .as_array()
        .and_then(|t| t.last()?["url"].as_str())
        .map(bigger)
        .unwrap_or_else(|| thumb(id));
    let explicit = row["badges"]
        .as_array()
        .is_some_and(|b| b.iter().any(|b| b["musicInlineBadgeRenderer"]["icon"]["iconType"] == "MUSIC_EXPLICIT_BADGE"));
    Some(Track {
        id: format!("yt-{id}"),
        title,
        artist,
        duration_ms: secs.unwrap_or(0) * 1000,
        explicit,
        art: Some(art),
        yt_id: Some(id.to_string()),
    })
}

/// "4:09" or "1:02:33" in seconds.
fn clock(s: &str) -> Option<u64> {
    if !s.contains(':') {
        return None;
    }
    s.trim().split(':').try_fold(0u64, |total, part| Some(total * 60 + part.parse::<u64>().ok()?))
}

/// The cover at a size fit for the record label: "…=w120-h120-l90-rj" → "…=w544-h544-l90-rj".
fn bigger(url: &str) -> String {
    match url.rsplit_once("=w") {
        Some((base, size)) => {
            let rest = size.split('-').skip(2).map(|p| format!("-{p}")).collect::<String>();
            format!("{base}=w544-h544{rest}")
        }
        None => url.to_string(),
    }
}

// ------------------------------------------------------------------ picking the right one

/// Lowercase letters and digits only, words separated by one space.
pub(crate) fn plain(s: &str) -> String {
    // "ｉｎｊｕｒｙ" is written with wide letters; they stand for the ordinary ones.
    let narrow = |c: char| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    };
    let spaced: String = s.chars().map(narrow).collect::<String>().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title without "(feat. …)" and "- Remastered 2011".
pub(crate) fn core(title: &str) -> String {
    let short = title.split(" - ").next().unwrap_or(title);
    let short = short.split(['(', '[']).next().unwrap_or(short);
    let short = plain(short);
    if short.is_empty() { plain(title) } else { short }
}

/// Words that make it a different recording, unless the song asked for has them too.
const OTHER_VERSIONS: [&str; 14] = [
    "live", "cover", "remix", "sped up", "slowed", "nightcore", "8d", "reverb", "karaoke", "instrumental", "acoustic", "demo", "tribute",
    "acapella",
];
/// Words that may mean one, but often sit on the ordinary version too.
const MAYBE_OTHER: [&str; 2] = ["edit", "mix"];

pub(crate) fn has_words(text: &str, words: &str) -> bool {
    format!(" {text} ").contains(&format!(" {words} "))
}

fn best<'a>(found: &'a [Track], want: &TrackReq) -> Option<&'a Track> {
    let want_core = core(&want.title);
    let want_title = plain(&want.title);
    let artists: Vec<String> = want.artist.split(',').map(plain).filter(|a| !a.is_empty()).collect();
    let mut top: Option<(f64, &Track)> = None;
    for (i, t) in found.iter().enumerate() {
        let (title, artist) = (plain(&t.title), plain(&t.artist));
        if !(has_words(&title, &want_core) || has_words(&want_title, &core(&t.title))) {
            continue;
        }
        let same_artist = artists.iter().filter(|a| has_words(&artist, a) || has_words(a, &artist)).count();
        if !artists.is_empty() && same_artist == 0 {
            continue;
        }
        let differs = |word: &str| has_words(&title, word) != has_words(&want_title, word);
        if OTHER_VERSIONS.iter().any(|w| differs(w)) {
            continue; // no match at all, so the wider search can have a go
        }
        let mut score = 10.0 * same_artist as f64 - i as f64;
        if want.duration_ms > 0 && t.duration_ms > 0 {
            let off = (want.duration_ms as f64 - t.duration_ms as f64).abs() / 1000.0;
            if off > 15.0 {
                continue;
            }
            score -= off * 3.0;
        }
        score -= 12.0 * MAYBE_OTHER.iter().filter(|w| differs(w)).count() as f64;
        if t.explicit != want.explicit {
            score -= 6.0;
        }
        if top.is_none_or(|(s, _)| score > s) {
            top = Some((score, t));
        }
    }
    top.map(|(_, t)| t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Vec<Track> {
        parse(&serde_json::from_str(include_str!("testdata/search.json")).unwrap()).unwrap()
    }

    fn want(title: &str, artist: &str, secs: u64) -> TrackReq {
        TrackReq { id: "x".into(), title: title.into(), artist: artist.into(), duration_ms: secs * 1000, yt_id: None, explicit: false }
    }

    fn listed(id: &str, title: &str, artist: &str, secs: u64, explicit: bool) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(), duration_ms: secs * 1000, explicit, art: None, yt_id: Some(id.into()) }
    }

    #[test]
    fn reads_a_real_answer() {
        let songs = page();
        assert_eq!(songs.len(), 8);
        assert_eq!(songs[0].title, "Under Pressure (feat. David Bowie)");
        assert_eq!(songs[0].artist, "Queen");
        assert_eq!(songs[0].duration_ms, 249_000);
        assert_eq!(songs[0].id, "yt-BaxnrepwXck");
        assert!(songs[0].art.as_deref().unwrap().ends_with("=w544-h544-l90-rj"));
        assert_eq!(songs[1].artist, "Queen, David Bowie");
    }

    #[test]
    fn a_changed_format_is_an_error_but_no_results_are_not() {
        assert!(parse(&json!({ "contents": { "x": [] } })).unwrap().is_empty());
        assert!(parse(&json!({ "error": 1 })).is_err());
        assert!(parse(&json!({ "contents": [{ "musicResponsiveListItemRenderer": {} }] })).is_err());
    }

    #[test]
    fn picks_the_right_artist_and_nothing_when_unsure() {
        let songs = page();
        assert_eq!(best(&songs, &want("Under Pressure - Remastered 2011", "Queen, David Bowie", 248)).unwrap().artist, "Queen, David Bowie");
        assert_eq!(best(&songs, &want("Under Pressure", "LASØ", 210)).unwrap().artist, "LASØ");
        assert!(best(&songs, &want("Under Pressure", "Somebody Else", 248)).is_none());
        assert!(best(&songs, &want("Under Pressure", "Queen", 400)).is_none());
        assert!(best(&songs, &want("Radio Ga Ga", "Queen", 248)).is_none());
    }

    #[test]
    fn avoids_other_recordings_and_matches_explicit() {
        let songs = [
            listed("live", "Song (Live)", "Band", 200, false),
            listed("clean", "Song", "Band", 201, false),
            listed("explicit", "Song", "Band", 201, true),
        ];
        assert_eq!(best(&songs, &want("Song", "Band", 200)).unwrap().id, "clean");
        assert_eq!(best(&songs, &TrackReq { explicit: true, ..want("Song", "Band", 200) }).unwrap().id, "explicit");
        assert_eq!(best(&songs, &want("Song - Live", "Band", 200)).unwrap().id, "live");
        assert!(best(&songs[..1], &want("Song", "Band", 200)).is_none());
    }

    #[test]
    fn reads_lengths() {
        assert_eq!(clock("4:09"), Some(249));
        assert_eq!(clock("1:02:33"), Some(3753));
        assert_eq!(clock("Hot Space"), None);
        assert_eq!(clock("Album: Two"), None);
    }
}
