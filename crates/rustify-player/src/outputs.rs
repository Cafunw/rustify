//! What becomes of the music when the device it plays on goes away: it stops there instead of going on out loud, and
//! comes back with the device. Every device keeps its own volume.
use super::*;
use rustify_audio::Sink;

/// A device that is only set up anew is back within this time, as after a restart of the sound server.
const PATIENCE: Duration = Duration::from_millis(2000);
/// Before that nobody knows which devices are left.
const SETTLES: Duration = Duration::from_millis(400);
/// For so long the music waits for its device. Whoever comes back later wants to begin by hand.
const WAITS: Duration = Duration::from_secs(60 * 60);
/// How far before the place it stopped at it goes on, so that nothing is missed.
const BEFORE: u64 = 1500;
/// How often to look for the device: right after the loss, later on, and while the system could move the music.
const SOON: Duration = Duration::from_millis(100);
const LATER: Duration = Duration::from_millis(1000);
const CHECKS: Duration = Duration::from_millis(400);
/// The most that the music begins with on a device that nobody has set a volume for, after it fell back to that.
const UNHEARD: f32 = 0.4;

/// The music stopped because its device is gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Gone {
    pub name: String,
    pub position_ms: u64,
}

/// The device that is waited for.
pub(super) struct Away {
    sink: Sink,
    since: Instant,
    /// It is not only set up anew, and the music has stopped.
    stopped: bool,
    generation: u64,
}

/// What is known about the outputs.
#[derive(Default)]
pub(super) struct Outputs {
    /// What the music plays on, or did last.
    sink: Option<Sink>,
    away: Option<Away>,
    /// Go on with whatever device is left.
    goes_on: bool,
    /// The volume was set while nothing played, so it is for the next device.
    chosen: bool,
    /// The device before it was lost.
    fell: bool,
    /// The song that is loading takes over from one that was heard.
    flows: bool,
    looked: Option<Instant>,
    /// The output here and its volume, while a speaker in the network has the sound.
    home: (Option<String>, f32),
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Wait,
    GoOn,
    Stop,
}
/// `now` is what a song would play on, `there` whether the old device still exists.
fn judge(old: &Sink, now: Option<&Sink>, there: bool, waited: Duration, goes_on: bool) -> Verdict {
    if waited < SETTLES {
        return Verdict::Wait;
    }
    match now {
        Some(now) if now.id == old.id => Verdict::GoOn,
        // With the old one still there somebody has chosen another one in the system.
        Some(_) if there || goes_on => Verdict::GoOn,
        _ if waited < PATIENCE => Verdict::Wait,
        _ => Verdict::Stop,
    }
}

impl Engine {
    pub(super) fn go_on_elsewhere(&mut self, on: bool) {
        self.outputs.goes_on = on
    }
    pub(super) fn set_volumes(&mut self, volumes: HashMap<String, f32>) {
        self.state.volumes = Arc::new(volumes);
        // The volume of the last session is not a choice for this device.
        self.outputs.chosen = false
    }
    pub(super) fn set_volume(&mut self, volume: f32) {
        self.state.volume = volume.clamp(0.0, 1.5);
        match (&self.player, &self.outputs.sink) {
            (Some(player), sink) => {
                player.set_volume(self.state.volume);
                // That of a speaker in the network is its own, and none of a device here.
                if let Some(id) = sink.as_ref().filter(|_| !self.is_away()).map(|s| s.id.clone()) {
                    self.keep_volume(id)
                }
            }
            (None, _) => self.outputs.chosen = true,
        }
        self.publish()
    }
    /// The sound goes to a speaker in the network. What is only a preview stays on the output that it had.
    pub(super) fn leave_home(&mut self) {
        self.outputs.home = (self.output.clone(), self.state.volume)
    }
    /// The output of this computer, for what is only a preview.
    pub(super) fn own_output(&self) -> Option<&str> {
        if self.is_away() { self.outputs.home.0.as_deref() } else { self.output.as_deref() }
    }
    pub(super) fn own_volume(&self) -> f32 {
        if self.is_away() { self.outputs.home.1 } else { self.state.volume }
    }
    fn keep_volume(&mut self, id: String) {
        if self.state.volumes.get(&id) != Some(&self.state.volume) {
            Arc::make_mut(&mut self.state.volumes).insert(id, self.state.volume);
        }
    }
    /// A song begins on a device. Another one than before gets the volume that it had.
    pub(super) fn meet_output(&mut self, player: &AudioOutput) {
        let (chosen, fell) = (std::mem::take(&mut self.outputs.chosen), std::mem::take(&mut self.outputs.fell));
        let Some(sink) = player.sink().cloned() else { return };
        let other = self.outputs.sink.as_ref().is_none_or(|old| old.id != sink.id);
        if self.state.sink.as_deref() != Some(sink.id.as_str()) {
            self.state.sink = Some(sink.id.as_str().into())
        }
        if other && !chosen {
            let before = self.state.volume;
            let own = self.state.volumes.get(&sink.id).copied();
            let volume = own.unwrap_or(if fell { before.min(UNHEARD) } else { before });
            // The first one of all is no change that anybody heard.
            if own.is_some() && self.outputs.sink.is_some() {
                self.tell_volume(&sink.name, before, volume)
            }
            self.state.volume = volume;
            player.set_volume(volume)
        }
        self.keep_volume(sink.id.clone());
        self.outputs.sink = Some(sink)
    }

    /// The system has moved the music to another device without a word. Asked now and then, as it takes a moment.
    pub(super) fn output_moved(&mut self) -> bool {
        if cfg!(windows) || !self.state.is_playing() || self.outputs.looked.is_some_and(|at| at.elapsed() < CHECKS) {
            return false;
        }
        self.outputs.looked = Some(Instant::now());
        self.player.as_ref().is_some_and(|p| p.is_moved())
    }

    /// Keeps the place while the device may still come back. `false` when it is not known which one it was.
    pub(super) fn wait_for_output(&mut self, position_ms: u64) -> bool {
        let Some(sink) = self.outputs.sink.clone() else { return false };
        (self.outputs.fell, self.outputs.flows) = (true, false);
        self.outputs.away = Some(Away { sink, since: Instant::now(), stopped: false, generation: self.state.playback_generation });
        self.state.playing = false;
        self.state.audio_loading = true;
        self.state.position_ms = position_ms;
        self.publish();
        true
    }
    /// A song is asked for. Where many are skipped, only the first of them was heard.
    pub(super) fn song_asked(&mut self) {
        if !self.state.audio_loading {
            self.outputs.flows = self.state.playing
        }
    }
    /// The device left while the next song was loading, and nobody wants to hear that one on `player` instead.
    pub(super) fn left_while_loading(&mut self, player: &AudioOutput) -> bool {
        let flows = std::mem::take(&mut self.outputs.flows) && !self.outputs.goes_on && !self.pending_paused;
        let (Some(old), Some(now)) = (&self.outputs.sink, player.sink()) else { return false };
        flows && old.id != now.id && AudioOutput::sinks().iter().all(|s| s.id != old.id)
    }
    /// The device left while nothing was heard. What plays next is on another one, unless this one is there again.
    pub(super) fn lost_in_silence(&mut self) {
        self.outputs.fell = self.outputs.sink.as_ref().is_some_and(|old| !AudioOutput::sinks().contains(old))
    }
    /// Forgets the device that was waited for.
    pub(super) fn end_wait(&mut self) {
        self.outputs.away = None;
        self.state.gone = None
    }
    /// Whether the music only holds its breath, and nothing has stopped it yet.
    fn holds(&self) -> bool {
        self.outputs.away.as_ref().is_some_and(|a| !a.stopped)
    }
    /// Another output was chosen by hand. The music that the loss has stopped goes on there.
    pub(super) fn output_chosen(&mut self) -> bool {
        if self.outputs.away.is_none() && self.state.gone.is_none() {
            return false;
        }
        self.outputs.fell = false;
        self.end_wait();
        self.pending = self.state.now_playing.clone();
        self.pending_auto = false;
        self.pending.is_some()
    }
    /// A command while the device is waited for. `true` when that is all there is to do about it.
    pub(super) fn while_away(&mut self, command: &PlayerCommand) -> bool {
        if !self.holds() {
            // Whoever wants no music now is not to be surprised by it either, once the device is back.
            if matches!(command, PlayerCommand::SetPaused(true)) {
                self.outputs.away = None
            }
            return false;
        }
        match command {
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(true) => {
                self.end_wait();
                self.state.audio_loading = false;
                self.state.paused = true;
            }
            PlayerCommand::SetPaused(false) => return true,
            PlayerCommand::SeekMs(ms) => {
                let position = (*ms).min(self.state.duration_ms);
                let _ = self.accept_seek(position, Ok(()), true);
                self.defer_seek(Some(position), false)
            }
            _ => return false,
        }
        self.publish();
        true
    }
    /// Looks for the device that went away. Returns when to look again, or has something to play.
    pub(super) fn look_for_output(&mut self) -> Option<Duration> {
        let away = self.outputs.away.as_ref()?;
        if away.generation != self.state.playback_generation || self.stop_requested {
            self.end_wait();
            self.publish();
            return None;
        }
        let (waited, stopped) = (away.since.elapsed(), away.stopped);
        let now = AudioOutput::sink_for(self.output.as_deref());
        if stopped {
            if now.as_ref().is_some_and(|now| now.id == away.sink.id) {
                let at = self.pending_seek.unwrap_or(self.state.position_ms);
                self.defer_seek(Some(at.saturating_sub(BEFORE)), false);
                self.outputs.fell = false;
                self.step_back();
                self.go_on_here();
                return None;
            }
            if waited > WAITS {
                self.outputs.away = None;
                return None;
            }
            return Some(LATER);
        }
        let there = || AudioOutput::sinks().iter().any(|s| s.id == away.sink.id);
        let there = now.as_ref().is_some_and(|now| now.id != away.sink.id) && there();
        match judge(&away.sink, now.as_ref(), there, waited, self.outputs.goes_on) {
            Verdict::Wait => Some(SOON),
            Verdict::GoOn => {
                self.outputs.fell = !there;
                if !there && now.as_ref().is_some_and(|now| now.id != away.sink.id) {
                    self.tell_why(Why::WentOn(away.sink.name.clone()))
                }
                self.go_on_here();
                None
            }
            Verdict::Stop => {
                let position_ms = self.pending_seek.unwrap_or(self.state.position_ms);
                self.state.gone = Some(Arc::new(Gone { name: away.sink.name.clone(), position_ms }));
                self.tell_why(Why::Gone(away.sink.name.clone()));
                self.state.audio_loading = false;
                self.state.paused = true;
                self.begin_rest();
                if let Some(away) = &mut self.outputs.away {
                    away.stopped = true
                }
                self.publish();
                Some(LATER)
            }
        }
    }
    fn go_on_here(&mut self) {
        self.pending = self.state.now_playing.clone();
        self.pending_auto = false;
        self.end_wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_audio::outputs::pretend;

    fn sink(id: &str) -> Sink {
        Sink { id: id.into(), name: id.into() }
    }

    #[test]
    fn music_stops_only_for_a_device_that_stays_away() {
        let (old, other) = (sink("a"), sink("b"));
        let ms = Duration::from_millis;
        let at = |now: Option<&Sink>, there, waited, goes_on| judge(&old, now, there, ms(waited), goes_on);
        assert_eq!(at(Some(&old), true, 50, false), Verdict::Wait, "the list may not know yet");
        assert_eq!(at(Some(&old), true, 500, false), Verdict::GoOn, "the sound server began again");
        assert_eq!(at(None, false, 1500, false), Verdict::Wait);
        assert_eq!(at(Some(&other), false, 1500, false), Verdict::Wait, "never out loud on its own");
        assert_eq!(at(Some(&other), false, 2100, false), Verdict::Stop);
        assert_eq!(at(None, false, 2100, true), Verdict::Stop, "there is nothing to go on with");
        assert_eq!(at(Some(&other), true, 500, false), Verdict::GoOn, "another one was chosen");
        assert_eq!(at(Some(&other), false, 500, true), Verdict::GoOn, "as the listener wants it");
    }

    fn engine() -> (Engine, Sender<PlayerCommand>) {
        // Nothing here is to be heard.
        std::env::set_var("RUSTIFY_FIXTURE", std::env::temp_dir());
        crate::blends::engine()
    }

    /// Runs the engine as its loop does until it has something to play or `done`.
    fn until(engine: &mut Engine, done: impl Fn(&Engine) -> bool) {
        let start = Instant::now();
        while engine.pending.is_none() && !done(engine) {
            assert!(start.elapsed() < Duration::from_secs(20), "it never happened");
            if engine.look_for_output().is_some() {
                std::thread::sleep(Duration::from_millis(10))
            }
        }
    }

    #[test]
    fn a_device_that_comes_back_brings_the_music_with_it() {
        let (mut engine, _tx) = engine();
        pretend::plug("Earbuds", false);
        engine.output = Some("Earbuds".into());
        engine.outputs.sink = AudioOutput::sink_for(Some("Earbuds"));
        engine.begin_track(crate::blends::track("a"));
        engine.state.playing = true;
        engine.state.audio_loading = false;
        pretend::unplug("Earbuds");
        engine.reopen_output(42_000);
        assert!(engine.state.is_on() && !engine.state.is_playing(), "it may be back at once");
        until(&mut engine, |e| e.state.gone.is_some());
        assert_eq!(engine.state.gone.as_deref(), Some(&Gone { name: "Earbuds".into(), position_ms: 42_000 }));
        assert!(engine.pending.is_none() && engine.state.paused && !engine.state.is_on());
        pretend::plug("Earbuds", false);
        until(&mut engine, |_| false);
        assert_eq!(engine.pending.take().unwrap().title, "a");
        assert_eq!(engine.pending_seek, Some(40_500));
        assert!(engine.state.gone.is_none() && engine.outputs.away.is_none());

        // Whoever paused in between wants no music, whatever comes back.
        engine.state.playing = true;
        pretend::unplug("Earbuds");
        engine.reopen_output(50_000);
        assert!(engine.while_away(&PlayerCommand::TogglePause));
        pretend::plug("Earbuds", false);
        assert!(engine.look_for_output().is_none() && engine.pending.is_none() && engine.state.paused);

        // The same for somebody who goes on elsewhere, or falls asleep, once the music has stopped.
        engine.state.playing = true;
        pretend::unplug("Earbuds");
        engine.reopen_output(50_000);
        until(&mut engine, |e| e.state.gone.is_some());
        assert!(!engine.while_away(&PlayerCommand::SetPaused(true)));
        pretend::plug("Earbuds", false);
        assert!(engine.look_for_output().is_none() && engine.pending.is_none());
        assert!(engine.state.gone.is_some(), "it is still told where the music stopped");
        pretend::unplug("Earbuds")
    }

    #[test]
    fn a_song_that_was_loading_stops_with_its_device() {
        let (mut engine, _tx) = engine();
        let output = |engine: &Engine| AudioOutput::play_owned(vec![0.; 44_100], 44_100, 1, Some("Plugs"), engine.eq.clone(), 1., "loading");
        pretend::plug("Plugs", false);
        engine.output = Some("Plugs".into());
        engine.outputs.sink = AudioOutput::sink_for(Some("Plugs"));
        for heard in [true, false] {
            engine.begin_track(crate::blends::track("a"));
            (engine.state.playing, engine.state.audio_loading) = (heard, false);
            // Two are skipped, and only the first of them was heard.
            engine.begin_track(crate::blends::track("b"));
            engine.begin_track(crate::blends::track("c"));
            pretend::unplug("Plugs");
            let player = output(&engine).unwrap();
            assert_eq!(engine.left_while_loading(&player), heard);
            assert!(!engine.left_while_loading(&player), "asked for only once");
            pretend::plug("Plugs", false)
        }
        engine.begin_track(crate::blends::track("a"));
        (engine.state.playing, engine.state.audio_loading) = (true, false);
        engine.begin_track(crate::blends::track("b"));
        pretend::unplug("Plugs");
        engine.start_output(output(&engine), 200_000, 2, Default::default());
        assert!(engine.player.is_none() && !engine.state.playing);
        until(&mut engine, |e| e.state.gone.is_some());
        assert_eq!(engine.state.gone.as_deref(), Some(&Gone { name: "Plugs".into(), position_ms: 0 }))
    }

    #[test]
    fn every_device_has_its_own_volume() {
        let (mut engine, _tx) = engine();
        let silence = || DecodedAudio { samples: vec![0.; 44_100], sample_rate: 44_100, channels: 1 };
        let mut on = |engine: &mut Engine, id: &str| {
            pretend::plug(id, false);
            let audio = silence();
            let player = AudioOutput::play_owned(audio.samples, audio.sample_rate, audio.channels, Some(id), engine.eq.clone(), engine.state.volume, "volumes").unwrap();
            engine.meet_output(&player);
            let heard = if engine.state.volume > 0. { 10f32.powf(2.5 * (engine.state.volume - 1.)) } else { 0. };
            assert!((player.volume() - heard).abs() < 1e-6);
            engine.player = Some(player);
            engine.state.volume
        };
        engine.set_volume(0.9);
        engine.set_volumes([("Desk".to_string(), 0.3)].into());
        assert_eq!(on(&mut engine, "Over ears"), 0.9);
        assert_eq!(on(&mut engine, "Desk"), 0.3);
        engine.set_volume(0.25);
        assert_eq!(on(&mut engine, "Over ears"), 0.9);
        assert_eq!(on(&mut engine, "Desk"), 0.25);
        assert_eq!(on(&mut engine, "Over ears"), 0.9);
        engine.outputs.fell = true;
        assert_eq!(on(&mut engine, "Kitchen"), UNHEARD, "nobody has heard this one before");
        // Set while nothing plays it is for what comes next.
        engine.player = None;
        engine.set_volume(0.6);
        assert_eq!(on(&mut engine, "Desk"), 0.6);
        assert_eq!(engine.state.volumes.get("Kitchen"), Some(&UNHEARD));
        assert_eq!(engine.state.sink.as_deref(), Some("Desk"));
        // A speaker in the network has its own, and a preview is heard here as before.
        engine.output = Some("Desk".into());
        engine.apply_meta_command(PlayerCommand::SetOutput(Some(AWAY.into())));
        for _ in 0..2 {
            engine.set_volume(0.1);
            assert_eq!((engine.own_output(), engine.own_volume()), (Some("Desk"), 0.6));
            let audio = silence();
            let there = AudioOutput::play_owned(audio.samples, audio.sample_rate, audio.channels, Some(AWAY), engine.eq.clone(), 0.1, "volumes").unwrap();
            engine.meet_output(&there);
            engine.player = Some(there)
        }
        assert_eq!((engine.state.volume, engine.state.volumes.get("Desk")), (0.1, Some(&0.6)));
        assert_eq!(engine.state.sink.as_deref(), Some("Desk"), "the one here is still that one");
        engine.set_volume(0.6);
        engine.apply_meta_command(PlayerCommand::SetOutput(Some("Desk".into())));
        assert!(engine.state.sink.is_none());
        assert_eq!(on(&mut engine, "Desk"), 0.6);
        for id in ["Over ears", "Desk", "Kitchen"] {
            pretend::unplug(id)
        }
    }
}
