//! Reads what you drop from Spotify. A drag out of the Spotify app carries only
//! links (open.spotify.com/... or spotify:...); the track list comes from
//! Spotify's public embed page, so no login or API key is needed.

use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::{stream, StreamExt};
use serde::Serialize;
use serde_json::Value;

const BROWSER_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";
const KINDS: [&str; 3] = ["playlist", "album", "track"];
/// Songs read from one drop. Spotify's embed answers one song at a time, so this keeps a drop
/// to a couple of minutes; anything past it is counted as skipped.
const MAX_DROPPED: usize = 1000;
/// Song requests in flight at once: enough to be quick, few enough not to be rate limited.
const PARALLEL: usize = 4;
/// Tries per song (the first plus retries with a growing wait).
const TRIES: usize = 4;

pub fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(BROWSER_UA)
            .timeout(Duration::from_secs(25))
            .build()
            .expect("http client")
    })
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub explicit: bool,
    pub art: Option<String>,
    /// Set for YouTube tracks: that exact video is played instead of searching by title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yt_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub subtitle: String,
    pub cover: Option<String>,
    pub url: Option<String>,
    pub tracks: Vec<Track>,
    /// Songs of a big drop that couldn't be read (the app tells the user, then drops this).
    #[serde(skip_serializing_if = "is_zero")]
    pub skipped: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// How far a big drop has got, sent to the app as a "track-progress" event.
#[derive(Serialize, Clone, Copy)]
pub struct Progress {
    pub count: usize,
    pub total: usize,
}

#[derive(Default)]
pub struct ReadStats {
    pub skipped: usize,
    /// Answers of HTTP 429 along the way (they are retried).
    pub rate_limited: usize,
}

/// Pulls every (kind, id) pair out of dropped/pasted text, in order, without duplicates.
pub fn parse_refs(input: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let separators = |c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\'' | '<' | '>' | '(' | ')');
    for token in input.split(separators) {
        if let Some(r) = parse_one(token.trim()) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

fn parse_one(token: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = if let Some(i) = token.find("open.spotify.com/") {
        let path = token[i + "open.spotify.com/".len()..].split(['?', '#']).next()?;
        path.split('/').filter(|s| !s.is_empty()).collect()
    } else if token.starts_with("spotify:") {
        token.split(':').collect()
    } else {
        return None;
    };
    parts
        .windows(2)
        .find(|w| KINDS.contains(&w[0]) && valid_id(w[1]))
        .map(|w| (w[0].to_string(), w[1].to_string()))
}

fn valid_id(s: &str) -> bool {
    (16..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn net(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "Spotify took too long to answer".into()
    } else {
        format!("Couldn't reach Spotify ({e})")
    }
}

/// Why one request failed: worth another try (with how long Spotify asked us to wait), or final.
enum Fail {
    Retry(String, Option<Duration>),
    Final(String),
}

async fn entity_once(kind: &str, id: &str, limited: &AtomicUsize) -> Result<Value, Fail> {
    let url = format!("https://open.spotify.com/embed/{kind}/{id}");
    let res = http().get(&url).send().await.map_err(|e| Fail::Retry(net(e), None))?;
    let status = res.status();
    if status.as_u16() == 429 {
        limited.fetch_add(1, Relaxed);
        let wait = res
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        return Err(Fail::Retry("Spotify is asking for a short break".into(), wait));
    }
    if status.as_u16() == 404 {
        return Err(Fail::Final("That playlist is private or doesn't exist".into()));
    }
    if !status.is_success() {
        let msg = format!("Spotify answered {status}");
        return Err(if status.is_server_error() { Fail::Retry(msg, None) } else { Fail::Final(msg) });
    }
    let html = res.text().await.map_err(|e| Fail::Retry(net(e), None))?;
    let marker = r#"<script id="__NEXT_DATA__" type="application/json">"#;
    let start = html.find(marker).ok_or_else(|| Fail::Final("Spotify changed its page format".into()))? + marker.len();
    let end = start + html[start..].find("</script>").ok_or_else(|| Fail::Final("Spotify changed its page format".into()))?;
    let v: Value =
        serde_json::from_str(&html[start..end]).map_err(|_| Fail::Final("Couldn't read Spotify's data".into()))?;
    v.pointer("/props/pageProps/state/data/entity")
        .filter(|e| !e.is_null())
        .cloned()
        .ok_or_else(|| Fail::Final("That playlist is private or unavailable".into()))
}

/// Reads a page of the embed, trying again with a growing wait on rate limits and network errors.
async fn entity(kind: &str, id: &str, tries: usize, limited: &AtomicUsize) -> Result<Value, String> {
    let mut wait = Duration::from_millis(1000);
    for attempt in 1..=tries.max(1) {
        match entity_once(kind, id, limited).await {
            Ok(v) => return Ok(v),
            Err(Fail::Final(m)) => return Err(m),
            Err(Fail::Retry(m, _)) if attempt == tries => return Err(m),
            Err(Fail::Retry(_, asked)) => {
                tokio::time::sleep(asked.unwrap_or(wait).min(Duration::from_secs(20))).await;
                wait *= 2;
            }
        }
    }
    Err("Couldn't reach Spotify".into())
}

fn best_image(e: &Value) -> Option<String> {
    if let Some(images) = e.pointer("/visualIdentity/image").and_then(Value::as_array) {
        if let Some(url) = images
            .iter()
            .max_by_key(|i| i["maxWidth"].as_u64().unwrap_or(0))
            .and_then(|i| i["url"].as_str())
        {
            return Some(url.to_string());
        }
    }
    e.pointer("/coverArt/sources/0/url").and_then(Value::as_str).map(String::from)
}

fn list_item(v: &Value, art: Option<&String>) -> Option<Track> {
    if v["entityType"].as_str().is_some_and(|t| t != "track") {
        return None;
    }
    let id = v["uri"].as_str()?.rsplit(':').next()?.to_string();
    Some(Track {
        id,
        title: v["title"].as_str()?.to_string(),
        artist: v["subtitle"].as_str().unwrap_or_default().to_string(),
        duration_ms: v["duration"].as_u64().unwrap_or(0),
        explicit: v["isExplicit"].as_bool().unwrap_or(false),
        art: art.cloned(),
        yt_id: None,
    })
}

fn single_track(e: &Value) -> Option<Track> {
    let artist = e["artists"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    Some(Track {
        id: e["id"].as_str()?.to_string(),
        title: e["name"].as_str().or(e["title"].as_str())?.to_string(),
        artist,
        duration_ms: e["duration"].as_u64().unwrap_or(0),
        explicit: e["isExplicit"].as_bool().unwrap_or(false),
        art: best_image(e),
        yt_id: None,
    })
}

/// Reads many songs, a few at a time and in the order given. Songs that still fail after the
/// retries are left out and counted. `progress` hears about every song as it finishes.
pub async fn read_tracks(
    ids: &[String],
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> (Vec<Track>, ReadStats) {
    let total = ids.len();
    // Owned ids and a shared counter: borrowed ones make this future too hard for the Tauri
    // command machinery to prove Send ("FnOnce is not general enough").
    let limited = std::sync::Arc::new(AtomicUsize::new(0));
    let mut done: Vec<(usize, Option<Track>)> = Vec::with_capacity(total);
    let mut reads = stream::iter(ids.to_vec().into_iter().enumerate())
        .map(|(i, id)| {
            let limited = limited.clone();
            async move { (i, entity("track", &id, TRIES, &limited).await.ok().and_then(|e| single_track(&e))) }
        })
        .buffer_unordered(PARALLEL);
    while let Some(r) = reads.next().await {
        done.push(r);
        progress(Progress { count: done.len(), total });
    }
    done.sort_by_key(|(i, _)| *i);
    let tracks: Vec<Track> = done.into_iter().filter_map(|(_, t)| t).collect();
    let stats = ReadStats { skipped: total - tracks.len(), rate_limited: limited.load(Relaxed) };
    (tracks, stats)
}

/// Today's date like "10 Dec 2026" (UTC; no date crate needed).
fn today() -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0) as i64;
    // Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{day} {} {year}", MONTHS[month as usize - 1])
}

pub async fn fetch(input: &str, progress: &(dyn Fn(Progress) + Send + Sync)) -> Result<Collection, String> {
    let refs = parse_refs(input);
    let (kind, id) = refs.first().cloned().ok_or("That doesn't look like a Spotify link")?;
    let dropped: Vec<String> = refs.iter().filter(|(k, _)| k == "track").map(|(_, i)| i.clone()).collect();

    if kind == "track" || dropped.len() > 1 {
        // Songs dragged out of Spotify (Ctrl+A in a playlist gives one link per song): make an
        // ad-hoc collection. The embed only lists 100 songs of a playlist, but one song's page
        // always works, so this is how bigger playlists get in.
        let excess = dropped.len().saturating_sub(MAX_DROPPED);
        let ids: Vec<String> = dropped.into_iter().take(MAX_DROPPED).collect();
        // If the drop also names a playlist or album, borrow its name and cover (best effort).
        let named = match refs.iter().find(|(k, _)| k != "track") {
            Some((k, i)) => entity(k, i, 1, &AtomicUsize::new(0)).await.ok(),
            None => None,
        };
        let (tracks, stats) = read_tracks(&ids, progress).await;
        let first = tracks.first().ok_or("Couldn't read those songs from Spotify")?.clone();
        let mut h = DefaultHasher::new();
        ids.hash(&mut h);
        let single = tracks.len() == 1;
        let title = named.as_ref().and_then(|e| e["name"].as_str().or(e["title"].as_str())).map(String::from);
        return Ok(Collection {
            id: if single { format!("track:{}", first.id) } else { format!("tracks:{:x}", h.finish()) },
            kind: "tracks".into(),
            name: if single {
                first.title.clone()
            } else {
                title.clone().unwrap_or_else(|| format!("{} songs · {}", tracks.len(), today()))
            },
            subtitle: if single {
                first.artist.clone()
            } else if title.is_some() {
                format!("{} songs, dropped from Spotify", tracks.len())
            } else {
                "Dropped from Spotify".into()
            },
            cover: named.as_ref().and_then(best_image).or_else(|| first.art.clone()),
            url: single.then(|| format!("https://open.spotify.com/track/{}", first.id)),
            skipped: stats.skipped + excess,
            tracks,
        });
    }

    let e = entity(&kind, &id, TRIES, &AtomicUsize::new(0)).await?;
    let cover = best_image(&e);
    let album_art = if kind == "album" { cover.clone() } else { None };
    let tracks: Vec<Track> = e["trackList"]
        .as_array()
        .map(|list| list.iter().filter_map(|t| list_item(t, album_art.as_ref())).collect())
        .unwrap_or_default();
    if tracks.is_empty() {
        return Err("That playlist has no playable songs".into());
    }
    Ok(Collection {
        id: format!("{kind}:{id}"),
        name: e["name"].as_str().or(e["title"].as_str()).unwrap_or("Untitled").to_string(),
        subtitle: e["subtitle"].as_str().unwrap_or_default().to_string(),
        url: Some(format!("https://open.spotify.com/{kind}/{id}")),
        kind,
        cover,
        tracks,
        skipped: 0,
    })
}

/// Per-track cover art via Spotify's public oEmbed endpoint (upgraded to 640px).
pub async fn track_art(id: &str) -> Result<Option<String>, String> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().unwrap().get(id) {
        return Ok(hit.clone());
    }
    let url = format!("https://open.spotify.com/oembed?url=https://open.spotify.com/track/{id}");
    let v: Value = http().get(url).send().await.map_err(net)?.json().await.map_err(net)?;
    let art = v["thumbnail_url"].as_str().map(|u| u.replace("ab67616d00001e02", "ab67616d0000b273"));
    cache.lock().unwrap().insert(id.to_string(), art.clone());
    Ok(art)
}

#[cfg(test)]
mod tests {
    use super::{parse_refs, today};

    #[test]
    fn a_big_drop_keeps_every_song_in_order() {
        // Ctrl+A in the Spotify app drags one link per song, in both text/plain and text/uri-list.
        let ids: Vec<String> = (0..320).map(|i| format!("{i:022}")).collect();
        let list: String = ids.iter().map(|i| format!("https://open.spotify.com/track/{i}\n")).collect();
        let drop = format!("{list}\n{list}");
        let refs = parse_refs(&drop);
        assert_eq!(refs.len(), 320);
        assert!(refs.iter().zip(&ids).all(|((k, i), want)| k == "track" && i == want));
    }

    #[test]
    fn today_looks_like_a_date() {
        let d = today();
        let parts: Vec<&str> = d.split(' ').collect();
        assert_eq!(parts.len(), 3, "{d}");
        assert!(parts[2].parse::<u32>().unwrap() >= 2025, "{d}");
    }

    #[test]
    fn parses_spotify_drops() {
        let drop = "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc\nspotify:track:4uLU6hMCjMI75M1A2tKUQC";
        assert_eq!(
            parse_refs(drop),
            vec![
                ("playlist".into(), "37i9dQZF1DXcBWIGoYBM5M".into()),
                ("track".into(), "4uLU6hMCjMI75M1A2tKUQC".into())
            ]
        );
        assert_eq!(
            parse_refs("https://open.spotify.com/intl-de/album/4LH4d3cOWNNsVw41Gqt2kv"),
            vec![("album".into(), "4LH4d3cOWNNsVw41Gqt2kv".into())]
        );
        assert_eq!(
            parse_refs("spotify:user:someone:playlist:37i9dQZF1DXcBWIGoYBM5M"),
            vec![("playlist".into(), "37i9dQZF1DXcBWIGoYBM5M".into())]
        );
        assert!(parse_refs("hello world https://example.com").is_empty());
    }
}
