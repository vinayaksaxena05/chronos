//! Media sessions as Chronos sees them: plain data published by the media
//! worker, and the rules for choosing which session to show and where its
//! playback is now. No Windows types, so all of it is unit-tested here.
//!
//! The rules come from real players (docs/media-integration.md §13): Edge
//! reports no position while playing and Spotify only every ~4.5 s, so the
//! position is extrapolated; Spotify reports no playback rate and Edge 0.0
//! just after resuming, so a missing or non-positive rate counts as 1.0 while
//! playing; and Windows' own "current session" flips, so Chronos chooses.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// A session's playback state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
    Changing,
    Unknown,
}

/// Which commands the session's app accepts right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Controls {
    pub play: bool,
    pub pause: bool,
    pub toggle: bool,
    pub previous: bool,
    pub next: bool,
    /// Jumping to a position.
    pub seek: bool,
}

/// A button on the media panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaButton {
    Previous,
    PlayPause,
    Next,
}

/// What to ask a session's app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    Previous,
    Next,
    Play,
    Pause,
    /// For apps that only accept a toggle.
    PlayPause,
    /// Jump to this position.
    Seek(Duration),
}

/// Where playback was when the app last reported it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timeline {
    pub position: Duration,
    /// The track's length; zero when unknown.
    pub end: Duration,
    /// When the app reported `position`.
    pub updated: SystemTime,
    /// Playback rate, when the app reports one.
    pub rate: Option<f64>,
}

/// A small decoded image (album art): premultiplied BGRA
/// pixels, rows top to bottom. Two images are the same when their `key`s
/// are, so comparing snapshots never compares pixels.
pub struct Artwork {
    /// What the image is of, e.g. the app id and the track.
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl PartialEq for Artwork {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.width == other.width && self.height == other.height
    }
}

impl fmt::Debug for Artwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Artwork({:?}, {}x{})", self.key, self.width, self.height)
    }
}

/// One app's media session.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaSession {
    /// Windows' identifier for the app: an AppUserModelID (`MSEdge`,
    /// `SpotifyAB.SpotifyMusic_…!Spotify`) or an exe name (`Spotify.exe`).
    pub app_id: String,
    /// The app's name for display (see `app_name`).
    pub app_name: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub state: PlaybackState,
    pub controls: Controls,
    pub timeline: Option<Timeline>,
    /// The track's artwork, decoded; `None` when the app gives none.
    pub artwork: Option<Arc<Artwork>>,
}

/// Everything the media worker knows, published as one value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaSnapshot {
    pub sessions: Vec<MediaSession>,
    /// The app id of Windows' current session, if any.
    pub current: Option<String>,
}

impl MediaSession {
    /// The title to show: the track's, or the app's name when it gave none.
    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(&self.app_name)
    }

    /// The artist, when the app gave a non-empty one.
    pub fn display_artist(&self) -> Option<&str> {
        self.artist
            .as_deref()
            .filter(|artist| !artist.trim().is_empty())
    }

    /// Position and length at `now`; `None` when the length is unknown. While
    /// playing, the position moves on from the last report at the playback
    /// rate. It never passes the end, and a clock that went backwards
    /// doesn't move it back.
    pub fn progress_at(&self, now: SystemTime) -> Option<(Duration, Duration)> {
        let timeline = self.timeline?;
        let end = self.length()?;
        let mut position = timeline.position;
        if self.state == PlaybackState::Playing {
            let rate = timeline
                .rate
                .filter(|rate| rate.is_finite() && *rate > 0.0)
                .unwrap_or(1.0);
            let elapsed = now.duration_since(timeline.updated).unwrap_or_default();
            let moved =
                Duration::try_from_secs_f64(elapsed.as_secs_f64() * rate).unwrap_or_default();
            position = position.saturating_add(moved);
        }
        Some((position.min(end), end))
    }

    /// The track's length, when the app reports a believable one.
    pub fn length(&self) -> Option<Duration> {
        let end = self.timeline?.end;
        // Edge reports 2^32 s for some videos it can't measure; no real track is that long.
        (!end.is_zero() && end.as_secs() < u64::from(u32::MAX)).then_some(end)
    }

    /// What pressing `button` asks the app to do; `None` when it doesn't
    /// allow that now. Play/pause sends the specific command when it can:
    /// Spotify ignores the toggle (docs/media-integration.md §13).
    pub fn command_for(&self, button: MediaButton) -> Option<MediaCommand> {
        let c = self.controls;
        let (allowed, command) = match button {
            MediaButton::Previous => (c.previous, MediaCommand::Previous),
            MediaButton::Next => (c.next, MediaCommand::Next),
            MediaButton::PlayPause => {
                let (specific, command) = if self.state == PlaybackState::Playing {
                    (c.pause, MediaCommand::Pause)
                } else {
                    (c.play, MediaCommand::Play)
                };
                if !specific && c.toggle {
                    return Some(MediaCommand::PlayPause);
                }
                (specific, command)
            }
        };
        allowed.then_some(command)
    }

    /// The position at `fraction` (0–1) of the track, when the app allows
    /// seeking and the length is known.
    pub fn seek_target(&self, fraction: f64) -> Option<Duration> {
        let end = self.length().filter(|_| self.controls.seek)?;
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some(end.mul_f64(fraction))
    }
}

/// The index of the session to show, without flipping between apps:
///
/// 1. the one shown before (`keep`), while it's playing;
/// 2. otherwise the first playing session;
/// 3. otherwise the one shown before, while it exists;
/// 4. otherwise Windows' current session;
/// 5. otherwise the first.
pub fn choose(snapshot: &MediaSnapshot, keep: Option<&str>) -> Option<usize> {
    let sessions = &snapshot.sessions;
    let position =
        |id: Option<&str>| id.and_then(|id| sessions.iter().position(|s| s.app_id == id));
    let playing = |index: &usize| {
        sessions
            .get(*index)
            .is_some_and(|s| s.state == PlaybackState::Playing)
    };
    position(keep)
        .filter(playing)
        .or_else(|| {
            sessions
                .iter()
                .position(|s| s.state == PlaybackState::Playing)
        })
        .or_else(|| position(keep))
        .or_else(|| position(snapshot.current.as_deref()))
        .or_else(|| (!sessions.is_empty()).then_some(0))
}

impl MediaSnapshot {
    /// The index of `app_id`'s session.
    pub fn index_of(&self, app_id: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.app_id == app_id)
    }
}

/// The session `step` places away from `current`, wrapping around: how the
/// panel's arrows and the mouse wheel switch players by hand.
pub fn step_session(snapshot: &MediaSnapshot, current: Option<&str>, step: i32) -> Option<usize> {
    let count = i64::try_from(snapshot.sessions.len())
        .ok()
        .filter(|&n| n > 0)?;
    let from = current.and_then(|id| snapshot.index_of(id)).unwrap_or(0);
    let to = (from as i64 + i64::from(step)).rem_euclid(count);
    usize::try_from(to).ok()
}

/// Whether a session other than `pinned` started playing between two
/// snapshots: a player picked by hand stays until then (or until it closes).
pub fn another_started(before: &MediaSnapshot, after: &MediaSnapshot, pinned: &str) -> bool {
    let was_playing = |id: &str| {
        before
            .index_of(id)
            .and_then(|i| before.sessions.get(i))
            .is_some_and(|s| s.state == PlaybackState::Playing)
    };
    after
        .sessions
        .iter()
        .any(|s| s.app_id != pinned && s.state == PlaybackState::Playing && !was_playing(&s.app_id))
}

/// A readable name for an app id: known players by name, anything else from
/// the id itself (`vlc.exe` → "vlc", `Vendor.App_hash!Entry` → "Entry").
///
/// Asking Windows' shell for every app's real name and icon cost 8 MB of
/// memory (measured in Phase 5), so the common players are listed here.
pub fn app_name(app_id: &str) -> String {
    let lower = app_id.to_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("msedge", "Microsoft Edge"),
        ("chrome", "Google Chrome"),
        ("firefox", "Firefox"),
        // Firefox's id in a default install.
        ("308046b0af4a39cb", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vlc", "VLC"),
        ("zunemusic", "Media Player"),
        ("zunevideo", "Movies & TV"),
        ("applemusic", "Apple Music"),
        ("itunes", "iTunes"),
        ("foobar2000", "foobar2000"),
        ("musicbee", "MusicBee"),
    ];
    if let Some((_, name)) = known.iter().find(|(part, _)| lower.contains(part)) {
        return (*name).to_owned();
    }
    let name = app_id.rsplit('!').next().unwrap_or(app_id);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if name.is_empty() {
        app_id.to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(app_id: &str, state: PlaybackState) -> MediaSession {
        MediaSession {
            app_id: app_id.to_owned(),
            app_name: app_id.to_owned(),
            title: None,
            artist: None,
            state,
            controls: Controls::default(),
            timeline: None,
            artwork: None,
        }
    }

    fn snapshot(sessions: Vec<MediaSession>, current: Option<&str>) -> MediaSnapshot {
        MediaSnapshot {
            sessions,
            current: current.map(str::to_owned),
        }
    }

    #[test]
    fn keeps_the_shown_session_while_it_plays() {
        let both = snapshot(
            vec![
                session("Spotify", PlaybackState::Playing),
                session("MSEdge", PlaybackState::Playing),
            ],
            Some("Spotify"),
        );
        assert_eq!(choose(&both, Some("MSEdge")), Some(1));
        assert_eq!(choose(&both, None), Some(0));
    }

    #[test]
    fn moves_to_a_playing_session_when_the_shown_one_pauses() {
        let snap = snapshot(
            vec![
                session("Spotify", PlaybackState::Paused),
                session("MSEdge", PlaybackState::Playing),
            ],
            Some("Spotify"),
        );
        assert_eq!(choose(&snap, Some("Spotify")), Some(1));
    }

    #[test]
    fn with_nothing_playing_keeps_the_shown_then_windows_then_first() {
        let paused = snapshot(
            vec![
                session("Spotify", PlaybackState::Paused),
                session("MSEdge", PlaybackState::Paused),
            ],
            Some("MSEdge"),
        );
        assert_eq!(choose(&paused, Some("Spotify")), Some(0));
        assert_eq!(choose(&paused, Some("gone")), Some(1));
        assert_eq!(
            choose(&snapshot(paused.sessions.clone(), None), None),
            Some(0)
        );
        assert_eq!(choose(&MediaSnapshot::default(), Some("Spotify")), None);
    }

    fn timed(state: PlaybackState, rate: Option<f64>, now: SystemTime) -> MediaSession {
        MediaSession {
            timeline: Some(Timeline {
                position: Duration::from_secs(100),
                end: Duration::from_secs(200),
                updated: now - Duration::from_secs(10),
                rate,
            }),
            ..session("app", state)
        }
    }

    #[test]
    fn switching_by_hand_wraps_around() {
        let s = snapshot(
            vec![
                session("a", PlaybackState::Playing),
                session("b", PlaybackState::Paused),
                session("c", PlaybackState::Paused),
            ],
            None,
        );
        assert_eq!(step_session(&s, Some("b"), 1), Some(2));
        assert_eq!(step_session(&s, Some("c"), 1), Some(0));
        assert_eq!(step_session(&s, Some("a"), -1), Some(2));
        // Nothing shown, or gone: count from the first.
        assert_eq!(step_session(&s, Some("gone"), 1), Some(1));
        assert_eq!(step_session(&s, None, -1), Some(2));
        assert_eq!(step_session(&snapshot(vec![], None), None, 1), None);
    }

    #[test]
    fn a_pick_by_hand_gives_way_only_when_another_player_starts() {
        let before = snapshot(
            vec![
                session("a", PlaybackState::Playing),
                session("pinned", PlaybackState::Paused),
                session("c", PlaybackState::Paused),
            ],
            None,
        );
        // Nothing new playing: "a" was already playing.
        assert!(!another_started(&before, &before, "pinned"));
        // The pinned one starting is no reason to give way.
        let mut after = before.clone();
        if let Some(s) = after.sessions.get_mut(1) {
            s.state = PlaybackState::Playing;
        }
        assert!(!another_started(&before, &after, "pinned"));
        // "c" starts.
        let mut after = before.clone();
        if let Some(s) = after.sessions.get_mut(2) {
            s.state = PlaybackState::Playing;
        }
        assert!(another_started(&before, &after, "pinned"));
        // A new player appears already playing.
        let mut after = before.clone();
        after.sessions.push(session("d", PlaybackState::Playing));
        assert!(another_started(&before, &after, "pinned"));
    }

    #[test]
    fn playing_position_moves_on_from_the_last_report() {
        let now = SystemTime::now();
        let secs = |s: MediaSession| s.progress_at(now).map(|(p, _)| p.as_secs_f64().round());
        // Spotify gives no rate; Edge gives 0.0 just after resuming: both 1.0.
        assert_eq!(secs(timed(PlaybackState::Playing, None, now)), Some(110.0));
        assert_eq!(
            secs(timed(PlaybackState::Playing, Some(0.0), now)),
            Some(110.0)
        );
        assert_eq!(
            secs(timed(PlaybackState::Playing, Some(1.5), now)),
            Some(115.0)
        );
        assert_eq!(
            secs(timed(PlaybackState::Paused, Some(1.0), now)),
            Some(100.0)
        );
    }

    #[test]
    fn position_stays_within_the_track() {
        let now = SystemTime::now();
        let mut long_ago = timed(PlaybackState::Playing, None, now);
        if let Some(t) = &mut long_ago.timeline {
            t.updated = now - Duration::from_secs(3600);
        }
        assert_eq!(
            long_ago.progress_at(now),
            Some((Duration::from_secs(200), Duration::from_secs(200)))
        );
        // A clock that went backwards doesn't move it.
        let mut future = timed(PlaybackState::Playing, None, now);
        if let Some(t) = &mut future.timeline {
            t.updated = now + Duration::from_secs(60);
        }
        assert_eq!(future.progress_at(now).map(|(p, _)| p.as_secs()), Some(100));
        // Unknown length: no progress at all.
        let mut endless = timed(PlaybackState::Playing, None, now);
        if let Some(t) = &mut endless.timeline {
            t.end = Duration::ZERO;
        }
        assert_eq!(endless.progress_at(now), None);
        // Edge's placeholder length counts as unknown too.
        if let Some(t) = &mut endless.timeline {
            t.end = Duration::from_secs(1 << 32);
        }
        assert_eq!(endless.progress_at(now), None);
    }

    #[test]
    fn buttons_send_what_the_app_allows() {
        use MediaButton::{Next, PlayPause, Previous};
        let mut s = session("app", PlaybackState::Playing);
        // Nothing allowed: nothing sent.
        for button in [Previous, PlayPause, Next] {
            assert_eq!(s.command_for(button), None);
        }
        s.controls = Controls {
            play: true,
            pause: true,
            toggle: true,
            previous: true,
            next: true,
            seek: false,
        };
        assert_eq!(s.command_for(Previous), Some(MediaCommand::Previous));
        assert_eq!(s.command_for(Next), Some(MediaCommand::Next));
        // The specific command wins over the toggle.
        assert_eq!(s.command_for(PlayPause), Some(MediaCommand::Pause));
        s.state = PlaybackState::Paused;
        assert_eq!(s.command_for(PlayPause), Some(MediaCommand::Play));
        // Only the toggle allowed (Edge while playing has pause; some apps
        // only toggle).
        s.controls.play = false;
        assert_eq!(s.command_for(PlayPause), Some(MediaCommand::PlayPause));
        s.controls.toggle = false;
        assert_eq!(s.command_for(PlayPause), None);
    }

    #[test]
    fn seeking_needs_permission_and_a_length() {
        let now = SystemTime::now();
        let mut s = timed(PlaybackState::Playing, None, now);
        assert_eq!(s.seek_target(0.5), None);
        s.controls.seek = true;
        assert_eq!(s.seek_target(0.5), Some(Duration::from_secs(100)));
        // Outside the track: clamped to its ends.
        assert_eq!(s.seek_target(-1.0), Some(Duration::ZERO));
        assert_eq!(s.seek_target(2.0), Some(Duration::from_secs(200)));
        assert_eq!(s.seek_target(f64::NAN), Some(Duration::ZERO));
        // Unknown or placeholder length: no seeking.
        if let Some(t) = &mut s.timeline {
            t.end = Duration::from_secs(1 << 32);
        }
        assert_eq!(s.seek_target(0.5), None);
    }

    #[test]
    fn missing_text_falls_back_to_the_app() {
        let mut spotify = session("Spotify.exe", PlaybackState::Playing);
        spotify.app_name = "Spotify".to_owned();
        assert_eq!(spotify.display_title(), "Spotify");
        spotify.title = Some("   ".to_owned());
        assert_eq!(spotify.display_title(), "Spotify");
        spotify.title = Some("Song".to_owned());
        assert_eq!(spotify.display_title(), "Song");
        assert_eq!(spotify.display_artist(), None);
    }

    #[test]
    fn app_names_from_ids() {
        // Ids seen in Phase 3, and the usual players.
        assert_eq!(
            app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            "Spotify"
        );
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("MSEdge"), "Microsoft Edge");
        assert_eq!(app_name("Chrome"), "Google Chrome");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(
            app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
            "Media Player"
        );
        // Unknown apps: from the id.
        assert_eq!(app_name("someplayer.exe"), "someplayer");
        assert_eq!(app_name("Vendor.App_hash!Player"), "Player");
        assert_eq!(app_name(""), "");
    }
}
