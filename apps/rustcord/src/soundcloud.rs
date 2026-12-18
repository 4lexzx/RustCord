//! "Listening to SoundCloud" in your presence, as "Listening to Spotify" is
//! for a connected Spotify account: the track, its artist and how far in.
//!
//! SoundCloud plays in a browser tab, and the browser tells Windows what is
//! playing (the media controls behind the volume keys: title, artist,
//! album, position), but not which site it comes from. SoundCloud gives
//! itself away in its tab's title: while a track plays it is "<title> by
//! <artist>" ("<title> in <playlist>" in a playlist), the very title and
//! artist it hands the browser. So a browser window whose title reads so
//! marks that playback as SoundCloud's, and it stays SoundCloud's when you
//! switch to another tab: through the next tracks too, unless a window shows
//! the new title as some other site's, or its cover isn't square (SoundCloud's
//! always are; YouTube's aren't).
//!
//! Only titles are read, every five seconds while you're online and share
//! your activity (Settings → Activity Privacy). Windows only, for now.

use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// One player Windows knows of (a browser, a music app).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    /// The app that plays (its AppUserModelID: "Chrome", "MSEdge"…).
    pub source: String,
    pub title: String,
    pub artist: String,
    /// The playlist (or album) it plays from; may be empty.
    pub album: String,
    pub playing: bool,
    /// Where it is and how long it is, when the player says.
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl Session {
    fn track(&self) -> (String, String) {
        (self.title.clone(), self.artist.clone())
    }
}

/// SoundCloud's "by" and "in" in the languages it comes in.
const BY: &[&str] = &["by", "von", "par", "de", "di", "door", "por", "av", "od", "przez"];
const IN: &[&str] = &["in", "dans", "en", "em", "på", "w"];

/// Whether a window title is SoundCloud's tab title for `s`, the browser's
/// own ending (" - Google Chrome", " and 3 more pages - Microsoft Edge"…)
/// aside.
fn soundcloud_title(window: &str, s: &Session) -> bool {
    let window = window.trim_start_matches("▶ ");
    let Some(rest) = window.strip_prefix(s.title.as_str()).and_then(|r| r.strip_prefix(' ')) else { return false };
    let named = |words: &[&str], name: &str| {
        !name.is_empty()
            && words.iter().any(|w| {
                rest.strip_prefix(w).and_then(|r| r.strip_prefix(' ')).and_then(|r| r.strip_prefix(name)).is_some_and(|end| end.is_empty() || end.starts_with(' '))
            })
    };
    named(BY, &s.artist) || named(IN, &s.album)
}

/// Whether a window shows `s`'s title as some other site's ("<title> -
/// YouTube - Google Chrome").
fn other_site(window: &str, s: &Session) -> bool {
    window.trim_start_matches("▶ ").strip_prefix(s.title.as_str()).is_some_and(|rest| rest.starts_with(" - ") || rest.starts_with(" | ") || rest.starts_with(" — ")) && !soundcloud_title(window, s)
}

/// A pause longer than this ends it (a SoundCloud tab paused and left).
const PAUSED_FOR: Duration = Duration::from_secs(30 * 60);

/// Which player is SoundCloud's, from one look to the next.
#[derive(Default)]
pub struct Recognizer {
    locked: Option<Lock>,
}

struct Lock {
    source: String,
    track: (String, String),
    /// When this track was first seen playing (for one without a position).
    since_ms: u64,
    paused_at: Option<Instant>,
}

impl Recognizer {
    /// The SoundCloud track playing now, and since when it played (Unix
    /// ms, when the player gives no position), from Windows' players and
    /// the windows' titles. `square_cover` says whether a player's cover is
    /// square (`None`: unknown); it's only asked when a track changes out
    /// of sight.
    pub fn look(&mut self, sessions: &[Session], windows: &[String], now: Instant, now_ms: u64, square_cover: impl Fn(&Session) -> Option<bool>) -> Option<(Session, u64)> {
        let seen = sessions.iter().find(|s| !s.title.is_empty() && windows.iter().any(|w| soundcloud_title(w, s)));
        if let Some(s) = seen {
            let same = self.locked.as_ref().is_some_and(|l| l.source == s.source && l.track == s.track());
            if !same {
                self.locked = Some(Lock { source: s.source.clone(), track: s.track(), since_ms: now_ms, paused_at: None });
            }
        }
        let lock = self.locked.as_mut()?;
        let Some(s) = sessions.iter().find(|s| s.source == lock.source) else {
            self.locked = None;
            return None;
        };
        if s.track() != lock.track {
            // A new track out of sight: still SoundCloud's unless something says otherwise.
            if s.title.is_empty() || windows.iter().any(|w| other_site(w, s)) || square_cover(s) == Some(false) {
                self.locked = None;
                return None;
            }
            (lock.track, lock.since_ms) = (s.track(), now_ms);
        }
        if s.playing {
            lock.paused_at = None;
            return Some((s.clone(), lock.since_ms));
        }
        if now.duration_since(*lock.paused_at.get_or_insert(now)) > PAUSED_FOR {
            self.locked = None;
        }
        None
    }
}

/// Discord's limit on an activity's texts.
fn cut(s: &str) -> String {
    s.chars().take(128).collect()
}

/// The presence activity for a SoundCloud track: "Listening to SoundCloud",
/// the title, the artist, and its time bar when the length is known.
pub fn activity(s: &Session, since_ms: u64, now_ms: u64) -> Value {
    let mut a = json!({ "type": 2, "name": "SoundCloud", "details": cut(&s.title), "state": cut(&s.artist) });
    match (s.position_ms, s.duration_ms.filter(|d| *d > 0)) {
        (Some(at), Some(length)) => {
            let start = now_ms.saturating_sub(at.min(length));
            a["timestamps"] = json!({ "start": start, "end": start + length });
        }
        _ => a["timestamps"] = json!({ "start": since_ms }),
    }
    a
}

/// Is `b` the same as `a` (same track, started within three seconds)? A
/// look's position jitters by a second or so; a seek or a new track is a change.
pub fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a["details"] == b["details"] && a["state"] == b["state"] && a["timestamps"]["end"].is_null() == b["timestamps"]["end"].is_null() && {
                let start = |v: &Value| v["timestamps"]["start"].as_u64().unwrap_or(0);
                start(a).abs_diff(start(b)) < 3000
            }
        }
        _ => false,
    }
}

/// One look: the players Windows knows of and the visible windows' titles.
#[cfg(windows)]
pub fn look_around() -> (Vec<Session>, Vec<String>) {
    (sessions().unwrap_or_default(), window_titles())
}

#[cfg(not(windows))]
pub fn look_around() -> (Vec<Session>, Vec<String>) {
    (Vec::new(), Vec::new())
}

/// Windows' media sessions (GlobalSystemMediaTransportControlsSessionManager).
#[cfg(windows)]
fn sessions() -> windows::core::Result<Vec<Session>> {
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
    // 100 ns ticks: Windows' times count from 1601, Unix's from 1970.
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    let manager = Manager::RequestAsync()?.get()?;
    let list = manager.GetSessions()?;
    let mut out = Vec::new();
    for i in 0..list.Size()? {
        let session = list.GetAt(i)?;
        let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|op| op.get()) else { continue };
        let playing = session.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).is_ok_and(|s| s == Status::Playing);
        let (mut position_ms, mut duration_ms) = (None, None);
        if let Ok(t) = session.GetTimelineProperties() {
            let (end, at, updated) = (t.EndTime().map_or(0, |d| d.Duration), t.Position().map_or(0, |d| d.Duration), t.LastUpdatedTime().map_or(0, |d| d.UniversalTime));
            if end > 0 {
                // The position as of its last update, moved on while playing.
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64 / 100) + UNIX_EPOCH_TICKS;
                let ran = if playing && updated > 0 { (now - updated).max(0) } else { 0 };
                position_ms = Some(((at + ran).max(0) / 10_000) as u64);
                duration_ms = Some((end / 10_000) as u64);
            }
        }
        out.push(Session {
            source: session.SourceAppUserModelId().map(|s| s.to_string()).unwrap_or_default(),
            title: props.Title().map(|s| s.to_string()).unwrap_or_default(),
            artist: props.Artist().map(|s| s.to_string()).unwrap_or_default(),
            album: props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
            playing,
            position_ms,
            duration_ms,
        });
    }
    Ok(out)
}

/// Whether the cover a player shows for `source` is square (`None`: none, or unreadable).
#[cfg(windows)]
pub fn square_cover(source: &str) -> Option<bool> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
    use windows::Storage::Streams::DataReader;
    /// Covers are small pictures; anything bigger isn't read.
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let manager = Manager::RequestAsync().ok()?.get().ok()?;
    let list = manager.GetSessions().ok()?;
    let session = (0..list.Size().ok()?).filter_map(|i| list.GetAt(i).ok()).find(|s| s.SourceAppUserModelId().is_ok_and(|id| id.to_string() == source))?;
    let stream = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    Some(w.abs_diff(h) <= w.max(h) / 50)
}

#[cfg(not(windows))]
pub fn square_cover(_: &str) -> Option<bool> {
    None
}

/// The titles of the visible top-level windows.
#[cfg(windows)]
fn window_titles() -> Vec<String> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible};
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the Vec `window_titles` lent EnumWindows, alive for the call.
        let out = unsafe { &mut *(out as *mut Vec<String>) };
        // SAFETY: plain reads of a window EnumWindows handed over.
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 || len > 1024 {
                return 1;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n > 0 {
                out.push(String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        1
    }
    let mut out: Vec<String> = Vec::new();
    // SAFETY: `each` only uses `out` during the call.
    unsafe { EnumWindows(Some(each), &mut out as *mut Vec<String> as LPARAM) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chrome(title: &str, artist: &str, album: &str, playing: bool) -> Session {
        Session { source: "Chrome".into(), title: title.into(), artist: artist.into(), album: album.into(), playing, ..Default::default() }
    }

    #[test]
    fn soundcloud_is_known_by_its_tab_title() {
        let s = chrome("Midnight City", "M83", "", true);
        assert!(soundcloud_title("Midnight City by M83 - Google Chrome", &s));
        assert!(soundcloud_title("Midnight City by M83 and 3 more pages - Personal - Microsoft\u{200b} Edge", &s));
        assert!(soundcloud_title("▶ Midnight City by M83", &s));
        assert!(soundcloud_title("Midnight City von M83 — Mozilla Firefox", &s));
        assert!(soundcloud_title("Midnight City in Night Drive - Google Chrome", &chrome("Midnight City", "M83", "Night Drive", true)));
        assert!(!soundcloud_title("Midnight City - YouTube - Google Chrome", &s));
        assert!(!soundcloud_title("Midnight City by M83X - Google Chrome", &s), "another artist");
        assert!(other_site("Midnight City - YouTube - Google Chrome", &s));
        assert!(!other_site("Midnight City by M83 - Google Chrome", &s));
    }

    #[test]
    fn the_tab_is_followed_out_of_sight_until_something_says_otherwise() {
        let mut r = Recognizer::default();
        let t0 = Instant::now();
        let first = chrome("Midnight City", "M83", "", true);
        // Not seen as SoundCloud's yet: nothing.
        assert!(r.look(&[first.clone()], &[], t0, 1000, |_| None).is_none());
        let shown = vec!["Midnight City by M83 - Google Chrome".to_string()];
        assert_eq!(r.look(&[first.clone()], &shown, t0, 1000, |_| None), Some((first.clone(), 1000)));
        // Another tab in front: still SoundCloud.
        assert!(r.look(&[first.clone()], &["Inbox - Google Chrome".into()], t0, 6000, |_| None).is_some());
        // The next track, out of sight, square cover: SoundCloud's.
        let next = chrome("Outro", "M83", "", true);
        assert_eq!(r.look(&[next.clone()], &[], t0, 9000, |_| Some(true)), Some((next.clone(), 9000)));
        // Paused: nothing, but it comes back.
        let paused = chrome("Outro", "M83", "", false);
        assert!(r.look(&[paused], &[], t0, 9500, |_| None).is_none());
        assert!(r.look(&[next.clone()], &[], t0, 9600, |_| None).is_some());
        // A video from another site: not SoundCloud's.
        let video = chrome("Cats", "Some Channel", "", true);
        assert!(r.look(&[video.clone()], &[], t0, 10_000, |_| Some(false)).is_none());
        assert!(r.look(&[video], &[], t0, 11_000, |_| Some(true)).is_none(), "it stays forgotten");
    }

    #[test]
    fn a_track_with_its_length_gets_a_time_bar() {
        let mut s = chrome("Midnight City", "M83", "", true);
        assert_eq!(activity(&s, 500, 10_000)["timestamps"], json!({ "start": 500 }));
        (s.position_ms, s.duration_ms) = (Some(4000), Some(240_000));
        let a = activity(&s, 500, 10_000);
        assert_eq!(a["timestamps"], json!({ "start": 6000, "end": 246_000 }));
        assert_eq!((a["type"].as_u64(), a["name"].as_str(), a["details"].as_str()), (Some(2), Some("SoundCloud"), Some("Midnight City")));
        s.position_ms = Some(5000);
        assert!(same(Some(&a), Some(&activity(&s, 500, 11_000))), "a second on: the same");
        s.title = "Outro".into();
        assert!(!same(Some(&a), Some(&activity(&s, 500, 11_000))));
    }
}
