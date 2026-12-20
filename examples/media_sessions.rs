//! Chronos Media, Phase 3: what Windows' media sessions (Global System Media
//! Transport Controls, GSMTC) actually expose for each player on this PC.
//! See docs/media-integration.md §4 and §13.
//!
//! ```powershell
//! cargo run --release --example media_sessions               # list sessions (read-only)
//! cargo run --release --example media_sessions -- watch 60   # log their events for 60 s
//! cargo run --release --example media_sessions -- toggle spotify   # play/pause Spotify
//! cargo run --release --example media_sessions -- seek msedge 30    # jump 30 s ahead in Edge
//! ```
//!
//! Track titles and artists are printed as their length only, unless
//! `--show-text` is added. Nothing is sent to any player except by `toggle`,
//! `next`, `previous` and `seek`, which pick the first session whose app id
//! contains the given name.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    if let Err(error) = probe::main() {
        eprintln!("error: {error}");
    }
}

#[cfg(windows)]
mod probe {
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use windows::Foundation::{DateTime, TimeSpan, TypedEventHandler};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    use windows::core::{HSTRING, Result};

    pub fn main() -> Result<()> {
        let args: Vec<String> = std::env::args().collect();
        let show_text = args.iter().any(|a| a == "--show-text");
        // SAFETY: once, on this thread, before any WinRT call. The
        // multithreaded apartment is what the media worker will use.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };

        let started = Instant::now();
        let manager = Manager::RequestAsync()?.join()?;
        println!(
            "session manager ready in {} ms",
            started.elapsed().as_millis()
        );

        match args.get(1).map(String::as_str) {
            Some("watch") => {
                let seconds = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60);
                list(&manager, show_text)?;
                watch(&manager, seconds)
            }
            Some(command @ ("toggle" | "next" | "previous" | "seek")) => {
                let app = args.get(2).map_or("", String::as_str);
                let by: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
                send(&manager, command, app, by)
            }
            _ => list(&manager, show_text),
        }
    }

    fn list(manager: &Manager, show_text: bool) -> Result<()> {
        let sessions = manager.GetSessions()?;
        println!("sessions: {}", sessions.Size()?);
        for (index, session) in sessions.into_iter().enumerate() {
            println!("#{index}");
            if let Err(error) = describe(&session, show_text) {
                println!("  error: {error}");
            }
        }
        match manager.GetCurrentSession() {
            Ok(current) => println!(
                "Windows' current session: {}",
                current.SourceAppUserModelId()?
            ),
            Err(_) => println!("Windows' current session: none"),
        }
        Ok(())
    }

    fn describe(session: &Session, show_text: bool) -> Result<()> {
        let id = session.SourceAppUserModelId()?;
        println!("  app id: {id}  (display name: {})", display_name(&id));
        let text = |value: HSTRING| {
            if value.is_empty() {
                "missing".to_owned()
            } else if show_text {
                format!("{value:?}")
            } else {
                format!("present ({} chars)", value.len())
            }
        };
        let started = Instant::now();
        match session.TryGetMediaPropertiesAsync()?.join() {
            Ok(media) => {
                println!(
                    "  metadata ({} ms): title {}, artist {}, album {}",
                    started.elapsed().as_millis(),
                    text(media.Title()?),
                    text(media.Artist()?),
                    text(media.AlbumTitle()?),
                );
                let artwork = media.Thumbnail().and_then(|reference| {
                    let stream = reference.OpenReadAsync()?.join()?;
                    Ok(format!(
                        "{} bytes, {}",
                        stream.Size()?,
                        stream.ContentType()?
                    ))
                });
                match artwork {
                    Ok(found) => println!("  artwork: {found}"),
                    Err(_) => println!("  artwork: none"),
                }
            }
            Err(error) => println!("  metadata: unavailable ({error})"),
        }
        let playback = session.GetPlaybackInfo()?;
        let controls = playback.Controls()?;
        println!(
            "  status: {}  controls: play {} pause {} toggle {} previous {} next {} seek {}",
            status_name(playback.PlaybackStatus()?),
            controls.IsPlayEnabled()?,
            controls.IsPauseEnabled()?,
            controls.IsPlayPauseToggleEnabled()?,
            controls.IsPreviousEnabled()?,
            controls.IsNextEnabled()?,
            controls.IsPlaybackPositionEnabled()?,
        );
        print_timeline(session)
    }

    fn print_timeline(session: &Session) -> Result<()> {
        let timeline = session.GetTimelineProperties()?;
        let rate = session
            .GetPlaybackInfo()?
            .PlaybackRate()
            .and_then(|r| r.Value())
            .ok();
        println!(
            "  timeline: position {:.1} s of {:.1}–{:.1} s, updated {:.1} s ago, rate {rate:?}",
            seconds(timeline.Position()?),
            seconds(timeline.StartTime()?),
            seconds(timeline.EndTime()?),
            age(timeline.LastUpdatedTime()?),
        );
        Ok(())
    }

    enum Event {
        Sessions,
        Current,
        Media(usize),
        Playback(usize),
        Timeline(usize),
    }

    /// Logs every event for `seconds`, then reports how many of each arrived.
    /// Handlers run on thread-pool threads; they only send a message here.
    fn watch(manager: &Manager, seconds: u64) -> Result<()> {
        let (tx, rx) = mpsc::channel::<Event>();
        let sender = tx.clone();
        let sessions_token = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = sender.send(Event::Sessions);
            Ok(())
        }))?;
        let sender = tx.clone();
        let current_token =
            manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                let _ = sender.send(Event::Current);
                Ok(())
            }))?;
        let mut subscribed = Vec::new();
        for (index, session) in manager.GetSessions()?.into_iter().enumerate() {
            let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
            let media = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = a.send(Event::Media(index));
                Ok(())
            }))?;
            let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = b.send(Event::Playback(index));
                Ok(())
            }))?;
            let timeline =
                session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = c.send(Event::Timeline(index));
                    Ok(())
                }))?;
            subscribed.push((session, media, playback, timeline));
        }
        drop(tx);

        println!("watching events for {seconds} s: play, pause, skip and seek in your players now");
        let started = Instant::now();
        let deadline = started + Duration::from_secs(seconds);
        let mut counts = [0u32; 5];
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let Ok(event) = rx.recv_timeout(left) else {
                break;
            };
            let at = started.elapsed().as_secs_f32();
            let (kind, label, index) = match event {
                Event::Sessions => (0, "SessionsChanged", None),
                Event::Current => (1, "CurrentSessionChanged", None),
                Event::Media(i) => (2, "MediaPropertiesChanged", Some(i)),
                Event::Playback(i) => (3, "PlaybackInfoChanged", Some(i)),
                Event::Timeline(i) => (4, "TimelinePropertiesChanged", Some(i)),
            };
            counts[kind] += 1;
            match index {
                Some(i) => println!("[{at:7.2} s] {label} #{i}"),
                None => println!("[{at:7.2} s] {label}"),
            }
            if let Some((session, ..)) = index.and_then(|i| subscribed.get(i)) {
                // Any call can come back empty mid-change (an "error" with code 0,
                // seen from Edge while pausing): log it and keep watching.
                let read = match kind {
                    3 => session
                        .GetPlaybackInfo()
                        .and_then(|p| p.PlaybackStatus())
                        .map(|s| println!("  status now {}", status_name(s))),
                    4 => print_timeline(session),
                    _ => Ok(()),
                };
                if let Err(error) = read {
                    println!("  (could not read it: {:?} {error})", error.code());
                }
            }
        }
        println!(
            "events: sessions {}, current {}, metadata {}, playback {}, timeline {}",
            counts[0], counts[1], counts[2], counts[3], counts[4]
        );
        manager.RemoveSessionsChanged(sessions_token)?;
        manager.RemoveCurrentSessionChanged(current_token)?;
        for (session, media, playback, timeline) in &subscribed {
            session.RemoveMediaPropertiesChanged(*media)?;
            session.RemovePlaybackInfoChanged(*playback)?;
            session.RemoveTimelinePropertiesChanged(*timeline)?;
        }
        println!("unsubscribed");
        Ok(())
    }

    /// Sends `command` (toggle, next, previous, or seek `by` seconds) to the
    /// first session whose app id contains `app` (case-insensitive), and
    /// reports what changed.
    fn send(manager: &Manager, command: &str, app: &str, by: f64) -> Result<()> {
        let wanted = app.to_lowercase();
        let Some(session) = manager.GetSessions()?.into_iter().find(|s| {
            s.SourceAppUserModelId()
                .is_ok_and(|id| id.to_string().to_lowercase().contains(&wanted))
        }) else {
            println!("no session matches {app:?}");
            return Ok(());
        };
        let before = session.GetPlaybackInfo()?.PlaybackStatus()?;
        let position = seconds(session.GetTimelineProperties()?.Position()?);
        let accepted = match command {
            "next" => session.TrySkipNextAsync()?.join()?,
            "previous" => session.TrySkipPreviousAsync()?.join()?,
            "seek" => {
                let target = ((position + by).max(0.0) * 1e7) as i64;
                session.TryChangePlaybackPositionAsync(target)?.join()?
            }
            _ => session.TryTogglePlayPauseAsync()?.join()?,
        };
        std::thread::sleep(Duration::from_millis(1000));
        let after = session.GetPlaybackInfo()?.PlaybackStatus()?;
        println!(
            "{}: {command} accepted {accepted}; status {} -> {}; position {position:.1} s -> {:.1} s",
            session.SourceAppUserModelId()?,
            status_name(before),
            status_name(after),
            seconds(session.GetTimelineProperties()?.Position()?),
        );
        Ok(())
    }

    /// The app's name from the shell (`shell:AppsFolder\<id>`); the id itself
    /// when the shell doesn't know it (Win32 players report their exe name).
    fn display_name(id: &HSTRING) -> String {
        let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
        // SAFETY: a shell lookup; the returned string is freed after copying.
        unsafe {
            SHCreateItemFromParsingName::<_, _, IShellItem>(&path, None)
                .and_then(|item| item.GetDisplayName(SIGDN_NORMALDISPLAY))
                .map(|name| {
                    let text = name.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(name.0 as _));
                    text
                })
                .unwrap_or_else(|_| format!("unknown to the shell; id {id}"))
        }
    }

    fn status_name(status: Status) -> &'static str {
        match status {
            Status::Closed => "closed",
            Status::Opened => "opened",
            Status::Changing => "changing",
            Status::Stopped => "stopped",
            Status::Playing => "playing",
            Status::Paused => "paused",
            _ => "unknown",
        }
    }

    fn seconds(span: TimeSpan) -> f64 {
        span.Duration as f64 / 1e7
    }

    /// Seconds since a WinRT `DateTime` (100-ns ticks since 1601).
    fn age(time: DateTime) -> f64 {
        const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as i64 / 100)
            .unwrap_or(0);
        (now - (time.UniversalTime - UNIX_EPOCH_TICKS)) as f64 / 1e7
    }
}
