use crate::media::{MediaTimeline, PlaybackStatus, RawSession, SessionSource, app_family};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, TRUE};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible,
};
use windows::core::{BOOL, Interface, PWSTR};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedWindow {
    pub pid: u32,
    pub exe_name: String,
    pub class_name: String,
    pub title: String,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedMediaTitle {
    pub app_id: String,
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpotifyPrefStatus {
    Enabled,
    Disabled(PathBuf),
    NotConfigured,
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

const HELPER_WINDOW_CLASSES: &[&str] = &[
    "ime",
    "msctfime ui",
    "gdi+ hook window class",
    "chrome_messagewindow",
    "shell_traywnd",
    "edgeuiinputtopwndclass",
];

const SPOTIFY_IDLE_TITLES: &[&str] = &[
    "spotify",
    "spotify free",
    "spotify premium",
    "advertisement",
    "spotify - web player",
    "anglehiddenwindow",
    "gdi+ window",
    "spotify.exe",
];

const BROWSER_EXES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "arc.exe",
    "zen.exe",
    "floorp.exe",
    "waterfox.exe",
    "librewolf.exe",
];

const BROWSER_SUFFIXES: &[&str] = &[
    " - google chrome",
    " - microsoft edge",
    " — mozilla firefox",
    " - mozilla firefox",
    " — zen browser",
    " - zen browser",
    " - brave",
    " - opera gx",
    " - opera",
    " - vivaldi",
    " - arc",
    " — floorp",
    " - floorp",
    " — waterfox",
    " - waterfox",
    " — librewolf",
    " - librewolf",
    " - chromium",
];

const BROWSER_PROFILE_SUFFIXES: &[&str] = &[
    " - personal",
    " - work",
    " - kişisel",
    " - iş",
];

struct PlayerSpec {
    exes: &'static [&'static str],
    display_name: &'static str,
    suffixes: &'static [&'static str],
    idle_titles: &'static [&'static str],
    strip_track_num_prefix: bool,
    strip_album_brackets: bool,
}

const DEDICATED_PLAYERS: &[PlayerSpec] = &[
    PlayerSpec {
        exes: &["vlc.exe"],
        display_name: "VLC",
        suffixes: &[" - vlc media player", " - vlc ortam oynatıcısı", " - vlc"],
        idle_titles: &["vlc media player", "vlc ortam oynatıcısı", "vlc"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["potplayermini.exe", "potplayermini64.exe", "potplayer.exe"],
        display_name: "PotPlayer",
        suffixes: &[" - potplayer"],
        idle_titles: &["potplayer"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["mpc-hc.exe", "mpc-hc64.exe"],
        display_name: "MPC-HC",
        suffixes: &[
            " - media player classic home cinema",
            " - mpc-hc",
            " - media player classic",
        ],
        idle_titles: &[
            "media player classic home cinema",
            "mpc-hc",
            "media player classic",
        ],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["mpc-be.exe", "mpc-be64.exe"],
        display_name: "MPC-BE",
        suffixes: &[
            " - media player classic black edition",
            " - mpc-be",
            " - media player classic",
        ],
        idle_titles: &[
            "media player classic black edition",
            "mpc-be",
            "media player classic",
        ],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["mpv.exe", "mpv.net.exe"],
        display_name: "mpv",
        suffixes: &[" - mpv.net", " - mpv"],
        idle_titles: &["no file", "mpv", "mpv.net"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["foobar2000.exe"],
        display_name: "foobar2000",
        suffixes: &[" [foobar2000]", "[foobar2000]", " - foobar2000"],
        idle_titles: &["foobar2000"],
        strip_track_num_prefix: false,
        strip_album_brackets: true,
    },
    PlayerSpec {
        exes: &["aimp.exe"],
        display_name: "AIMP",
        suffixes: &[" - aimp"],
        idle_titles: &["aimp"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["winamp.exe"],
        display_name: "Winamp",
        suffixes: &[" - winamp"],
        idle_titles: &["winamp"],
        strip_track_num_prefix: true,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["musicbee.exe"],
        display_name: "MusicBee",
        suffixes: &[" - musicbee"],
        idle_titles: &["musicbee"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["wmplayer.exe"],
        display_name: "Windows Media Player",
        suffixes: &[" - windows media player", " - media player"],
        idle_titles: &["windows media player", "media player"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &[
            "youtube music desktop app.exe",
            "youtube music.exe",
            "pear-desktop.exe",
        ],
        display_name: "YouTube Music",
        suffixes: &[
            " - youtube music desktop app",
            " - youtube music",
            " - pear desktop",
        ],
        idle_titles: &[
            "youtube music",
            "youtube music desktop app",
            "pear desktop",
        ],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["tidal.exe"],
        display_name: "TIDAL",
        suffixes: &[" - tidal"],
        idle_titles: &["tidal"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["deezer.exe"],
        display_name: "Deezer",
        suffixes: &[" - deezer"],
        idle_titles: &["deezer"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["applemusic.exe"],
        display_name: "Apple Music",
        suffixes: &[" - apple music"],
        idle_titles: &["apple music"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["yandexmusic.exe"],
        display_name: "Yandex Music",
        suffixes: &[" - yandex music", " - яндекс музыка"],
        idle_titles: &["yandex music", "яндекс музыка"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["audacious.exe"],
        display_name: "Audacious",
        suffixes: &[" - audacious"],
        idle_titles: &["audacious"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["strawberry.exe"],
        display_name: "Strawberry",
        suffixes: &[" - strawberry music player", " - strawberry"],
        idle_titles: &["strawberry", "strawberry music player"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
    PlayerSpec {
        exes: &["dopamine.exe"],
        display_name: "Dopamine",
        suffixes: &[" - dopamine"],
        idle_titles: &["dopamine"],
        strip_track_num_prefix: false,
        strip_album_brackets: false,
    },
];

pub fn is_known_media_exe(exe_name: &str) -> bool {
    let lower = exe_name.trim().to_ascii_lowercase();
    lower == "spotify.exe"
        || BROWSER_EXES.contains(&lower.as_str())
        || DEDICATED_PLAYERS.iter().any(|p| p.exes.contains(&lower.as_str()))
}

fn strip_suffix_ci<'a>(text: &'a str, suffix_lower: &str) -> Option<&'a str> {
    let n = suffix_lower.chars().count();
    if n == 0 {
        return None;
    }
    let (byte_idx, _) = text.char_indices().rev().nth(n - 1)?;
    if text[byte_idx..].to_lowercase() == suffix_lower {
        Some(&text[..byte_idx])
    } else {
        None
    }
}

fn strip_any_suffix_ci<'a>(text: &'a str, suffixes_lower: &[&str]) -> (&'a str, bool) {
    for suffix in suffixes_lower {
        if let Some(prefix) = strip_suffix_ci(text, suffix) {
            return (prefix, true);
        }
    }
    (text, false)
}

fn split_first_separator(text: &str) -> Option<(&str, &str)> {
    const SEPS: &[&str] = &[" - ", " — ", " – "];
    let mut best: Option<(usize, usize)> = None;
    for sep in SEPS {
        if let Some(pos) = text.find(sep)
            && best.is_none_or(|(b_pos, _)| pos < b_pos)
        {
            best = Some((pos, sep.len()));
        }
    }
    let (pos, len) = best?;
    let left = text[..pos].trim();
    let right = text[pos + len..].trim();
    if left.is_empty() || right.is_empty() {
        None
    } else {
        Some((left, right))
    }
}

fn strip_leading_track_number(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && bytes.get(i..i + 2) == Some(b". ") {
        text[i + 2..].trim_start()
    } else {
        text
    }
}

fn strip_leading_album_bracket(text: &str) -> &str {
    if let Some(after_open) = text.strip_prefix('[')
        && let Some(close_idx) = after_open.find(']')
    {
        let rest = after_open[close_idx + 1..].trim_start();
        if !rest.is_empty() {
            return rest;
        }
    }
    text
}

fn strip_leading_notification_count(text: &str) -> &str {
    if let Some(after_open) = text.strip_prefix('(')
        && let Some(close_idx) = after_open.find(") ")
        && close_idx > 0
        && after_open[..close_idx].bytes().all(|b| b.is_ascii_digit())
    {
        return after_open[close_idx + 2..].trim_start();
    }
    text
}

fn strip_trailing_profile_suffix(text: &str) -> &str {
    let trimmed = text.trim_end();
    let (stripped_fixed, matched) = strip_any_suffix_ci(trimmed, BROWSER_PROFILE_SUFFIXES);
    if matched {
        return stripped_fixed.trim_end();
    }
    for marker in [" - profile ", " - profil "] {
        if let Some(pos) = trimmed.to_lowercase().rfind(marker) {
            let tail = trimmed[pos + marker.len()..].trim();
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                return trimmed[..pos].trim_end();
            }
        }
    }
    trimmed
}

fn parse_spotify_title(raw_title: &str) -> Option<ParsedMediaTitle> {
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if SPOTIFY_IDLE_TITLES.contains(&lower.as_str()) {
        return None;
    }

    let (artist, title) = match split_first_separator(trimmed) {
        Some((art, trk)) => (art.to_string(), trk.to_string()),
        None => ("Spotify".to_string(), trimmed.to_string()),
    };

    Some(ParsedMediaTitle {
        app_id: "Spotify.exe".to_string(),
        title,
        artist,
    })
}

fn parse_dedicated_player(
    spec: &PlayerSpec,
    exe_name: &str,
    raw_title: &str,
    has_active_audio: bool,
) -> Option<ParsedMediaTitle> {
    if !has_active_audio {
        return None;
    }
    let (without_suffix, _) = strip_any_suffix_ci(raw_title.trim(), spec.suffixes);
    let cleaned = without_suffix.trim();
    if cleaned.is_empty() {
        return None;
    }
    let cleaned_lower = cleaned.to_lowercase();
    if spec.idle_titles.contains(&cleaned_lower.as_str()) {
        return None;
    }

    let body = if spec.strip_track_num_prefix {
        strip_leading_track_number(cleaned)
    } else {
        cleaned
    };

    let (artist, title) = match split_first_separator(body) {
        Some((art, trk)) => {
            let final_title = if spec.strip_album_brackets {
                strip_leading_album_bracket(trk)
            } else {
                trk
            };
            (art.to_string(), final_title.to_string())
        }
        None => (spec.display_name.to_string(), body.to_string()),
    };

    if title.trim().is_empty() {
        return None;
    }

    Some(ParsedMediaTitle {
        app_id: exe_name.to_string(),
        title,
        artist,
    })
}

fn parse_browser_title(
    exe_name: &str,
    raw_title: &str,
    has_active_audio: bool,
) -> Option<ParsedMediaTitle> {
    if !has_active_audio {
        return None;
    }
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (after_browser, _) = strip_any_suffix_ci(trimmed, BROWSER_SUFFIXES);
    let after_profile = strip_trailing_profile_suffix(after_browser);
    let clean = strip_leading_notification_count(after_profile).trim();
    if clean.is_empty() {
        return None;
    }

    const MEDIA_SITES: &[(&str, &str)] = &[
        (" - youtube music", "YouTube Music"),
        (" - youtube", "YouTube"),
        (" - soundcloud", "SoundCloud"),
        (" - twitch", "Twitch"),
        (" - kick", "Kick"),
        (" - apple music", "Apple Music"),
        (" - deezer", "Deezer"),
        (" - bandcamp", "Bandcamp"),
        (" - vimeo", "Vimeo"),
        (" - dailymotion", "Dailymotion"),
        (" - netflix", "Netflix"),
        (" - prime video", "Prime Video"),
        (" - disney+", "Disney+"),
    ];

    for (suffix, site_artist) in MEDIA_SITES {
        if let Some(prefix) = strip_suffix_ci(clean, suffix) {
            let title = strip_leading_notification_count(prefix.trim()).trim();
            if !title.is_empty() {
                return Some(ParsedMediaTitle {
                    app_id: exe_name.to_string(),
                    title: title.to_string(),
                    artist: (*site_artist).to_string(),
                });
            }
            return None;
        }
    }

    for spotify_suffix in [" • spotify", " - spotify", " | spotify"] {
        if let Some(prefix) = strip_suffix_ci(clean, spotify_suffix) {
            let body = prefix.trim();
            let body_lower = body.to_lowercase();
            if body.is_empty()
                || body_lower == "web player"
                || body_lower.starts_with("web player:")
            {
                return None;
            }
            let (title, artist) = if let Some((trk, art)) = body.split_once(" • ") {
                let t = trk.trim();
                let a = art.trim();
                if !t.is_empty() && !a.is_empty() {
                    (t.to_string(), a.to_string())
                } else {
                    (body.to_string(), "Spotify".to_string())
                }
            } else if let Some((art, trk)) = split_first_separator(body) {
                (trk.to_string(), art.to_string())
            } else {
                (body.to_string(), "Spotify".to_string())
            };
            return Some(ParsedMediaTitle {
                app_id: exe_name.to_string(),
                title,
                artist,
            });
        }
    }

    None
}

pub fn parse_media_window(
    win: &ObservedWindow,
    has_active_audio: bool,
) -> Option<ParsedMediaTitle> {
    if win.title.trim().is_empty() {
        return None;
    }
    let class_lower = win.class_name.trim().to_ascii_lowercase();
    if HELPER_WINDOW_CLASSES.contains(&class_lower.as_str()) {
        return None;
    }

    let exe_lower = win.exe_name.trim().to_ascii_lowercase();
    if exe_lower == "spotify.exe" {
        return parse_spotify_title(&win.title);
    }
    if let Some(spec) = DEDICATED_PLAYERS
        .iter()
        .find(|p| p.exes.contains(&exe_lower.as_str()))
    {
        return parse_dedicated_player(spec, &win.exe_name, &win.title, has_active_audio);
    }
    if BROWSER_EXES.contains(&exe_lower.as_str()) {
        return parse_browser_title(&win.exe_name, &win.title, has_active_audio);
    }

    None
}

struct RememberedTrack {
    app_id: String,
    title: String,
    artist: String,
    seq: u64,
    was_playing: bool,
}

#[derive(Default)]
pub struct FallbackTracker {
    remembered: HashMap<String, RememberedTrack>,
}

impl FallbackTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn collect_from_observations(
        &mut self,
        windows: &[ObservedWindow],
        active_audio_exes: &HashSet<String>,
        covered_smtc_families: &HashSet<String>,
        running_families: &HashSet<String>,
        shared_seq: &mut u64,
    ) -> Vec<RawSession> {
        let active_audio_families: HashSet<String> = active_audio_exes
            .iter()
            .map(|e| app_family(e))
            .filter(|f| !f.is_empty())
            .collect();

        self.remembered
            .retain(|fam, _| running_families.contains(fam) && !covered_smtc_families.contains(fam));

        struct BestMatch {
            parsed: ParsedMediaTitle,
            has_audio: bool,
            visible: bool,
        }

        let mut playing_by_family: HashMap<String, BestMatch> = HashMap::new();

        for win in windows {
            let fam = app_family(&win.exe_name);
            if fam.is_empty() || covered_smtc_families.contains(&fam) {
                continue;
            }
            let exe_lower = win.exe_name.trim().to_ascii_lowercase();
            let has_audio =
                active_audio_exes.contains(&exe_lower) || active_audio_families.contains(&fam);
            let Some(parsed) = parse_media_window(win, has_audio) else {
                continue;
            };

            let replace = match playing_by_family.get(&fam) {
                None => true,
                Some(prev) => !prev.visible && win.visible,
            };
            if replace {
                playing_by_family.insert(
                    fam,
                    BestMatch {
                        parsed,
                        has_audio,
                        visible: win.visible,
                    },
                );
            }
        }

        let mut out = Vec::with_capacity(playing_by_family.len() + self.remembered.len());

        for (fam, best) in &playing_by_family {
            let changed_or_resumed = match self.remembered.get(fam) {
                None => true,
                Some(prev) => {
                    !prev.was_playing
                        || prev.title != best.parsed.title
                        || prev.artist != best.parsed.artist
                }
            };
            let seq = if changed_or_resumed {
                *shared_seq += 1;
                *shared_seq
            } else {
                self.remembered.get(fam).map_or(*shared_seq, |p| p.seq)
            };

            self.remembered.insert(
                fam.clone(),
                RememberedTrack {
                    app_id: best.parsed.app_id.clone(),
                    title: best.parsed.title.clone(),
                    artist: best.parsed.artist.clone(),
                    seq,
                    was_playing: true,
                },
            );

            out.push(RawSession {
                app_id: best.parsed.app_id.clone(),
                is_current: false,
                status: PlaybackStatus::Playing,
                title: best.parsed.title.clone(),
                artist: best.parsed.artist.clone(),
                album: String::new(),
                timeline: MediaTimeline::default(),
                updated_order: seq,
                source: SessionSource::WindowFallback,
                has_active_audio: best.has_audio,
                is_changing: false,
            });
        }

        for (fam, rem) in &mut self.remembered {
            if playing_by_family.contains_key(fam) {
                continue;
            }
            rem.was_playing = false;
            out.push(RawSession {
                app_id: rem.app_id.clone(),
                is_current: false,
                status: PlaybackStatus::Paused,
                title: rem.title.clone(),
                artist: rem.artist.clone(),
                album: String::new(),
                timeline: MediaTimeline::default(),
                updated_order: rem.seq,
                source: SessionSource::WindowFallback,
                has_active_audio: false,
                is_changing: false,
            });
        }

        out
    }
}

pub fn parse_spotify_prefs_smtc(content: &str) -> Option<bool> {
    let mut found = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((key, val)) = line.split_once('=')
            && key.trim() == "ui.system_media_controls_enabled"
        {
            match val.trim() {
                "true" => found = Some(true),
                "false" => found = Some(false),
                _ => {}
            }
        }
    }
    found
}

pub fn inspect_spotify_smtc_pref() -> SpotifyPrefStatus {
    let Ok(appdata) = env::var("APPDATA") else {
        return SpotifyPrefStatus::NotConfigured;
    };
    let spotify_dir = PathBuf::from(appdata).join("Spotify");
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();

    let users_dir = spotify_dir.join("Users");
    if let Ok(entries) = fs::read_dir(&users_dir) {
        for entry in entries.flatten() {
            let prefs = entry.path().join("prefs");
            if prefs.is_file() {
                let mtime = fs::metadata(&prefs)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                candidates.push((mtime, prefs));
            }
        }
    }
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    let root_prefs = spotify_dir.join("prefs");
    if root_prefs.is_file() {
        candidates.push((std::time::SystemTime::UNIX_EPOCH, root_prefs));
    }

    let mut saw_enabled = false;
    for (_, path) in candidates {
        if let Ok(content) = fs::read_to_string(&path) {
            match parse_spotify_prefs_smtc(&content) {
                Some(false) => return SpotifyPrefStatus::Disabled(path),
                Some(true) => saw_enabled = true,
                None => {}
            }
        }
    }

    if saw_enabled {
        SpotifyPrefStatus::Enabled
    } else {
        SpotifyPrefStatus::NotConfigured
    }
}

fn query_exe_name_for_pid(pid: u32, cache: &mut HashMap<u32, Option<String>>) -> Option<String> {
    if pid == 0 || pid == 4 {
        return None;
    }
    if let Some(cached) = cache.get(&pid) {
        return cached.clone();
    }

    let resolved = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .ok()
            .and_then(|handle| {
                let _guard = HandleGuard(handle);
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .ok()?;
                if len == 0 {
                    return None;
                }
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                let name = full.rsplit(['\\', '/']).next()?.trim().to_ascii_lowercase();
                if name.is_empty() {
                    None
                } else {
                    Some(name)
                }
            })
    };

    cache.insert(pid, resolved.clone());
    resolved
}

pub fn query_active_audio_exes() -> HashSet<String> {
    let mut active = HashSet::new();
    let mut pid_cache = HashMap::new();

    unsafe {
        let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return active;
        };
        let Ok(devices) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return active;
        };
        let dev_count = devices.GetCount().unwrap_or(0);

        for dev_idx in 0..dev_count {
            let Ok(device) = devices.Item(dev_idx) else {
                continue;
            };
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let sess_count = sessions.GetCount().unwrap_or(0);

            for sess_idx in 0..sess_count {
                let Ok(ctrl) = sessions.GetSession(sess_idx) else {
                    continue;
                };
                if ctrl.GetState() != Ok(AudioSessionStateActive) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if let Some(exe) = query_exe_name_for_pid(pid, &mut pid_cache) {
                    active.insert(exe);
                }
            }
        }
    }

    active
}

struct WindowEnumContext {
    pid_cache: HashMap<u32, Option<String>>,
    windows: Vec<ObservedWindow>,
    running_families: HashSet<String>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut WindowEnumContext) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    let Some(exe_name) = query_exe_name_for_pid(pid, &mut ctx.pid_cache) else {
        return TRUE;
    };
    if !is_known_media_exe(&exe_name) {
        return TRUE;
    }

    let fam = app_family(&exe_name);
    if !fam.is_empty() {
        ctx.running_families.insert(fam);
    }

    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    if title_len <= 0 {
        return TRUE;
    }

    let mut title_buf = vec![0u16; (title_len as usize) + 1];
    let read_len = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
    if read_len <= 0 {
        return TRUE;
    }
    let title = String::from_utf16_lossy(&title_buf[..read_len as usize]);
    if title.trim().is_empty() {
        return TRUE;
    }

    let mut class_buf = [0u16; 256];
    let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    let class_name = if class_len > 0 {
        String::from_utf16_lossy(&class_buf[..class_len as usize])
    } else {
        String::new()
    };
    let visible = unsafe { IsWindowVisible(hwnd).as_bool() };

    ctx.windows.push(ObservedWindow {
        pid,
        exe_name,
        class_name,
        title,
        visible,
    });

    TRUE
}

pub fn enumerate_media_windows() -> (Vec<ObservedWindow>, HashSet<String>) {
    let mut ctx = WindowEnumContext {
        pid_cache: HashMap::new(),
        windows: Vec::new(),
        running_families: HashSet::new(),
    };

    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut ctx as *mut WindowEnumContext as isize),
        );
    }

    (ctx.windows, ctx.running_families)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SourceFilter;
    use crate::media::select_best_session;

    fn win(exe: &str, title: &str, visible: bool) -> ObservedWindow {
        ObservedWindow {
            pid: 1234,
            exe_name: exe.to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            title: title.to_string(),
            visible,
        }
    }

    #[test]
    fn spotify_parses_playing_minimized_and_turkish_and_rejects_idle() {
        let playing = parse_media_window(
            &win("spotify.exe", "Müslüm Gürses - Hasret Rüzgârları", false),
            false,
        )
        .unwrap();
        assert_eq!(playing.app_id, "Spotify.exe");
        assert_eq!(playing.artist, "Müslüm Gürses");
        assert_eq!(playing.title, "Hasret Rüzgârları");

        let remastered = parse_media_window(
            &win("spotify.exe", "Daft Punk - Something About Us - Remastered", true),
            true,
        )
        .unwrap();
        assert_eq!(remastered.artist, "Daft Punk");
        assert_eq!(remastered.title, "Something About Us - Remastered");

        for idle in ["Spotify", "Spotify Free", "Spotify Premium", "Advertisement"] {
            assert!(parse_media_window(&win("spotify.exe", idle, true), true).is_none());
        }
    }

    #[test]
    fn dedicated_players_parse_correctly_when_audio_active() {
        let vlc_en = parse_media_window(
            &win("vlc.exe", "Sezen Aksu - Tükeneceğiz - VLC media player", true),
            true,
        )
        .unwrap();
        assert_eq!((vlc_en.artist.as_str(), vlc_en.title.as_str()), ("Sezen Aksu", "Tükeneceğiz"));

        let vlc_tr = parse_media_window(
            &win("vlc.exe", "film.mkv - VLC ortam oynatıcısı", true),
            true,
        )
        .unwrap();
        assert_eq!((vlc_tr.artist.as_str(), vlc_tr.title.as_str()), ("VLC", "film.mkv"));

        let pot = parse_media_window(
            &win("potplayermini64.exe", "Anime.Episode.01.mkv - PotPlayer", true),
            true,
        )
        .unwrap();
        assert_eq!((pot.artist.as_str(), pot.title.as_str()), ("PotPlayer", "Anime.Episode.01.mkv"));

        let mpc = parse_media_window(
            &win("mpc-hc64.exe", "Concert.mp4 - Media Player Classic Home Cinema", true),
            true,
        )
        .unwrap();
        assert_eq!((mpc.artist.as_str(), mpc.title.as_str()), ("MPC-HC", "Concert.mp4"));

        let mpv = parse_media_window(&win("mpv.exe", "OST Track - mpv", true), true).unwrap();
        assert_eq!((mpv.artist.as_str(), mpv.title.as_str()), ("mpv", "OST Track"));
        assert!(parse_media_window(&win("mpv.exe", "No file - mpv", true), true).is_none());

        let foobar = parse_media_window(
            &win("foobar2000.exe", "Artist - [Album] Title [foobar2000]", true),
            true,
        )
        .unwrap();
        assert_eq!((foobar.artist.as_str(), foobar.title.as_str()), ("Artist", "Title"));

        let winamp = parse_media_window(
            &win("winamp.exe", "1. Barış Manço - Gülpembe - Winamp", true),
            true,
        )
        .unwrap();
        assert_eq!((winamp.artist.as_str(), winamp.title.as_str()), ("Barış Manço", "Gülpembe"));

        // Özel oynatıcılar WASAPI sesi etkin değilken sessiz kalır
        assert!(
            parse_media_window(
                &win("vlc.exe", "Sezen Aksu - Tükeneceğiz - VLC media player", true),
                false
            )
            .is_none()
        );
    }

    #[test]
    fn browser_requires_active_audio_and_recognized_media_site() {
        let yt = parse_media_window(
            &win("chrome.exe", "(3) Lo-fi Beats - YouTube - Google Chrome", true),
            true,
        )
        .unwrap();
        assert_eq!((yt.artist.as_str(), yt.title.as_str()), ("YouTube", "Lo-fi Beats"));

        let edge_ytm = parse_media_window(
            &win("msedge.exe", "Midnight City - YouTube Music - Personal - Microsoft Edge", true),
            true,
        )
        .unwrap();
        assert_eq!((edge_ytm.artist.as_str(), edge_ytm.title.as_str()), ("YouTube Music", "Midnight City"));

        // Sesi kapalı tarayıcı sekmesi katmanı tetiklememeli
        assert!(
            parse_media_window(
                &win("chrome.exe", "(3) Lo-fi Beats - YouTube - Google Chrome", true),
                false
            )
            .is_none()
        );

        // Medya dışı tarayıcı sekmesi aktif ses olsa bile reddedilmeli
        assert!(
            parse_media_window(
                &win("chrome.exe", "GitHub Dashboard - Google Chrome", true),
                true
            )
            .is_none()
        );
    }

    #[test]
    fn ignores_games_discord_fxsound_even_with_active_audio() {
        for (exe, title) in [
            ("RocketLeague.exe", "Rocket League (64-bit, DX11, Cooked)"),
            ("Discord.exe", "Discord | #general"),
            ("FxSound.exe", "FxSound"),
            ("antigravity.exe", "Antigravity"),
        ] {
            assert!(parse_media_window(&win(exe, title, true), true).is_none());
        }
    }

    #[test]
    fn fallback_tracker_transitions_pause_close_and_deduplicates_smtc() {
        let mut tracker = FallbackTracker::new();
        let mut seq = 0u64;
        let audio: HashSet<String> = ["spotify.exe".to_string()].into_iter().collect();
        let running: HashSet<String> = ["spotify".to_string()].into_iter().collect();
        let empty_smtc = HashSet::new();

        // Pencere yedeği üzerinden çalıyor
        let s1 = tracker.collect_from_observations(
            &[win("spotify.exe", "Sagopa Kajmer - Baytar", false)],
            &audio,
            &empty_smtc,
            &running,
            &mut seq,
        );
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].status, PlaybackStatus::Playing);
        assert_eq!(s1[0].title, "Baytar");
        assert_eq!(s1[0].artist, "Sagopa Kajmer");
        assert_eq!(s1[0].updated_order, 1);

        // Duraklatıldı: Spotify çalışırken başlığı "Spotify Premium" değerine döndürür
        let s2 = tracker.collect_from_observations(
            &[win("spotify.exe", "Spotify Premium", false)],
            &HashSet::new(),
            &empty_smtc,
            &running,
            &mut seq,
        );
        assert_eq!(s2.len(), 1);
        assert_eq!(s2[0].status, PlaybackStatus::Paused);
        assert_eq!(s2[0].title, "Baytar");

        // Kapatıldı: Spotify artık running_families içinde yok -> temizlendi
        let s3 = tracker.collect_from_observations(
            &[],
            &HashSet::new(),
            &empty_smtc,
            &HashSet::new(),
            &mut seq,
        );
        assert!(s3.is_empty());

        // SMTC aynı uygulama ailesini kapsadığında tekilleştirilir
        let covered: HashSet<String> = ["spotify".to_string()].into_iter().collect();
        let s4 = tracker.collect_from_observations(
            &[win("spotify.exe", "Sagopa Kajmer - Baytar", true)],
            &audio,
            &covered,
            &running,
            &mut seq,
        );
        assert!(s4.is_empty());

        // select_best_session ile entegrasyon kontrolü
        let best = select_best_session(&s1, SourceFilter::AllMedia, None).unwrap();
        assert_eq!(best.title, "Baytar");
    }

    #[test]
    fn parse_spotify_prefs_smtc_detects_enabled_disabled_and_missing() {
        assert_eq!(
            parse_spotify_prefs_smtc("language=\"ru\"\nui.system_media_controls_enabled=false\n"),
            Some(false)
        );
        assert_eq!(
            parse_spotify_prefs_smtc("ui.system_media_controls_enabled=true"),
            Some(true)
        );
        assert_eq!(
            parse_spotify_prefs_smtc("ui.hardware_acceleration=false\n"),
            None
        );
    }
}
