//! YouTube and YouTube Music links. A watch link becomes a one-song collection,
//! a playlist link the whole playlist (any length). The list itself is read by
//! yt-dlp on desktop (ytdlp.rs) and by NewPipe on Android (android.rs); this
//! file understands the links and tidies titles so lyrics lookup works.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{
    resolver::Resolver,
    spotify::{Collection, Track},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Video(String),
    Playlist(String),
    /// An auto-generated Mix (list=RD…): it never ends, so it can't be a collection.
    Mix,
}

/// One video as the extractor reported it.
#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub artist: Option<String>,
    pub secs: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Listing {
    pub name: Option<String>,
    pub by: Option<String>,
    pub entries: Vec<Entry>,
}

#[derive(Serialize, Clone)]
pub struct Progress {
    pub count: usize,
    pub total: Option<usize>,
}

pub fn emit_progress(app: &AppHandle, count: usize, total: Option<usize>) {
    let _ = app.emit("read-progress", Progress { count, total });
}

// ------------------------------------------------------------------ links

pub fn valid_video_id(s: &str) -> bool {
    s.len() == 11 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_list_id(s: &str) -> bool {
    (13..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The first YouTube / YouTube Music link in dropped or pasted text.
pub fn parse_link(input: &str) -> Option<Link> {
    let separators = |c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\'' | '<' | '>' | '(' | ')');
    input.split(separators).find_map(|t| parse_one(t.trim()))
}

fn parse_one(token: &str) -> Option<Link> {
    let rest = token.split_once("://").map_or(token, |(_, r)| r);
    let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    let short = host == "youtu.be";
    if !(short || host == "youtube.com" || host.ends_with(".youtube.com")) {
        return None;
    }
    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let param = |name: &str| {
        query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
    };
    let mut segs = path.split('/').filter(|s| !s.is_empty());
    let video = if short {
        segs.next().map(String::from)
    } else {
        match segs.next() {
            Some("watch") => param("v"),
            Some("shorts" | "live" | "embed" | "v") => segs.next().map(String::from),
            _ => None,
        }
    }
    .filter(|v| valid_video_id(v));
    let list = param("list").filter(|l| valid_list_id(l));

    match (video, list) {
        // RDCLAK… are finite, curated playlists; every other RD… is an endless Mix.
        (Some(v), Some(l)) if l.starts_with("RD") => Some(Link::Video(v)),
        (None, Some(l)) if l.starts_with("RD") && !l.starts_with("RDCLAK") => Some(Link::Mix),
        (_, Some(l)) => Some(Link::Playlist(l)),
        (Some(v), None) => Some(Link::Video(v)),
        (None, None) => None,
    }
}

// ------------------------------------------------------------------ titles

const JUNK_WORDS: [&str; 14] = [
    "official", "lyrics", "lyric", "lyrical", "audio", "video", "visualizer", "visualiser", "mv", "hd", "hq", "4k", "music", "clip",
];
const JUNK_FILLER: [&str; 11] = ["with", "the", "full", "song", "version", "new", "original", "m", "v", "1080p", "explicit"];

/// "(Official Video)", "[Lyrics]", "Audio" and friends, but not "(Live)" or "(Remastered 2011)".
fn is_junk(s: &str) -> bool {
    let lower = s.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    !words.is_empty()
        && words.iter().any(|w| JUNK_WORDS.contains(w))
        && words.iter().all(|w| JUNK_WORDS.contains(w) || JUNK_FILLER.contains(w))
}

fn strip_junk(title: &str) -> String {
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '(' => ')',
            '[' => ']',
            '【' => '】',
            _ => {
                out.push(c);
                continue;
            }
        };
        let mut inner = String::new();
        let mut closed = false;
        for d in chars.by_ref() {
            if d == close {
                closed = true;
                break;
            }
            inner.push(d);
        }
        if !(closed && is_junk(&inner)) {
            out.push(c);
            out.push_str(&inner);
            if closed {
                out.push(close);
            }
        }
    }
    // "Title | Official Video" and "Title - Lyrics" leave the junk after a separator.
    for sep in [" | ", " // ", " - ", " – "] {
        if let Some((head, tail)) = out.rsplit_once(sep) {
            if is_junk(tail) {
                out = head.to_string();
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(|c| c == '-' || c == '|' || c == ' ').to_string()
}

/// A readable (title, artist) from a YouTube title, its channel and, on YouTube Music, its artist tag.
pub fn tidy(raw_title: &str, channel: &str, artist: Option<&str>) -> (String, String) {
    let topic = channel.strip_suffix(" - Topic");
    let hint = artist.map(str::trim).filter(|a| !a.is_empty()).or(topic).unwrap_or(channel).trim().to_string();
    let trusted = artist.is_some_and(|a| !a.trim().is_empty()) || topic.is_some();
    let cleaned = strip_junk(raw_title);
    let title = if cleaned.is_empty() { raw_title.trim().to_string() } else { cleaned };

    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = title.split_once(sep) {
            let (left, right) = (left.trim(), right.trim().trim_matches(|c| matches!(c, '"' | '“' | '”')));
            if left.is_empty() || right.is_empty() {
                continue;
            }
            let (l, h) = (left.to_lowercase(), hint.to_lowercase());
            if !trusted || l.contains(&h) || h.contains(&l) {
                return (right.to_string(), left.to_string());
            }
            break;
        }
    }
    (title, hint)
}

pub fn thumb(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")
}

pub fn track(e: &Entry) -> Track {
    let (title, artist) = tidy(&e.title, &e.channel, e.artist.as_deref());
    Track {
        id: format!("yt-{}", e.id),
        title,
        artist,
        duration_ms: (e.secs.max(0.0) * 1000.0) as u64,
        explicit: false,
        art: Some(thumb(&e.id)),
        yt_id: Some(e.id.clone()),
    }
}

// ------------------------------------------------------------------ collections

/// Plain words for the errors people actually hit.
pub fn friendly(err: &str, what: &str) -> String {
    let e = err.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["urlopen error", "name resolution", "network is unreachable", "timed out", "getaddrinfo", "connection refused", "connection reset", "failed to resolve", "dns error", "error sending request"]) {
        "Couldn't reach YouTube. Check your internet connection".into()
    } else if has(&["private", "does not exist", "unavailable", "not available", "been removed", "terminated", "http error 400", "http error 404"]) {
        format!("That {what} is private or unavailable")
    } else if has(&["sign in", "confirm you"]) {
        "YouTube wants a sign-in for that. Try again in a while".into()
    } else {
        err.trim_start_matches("ERROR: ").chars().take(140).collect()
    }
}

pub async fn fetch(app: &AppHandle, resolver: &std::sync::Arc<Resolver>, input: &str) -> Result<Collection, String> {
    let link = parse_link(input).ok_or("That doesn't look like a YouTube link")?;
    if link == Link::Mix {
        return Err("That's a YouTube Mix, which never ends. Open one song from it and share that instead".into());
    }
    #[cfg(desktop)]
    let listing = crate::ytdlp::read(resolver, app, &link).await?;
    #[cfg(target_os = "android")]
    let listing = {
        let _ = (app, resolver);
        crate::android::read(&link).await?
    };
    #[cfg(target_os = "ios")]
    let listing: Listing = {
        let _ = (app, resolver);
        return Err("Not supported on this device yet".into());
    };
    build(&link, listing)
}

fn build(link: &Link, listing: Listing) -> Result<Collection, String> {
    let tracks: Vec<Track> = listing.entries.iter().filter(|e| valid_video_id(&e.id)).map(track).collect();
    let first = tracks.first().ok_or("That playlist has no playable songs")?.clone();
    Ok(match link {
        Link::Playlist(list) => Collection {
            id: format!("yt:{list}"),
            kind: "playlist".into(),
            name: listing.name.filter(|n| !n.is_empty()).unwrap_or_else(|| "YouTube playlist".into()),
            subtitle: listing.by.filter(|n| !n.is_empty()).unwrap_or_else(|| "YouTube".into()),
            cover: first.art.clone(),
            url: Some(format!("https://www.youtube.com/playlist?list={list}")),
            tracks,
            skipped: 0,
        },
        _ => {
            let id = first.yt_id.clone().unwrap_or_default();
            Collection {
                id: format!("yt:{id}"),
                kind: "tracks".into(),
                name: first.title.clone(),
                subtitle: first.artist.clone(),
                cover: first.art.clone(),
                url: Some(format!("https://www.youtube.com/watch?v={id}")),
                tracks: vec![first],
                skipped: 0,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> Option<Link> {
        Some(Link::Video(id.into()))
    }

    #[test]
    fn parses_video_links() {
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=abc",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=xyz",
            "m.youtube.com/watch?feature=share&v=dQw4w9WgXcQ",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
        ] {
            assert_eq!(parse_link(url), video("dQw4w9WgXcQ"), "{url}");
        }
    }

    #[test]
    fn parses_playlists_and_mixes() {
        let pl = Some(Link::Playlist("PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".into()));
        assert_eq!(parse_link("https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"), pl);
        assert_eq!(parse_link("https://music.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI&si=q"), pl);
        assert_eq!(parse_link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI&index=3"), pl);
        assert_eq!(parse_link("https://youtu.be/dQw4w9WgXcQ?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"), pl);
        // Mixes are one song; curated RDCLAK lists are real playlists.
        assert_eq!(parse_link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ&start_radio=1"), video("dQw4w9WgXcQ"));
        assert_eq!(parse_link("https://www.youtube.com/playlist?list=RDdQw4w9WgXcQ"), Some(Link::Mix));
        assert!(matches!(parse_link("https://www.youtube.com/playlist?list=RDCLAK5uy_kRHSmBvTWKQkMGXd01s3rr_s1jBQVd_0Q"), Some(Link::Playlist(_))));
        // Watch later / liked lists need a login; the video alone still plays.
        assert_eq!(parse_link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=WL"), video("dQw4w9WgXcQ"));
    }

    #[test]
    fn ignores_other_links() {
        assert_eq!(parse_link("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"), None);
        assert_eq!(parse_link("https://notyoutube.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(parse_link("https://www.youtube.com/"), None);
        assert_eq!(parse_link("hello"), None);
    }

    #[test]
    fn cleans_titles() {
        let t = |title, ch, art| tidy(title, ch, art);
        assert_eq!(t("Peso Pluma - BELLAKEO (Official Video)", "Peso Pluma", None), ("BELLAKEO".into(), "Peso Pluma".into()));
        assert_eq!(t("Taylor Swift - The Fate of Ophelia (Official Music Video)", "Taylor Swift", None), ("The Fate of Ophelia".into(), "Taylor Swift".into()));
        assert_eq!(t("Ed Sheeran - Shape of You [Lyrics]", "Lyrics Hub", None), ("Shape of You".into(), "Ed Sheeran".into()));
        assert_eq!(t("Song Name (Audio)", "Some Band", None), ("Song Name".into(), "Some Band".into()));
        assert_eq!(t("Song Name | Official Video", "Some Band", None), ("Song Name".into(), "Some Band".into()));
        assert_eq!(t("Artist – Title (Official Lyric Video) [HD]", "x", None), ("Title".into(), "Artist".into()));
        // Real parentheses survive; YouTube Music's own tags are trusted.
        assert_eq!(t("Song (Live at Wembley)", "Band", None), ("Song (Live at Wembley)".into(), "Band".into()));
        assert_eq!(t("Foo - Remastered 2011", "Queen - Topic", None), ("Foo - Remastered 2011".into(), "Queen".into()));
        assert_eq!(t("Bohemian Rhapsody", "Queen - Topic", Some("Queen")), ("Bohemian Rhapsody".into(), "Queen".into()));
        assert_eq!(t("Queen - Bohemian Rhapsody (Official Video)", "Queen Official", Some("Queen")), ("Bohemian Rhapsody".into(), "Queen".into()));
        assert_eq!(t("Just A Title", "A Channel", None), ("Just A Title".into(), "A Channel".into()));
    }

    #[test]
    fn friendly_errors() {
        assert!(friendly("[youtube:tab] x: YouTube said: The playlist does not exist.", "playlist").contains("private or unavailable"));
        assert!(friendly("Unable to download API page: <urlopen error [Errno -3] Temporary failure in name resolution>", "playlist").contains("internet"));
        assert!(friendly("[youtube:tab] PLx: Unable to download API page: HTTP Error 400: Bad Request", "playlist").contains("private or unavailable"));
        assert_eq!(friendly("Private video. Sign in if you've been granted access", "video"), "That video is private or unavailable");
    }

    #[test]
    fn builds_collections() {
        let e = |id: &str, title: &str| Entry { id: id.into(), title: title.into(), channel: "Ch".into(), secs: 100.0, ..Default::default() };
        let one = build(&Link::Video("aaaaaaaaaaa".into()), Listing { entries: vec![e("aaaaaaaaaaa", "A - B (Audio)")], ..Default::default() }).unwrap();
        assert_eq!((one.id.as_str(), one.kind.as_str(), one.name.as_str()), ("yt:aaaaaaaaaaa", "tracks", "B"));
        assert_eq!(one.tracks[0].yt_id.as_deref(), Some("aaaaaaaaaaa"));
        let pl = Listing { name: Some("Mine".into()), entries: vec![e("aaaaaaaaaaa", "x"), e("bad", "y")], ..Default::default() };
        let c = build(&Link::Playlist("PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".into()), pl).unwrap();
        assert_eq!((c.id.as_str(), c.tracks.len()), ("yt:PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI", 1));
        assert!(build(&Link::Video("aaaaaaaaaaa".into()), Listing::default()).is_err());
    }
}
