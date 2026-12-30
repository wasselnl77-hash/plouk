mod audio;
mod decode;
mod lastfm;
mod loudness;
mod lyrics;
mod media;
mod pitch;
mod resolver;
mod search;
mod snapshot;
mod spotify;
mod tone;
mod updater;
mod youtube;

#[cfg(target_os = "android")]
mod android;
#[cfg(desktop)]
mod discord;
#[cfg(desktop)]
mod ytdlp;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use audio::{Cmd, Engine, Loaded};
use media::{Media, MediaCmd};
use resolver::{CacheInfo, EngineState, Prepared, Resolver, TrackReq};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};
use tokio::sync::oneshot;

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        #[cfg(desktop)]
        {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
}

/// A Spotify or YouTube link handed to Plouk at launch (`plouk <link>`), waiting for the page to pick it up.
struct LaunchUri(Mutex<Option<String>>);

#[cfg(desktop)]
fn spotify_arg(args: &[String]) -> Option<String> {
    args.iter().skip(1).find(|a| !spotify::parse_refs(a).is_empty() || youtube::parse_link(a).is_some()).cloned()
}

#[tauri::command]
async fn take_launch_uri(launch: State<'_, LaunchUri>) -> Result<Option<String>, String> {
    #[cfg(target_os = "android")]
    if let Some(shared) = android::take_shared().await {
        return Ok(Some(shared));
    }
    Ok(launch.0.lock().unwrap().take())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Platform {
    os: &'static str,
    mobile: bool,
}

#[tauri::command]
fn platform() -> Platform {
    Platform { os: std::env::consts::OS, mobile: cfg!(mobile) }
}

// ------------------------------------------------------------- options

struct Prefs {
    close_to_tray: AtomicBool,
    /// Started by "start at login" (`--autostarted`, or `--hidden` from older versions).
    autostarted: bool,
}

#[tauri::command]
fn launch_hidden(prefs: State<'_, Prefs>) -> bool {
    prefs.autostarted
}

#[tauri::command]
fn set_close_to_tray(prefs: State<'_, Prefs>, on: bool) {
    prefs.close_to_tray.store(on, Ordering::Relaxed);
}

#[derive(Serialize)]
struct Autostart {
    enabled: bool,
    supported: bool,
}

#[tauri::command]
fn autostart_state(app: AppHandle) -> Autostart {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        Autostart { enabled: app.autolaunch().is_enabled().unwrap_or(false), supported: true }
    }
    #[cfg(mobile)]
    {
        let _ = app;
        Autostart { enabled: false, supported: false }
    }
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_autostart::ManagerExt;
        let launcher = app.autolaunch();
        if enabled { launcher.enable() } else { launcher.disable() }.map_err(|e| e.to_string())
    }
    #[cfg(mobile)]
    {
        let _ = (app, enabled);
        Err("Starting at login isn't available on this device".into())
    }
}

#[tauri::command]
fn cache_info(resolver: State<'_, Arc<Resolver>>) -> CacheInfo {
    resolver.cache_info()
}

#[tauri::command]
fn clear_cache(resolver: State<'_, Arc<Resolver>>) -> u64 {
    resolver.clear_cache()
}

#[tauri::command]
fn set_cache_limit(resolver: State<'_, Arc<Resolver>>, bytes: u64) {
    resolver.set_cache_limit(bytes);
}

/// Where saved songs go: a "Plouk" folder in the user's Downloads.
fn saved_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().download_dir().map_err(|e| e.to_string())?.join("Plouk"))
}

/// Keeps a copy of a song as "Artist - Title.<format>" in Downloads/Plouk, in whatever format
/// it was fetched in (usually m4a or opus). Never overwrites: a clash gets " (2)", " (3)"...
#[tauri::command]
async fn save_song(app: AppHandle, resolver: State<'_, Arc<Resolver>>, track: TrackReq) -> Result<String, String> {
    let name = format!("{} - {}", track.artist, track.title);
    let src = std::path::PathBuf::from(resolver.inner().clone().prepare(track).await?.path);
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("m4a").to_string();
    // Characters no file system likes, and no leading dots or overlong names.
    let mut base: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .to_string();
    // File systems count bytes, and one character can take four.
    while base.len() > 200 {
        base.pop();
    }
    if base.is_empty() {
        base = "Song".into();
    }
    // Android apps can't write to Downloads themselves; the system puts the copy there.
    #[cfg(target_os = "android")]
    {
        let _ = app;
        return android::save_song(&src, &format!("{base}.{ext}")).await;
    }
    #[cfg(not(target_os = "android"))]
    {
        let dir = saved_dir(&app)?;
        copy_to(&src, &dir, &base, &ext)
    }
}

/// Copies `src` into `dir` without overwriting anything there.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn copy_to(src: &std::path::Path, dir: &std::path::Path, base: &str, ext: &str) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut dest = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }
    std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().into_owned())
}

/// Opens the Downloads/Plouk folder in the file manager.
#[tauri::command]
fn open_saved_dir(app: AppHandle) -> Result<(), String> {
    let dir = saved_dir(&app)?;
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_cache_dir(resolver: State<'_, Arc<Resolver>>) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(mobile) {
        return Err("Not available on this device".into());
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(resolver.cache_dir()).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_engine(app: AppHandle, resolver: State<'_, Arc<Resolver>>) -> Result<String, String> {
    resolver.update_now(&app).await
}

/// Looks for a newer Plouk and downloads it (see updater.rs). None when up to date.
#[tauri::command]
async fn update_check(app: AppHandle) -> Result<Option<updater::UpdateStatus>, String> {
    updater::check(&app).await
}

#[tauri::command]
fn update_apply(app: AppHandle) -> Result<(), String> {
    updater::apply(&app)
}

/// Plouk's own window as raw pixels, for the options warp.
#[tauri::command]
async fn capture_window(window: tauri::WebviewWindow) -> Result<tauri::ipc::Response, String> {
    let grab = move || {
        let shot = snapshot::capture();
        #[cfg(target_os = "linux")]
        let shot = shot.or_else(|_| snapshot::capture_view(&window));
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        shot
    };
    tauri::async_runtime::spawn_blocking(grab)
        .await
        .map_err(|e| e.to_string())?
        .map(tauri::ipc::Response::new)
}

#[derive(Serialize)]
struct AppInfo {
    version: String,
    engine: EngineState,
}

#[tauri::command]
fn app_info(app: AppHandle, resolver: State<'_, Arc<Resolver>>) -> AppInfo {
    AppInfo { version: app.package_info().version.to_string(), engine: resolver.state() }
}

// ------------------------------------------------------------- spotify & youtube

#[tauri::command]
async fn fetch_collection(
    app: AppHandle,
    resolver: State<'_, Arc<Resolver>>,
    input: String,
) -> Result<spotify::Collection, String> {
    use tauri::Emitter;
    if spotify::parse_refs(&input).is_empty() && youtube::parse_link(&input).is_some() {
        return youtube::fetch(&app, resolver.inner(), &input).await;
    }
    spotify::fetch(&input, &|p| {
        let _ = app.emit("track-progress", p);
    })
    .await
}

/// The search box (see search.rs). Only asked when the user presses Enter.
#[tauri::command]
async fn search_songs(resolver: State<'_, Arc<Resolver>>, query: String) -> Result<Vec<spotify::Track>, String> {
    search::songs(resolver.inner(), &query).await
}

#[tauri::command]
async fn track_art(id: String) -> Result<Option<String>, String> {
    spotify::track_art(&id).await
}

#[tauri::command]
async fn prepare_track(resolver: State<'_, Arc<Resolver>>, track: TrackReq) -> Result<Prepared, String> {
    resolver.inner().clone().prepare(track).await
}

#[tauri::command]
fn engine_state(resolver: State<'_, Arc<Resolver>>) -> EngineState {
    resolver.state()
}

#[tauri::command]
async fn lyrics(track: TrackReq) -> Result<lyrics::Lyrics, String> {
    lyrics::find(&track).await
}

// ------------------------------------------------------------- audio

async fn ask(engine: &Engine, make: impl FnOnce(oneshot::Sender<Result<Loaded, String>>) -> Cmd) -> Result<Loaded, String> {
    let (tx, rx) = oneshot::channel();
    engine.send(make(tx));
    rx.await.map_err(|_| "Audio engine stopped".to_string())?
}

#[tauri::command]
async fn audio_load(engine: State<'_, Engine>, path: String, start: f64, autoplay: bool) -> Result<Loaded, String> {
    ask(&engine, |reply| Cmd::Load { path, start, autoplay, reply }).await
}

#[tauri::command]
async fn audio_crossfade(engine: State<'_, Engine>, path: String, secs: f64) -> Result<Loaded, String> {
    ask(&engine, |reply| Cmd::Crossfade { path, secs, reply }).await
}

#[tauri::command]
fn audio_play(engine: State<'_, Engine>) {
    engine.send(Cmd::Play);
}

#[tauri::command]
fn audio_pause(engine: State<'_, Engine>) {
    engine.send(Cmd::Pause);
}

#[tauri::command]
fn audio_seek(engine: State<'_, Engine>, secs: f64, n: u64) {
    engine.send(Cmd::Seek { secs, n });
}

#[tauri::command]
fn audio_volume(engine: State<'_, Engine>, volume: f32) {
    engine.send(Cmd::Volume(volume));
}

#[tauri::command]
fn audio_rate(engine: State<'_, Engine>, rate: f32) {
    engine.send(Cmd::Rate(rate));
}

#[tauri::command]
fn audio_pitch(engine: State<'_, Engine>, semitones: f32) {
    engine.send(Cmd::Pitch(semitones));
}

#[tauri::command]
fn audio_tone(engine: State<'_, Engine>, bass: f32, treble: f32) {
    engine.send(Cmd::Tone { bass, treble });
}

#[tauri::command]
fn audio_stop(engine: State<'_, Engine>) {
    engine.send(Cmd::Stop);
}

#[tauri::command]
fn audio_normalize(engine: State<'_, Engine>, on: bool) {
    engine.send(Cmd::Normalize(on));
}

#[tauri::command]
fn audio_eco(engine: State<'_, Engine>, on: bool) {
    engine.send(Cmd::Eco(on));
}

// ------------------------------------------------------------- system

#[tauri::command]
fn media_meta(app: AppHandle, media: State<'_, Media>, title: String, artist: String, album: String, cover: Option<String>, duration: f64) {
    #[cfg(desktop)]
    app.state::<discord::Discord>().send(discord::Msg::Track {
        title: title.clone(),
        artist: artist.clone(),
        album: album.clone(),
        cover: cover.clone(),
        duration,
    });
    #[cfg(mobile)]
    let _ = app;
    media.send(MediaCmd::Meta { title, artist, album, cover, duration });
}

#[tauri::command]
fn media_playback(app: AppHandle, media: State<'_, Media>, playing: bool, pos: f64) {
    #[cfg(desktop)]
    app.state::<discord::Discord>().send(discord::Msg::Playback { playing, pos });
    #[cfg(mobile)]
    let _ = app;
    media.send(MediaCmd::Playback { playing, pos });
}

// ------------------------------------------------------------- Last.fm (see lastfm.rs)

#[tauri::command]
fn lastfm_state(lastfm: State<'_, lastfm::Lastfm>) -> lastfm::LastfmState {
    lastfm.state()
}

#[tauri::command]
async fn lastfm_connect(app: AppHandle, lastfm: State<'_, lastfm::Lastfm>) -> Result<(), String> {
    lastfm.connect(&app).await
}

#[tauri::command]
async fn lastfm_finish(app: AppHandle, lastfm: State<'_, lastfm::Lastfm>) -> Result<Option<String>, String> {
    lastfm.finish(&app).await
}

#[tauri::command]
fn lastfm_disconnect(app: AppHandle, lastfm: State<'_, lastfm::Lastfm>) {
    lastfm.disconnect(&app)
}

#[tauri::command]
async fn lastfm_now_playing(lastfm: State<'_, lastfm::Lastfm>, song: lastfm::Scrobble) -> Result<(), String> {
    lastfm.now_playing(song).await
}

#[tauri::command]
async fn lastfm_scrobble(app: AppHandle, lastfm: State<'_, lastfm::Lastfm>, song: lastfm::Scrobble) -> Result<(), String> {
    lastfm.scrobble(&app, song).await
}

/// "Show on Discord" in Options.
#[tauri::command]
fn set_discord(_app: AppHandle, on: bool) {
    #[cfg(desktop)]
    _app.state::<discord::Discord>().send(discord::Msg::Enabled(on));
    #[cfg(mobile)]
    let _ = on;
}

#[tauri::command]
fn media_volume(media: State<'_, Media>, volume: f64) {
    media.send(MediaCmd::Volume(volume));
}

#[tauri::command]
fn load_state(app: AppHandle) -> Option<Value> {
    read_json(&app.path().app_data_dir().ok()?, "state")
}

/// A saved file: the library ("state"), or the lyrics the user added ("lyrics"). Every good one is
/// copied aside at launch, so if the file is ever damaged (a crash or power cut while writing) the
/// previous one is used instead of starting empty.
fn read_json(dir: &std::path::Path, name: &str) -> Option<Value> {
    let (main, backup) = (dir.join(format!("{name}.json")), dir.join(format!("{name}.json.bak")));
    let read = |p: &std::path::Path| serde_json::from_slice::<Value>(&std::fs::read(p).ok()?).ok().filter(Value::is_object);
    if let Some(state) = read(&main) {
        let _ = std::fs::copy(&main, &backup);
        return Some(state);
    }
    read(&backup)
}

/// Runs off the main thread: waiting for the disk there would freeze the window.
#[tauri::command(async)]
fn save_state(app: AppHandle, state: Value) -> Result<(), String> {
    write_json(&app, "state", &state)
}

#[tauri::command]
fn load_own_lyrics(app: AppHandle) -> Option<Value> {
    read_json(&app.path().app_data_dir().ok()?, "lyrics")
}

#[tauri::command(async)]
fn save_own_lyrics(app: AppHandle, all: Value) -> Result<(), String> {
    write_json(&app, "lyrics", &all)
}

fn write_json(app: &AppHandle, name: &str, value: &Value) -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{name}.json.tmp"));
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, &bytes)?;
        file.sync_all() // on disk before it takes the place of the old one
    };
    write().map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dir.join(format!("{name}.json"))).map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Quitting from outside the page (tray, media widget, window close): the page saves first and
/// then calls `quit_app`. If it doesn't answer, Plouk closes anyway.
#[cfg_attr(mobile, allow(dead_code))]
pub(crate) fn request_quit(app: &AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("quit-requested", ());
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        app.exit(0);
    });
}

// ------------------------------------------------------------- mini player

#[derive(Default)]
struct Mini {
    /// x, y, width, height and maximized state of the window before it became the mini player.
    saved: Mutex<Option<(i32, i32, u32, u32, bool)>>,
    /// Where the mini player was last left, so it comes back to the same corner.
    spot: Mutex<Option<(i32, i32)>>,
}

/// The mini player is the same window, made small, kept on top and put back afterwards. (Wayland
/// compositors may ignore "always on top" and where the window is placed.)
#[tauri::command]
fn set_mini(app: AppHandle, mini: State<'_, Mini>, on: bool) -> Result<(), String> {
    #[cfg(mobile)]
    {
        let _ = (app, mini, on);
        Err("The mini player is for computers".into())
    }
    #[cfg(desktop)]
    {
        use tauri::{LogicalSize, PhysicalPosition, PhysicalSize};
        const MINI: (f64, f64) = (400.0, 148.0);
        const MINI_MIN: (f64, f64) = (300.0, 110.0);
        const FULL_MIN: (f64, f64) = (1000.0, 660.0); // keep in step with tauri.conf.json
        let w = app.get_webview_window("main").ok_or("No window")?;
        let err = |e: tauri::Error| e.to_string();
        let mut saved = mini.saved.lock().unwrap();
        if on {
            if saved.is_some() {
                return Ok(());
            }
            let (pos, size) = (w.outer_position().map_err(err)?, w.inner_size().map_err(err)?);
            let maximized = w.is_maximized().map_err(err)?;
            if maximized {
                w.unmaximize().map_err(err)?;
            }
            *saved = Some((pos.x, pos.y, size.width, size.height, maximized));
            w.set_min_size(Some(LogicalSize::new(MINI_MIN.0, MINI_MIN.1))).map_err(err)?;
            w.set_size(LogicalSize::new(MINI.0, MINI.1)).map_err(err)?;
            let spot = *mini.spot.lock().unwrap();
            if let Some((x, y)) = spot {
                let _ = w.set_position(PhysicalPosition::new(x, y));
            } else if let Ok(Some(m)) = w.current_monitor() {
                // First time: the bottom right corner of the screen the window is on.
                let (area, scale) = (m.work_area(), m.scale_factor());
                let x = area.position.x + area.size.width as i32 - ((MINI.0 + 24.0) * scale) as i32;
                let y = area.position.y + area.size.height as i32 - ((MINI.1 + 24.0) * scale) as i32;
                let _ = w.set_position(PhysicalPosition::new(x, y));
            }
            let _ = w.set_always_on_top(true);
        } else if let Some((x, y, width, height, maximized)) = saved.take() {
            if let Ok(p) = w.outer_position() {
                *mini.spot.lock().unwrap() = Some((p.x, p.y));
            }
            let _ = w.set_always_on_top(false);
            w.set_min_size(Some(LogicalSize::new(FULL_MIN.0, FULL_MIN.1))).map_err(err)?;
            w.set_size(PhysicalSize::new(width, height)).map_err(err)?;
            let _ = w.set_position(PhysicalPosition::new(x, y));
            if maximized {
                let _ = w.maximize();
            }
        }
        Ok(())
    }
}

#[cfg(desktop)]
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use media::MediaKey;
    use tauri::{
        menu::{Menu, MenuItem, PredefinedMenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
        Emitter,
    };
    let show = MenuItem::with_id(app, "show", "Show Plouk", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Play / Pause", true, None::<&str>)?;
    let next = MenuItem::with_id(app, "next", "Next", true, None::<&str>)?;
    let prev = MenuItem::with_id(app, "prev", "Previous", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Plouk", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show, &PredefinedMenuItem::separator(app)?, &toggle, &next, &prev, &PredefinedMenuItem::separator(app)?, &quit],
    )?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    TrayIconBuilder::with_id("plouk")
        .icon(icon)
        .tooltip("Plouk")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "quit" => request_quit(app),
            action => {
                let _ = app.emit("media-key", MediaKey::new(action));
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    let args: Vec<String> = std::env::args().collect();
    #[cfg(desktop)]
    let (launch_uri, autostarted) = (spotify_arg(&args), args.iter().any(|a| a == "--autostarted" || a == "--hidden"));
    #[cfg(mobile)]
    let (launch_uri, autostarted) = (None, false);

    let builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            use tauri::Emitter;
            // Launching Plouk again with a link plays it in the running window.
            if let Some(uri) = spotify_arg(&args) {
                let _ = app.emit("media-key", media::MediaKey { uri: Some(uri), ..media::MediaKey::new("open") });
            }
            show_main(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostarted"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::Pending::default())
        .manage(discord::Discord::spawn());

    #[cfg(target_os = "android")]
    let builder = builder.plugin(android::init());

    let app = builder
        .manage(LaunchUri(Mutex::new(launch_uri)))
        .manage(Mini::default())
        .manage(Prefs { close_to_tray: AtomicBool::new(true), autostarted })
        .setup(|app| {
            let handle = app.handle().clone();
            app.manage(Engine::spawn(handle.clone()));
            app.manage(Media::spawn(handle.clone()));
            app.manage(lastfm::Lastfm::load(&handle));
            let resolver = Resolver::new(&handle)?;
            app.manage(resolver.clone());
            tauri::async_runtime::spawn(resolver.ensure(handle.clone()));

            #[cfg(desktop)]
            {
                if let Err(e) = build_tray(app) {
                    eprintln!("[plouk] tray unavailable: {e}");
                }
                // The page shows the window once it has painted; this is only a safety net.
                let hidden = app.state::<Prefs>().autostarted;
                tauri::async_runtime::spawn(async move {
                    if hidden {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                    if let Some(w) = handle.get_webview_window("main") {
                        if !w.is_visible().unwrap_or(true) {
                            let _ = w.show();
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides to the tray (music keeps playing) unless the user chose "Quit".
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if cfg!(desktop) {
                    api.prevent_close();
                    if window.state::<Prefs>().close_to_tray.load(Ordering::Relaxed) {
                        let _ = window.hide();
                    } else {
                        request_quit(window.app_handle());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            take_launch_uri,
            platform,
            fetch_collection,
            search_songs,
            track_art,
            prepare_track,
            engine_state,
            lyrics,
            audio_load,
            audio_crossfade,
            audio_play,
            audio_pause,
            audio_seek,
            audio_volume,
            audio_rate,
            audio_pitch,
            audio_tone,
            audio_stop,
            media_meta,
            media_playback,
            media_volume,
            set_discord,
            lastfm_state,
            lastfm_connect,
            lastfm_finish,
            lastfm_disconnect,
            lastfm_now_playing,
            lastfm_scrobble,
            load_state,
            save_state,
            load_own_lyrics,
            save_own_lyrics,
            quit_app,
            set_mini,
            launch_hidden,
            set_close_to_tray,
            autostart_state,
            set_autostart,
            cache_info,
            clear_cache,
            set_cache_limit,
            open_cache_dir,
            save_song,
            open_saved_dir,
            update_engine,
            update_check,
            update_apply,
            app_info,
            audio_normalize,
            audio_eco,
            capture_window,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Plouk");

    app.run(|_app, _event| {
        // macOS: clicking the Dock icon brings the hidden window back.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            show_main(_app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::read_json;

    #[test]
    fn a_damaged_library_falls_back_to_the_last_good_one() {
        let dir = std::env::temp_dir().join(format!("plouk-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_json(&dir, "state").is_none());
        std::fs::write(dir.join("state.json"), br#"{"v":1,"library":[1]}"#).unwrap();
        assert!(read_json(&dir, "state").is_some());
        for damaged in [&b""[..], br#"{"v":1,"libr"#, b"null"] {
            std::fs::write(dir.join("state.json"), damaged).unwrap();
            assert_eq!(read_json(&dir, "state").unwrap()["library"][0], 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
