<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/ehs-logo-dark.svg">
    <img src="docs/brand/ehs-logo-light.svg" alt="EHS studio" width="150">
  </picture>
</p>

<h1 align="center">Plouk</h1>

<p align="center">
  A little record player for Windows, macOS, Linux and Android.<br>
  Drag a playlist out of Spotify (or share it to Plouk on your phone), and it plays.
</p>

<p align="center">
  <img src="docs/screenshots/plouk.png" alt="Plouk playing Daft Punk's Discovery" width="880">
</p>

We made Plouk because music apps started to feel like spreadsheets. We wanted
something closer to putting on a record: you pick something, the needle drops,
and the rest of the screen gets out of the way.

So that's what it is. A turntable, a queue, and not much else.

## What it does

- **Drop anything from Spotify.** Playlists, albums, one song or a handful of
  them. Drag them straight out of the Spotify app, paste a link, or run
  `plouk <link>`. On your phone, tap Share → Plouk. You don't need a Spotify
  account or an API key.
- **Or paste a YouTube link.** A video, a YouTube Music song or a whole
  playlist, of any length. Auto-generated Mixes never end, so those play as
  the one song you opened.
- **Or just search.** Ctrl + F looks through your own library as you type.
  Press Enter and it searches YouTube Music too. Click a song to play it.
- **Your own playlists.** Make them, name them, and add any song from the
  right-click menu. The heart next to the song keeps it in Liked songs.
  Right-click a playlist to rename it or check its link for new songs.
- **A mini player.** View → Mini player (or Ctrl + Shift + M) shrinks the
  window to a small always-on-top card with the record and the main buttons.
  Drag it anywhere; Esc brings the full window back. (Some Wayland desktops
  ignore "always on top".)
- **It behaves like a turntable.** The tonearm is the progress bar. It creeps
  inward as the song plays, and you can grab it to seek. Changing songs swaps
  the record: the arm lifts, the old record slides away, the new one comes out
  of its sleeve, and the music starts when the needle lands. Pausing spins it
  down.
- **The colors come from the album.** The glow behind the frosted glass picks
  up the cover's colors and breathes a little with the bass.
- **Even volume.** Every song gets measured once and played at the same
  loudness, so a quiet acoustic track and a loud pop single sit nicely next to
  each other.
- **Play it your way.** Loop a song or the whole playlist, shuffle it (every
  song plays once before any repeats, and Previous goes back through what you
  really heard), and slow songs down or speed them up while they play, like a
  turntable's pitch control. Bass and treble knobs work like the ones on an old
  amp.
- **Your queue, your order.** Drag a song to a new spot (on a phone, press and
  hold, then drag). Right-click a song, or press and hold and let go, to play
  it next or remove it; removing has an Undo.
- **Keep a song.** Right-click a song and pick "Save song to Downloads".
  It lands in Downloads/Plouk as "Artist - Title", in the format
  it came in (usually .m4a or .opus). On a phone this needs Android 10.
- **Lyrics, also your own.** They come from YouTube Music and LRCLIB and follow
  the song. If they're wrong or missing, press the pencil: fix a word, paste
  them, or load an .lrc or .txt file. "Set timing" plays the song while you
  press Space at every line. Drop a whole pile of files named
  "Artist - Title.lrc" on the window and each finds its song.
- **Show it off, if you want.** Plouk can put what you're listening to on your
  Discord profile and scrobble it to Last.fm. Both are off until you turn
  them on.
- **The small stuff you'd expect.** Crossfade, a shelf with
  everything you've dropped in, media keys, a tray icon, automatic updates,
  and it remembers where you left off. There's a lite mode for slower
  computers and phones.

<p align="center">
  <img src="docs/screenshots/options.png" alt="The options panel" width="49%">
  <img src="docs/screenshots/menus.png" alt="The Playback menu" width="49%">
</p>

Opening the options bends the whole window out of the way with a radial blur,
then puts everything back when you close them. It's a silly amount of effort
for a settings screen and we're not sorry.

<p align="center">
  <img src="docs/screenshots/warp.png" alt="The window warping as the options open" width="49%">
  <img src="docs/screenshots/first-launch.png" alt="Plouk on first launch, waiting for a playlist" width="49%">
</p>

## On your phone

On Android you share instead of drag. In Spotify, open a playlist, album or
song, tap Share and pick Plouk. The same works for YouTube and YouTube Music.
It keeps playing with the screen off, shows up
on the lock screen and in the notification shade, and the buttons on your
headphones work. Your queue and the lyrics live in a sheet you pull up from
the bottom. On a tablet you get the full layout.

<p align="center">
  <img src="docs/screenshots/android.png" alt="Plouk playing on an Android phone" width="270">
  &nbsp;&nbsp;
  <img src="docs/screenshots/android-controls.png" alt="Plouk's controls in the Android notification shade" width="270">
</p>

## Getting it

Everything is on the [releases page](../../releases).

**Linux.** On Debian, Ubuntu or Mint, grab the `.deb` and install it:

```bash
sudo apt install ./plouk-0.4.3-linux-amd64.deb
```

On openSUSE or Fedora, grab the `.rpm`. It isn't signed by a repository, so
openSUSE needs to be told that's okay:

```bash
sudo zypper install --allow-unsigned-rpm ./plouk-0.4.3-linux-x86_64.rpm
```

On Fedora it's `sudo dnf install ./plouk-0.4.3-linux-x86_64.rpm`.

Anywhere else, the `.AppImage` works too: make it executable and run it.

**Windows.** Run `plouk-0.4.3-windows-x64-setup.exe`. The installer isn't
signed yet, so Windows SmartScreen may warn you: click **More info**, then
**Run anyway**. Windows 10 and 11 are supported.

**macOS.** Open the `.dmg` and drag Plouk into Applications. It runs on Apple
Silicon and Intel Macs with macOS 11 or newer. We don't have an Apple
developer account yet, so the app isn't signed. The first time, right-click
Plouk in Applications and choose Open. If macOS still refuses, go to System
Settings → Privacy & Security and click Open Anyway.

**Android.** Download the `.apk` on your phone and open it. Android asks you
to allow installs from your browser or files app; allow it once and you're
set. You need Android 8 or newer.

On a computer, the first song you play makes Plouk download its own copy of
[yt-dlp](https://github.com/yt-dlp/yt-dlp) (about 40 MB), plus
[Deno](https://deno.com) if you don't already have Node or Deno installed.
On Android there's nothing extra to download.

**Updates.** From 0.2.3 on, Plouk keeps itself up to date. It checks in the
background, and when a new version is ready a small note pops up with a
button. On a Mac or with the AppImage, the new version is already in place and
you just restart. With the `.deb`, Linux asks for your password first. On
Android, the system installer opens and you tap Update. Every update is signed,
and Plouk won't install one that doesn't match. You can turn this off in
Options → Storage & engine. If you have an older version, install 0.2.3 by
hand once.

## How it works

A drag out of Spotify only carries links, never audio. Plouk reads the song
list from Spotify's public embed page and then finds each song on YouTube
Music. (A YouTube link skips the search: the song list is read from YouTube
and each song plays its exact video.) On computers that's done with yt-dlp.
On Android, where apps can't run
programs like that, it uses the
[NewPipe extractor](https://github.com/TeamNewPipe/NewPipeExtractor), the
library behind the NewPipe app. Either way only the audio stream gets
fetched, so there are no ads. Songs are kept after the first play, and the
next two get fetched ahead of time, so skipping is instant.

It's written in Rust with [Tauri](https://tauri.app). The audio engine
(decoding, crossfades, loudness), the Spotify and YouTube parts and the system
integration live in `src-tauri/src`. The Android bits (NewPipe, the media
notification, sharing) are a small Kotlin plugin in
`src-tauri/gen/android/app/src/main/java/com/plouk/player`. The interface is
plain HTML, CSS and JavaScript with no build step, in `ui/`.

## Keyboard

| Key | What it does |
| --- | --- |
| Space | Play / pause |
| ← → | Seek 5 seconds |
| Shift + ← → | Previous / next song |
| ↑ ↓ | Volume |
| M | Mute |
| R | Loop off / playlist / song |
| S | Shuffle on / off |
| H | Like this song |
| [ / ] / \\ | Slower / faster / back to normal speed and pitch |
| Q / L | Queue / lyrics |
| Ctrl + F | Search |
| Ctrl + V | Play a copied Spotify or YouTube link |
| Ctrl + Shift + M | Mini player (Esc to come back) |
| Ctrl + , | Options |
| F10 | Open the menus |
| Ctrl + W / Ctrl + Q | Hide to tray / quit |

On a Mac, use ⌘ instead of Ctrl.

## Good to know

- Spotify's public page only shows the first 100 songs of a playlist, and
  private playlists can't be read. YouTube playlists have no such limit, but
  private ones still can't be read. On a laptop, to bring in a longer Spotify
  playlist: open it in the Spotify app, press Ctrl + A to select every song,
  and drag them all into Plouk. They're read one by one, so 300 songs take a
  minute or so.
- We build and test Plouk on openSUSE Tumbleweed (KDE, Wayland), Linux Mint
  (Cinnamon, X11) and on Android, phone and tablet sizes. The Windows and Mac versions are built on GitHub's
  machines, but we haven't had a real Windows PC or Mac to try them on yet.
  If something's off there, tell us.
- On Wayland the options animation falls back to a simpler version.
- The matching usually lands on the official audio, but now and then a wrong
  version sneaks in. Right-click it, choose "Wrong song?" and pick the right
  one; Plouk remembers.
- What you search for goes to YouTube Music, without an account. Typing alone
  only looks through your own library.
- Plouk is for listening at home. If you love an artist, go support them where
  it counts.

## Building it yourself

You'll need Rust and the [Tauri prerequisites](https://tauri.app/start/prerequisites/)
for your system, plus the Tauri CLI:

```bash
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

That gives you a `.deb` and an `.AppImage` on Linux, or a `.app` and a `.dmg`
on a Mac. On Linux you can also copy `src-tauri/target/release/plouk` to
`dist/plouk` and run `./install.sh` to put it in your app menu.

For Android you'll also need the Android SDK, the NDK and Java 17 or newer:

```bash
cargo tauri android build --apk
```

Releases build themselves: pushing a `v*` tag makes GitHub Actions build the
Linux, Windows, Mac and Android versions and attach them to a draft release.
Once every build has succeeded it adds `latest.json` and `SHA256SUMS.txt` and
publishes the release; if a build fails, the release stays a draft and nothing
public changes.

Want to fiddle with the design without the backend? Serve `ui/` with any
static file server and open it in a browser. It falls back to a fake player
with a few demo songs. Add `?mobile` to the address to see the phone layout.

## License

MIT. Do what you like with it, see [LICENSE](LICENSE).

<p align="center"><sub>Made by EHS studio. If you'd like to keep it going: <a href="https://buymeacoffee.com/wassel">buymeacoffee.com/wassel</a></sub></p>
