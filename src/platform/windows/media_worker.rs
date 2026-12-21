//! The media worker: one background thread that owns every Windows media
//! session object (GSMTC) and publishes plain `MediaSnapshot`s. The UI thread
//! never makes a media call; it only takes the latest snapshot when woken.
//! See docs/media-integration.md §4 and §13.
//!
//! - **Events, not polling.** Windows calls our handlers on its thread pool;
//!   they only send a message to this thread. A burst (a track change raises
//!   five events in 0.2 s) is merged: the worker waits for a short quiet spell,
//!   then reads everything once.
//! - **Bounded.** One snapshot slot, overwritten, plus a flag so at most one
//!   wake-up message is ever queued for the UI.
//! - **Never fatal.** Every read can fail or come back empty (Edge returned
//!   an empty object while pausing); a failed field is just missing. If the
//!   media service itself is unavailable (Windows 10 before 1809, or a lost
//!   connection), the worker publishes "no sessions" and retries with backoff.
//!   A panic would end the whole app (release builds abort), so this module
//!   denies the lints that catch the usual causes.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ::windows::Foundation::{DateTime, TimeSpan, TypedEventHandler};
use ::windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use ::windows::Storage::Streams::DataReader;
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use ::windows::core::HSTRING;

use chronos::media::{
    Artwork, Controls, MediaCommand, MediaSession, MediaSnapshot, PlaybackState, Timeline, app_name,
};

use super::media_art::{Decoder, MAX_BYTES};
use super::tray::post_media_update;

/// How long the worker waits for a burst of events to end before reading.
const QUIET: Duration = Duration::from_millis(100);
/// Read anyway after this long, even if events keep coming.
const MAX_MERGE: Duration = Duration::from_millis(500);
/// How long shutdown waits for the worker before letting it go.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(500);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(60);

/// Messages to the worker thread.
enum Message {
    /// A session's metadata, playback state or timeline changed.
    Changed,
    /// Sessions appeared or went away: subscriptions must be rebuilt.
    SessionsChanged,
    /// Ask the session of this app id to do something.
    Command(String, MediaCommand),
    Shutdown,
}

/// The latest snapshot, and whether the UI has already been told about it.
struct Shared {
    latest: Mutex<Option<MediaSnapshot>>,
    wake_pending: AtomicBool,
}

/// Handle to the worker thread; dropping it stops the thread.
pub struct MediaWorker {
    messages: Sender<Message>,
    shared: Arc<Shared>,
    done: Receiver<()>,
}

impl MediaWorker {
    /// Starts the worker. `None` only if the thread can't be created; Chronos
    /// then simply shows no media.
    pub fn start() -> Option<Self> {
        let (messages, inbox) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let shared = Arc::new(Shared {
            latest: Mutex::new(None),
            wake_pending: AtomicBool::new(false),
        });
        let (sender, thread_shared) = (messages.clone(), Arc::clone(&shared));
        let spawned = std::thread::Builder::new()
            .name("chronos-media".to_owned())
            .spawn(move || {
                // Built on its own thread: the COM objects it holds can't move.
                let worker = Worker {
                    messages: sender,
                    inbox,
                    shared: thread_shared,
                    art: HashMap::new(),
                    decoder: None,
                    published: None,
                };
                worker.run();
                let _ = finished.send(());
            });
        match spawned {
            Ok(_) => Some(Self {
                messages,
                shared,
                done,
            }),
            Err(error) => {
                log::warn!("media integration is off: no worker thread ({error})");
                None
            }
        }
    }

    /// The newest snapshot since the last call, if there is one.
    pub fn take(&self) -> Option<MediaSnapshot> {
        // Clear the flag first: a snapshot published after this point wakes
        // the UI again rather than being missed.
        self.shared.wake_pending.store(false, Ordering::SeqCst);
        self.shared.latest.lock().ok()?.take()
    }

    /// Asks the session of `app_id` to do `command`. The result shows up as
    /// a new snapshot.
    pub fn send(&self, app_id: &str, command: MediaCommand) {
        let _ = self
            .messages
            .send(Message::Command(app_id.to_owned(), command));
    }
}

impl Drop for MediaWorker {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Shutdown);
        // A media app that hangs a call could hold the worker; don't let it
        // hold up quitting Chronos.
        if self.done.recv_timeout(SHUTDOWN_WAIT).is_err() {
            log::warn!("the media worker didn't stop in time; leaving it");
        }
    }
}

/// Live subscriptions to one session's events.
struct Subscription {
    session: Session,
    media: i64,
    playback: i64,
    timeline: i64,
}

/// The connection to Windows' session manager, with its subscriptions.
struct Connection {
    manager: Manager,
    sessions_token: i64,
    current_token: i64,
    subscriptions: Vec<Subscription>,
}

/// How serving a connection ended.
enum Ended {
    Shutdown,
    /// The manager stopped answering; connect again. `after_reading`: it
    /// worked for a while first, so the retry delay starts over.
    Lost {
        after_reading: bool,
    },
}

struct Worker {
    messages: Sender<Message>,
    inbox: Receiver<Message>,
    shared: Arc<Shared>,
    /// The decoded artwork of each app's current track. Only successes are
    /// kept, so art that arrives after the track change is still picked up.
    art: HashMap<String, Arc<Artwork>>,
    /// Decodes images; created on this thread once COM has started.
    decoder: Option<Decoder>,
    /// The last snapshot handed to the UI, to skip repeats.
    published: Option<MediaSnapshot>,
}

impl Worker {
    fn run(mut self) {
        // SAFETY: once, at the start of this thread; balanced below.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if com.is_err() {
            log::warn!("media integration is off: COM didn't start ({com:?})");
            return;
        }
        self.decoder = Decoder::new();
        let mut retry = FIRST_RETRY;
        loop {
            let problem = match self.connect() {
                Ok(mut connection) => {
                    let ended = self.serve(&mut connection);
                    disconnect(connection);
                    match ended {
                        Ended::Shutdown => break,
                        Ended::Lost { after_reading } => {
                            if after_reading {
                                retry = FIRST_RETRY;
                            }
                            "lost the connection".to_owned()
                        }
                    }
                }
                Err(error) => error.to_string(),
            };
            // Always wait before trying again, so a service that connects but
            // then fails every read can't spin this thread.
            log::warn!("media sessions unavailable ({problem}); retrying in {retry:?}");
            self.publish(MediaSnapshot::default());
            match self.inbox.recv_timeout(retry) {
                Ok(Message::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                _ => retry = (retry * 2).min(MAX_RETRY),
            }
        }
        // SAFETY: balances the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }

    fn connect(&self) -> ::windows::core::Result<Connection> {
        let manager = Manager::RequestAsync()?.join()?;
        let sender = self.messages.clone();
        let sessions_token = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = sender.send(Message::SessionsChanged);
            Ok(())
        }))?;
        let sender = self.messages.clone();
        let current_token =
            manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                let _ = sender.send(Message::Changed);
                Ok(())
            }))?;
        let subscriptions = subscribe(&manager, &self.messages);
        Ok(Connection {
            manager,
            sessions_token,
            current_token,
            subscriptions,
        })
    }

    /// Publishes a first snapshot, then one per merged burst of events.
    /// Subscriptions are cleaned up by `disconnect`, however this ends.
    fn serve(&mut self, connection: &mut Connection) -> Ended {
        let mut subscriptions_stale = false;
        let Some(snapshot) = self.read(&connection.manager) else {
            return Ended::Lost {
                after_reading: false,
            };
        };
        self.publish(snapshot);
        loop {
            let mut refused = false;
            let first = match self.inbox.recv() {
                Ok(Message::Shutdown) | Err(_) => break,
                // An accepted command raises the app's own events; a refused
                // one doesn't, so read anyway and undo the UI's guess.
                Ok(Message::Command(app_id, command)) => {
                    if self.command(&connection.manager, &app_id, command) {
                        continue;
                    }
                    refused = true;
                    Message::Changed
                }
                Ok(message) => message,
            };
            subscriptions_stale |= matches!(first, Message::SessionsChanged);
            let started = Instant::now();
            loop {
                match self.inbox.recv_timeout(QUIET) {
                    Ok(Message::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                        return Ended::Shutdown;
                    }
                    Ok(Message::SessionsChanged) => subscriptions_stale = true,
                    Ok(Message::Changed) => {}
                    Ok(Message::Command(app_id, command)) => {
                        refused |= !self.command(&connection.manager, &app_id, command);
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                }
                if started.elapsed() >= MAX_MERGE {
                    break;
                }
            }
            if subscriptions_stale {
                // Sessions came or went: follow exactly the current ones.
                unsubscribe(&mut connection.subscriptions);
                connection.subscriptions = subscribe(&connection.manager, &self.messages);
                subscriptions_stale = false;
            }
            let Some(snapshot) = self.read(&connection.manager) else {
                return Ended::Lost {
                    after_reading: true,
                };
            };
            if refused {
                // The UI moved ahead of the app; republish even if nothing changed.
                self.published = None;
            }
            self.publish(snapshot);
        }
        Ended::Shutdown
    }

    /// Everything about every session; `None` if the manager itself failed.
    fn read(&mut self, manager: &Manager) -> Option<MediaSnapshot> {
        let sessions = manager.GetSessions().ok()?;
        let current = manager
            .GetCurrentSession()
            .and_then(|s| s.SourceAppUserModelId())
            .ok()
            .map(|id| id.to_string());
        let sessions = sessions
            .into_iter()
            .filter_map(|session| self.read_session(&session))
            .collect();
        Some(MediaSnapshot { sessions, current })
    }

    fn read_session(&mut self, session: &Session) -> Option<MediaSession> {
        let app_id = session.SourceAppUserModelId().ok()?.to_string();
        let app_name = app_name(&app_id);
        let properties = session
            .TryGetMediaPropertiesAsync()
            .and_then(|operation| operation.join())
            .ok();
        let text = |read: ::windows::core::Result<HSTRING>| {
            read.ok()
                .map(|value| value.to_string())
                .filter(|value| !value.trim().is_empty())
        };
        let playback = session.GetPlaybackInfo().ok();
        let state = playback
            .as_ref()
            .and_then(|p| p.PlaybackStatus().ok())
            .map_or(PlaybackState::Unknown, state_of);
        let controls = playback
            .as_ref()
            .and_then(|p| p.Controls().ok())
            .map(|c| Controls {
                play: c.IsPlayEnabled().unwrap_or(false),
                pause: c.IsPauseEnabled().unwrap_or(false),
                toggle: c.IsPlayPauseToggleEnabled().unwrap_or(false),
                previous: c.IsPreviousEnabled().unwrap_or(false),
                next: c.IsNextEnabled().unwrap_or(false),
                seek: c.IsPlaybackPositionEnabled().unwrap_or(false),
            })
            .unwrap_or_default();
        let rate = playback
            .as_ref()
            .and_then(|p| p.PlaybackRate().and_then(|r| r.Value()).ok());
        let timeline = session.GetTimelineProperties().ok().and_then(|t| {
            Some(Timeline {
                position: duration(t.Position().ok()?),
                end: duration(t.EndTime().ok()?),
                updated: system_time(t.LastUpdatedTime().ok()?),
                rate,
            })
        });
        let title = properties.as_ref().and_then(|p| text(p.Title()));
        let artist = properties.as_ref().and_then(|p| text(p.Artist()));
        let artwork = properties
            .as_ref()
            .and_then(|p| self.artwork(&app_id, title.as_deref(), artist.as_deref(), p));
        Some(MediaSession {
            app_id,
            app_name,
            title,
            artist,
            state,
            controls,
            timeline,
            artwork,
        })
    }

    /// The track's artwork, decoded once per track and app.
    fn artwork(
        &mut self,
        app_id: &str,
        title: Option<&str>,
        artist: Option<&str>,
        properties: &Properties,
    ) -> Option<Arc<Artwork>> {
        let key = format!(
            "{app_id}\u{1f}{}\u{1f}{}",
            title.unwrap_or_default(),
            artist.unwrap_or_default()
        );
        if let Some(cached) = self.art.get(app_id).filter(|art| art.key == key) {
            return Some(Arc::clone(cached));
        }
        let bytes = thumbnail_bytes(properties)?;
        let art = Arc::new(self.decoder.as_ref()?.image(&bytes, key)?);
        self.art.insert(app_id.to_owned(), Arc::clone(&art));
        Some(art)
    }

    /// Hands `snapshot` to the UI, unless it's the same as the last one.
    /// Sends `command` to the session of `app_id`; true if the app accepted.
    fn command(&self, manager: &Manager, app_id: &str, command: MediaCommand) -> bool {
        let session = manager.GetSessions().ok().and_then(|sessions| {
            sessions
                .into_iter()
                .find(|s| s.SourceAppUserModelId().is_ok_and(|id| id == app_id))
        });
        let Some(session) = session else {
            log::info!("{command:?} not sent: {app_id} has no session now");
            return false;
        };
        let sent = match command {
            MediaCommand::Previous => session.TrySkipPreviousAsync(),
            MediaCommand::Next => session.TrySkipNextAsync(),
            MediaCommand::Play => session.TryPlayAsync(),
            MediaCommand::Pause => session.TryPauseAsync(),
            MediaCommand::PlayPause => session.TryTogglePlayPauseAsync(),
            // In 100-ns ticks, like the timeline's position.
            MediaCommand::Seek(at) => session
                .TryChangePlaybackPositionAsync(i64::try_from(at.as_nanos() / 100).unwrap_or(0)),
        }
        .and_then(|operation| operation.join());
        match sent {
            Ok(true) => true,
            Ok(false) => {
                log::info!("{app_id} refused {command:?}");
                false
            }
            Err(error) => {
                log::warn!("{command:?} to {app_id} failed: {}", error.message());
                false
            }
        }
    }

    fn publish(&mut self, snapshot: MediaSnapshot) {
        if self.published.as_ref() == Some(&snapshot) {
            return;
        }
        self.published = Some(snapshot.clone());
        if let Ok(mut slot) = self.shared.latest.lock() {
            *slot = Some(snapshot);
        }
        if !self.shared.wake_pending.swap(true, Ordering::SeqCst) {
            post_media_update();
        }
    }
}

/// Subscribes to every current session's events. A session that refuses is
/// skipped: it still appears in snapshots, just without live updates.
fn subscribe(manager: &Manager, messages: &Sender<Message>) -> Vec<Subscription> {
    let Ok(sessions) = manager.GetSessions() else {
        return Vec::new();
    };
    sessions
        .into_iter()
        .filter_map(|session| {
            // Each event has its own handler type, so three closures.
            let (a, b, c) = (messages.clone(), messages.clone(), messages.clone());
            let media = session
                .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = a.send(Message::Changed);
                    Ok(())
                }))
                .ok()?;
            // A refused sign-up skips the session; undo the ones already made.
            let Ok(playback) = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = b.send(Message::Changed);
                Ok(())
            })) else {
                let _ = session.RemoveMediaPropertiesChanged(media);
                return None;
            };
            let Ok(timeline) =
                session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = c.send(Message::Changed);
                    Ok(())
                }))
            else {
                let _ = session.RemoveMediaPropertiesChanged(media);
                let _ = session.RemovePlaybackInfoChanged(playback);
                return None;
            };
            Some(Subscription {
                session,
                media,
                playback,
                timeline,
            })
        })
        .collect()
}

fn unsubscribe(subscriptions: &mut Vec<Subscription>) {
    for s in subscriptions.drain(..) {
        let _ = s.session.RemoveMediaPropertiesChanged(s.media);
        let _ = s.session.RemovePlaybackInfoChanged(s.playback);
        let _ = s.session.RemoveTimelinePropertiesChanged(s.timeline);
    }
}

fn disconnect(mut connection: Connection) {
    unsubscribe(&mut connection.subscriptions);
    let _ = connection
        .manager
        .RemoveSessionsChanged(connection.sessions_token);
    let _ = connection
        .manager
        .RemoveCurrentSessionChanged(connection.current_token);
}

fn state_of(status: Status) -> PlaybackState {
    match status {
        Status::Playing => PlaybackState::Playing,
        Status::Paused => PlaybackState::Paused,
        Status::Stopped | Status::Closed => PlaybackState::Stopped,
        Status::Changing | Status::Opened => PlaybackState::Changing,
        _ => PlaybackState::Unknown,
    }
}

/// A WinRT `TimeSpan` (100-ns ticks); negative counts as zero.
fn duration(span: TimeSpan) -> Duration {
    Duration::from_nanos(
        u64::try_from(span.Duration)
            .unwrap_or(0)
            .saturating_mul(100),
    )
}

/// A WinRT `DateTime` (100-ns ticks since 1601) as a `SystemTime`; anything
/// before 1970 counts as the epoch.
fn system_time(time: DateTime) -> SystemTime {
    const TICKS_1601_TO_1970: i64 = 116_444_736_000_000_000;
    let ticks = time.UniversalTime.saturating_sub(TICKS_1601_TO_1970);
    let nanos = u64::try_from(ticks).unwrap_or(0).saturating_mul(100);
    UNIX_EPOCH
        .checked_add(Duration::from_nanos(nanos))
        .unwrap_or(UNIX_EPOCH)
}

/// The thumbnail's bytes, if the app gives one of a sensible size.
fn thumbnail_bytes(properties: &Properties) -> Option<Vec<u8>> {
    let stream = properties
        .Thumbnail()
        .ok()?
        .OpenReadAsync()
        .ok()?
        .join()
        .ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader
        .LoadAsync(u32::try_from(size).ok()?)
        .ok()?
        .join()
        .ok()?;
    let mut bytes = vec![0u8; usize::try_from(loaded).ok()?];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winrt_times_convert_without_panicking() {
        assert_eq!(
            duration(TimeSpan {
                Duration: 15_000_000
            }),
            Duration::from_millis(1500)
        );
        assert_eq!(duration(TimeSpan { Duration: -5 }), Duration::ZERO);
        assert_eq!(
            duration(TimeSpan { Duration: i64::MAX }),
            Duration::from_nanos(u64::MAX)
        );
        assert_eq!(system_time(DateTime { UniversalTime: 0 }), UNIX_EPOCH);
        assert_eq!(
            system_time(DateTime {
                UniversalTime: 116_444_736_000_000_000 + 10_000_000
            }),
            UNIX_EPOCH + Duration::from_secs(1)
        );
    }
}
