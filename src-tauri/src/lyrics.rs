//! Lyrics, best source first: YouTube Music (licensed text, mostly from Musixmatch and LyricFind,
//! often with timing), then LRCLIB (free, written by its users). Both are asked at the same time.
//! Neither needs an account or key. YouTube doesn't promise its format, so trouble there only
//! means LRCLIB answers.

use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    resolver::TrackReq,
    search::{core, has_words, plain},
    spotify::http,
};

const UA: &str = concat!("Plouk/", env!("CARGO_PKG_VERSION"), " (music player)");
const TIMEOUT: Duration = Duration::from_secs(10);
/// How long all of LRCLIB's searches together may take.
const PATIENCE: Duration = Duration::from_secs(15);
/// Timing written for another recording is only trusted when the lengths are this close (seconds).
const SAME_LENGTH: f64 = 4.0;

#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    pub synced: Option<String>,
    pub plain: Option<String>,
    pub instrumental: bool,
    /// Who the words come from, shown under them.
    pub source: Option<String>,
}

pub async fn find(track: &TrackReq) -> Result<Lyrics, String> {
    let (yt, lrc) = (youtube(track), tokio::time::timeout(PATIENCE, lrclib(track)));
    tokio::pin!(yt, lrc);
    let mut early = None;
    let yt = loop {
        tokio::select! {
            found = &mut yt => break found,
            found = &mut lrc, if early.is_none() => early = Some(found),
        }
    };
    if let Err(e) = &yt {
        eprintln!("[plouk] YouTube Music lyrics failed: {e}");
    }
    let yt_failed = yt.is_err();
    let yt = yt.unwrap_or_default();
    if yt.synced.is_some() {
        return Ok(yt); // nothing LRCLIB has would be preferred, so don't wait for it
    }
    let lrc = match early {
        Some(found) => found,
        None => lrc.await,
    };
    let lrc = lrc.unwrap_or_else(|_| Err("too slow".into()));
    // "Couldn't ask" is not "has no lyrics": the page only remembers real answers.
    let failed = yt_failed || lrc.is_err();
    let lrc = lrc.map(|items| choose(&items, track)).unwrap_or_default();
    let best = better(yt, lrc);
    if best == Lyrics::default() && failed {
        return Err("Couldn't reach the lyrics service".into());
    }
    Ok(best)
}

fn better(yt: Lyrics, lrc: Lyrics) -> Lyrics {
    if yt.synced.is_some() || (yt.plain.is_some() && lrc.synced.is_none()) {
        yt
    } else {
        lrc
    }
}

// ------------------------------------------------------------------ YouTube Music

async fn ask(what: &str, client: (&str, &str), mut body: Value) -> Result<Value, String> {
    body["context"] = json!({ "client": { "clientName": client.0, "clientVersion": client.1, "hl": "en" } });
    http()
        .post(format!("https://music.youtube.com/youtubei/v1/{what}?prettyPrint=false"))
        .header("Origin", "https://music.youtube.com")
        .timeout(TIMEOUT)
        .json(&body)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())
}

const WEB: (&str, &str) = ("WEB_REMIX", "1.20260101.01.00");
/// Only the phone app gets the timing.
const PHONE: (&str, &str) = ("ANDROID_MUSIC", "7.21.50");

async fn youtube(track: &TrackReq) -> Result<Lyrics, String> {
    if let Some(id) = &track.yt_id {
        let found = of_video(id).await?;
        if found != Lyrics::default() {
            return Ok(found);
        }
    }
    // Uploads often have none where the official song does.
    match crate::search::look(track).await? {
        Some(id) if track.yt_id.as_ref() != Some(&id) => of_video(&id).await,
        _ => Ok(Lyrics::default()),
    }
}

async fn of_video(id: &str) -> Result<Lyrics, String> {
    let page = ask("next", WEB, json!({ "videoId": id })).await?;
    let Some(tab) = lyrics_tab(&page) else { return Ok(Lyrics::default()) };
    if let Some(timed) = ask("browse", PHONE, json!({ "browseId": tab })).await.ok().and_then(|p| read_timed(&p)) {
        return Ok(timed);
    }
    Ok(read_plain(&ask("browse", WEB, json!({ "browseId": tab })).await?).unwrap_or_default())
}

/// The first value with this name, however deep.
fn dig<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => map.get(name).or_else(|| map.values().find_map(|inner| dig(inner, name))),
        Value::Array(list) => list.iter().find_map(|inner| dig(inner, name)),
        _ => None,
    }
}

fn lyrics_tab(page: &Value) -> Option<String> {
    match page {
        Value::Object(map) => map
            .get("browseId")
            .and_then(Value::as_str)
            .filter(|id| id.starts_with("MPLY"))
            .map(String::from)
            .or_else(|| map.values().find_map(lyrics_tab)),
        Value::Array(list) => list.iter().find_map(lyrics_tab),
        _ => None,
    }
}

fn source(text: &str) -> Option<String> {
    let name = text.trim().trim_start_matches("Source:").trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn read_timed(page: &Value) -> Option<Lyrics> {
    let mut out = String::new();
    for line in dig(page, "timedLyricsData")?.as_array()? {
        let ms = &line["cueRange"]["startTimeMilliseconds"];
        let ms = ms.as_f64().or_else(|| ms.as_str()?.parse().ok())?;
        let words = line["lyricLine"].as_str().unwrap_or("").trim().trim_matches('♪').trim();
        out.push_str(&stamp(ms / 1000.0));
        out.push_str(words);
        out.push('\n');
    }
    let from = dig(page, "sourceMessage").and_then(Value::as_str).and_then(source);
    (!out.is_empty()).then_some(Lyrics { synced: Some(out), source: from, ..Default::default() })
}

fn read_plain(page: &Value) -> Option<Lyrics> {
    let shelf = dig(page, "musicDescriptionShelfRenderer")?;
    let text = |v: &Value| -> String { v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect() };
    let words = text(&shelf["description"]).replace("\r\n", "\n");
    (!words.trim().is_empty()).then(|| Lyrics { plain: Some(words), source: source(&text(&shelf["footer"])), ..Default::default() })
}

// ------------------------------------------------------------------ LRCLIB

async fn search(params: &[(&str, &str)]) -> Result<Vec<Value>, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(700 * attempt)).await; // it is often busy for a moment
        }
        let req = http().get("https://lrclib.net/api/search").header("User-Agent", UA).timeout(TIMEOUT).query(params);
        match req.send().await.and_then(|r| r.error_for_status()) {
            Ok(res) => return res.json().await.map_err(|e| e.to_string()),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// The title as people write it, apostrophes and all, without "(feat. …)" and "- slowed".
fn short(title: &str) -> &str {
    let t = title.split(" - ").next().unwrap_or(title);
    let t = t.split(['(', '[']).next().unwrap_or(t).trim();
    if t.is_empty() { title } else { t }
}

async fn lrclib(track: &TrackReq) -> Result<Vec<Value>, String> {
    let title = short(&track.title);
    let artists: Vec<&str> = track.artist.split(',').map(str::trim).filter(|a| !a.is_empty()).collect();
    // Some songs are listed under the second name only.
    for artist in artists.iter().take(2) {
        let mut items = search(&[("track_name", title), ("artist_name", artist)]).await?;
        items.retain(|v| fits(v, track));
        if !items.is_empty() {
            return Ok(items);
        }
    }
    let mut items = search(&[("q", &format!("{title} {}", artists.first().unwrap_or(&"")))]).await?;
    items.retain(|v| fits(v, track));
    Ok(items)
}

/// Same title and artist. The wide search also returns whatever is merely similar.
fn fits(v: &Value, track: &TrackReq) -> bool {
    let artist = plain(v["artistName"].as_str().unwrap_or(""));
    // "I'm" and "im" are the same word here.
    let title = |t: &str| core(t).replace(' ', "");
    title(v["trackName"].as_str().unwrap_or("")) == title(&track.title)
        && !artist.is_empty()
        && track.artist.split(',').map(plain).any(|a| !a.is_empty() && (has_words(&artist, &a) || has_words(&a, &artist)))
}

fn choose(items: &[Value], track: &TrackReq) -> Lyrics {
    let want = track.duration_ms as f64 / 1000.0;
    let secs = |v: &Value| v["duration"].as_f64().filter(|d| *d > 0.0);
    let off = |v: &Value| if want > 0.0 { secs(v).map_or(30.0, |d| (d - want).abs()) } else { 0.0 };
    let nearest = |key: &str, limit: f64| {
        items
            .iter()
            .filter(|v| v[key].as_str().is_some_and(|s| !s.trim().is_empty()) && off(v) <= limit)
            .min_by(|a, b| off(a).total_cmp(&off(b)))
    };
    let from = Some("LRCLIB".to_string());
    let synced = |text: String| Lyrics { synced: Some(text), source: from.clone(), ..Default::default() };
    let words = |text: String| Lyrics { plain: Some(text), source: from.clone(), ..Default::default() };

    if let Some(v) = nearest("syncedLyrics", SAME_LENGTH) {
        return synced(v["syncedLyrics"].as_str().unwrap_or("").to_string());
    }
    // A slowed or sped up version has the same words, evenly stretched.
    let title = plain(&track.title);
    if want > 0.0 && ["slowed", "sped up", "speed up", "nightcore"].iter().any(|w| has_words(&title, w)) {
        if let Some(v) = nearest("syncedLyrics", f64::MAX) {
            let factor = secs(v).map_or(0.0, |d| want / d);
            if (0.6..=1.7).contains(&factor) {
                return synced(stretch(v["syncedLyrics"].as_str().unwrap_or(""), factor));
            }
        }
    }
    if let Some(v) = nearest("plainLyrics", f64::MAX) {
        return words(v["plainLyrics"].as_str().unwrap_or("").to_string());
    }
    let instrumental = has_words(&title, "instrumental") || items.iter().any(|v| v["instrumental"].as_bool() == Some(true) && off(v) <= 10.0);
    Lyrics { instrumental, ..Default::default() }
}

// ------------------------------------------------------------------ timing

fn stamp(secs: f64) -> String {
    let hundredths = (secs.max(0.0) * 100.0).round() as u64;
    format!("[{:02}:{:02}.{:02}]", hundredths / 6000, hundredths / 100 % 60, hundredths % 100)
}

/// "[01:02.50]" in seconds; None for other tags like "[ar:…]".
fn seconds(tag: &str) -> Option<f64> {
    let (min, sec) = tag.split_once(':')?;
    Some(min.parse::<u32>().ok()? as f64 * 60.0 + sec.parse::<f64>().ok()?)
}

fn stretch(lrc: &str, factor: f64) -> String {
    let mut out = String::new();
    for line in lrc.lines() {
        let mut rest = line.trim_start();
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(at) = seconds(tag) else { break };
            out.push_str(&stamp(at * factor));
            rest = after;
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(title: &str, artist: &str, secs: u64) -> TrackReq {
        TrackReq { id: "x".into(), title: title.into(), artist: artist.into(), duration_ms: secs * 1000, yt_id: None, explicit: false }
    }

    fn entry(title: &str, artist: &str, secs: f64, synced: Option<&str>, plain: Option<&str>) -> Value {
        json!({ "trackName": title, "artistName": artist, "duration": secs, "syncedLyrics": synced, "plainLyrics": plain, "instrumental": false })
    }

    #[test]
    fn only_the_same_song_fits() {
        let song = want("Song - slowed", "Band, Guest", 200);
        assert!(fits(&entry("Song", "Guest", 1.0, None, None), &song));
        assert!(fits(&entry("SONG (feat. Guest)", "Band & Guest", 1.0, None, None), &song));
        assert!(!fits(&entry("Song", "Somebody Else", 1.0, None, None), &song));
        assert!(!fits(&entry("Songs of Love", "Band", 1.0, None, None), &song));
        assert!(!fits(&entry("Song", "", 1.0, None, None), &song));
        assert!(fits(&entry("im so tired.", "Band", 1.0, None, None), &want("I'm so tired", "Band", 90)));
        assert_eq!((short("shotgun. - slowed"), short("I'm (feat. X)"), short("(intro)")), ("shotgun.", "I'm", "(intro)"));
        assert!(fits(&entry("ｉｎｊｕｒｙ", "Band", 1.0, None, None), &want("injury", "Band", 90)));
    }

    #[test]
    fn timing_of_another_recording_is_not_used() {
        let items = [entry("Song", "Band", 215.0, Some("[00:10.00]a"), Some("a"))];
        assert_eq!(choose(&items, &want("Song", "Band", 214)).synced.as_deref(), Some("[00:10.00]a"));
        let other = choose(&items, &want("Song", "Band", 200));
        assert_eq!((other.synced, other.plain.as_deref()), (None, Some("a")));
    }

    #[test]
    fn slowed_songs_get_stretched_timing() {
        let items = [entry("Song", "Band", 100.0, Some("[ar:Band]\n[00:10.00][01:00.50] a\n[00:20.00]"), None)];
        let got = choose(&items, &want("Song - slowed", "Band", 120));
        assert_eq!(got.synced.as_deref(), Some("[ar:Band]\n[00:12.00][01:12.60] a\n[00:24.00]\n"));
        assert_eq!(choose(&items, &want("Song - slowed", "Band", 300)), Lyrics::default());
    }

    #[test]
    fn reads_youtube_answers() {
        let page = json!({ "a": [{ "timedLyricsModel": { "lyricsData": { "sourceMessage": "Source: Musixmatch", "timedLyricsData": [
            { "lyricLine": "first", "cueRange": { "startTimeMilliseconds": "61250" } },
            { "lyricLine": "♪", "cueRange": { "startTimeMilliseconds": "70000" } } ] } } }] });
        let got = read_timed(&page).unwrap();
        assert_eq!(got.synced.as_deref(), Some("[01:01.25]first\n[01:10.00]\n"));
        assert_eq!(got.source.as_deref(), Some("Musixmatch"));
        let page = json!({ "c": { "musicDescriptionShelfRenderer": {
            "description": { "runs": [{ "text": "first\r\nsecond" }] }, "footer": { "runs": [{ "text": "Source: LyricFind" }] } } } });
        let got = read_plain(&page).unwrap();
        assert_eq!((got.plain.as_deref(), got.source.as_deref()), (Some("first\nsecond"), Some("LyricFind")));
        assert!(read_plain(&json!({ "messageRenderer": {} })).is_none());
        let next = json!([{ "browseId": "UC1" }, { "tab": { "browseId": "MPLYt_x" } }]);
        assert_eq!(lyrics_tab(&next).as_deref(), Some("MPLYt_x"));
    }

    #[test]
    fn licensed_words_first_but_timing_wins() {
        let yt = || Lyrics { plain: Some("yt".into()), ..Default::default() };
        let lrc = || Lyrics { synced: Some("lrc".into()), ..Default::default() };
        assert_eq!(better(yt(), lrc()), lrc());
        assert_eq!(better(yt(), Lyrics { plain: Some("lrc".into()), ..Default::default() }), yt());
        assert_eq!(better(lrc(), yt()), lrc());
    }
}
