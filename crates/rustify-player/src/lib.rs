//! Self-contained background player service: context/queue/shuffle/repeat state,
//! audio fetching/caching/decoding and output. UI layers only send commands and
//! read immutable snapshots.

mod ab_repeat;
mod away;
mod fresh;
mod guests;
mod level;
mod loader;
mod longer;
mod make_room;
mod marks;
mod on_beat;
mod outputs;
mod past;
mod rest;
mod watch;
mod preview;
mod quiet;
mod taste;
mod rules;
mod paces;
mod transpose;
mod why;
pub use ab_repeat::{AbRepeat, AbRepeatAction, MIN_AB_GAP_MS};
pub use away::{is_away, AWAY, CLOCK, ONLY_FILES};
pub use fresh::{Freshness, Heard};
pub use guests::{Guest, GuestState};
pub use longer::{FoundPlaces, Length, Longer};
pub use rustify_audio::{Leap, Places, LONGEST_MS};
pub use marks::{Mark, Marks};
pub use on_beat::{Joining, LONGEST_WAIT};
pub use make_room::{Room, ASIDE};
pub use outputs::Gone;
pub use past::{Jump, Past};
pub use quiet::SkipQuiet;
pub use rest::{Again, GoOn, MOST_BACK};
pub use taste::TASTE_END;
pub use rules::{Kinds, Rules};
pub use paces::{Paces, TempoUnit, SONG_PACE};
pub use transpose::{Transpose, MAX_TRANSPOSE};
pub use why::{Passed, Why, Whys};

use loader::{Load, Loaded, Loader};
use rustify_audio::{DecodedAudio, Player as AudioOutput};
pub use rustify_audio::{EQ_BANDS, EQ_FREQUENCIES, EQ_MAX_DB};
pub use rustify_audio::{outline, system_volume, StreamDecoder};
#[cfg(feature = "lab")]
pub use rustify_audio::{others::pretend as pretend_others, outputs::pretend};
pub use rustify_audio::{Others, Program};
pub use rustify_audio::{Blend, Curve, CurvePoint, EqBlend, FilterBlend, VolumeBlend};
pub use rustify_audio::{eq::{EqConfig, EqEffect, EqShared, BASIC, PRO_FREQ}, exclusive_id, Bands, Correction, Crossfeed, Exclusive, Listen, Live, Pcm, Refusal, Scope, Source, Spectrum, Tones, Unusable, BANDS, EXCLUSIVE, TONES};
use rustify_core::catalog::{self, Track};
pub use rustify_core::VolumeLevel;
use rustify_core::{loudness::Levels, ApiClient, AudioCache, AuthSession, Loudness, SongLoudness, SpClient, SpotifyError};

/// How many consecutive license-restricted tracks auto-advance may skip before
/// stopping with the last error.
const MAX_AUTO_SKIPS: u8 = 8;
/// How long a track may take to deliver enough audio to start before it is
/// reported as unplayable and skipped when the player chose it.
const TRACK_LOAD_TIMEOUT: Duration = Duration::from_secs(10);

/// How long before a blend the next song is fetched, and how long before its decoder starts.
const BLEND_FETCH_MS: u64 = 20_000;
const BLEND_OPEN_MS: u64 = 8_000;

/// What mixers show next to the volume of the stream.
fn stream_title(track: &Track) -> String {
    match track.artist_names.as_str() {
        "" => track.title.clone(),
        artists => format!("{artists} - {}", track.title),
    }
}

fn license_restricted(err: &SpotifyError) -> bool {
    matches!(err, SpotifyError::Status { status, .. } if *status == 403)
}

fn load_timed_out(err: &SpotifyError) -> bool {
    matches!(err, SpotifyError::Io(e) if e.kind() == std::io::ErrorKind::TimedOut)
}

/// Whether a stored file is another song than `track`. Earlier versions kept what Spotify
/// offered for a song that is gone without looking at it, and the length tells them apart.
fn is_other_song(track: &Track, audio: &StreamDecoder) -> bool {
    let (wanted, stored) = (track.duration_ms, audio.duration_ms());
    !track.playable && wanted > 0 && stored > 0 && wanted.abs_diff(stored) > 5_000
}

fn relinked_uris() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, String>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn known_relink(uri: &str) -> Option<String> {
    relinked_uris().lock().ok()?.get(uri).cloned()
}

async fn resolve_track_uri(sp: &SpClient, uri: &str) -> String {
    if !uri.starts_with("spotify:track:") {
        return uri.to_string();
    }
    if let Some(resolved) = known_relink(uri) {
        return resolved;
    }
    // Without an answer nothing is kept, so the next try asks again.
    let Ok(resolved) = sp.resolved_track_uri(uri).await else { return uri.to_string() };
    if let Ok(mut guard) = relinked_uris().lock() {
        // A track that needs no relink stays without one for this run.
        guard.insert(uri.to_string(), resolved.clone().unwrap_or_else(|| uri.to_string()));
        if let Some(resolved) = &resolved {
            guard.insert(resolved.clone(), resolved.clone());
        }
    }
    resolved.unwrap_or_else(|| uri.to_string())
}
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    Context,
    Track,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpcomingSource {
    /// Index in the user queue (`play next` / `add to queue`).
    UserQueue(usize),
    /// Index in the active playback context.
    Context(usize),
    /// Index in the songs that are slipped in between those of the context.
    Guest(usize),
    /// Index in the songs that wait for the end of the context.
    After(usize),
    /// Index in the autoplay continuation appended after the context.
    Autoplay(usize),
}

/// How many songs [`PlayerState::upcoming`] has room for. Those that wait for the end of the context have as much
/// room again, so that they are seen behind a long one.
const SHOWN: usize = 64;

#[derive(Clone, Debug)]
pub struct UpcomingItem {
    pub source: UpcomingSource,
    pub track: Track,
}

#[derive(Clone)]
pub struct PlayerState {
    pub now_playing: Option<Track>,
    pub context_uri: String,
    pub context_label: String,
    pub context_len: usize,
    pub context_revision: u64,
    pub context_index: usize,
    /// The song of the context that plays or was the last one. What comes out of the queue is another one, and
    /// after the end of the context there is none.
    pub context_song: String,
    pub shuffle: bool,
    /// Shuffle with songs in between that fit the list.
    pub smart_shuffle: bool,
    pub guests: GuestState,
    pub repeat: RepeatMode,
    pub auto_advance: bool,
    /// Similar songs go on after the last one of the context.
    pub autoplay: bool,
    pub audio_loading: bool,
    pub playing: bool,
    pub paused: bool,
    /// Two songs sound, one going over into the other.
    pub mixing: bool,
    /// Once the bar shows B, A is still audible and its transition is editable.
    pub mixing_from: Option<(String, Blend)>,
    /// Progress of a temporary editor audition, independent of the queue and seek bar.
    pub mix_preview: Option<f32>,
    /// How far the clip is that plays next to the queue, from 0 to 1.
    pub clip: Option<f32>,
    /// Where a song is that is only tasted while the one that plays waits, and how long it is, in ms.
    pub taste: Option<(u64, u64)>,
    /// What plays stands still, though it still counts as playing, while something else is listened to.
    pub held: bool,
    pub position_ms: u64,
    /// Changes on every track start, even for two occurrences of the same URI.
    pub playback_generation: u64,
    /// Changes on a confirmed transport discontinuity, including short seeks and loops.
    pub seek_serial: u64,
    /// Number of clock-rate changes in published snapshots. A consumer that misses
    /// multiple changes cannot infer a seek from elapsed time alone.
    pub clock_serial: u64,
    pub ab_repeat: AbRepeat,
    /// The current output supports the existing seek path.
    pub ab_repeat_available: bool,
    /// The song that plays is made longer or shorter than it is.
    pub longer: Option<Longer>,
    pub duration_ms: u64,
    pub volume: f32,
    /// The volume of every output that was in use, by its id.
    pub volumes: Arc<HashMap<String, f32>>,
    /// The id of the device here that the music plays on, which the system may have chosen. None after another
    /// output was picked, until something plays there.
    pub sink: Option<Arc<str>>,
    /// The output that went away, for which the music has stopped.
    pub gone: Option<Arc<Gone>>,
    /// How fast podcasts are played.
    pub pace: f32,
    /// How many times as fast as it was recorded the song is played.
    pub song_pace: f32,
    /// A speaker in the network plays, and at no other speed than that of the song.
    pub away: bool,
    /// The silent parts of this song that are skipped, in ms.
    pub skips: Arc<Vec<(u32, u32)>>,
    /// Where this song ends for the listener, if that is before its last moment.
    pub ends_ms: Option<u64>,
    pub finished_serial: u64,
    /// Manual Next reached the end without a playable continuation.
    pub empty_next_serial: u64,
    pub error_serial: u64,
    pub error: Option<String>,
    /// A short message about a track that was skipped, such as after it took too long to load.
    pub notice_serial: u64,
    pub notice: Option<String>,
    pub format_label: String,
    /// Audio format number of the stream that is playing, when known.
    pub stream_format: Option<u32>,
    /// Sample rate in Hz of the stream that is playing, or 0 when unknown.
    pub sample_rate: u32,
    /// What the last track was played through. Empty before the first one.
    pub audio_backend: &'static str,
    /// Whether the output is ours alone, `None` where that was not asked for.
    pub exclusive: Option<Exclusive>,
    /// The voice is to be turned down, but the song is the same on both sides.
    pub one_sided: bool,
    /// What is in the file that is playing.
    pub source: Option<Source>,
    /// By how many dB the song is louder than its file, while all songs are played at the same loudness.
    pub level: Option<f32>,
    pub dj_level: f32,
    pub upcoming: Arc<Vec<UpcomingItem>>,
    /// How many songs before the end of the context `upcoming` has no room for.
    pub upcoming_more: usize,
    /// How many songs of the context are still to come that the rules of the listener leave out.
    pub upcoming_left_out: usize,
    /// How long everything lasts that comes after this song, in ms. `None` where there is no end, or where
    /// the length of a song is not known.
    pub upcoming_ms: Option<u64>,
    /// Earlier queues that can be brought back, the newest first, and how many times one was replaced.
    pub past: Arc<Vec<Arc<Past>>>,
    pub past_serial: u64,
    /// The last long jump in this song.
    pub jumped: Option<Jump>,
    /// What is heard once more since the music went on after a long pause.
    pub again: Option<Again>,
    /// The song that comes in at the next bar of this one.
    pub joining: Option<Joining>,
    /// The program that the music makes room for.
    pub room: Option<Arc<Room>>,
    /// What was done without having been asked for, the newest last.
    pub whys: Whys,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            now_playing: None,
            context_uri: String::new(),
            context_label: String::new(),
            context_len: 0,
            context_revision: 0,
            context_index: 0,
            context_song: String::new(),
            shuffle: false,
            smart_shuffle: false,
            guests: Default::default(),
            repeat: RepeatMode::Off,
            auto_advance: true,
            autoplay: true,
            audio_loading: false,
            playing: false,
            paused: false,
            mixing: false,
            mixing_from: None,
            mix_preview: None,
            clip: None,
            taste: None,
            held: false,
            position_ms: 0,
            playback_generation: 0,
            seek_serial: 0,
            clock_serial: 0,
            ab_repeat: AbRepeat::Off,
            ab_repeat_available: false,
            longer: None,
            duration_ms: 0,
            pace: 1.,
            song_pace: 1.,
            away: false,
            skips: Default::default(),
            ends_ms: None,
            volume: 0.8,
            volumes: Default::default(),
            sink: None,
            gone: None,
            finished_serial: 0,
            empty_next_serial: 0,
            error_serial: 0,
            error: None,
            notice_serial: 0,
            notice: None,
            format_label: String::new(),
            stream_format: None,
            sample_rate: 0,
            audio_backend: "",
            exclusive: None,
            one_sided: false,
            source: None,
            level: None,
            dj_level: 0.,
            upcoming: Arc::new(Vec::new()),
            upcoming_more: 0,
            upcoming_left_out: 0,
            upcoming_ms: None,
            past: Default::default(),
            past_serial: 0,
            jumped: None,
            again: None,
            joining: None,
            room: None,
            whys: Default::default(),
        }
    }
}

impl PlayerState {
    /// How fast what plays now goes on.
    pub fn speed(&self) -> f32 {
        match &self.now_playing {
            _ if self.away => 1.,
            Some(t) if is_speech(t) => self.pace,
            _ => self.song_pace,
        }
    }
    pub fn is_playing(&self) -> bool {
        self.playing && !self.paused && self.now_playing.is_some()
    }
    /// Whether it plays, or will as soon as the song is there. This is what a button for play and pause
    /// shows, which would tell of a stop between two songs otherwise. The clocks go by [`Self::is_playing`].
    pub fn is_on(&self) -> bool {
        (self.playing || self.audio_loading) && !self.paused && self.now_playing.is_some()
    }

    fn ab_output_available(&self, duration_ms: u64) -> bool {
        duration_ms >= MIN_AB_GAP_MS && self.now_playing.as_ref().is_some_and(|t| t.narration.is_none())
    }

    pub fn is_context_active(&self, uri: &str) -> bool {
        self.context_uri == uri && self.now_playing.is_some()
    }
}

/// Commands accepted by the player service.
pub enum PlayerCommand {
    PlayContext {
        label: String,
        uri: String,
        tracks: Vec<Track>,
        start: usize,
    },
    PlayTrack(Track),
    /// Plays this song now, also one that is blocked. The list goes on after it.
    PlayOnce(Track),
    /// Plays an earlier queue on, by the id of its [`Past`]. `undo` takes back that it was replaced.
    BringBack { id: u64, undo: bool },
    /// Where the song that is paused goes on after a long pause.
    GoOnFrom(GoOn),
    /// Whom to tell when there begins and ends something to hear.
    Watch(Option<Box<dyn FnMut(bool) + Send>>),
    /// The beats of what plays and of what may come next. A song that is asked for waits for the next bar, if there
    /// are any.
    SetGrids(Vec<(String, Arc<rustify_core::mix::Grid>)>),
    /// Makes the pause that is on a long one.
    #[cfg(feature = "lab")]
    RestLong,
    Prefetch(String),
    TogglePause,
    SetPaused(bool),
    /// Loads the current track again for the streaming quality selected now.
    ReloadAudio,
    Transfer {
        label: String,
        uri: String,
        tracks: Vec<Track>,
        index: usize,
        position_ms: u64,
        paused: bool,
    },
    Next,
    Previous,
    SeekMs(u64),
    SetAbRepeat { generation: u64, action: AbRepeatAction },
    /// Looks for the places of a song that sound alike. `beats` are its beats, if they are known.
    FindPlaces { uri: String, beats: Vec<(u32, bool)>, found: FoundPlaces },
    /// Makes the song that plays longer or shorter with the places that were found, or gives it back its length.
    SetLength { generation: u64, places: Arc<Places>, length: Option<Length>, without: Vec<Leap> },
    /// Goes to a little before that jump, and takes it.
    HearLeap { generation: u64, leap: Leap },
    SetVolume(f32),
    /// The volumes of the last session. Sent after `SetVolume`, which counts for the next output otherwise.
    SetVolumes(HashMap<String, f32>),
    /// Whether the music goes on with another output when its own goes away.
    GoOnElsewhere(bool),
    /// Whether the music makes room for other programs, and those next to which it stays loud, by their keys.
    MakeRoom { on: bool, loud: Vec<String> },
    SetEqualizer {
        enabled: bool,
        gains: [f32; EQ_BANDS],
    },
    /// Plays all songs equally loud, or as they are.
    Normalize(Option<VolumeLevel>),
    /// Plays songs in other keys from here on.
    SetTranspose(Transpose),
    /// How loud the voice of songs is, from 0, gone, to 1, as it was recorded.
    SetVoice(f32),
    /// Plays songs at other tempos from here on.
    SetPaces(Paces),
    ToggleShuffle,
    SetShuffle(bool),
    /// How songs that were heard lately are treated. `anew` orders what is still to come again.
    SetFreshness { to: Freshness, anew: bool },
    CycleRepeat,
    SetRepeat(RepeatMode),
    SetAutoAdvance(bool),
    /// Whether similar songs go on after the last one of the context.
    SetAutoplay(bool),
    /// How the songs of a context go over into each other, by the uris of the outgoing and the
    /// incoming one. An empty map turns it off.
    SetMix { context_uri: String, blends: HashMap<(String, String), Blend> },
    PreviewMix { songs: [(String, u64); 2], blend: Blend },
    /// Update an audible pair in place. Discard restores the saved blend without
    /// starting another audition.
    EditMix {
        context_uri: String,
        songs: [(String, u64); 2],
        blend: Option<Blend>,
        audition: bool,
    },
    StopMixPreview,
    /// Silence a preview while a control is being dragged; release is played later.
    HoldMixPreview,
    /// Plays a short MP3 file of the song `uri` over and over, next to the queue, which it leaves alone.
    PlayClip { uri: String, data: Arc<Vec<u8>>, muted: bool },
    MuteClip(bool),
    StopClip,
    /// Lets a song be heard from a place between 0 and 1, instead of the one that plays, which waits until
    /// `EndTaste`. `data` is a sound file, for a song that is not on the disk.
    Taste { uri: String, data: Option<Arc<Vec<u8>>>, at: f32 },
    /// The song is not to be heard any more, but another one may follow.
    Swallow,
    EndTaste,
    SetBlockedArtists(Vec<String>),
    /// Which songs are passed over where the listener did not pick them.
    SetRules(Rules),
    SetOutput(Option<String>),
    /// Forgets the songs that the listener added to play next, or those that wait for the end of the context.
    ClearQueue { after: bool },
    /// Brings back what the last `ClearQueue` took away, as long as the same context plays.
    UndoClear,
    PlayNext(Track),
    AddToQueue(Track),
    /// Adds songs that play once the context is over, before similar ones and before it starts again.
    PlayAfter(Vec<Track>),
    /// Plays the item at this index of the published `upcoming` snapshot.
    PlayUpcoming(usize),
    /// Moves a track within the user queue, context order or autoplay tail.
    MoveUpcoming { from: usize, to: usize },
    /// Asks for the song that plays and all that come after it, also those that the snapshot has no room for.
    WholeQueue(Sender<Vec<Track>>),
    /// Puts tracks in front of the item at this index of the `upcoming` snapshot.
    InsertUpcoming { at: usize, tracks: Vec<Track> },
    Guests(Guest),
    /// Removes an item of the user queue at this index of the published `upcoming` snapshot.
    RemoveUpcoming(usize),
    AppendDj { revision: u64, tracks: Vec<Track> },
    SkipDjSpeech(bool),
    /// How fast podcasts are played.
    SetPace(f32),
    /// How fast songs are played. They are not mixed at another speed than their own.
    /// Where songs begin and end for the listener.
    SetMarks(Marks),
    /// Which silent parts of songs are skipped.
    SkipQuiet(SkipQuiet),
    Stop,
    /// Replaces the context/volume without starting playback (used for restore).
    Restore {
        label: String,
        uri: String,
        tracks: Vec<Track>,
        index: usize,
        position_ms: u64,
        volume: f32,
    },
}

/// Whether this is an episode, which can be played faster.
pub fn is_speech(t: &Track) -> bool {
    t.uri.starts_with("spotify:episode:")
}

#[derive(Default)]
struct PlaybackNotifier {
    callback: OnceLock<Box<dyn Fn() + Send + Sync>>,
    queued: AtomicBool,
}
impl PlaybackNotifier {
    fn notify(&self) {
        if let Some(wake) = self.callback.get() {
            if !self.queued.swap(true, Ordering::AcqRel) { wake() }
        }
    }

    fn acknowledge(&self) {
        self.queued.store(false, Ordering::Release);
    }
}
type PlaybackWake = Arc<PlaybackNotifier>;

/// A handle to the background player service.
#[derive(Clone)]
pub struct Player {
    eq: Arc<EqShared>,
    tx: Sender<PlayerCommand>,
    shared: Arc<Mutex<Arc<PlayerState>>>,
    playback_wake: PlaybackWake,
}

impl Player {
    pub fn outputs() -> Vec<(String, String)> {
        AudioOutput::outputs()
    }
    pub fn spawn(session: AuthSession) -> Self {
        Self::spawn_with(session, AudioCache::default_dir())
    }

    pub fn spawn_with(session: AuthSession, cache: AudioCache) -> Self {
        let (tx, rx) = mpsc::channel::<PlayerCommand>();
        let shared = Arc::new(Mutex::new(Arc::new(PlayerState::default())));
        let shared2 = shared.clone();
        let eq = Arc::new(EqShared::new());
        let output_eq = eq.clone();
        let playback_wake = PlaybackWake::default();
        let engine_wake = playback_wake.clone();
        let account = session.username().unwrap_or_default();
        std::thread::spawn(move || {
            rustify_core::spclient::restore_format_access(cache.dir(), &account);
            let loader = match Loader::new(ApiClient::from_session(&session), cache.clone()) {
                Ok(loader) => loader,
                Err(e) => {
                    eprintln!("player runtime: {e}");
                    return;
                }
            };
            let sp = loader.sp.clone();
            loader.spawn(async move { sp.warm_up().await });
            let mut engine = Engine::new(shared2, rx, loader, cache, output_eq);
            engine.playback_wake = engine_wake;
            engine.run();
        });
        Self { tx, shared, eq, playback_wake }
    }

    /// Wake the event loop on transport changes, not on normal playback ticks.
    /// The callback runs on the player thread, after the new snapshot is available.
    pub fn on_playback_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.playback_wake.callback.set(Box::new(wake));
    }

    /// The event-loop handler acknowledges before reading the newest snapshot.
    /// Changes racing with that read can therefore wake it again.
    pub fn acknowledge_playback_change(&self) {
        self.playback_wake.acknowledge();
    }

    /// Cheap snapshot of the full player state.
    pub fn snapshot(&self) -> Arc<PlayerState> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn send(&self, cmd: PlayerCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn play_context(&self, label: String, uri: String, tracks: Vec<Track>, start: usize) {
        self.send(PlayerCommand::PlayContext {
            label,
            uri,
            tracks,
            start,
        });
    }

    pub fn play_track(&self, track: Track) {
        self.send(PlayerCommand::PlayTrack(track));
    }

    pub fn prefetch(&self, uri: &str) {
        if !uri.is_empty() {
            self.send(PlayerCommand::Prefetch(uri.to_string()));
        }
    }

    pub fn toggle_pause(&self) {
        self.send(PlayerCommand::TogglePause);
    }

    pub fn next(&self) {
        self.send(PlayerCommand::Next);
    }

    pub fn previous(&self) {
        self.send(PlayerCommand::Previous);
    }

    pub fn seek_ms(&self, ms: u64) {
        self.send(PlayerCommand::SeekMs(ms));
    }

    pub fn set_volume(&self, volume: f32) {
        self.send(PlayerCommand::SetVolume(volume));
    }

    pub fn reload_audio(&self) {
        self.send(PlayerCommand::ReloadAudio);
    }

    pub fn set_equalizer(&self, enabled: bool, gains: [f32; EQ_BANDS]) {
        self.eq.set(enabled, &gains);
    }

    /// Plays all songs equally loud, or as they are.
    pub fn normalize(&self, level: Option<VolumeLevel>) {
        self.send(PlayerCommand::Normalize(level));
    }

    pub fn set_transpose(&self, transpose: Transpose) {
        self.send(PlayerCommand::SetTranspose(transpose));
    }

    pub fn set_paces(&self, paces: Paces) {
        self.send(PlayerCommand::SetPaces(paces));
    }

    pub fn equalizer(&self) -> &EqShared {
        &self.eq
    }

    pub fn toggle_shuffle(&self) {
        self.send(PlayerCommand::ToggleShuffle);
    }

    pub fn set_shuffle(&self, on: bool) {
        self.send(PlayerCommand::SetShuffle(on));
    }

    pub fn cycle_repeat(&self) {
        self.send(PlayerCommand::CycleRepeat);
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        self.send(PlayerCommand::SetRepeat(mode));
    }

    pub fn set_auto_advance(&self, on: bool) {
        self.send(PlayerCommand::SetAutoAdvance(on));
    }

    pub fn set_autoplay(&self, on: bool) {
        self.send(PlayerCommand::SetAutoplay(on));
    }

    pub fn set_blocked_artists(&self, artists: Vec<String>) {
        self.send(PlayerCommand::SetBlockedArtists(artists));
    }

    pub fn play_next(&self, track: Track) {
        self.send(PlayerCommand::PlayNext(track));
    }

    pub fn add_to_queue(&self, track: Track) {
        self.send(PlayerCommand::AddToQueue(track));
    }

    pub fn play_upcoming(&self, index: usize) {
        self.send(PlayerCommand::PlayUpcoming(index));
    }

    pub fn move_upcoming(&self, from: usize, to: usize) {
        self.send(PlayerCommand::MoveUpcoming { from, to });
    }

    pub fn insert_upcoming(&self, at: usize, tracks: Vec<Track>) {
        self.send(PlayerCommand::InsertUpcoming { at, tracks });
    }

    pub fn remove_upcoming(&self, index: usize) {
        self.send(PlayerCommand::RemoveUpcoming(index));
    }

    pub fn stop(&self) {
        self.send(PlayerCommand::Stop);
    }
}

/// Pure queue/context state machine, independent of audio I/O.
pub struct QueueModel {
    /// Shared with earlier queues, which may be the same list.
    pub context_tracks: Arc<Vec<Track>>,
    pub context_label: String,
    pub context_uri: String,
    pub context_index: usize,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    shuffle_order: Vec<usize>,
    shuffle_pos: usize,
    freshness: Freshness,
    pub up_next: Vec<Track>,
    /// What plays once the context is over.
    after: Vec<Track>,
    /// The song that was taken out of one of these two lists last, until the context goes on.
    aside: Option<Track>,
    /// What was cleared last, and whether it came out of `after`.
    cleared: Option<(bool, Vec<Track>)>,
    pub auto_advance: bool,
    autoplay_tracks: Vec<Track>,
    autoplay_next: usize,
    autoplay_current: Option<usize>,
    seen_uris: HashSet<String>,
    before_dj: Option<(bool, RepeatMode, bool)>,
    revision: u64,
    skip_dj_speech: bool,
    blocked_artists: HashSet<String>,
    rules: Rules,
    /// The songs of the context that those leave out.
    left_out: HashSet<String>,
    guests: guests::Guests,
    pub smart: bool,
    /// Songs that the continuation passes over, and the list that does so as well.
    passed_over: Arc<HashSet<String>>,
    tuned: Option<String>,
    /// Songs Spotify said cannot be played, and that indeed could not.
    broken: HashSet<String>,
    mix_context: String,
    blends: HashMap<(String, String), Blend>,
    /// What it did on its own since that was told.
    whys: Vec<Why>,
    marks: Marks,
    paces: Arc<Paces>,
}

impl Default for QueueModel {
    fn default() -> Self {
        Self {
            context_tracks: Default::default(),
            context_label: String::new(),
            context_uri: String::new(),
            context_index: 0,
            shuffle: false,
            repeat: RepeatMode::Off,
            shuffle_order: Vec::new(),
            shuffle_pos: 0,
            freshness: Freshness::default(),
            up_next: Vec::new(),
            after: Vec::new(),
            aside: None,
            cleared: None,
            auto_advance: true,
            autoplay_tracks: Vec::new(),
            autoplay_next: 0,
            autoplay_current: None,
            seen_uris: HashSet::new(),
            before_dj: None,
            revision: 0,
            skip_dj_speech: false,
            blocked_artists: HashSet::new(),
            rules: Rules::default(),
            left_out: HashSet::new(),
            guests: Default::default(),
            smart: false,
            passed_over: Default::default(),
            tuned: None,
            broken: HashSet::new(),
            mix_context: String::new(),
            blends: HashMap::new(),
            whys: Vec::new(),
            marks: Marks::default(),
            paces: Default::default(),
        }
    }
}

fn time_seed(extra: usize) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    nanos ^ ((extra as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ 0xA5A5_5A5A_1234_5678
}

/// The time in seconds since 1970.
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl QueueModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_blocked_artists(&mut self, artists: Vec<String>) {
        self.blocked_artists = artists.into_iter().collect();
    }

    fn is_blocked(&self, track: &Track) -> bool {
        self.broken.contains(&track.uri) || track
            .artists
            .iter()
            .any(|a| !a.uri.is_empty() && self.blocked_artists.contains(&a.uri))
    }

    pub fn set_rules(&mut self, rules: Rules) {
        self.rules = rules;
        self.leave_out();
        // What was played stays, so that one can go back to it.
        let similar = self.autoplay_tracks.split_off(self.autoplay_next.min(self.autoplay_tracks.len()));
        self.autoplay_tracks.extend(similar.into_iter().filter(|t| !self.rules.leave(t)))
    }

    /// Whether a song of the context can have its turn.
    fn has_turn(&self, t: &Track) -> bool {
        t.is_playable() && !self.is_blocked(t) && !self.left_out.contains(&t.uri)
    }

    pub fn set_context(&mut self, label: String, uri: String, tracks: Vec<Track>, start: usize) {
        if tracks.is_empty() {
            return;
        }
        let len = tracks.len();
        let mut start = start.min(len - 1);
        if uri == rustify_core::dj::URI {
            if self.skip_dj_speech {
                start = (start..len).find(|i| tracks[*i].narration.is_none()).unwrap_or(start);
            }
            self.before_dj.get_or_insert((self.shuffle, self.repeat, self.auto_advance));
            self.shuffle = false;
            self.repeat = RepeatMode::Off;
            self.auto_advance = true;
        } else if let Some((shuffle, repeat, advance)) = self.before_dj.take() {
            self.shuffle = shuffle;
            self.repeat = repeat;
            self.auto_advance = advance;
        }
        self.revision = self.revision.wrapping_add(1);
        // Mostly it is another song of the list that plays.
        let same = |(a, b): (&Track, &Track)| a.uri == b.uri && a.playable == b.playable && a.title == b.title;
        if self.context_tracks.len() != len || !self.context_tracks.iter().zip(&tracks).all(same) {
            self.context_tracks = Arc::new(tracks);
        }
        self.context_label = label;
        self.context_uri = uri;
        self.context_index = start;
        self.up_next.clear();
        self.after.clear();
        self.aside = None;
        self.cleared = None;
        self.autoplay_tracks.clear();
        self.autoplay_next = 0;
        self.autoplay_current = None;
        self.seen_uris.clear();
        self.broken.clear();
        for t in self.context_tracks.iter() {
            if !t.uri.is_empty() {
                self.seen_uris.insert(t.uri.clone());
            }
        }
        self.leave_out();
        self.guests.begin();
        self.reset_shuffle(start);
    }

    pub fn set_single(&mut self, track: Track) {
        self.set_context(track.title.clone(), String::new(), vec![track], 0);
    }

    fn append_dj(&mut self, revision: u64, tracks: Vec<Track>) {
        if self.context_uri != rustify_core::dj::URI || self.revision != revision {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        // Keep a short rewind history without retaining hours of narration.
        let drop_count = self.context_index.saturating_sub(32);
        let list = Arc::make_mut(&mut self.context_tracks);
        list.drain(..drop_count);
        self.context_index -= drop_count;
        list.extend(tracks);
    }

    /// Appends an autoplay continuation, skipping tracks already seen in this
    /// context/continuation. Returns the number of newly added tracks.
    pub fn append_autoplay(&mut self, tracks: Vec<Track>) -> usize {
        let mut added = 0;
        let new = tracks.into_iter().filter(|t| !t.uri.is_empty() && !self.is_blocked(t) && !self.rules.leave(t) && !self.seen_uris.contains(&t.uri)).collect();
        for t in self.freshness.leave_out(new, now_secs()) {
            if !self.seen_uris.insert(t.uri.clone()) {
                continue;
            }
            self.autoplay_tracks.push(t);
            added += 1;
        }
        added
    }

    /// Takes out the songs of the continuation that did not play yet.
    fn drop_autoplay(&mut self) {
        for t in self.autoplay_tracks.drain(self.autoplay_next.min(self.autoplay_tracks.len())..) {
            self.seen_uris.remove(&t.uri);
        }
    }

    fn reset_shuffle(&mut self, first: usize) {
        if self.shuffle && !self.context_tracks.is_empty() {
            let len = self.context_tracks.len();
            let first = first.min(len - 1);
            self.shuffle_order = vec![first];
            self.shuffle_order.extend(self.shuffled((0..len).filter(|i| *i != first).collect(), &[first]));
            self.shuffle_pos = 0;
            if self.freshness.puts_off(&self.context_tracks, now_secs()) {
                self.whys.push(Why::Later)
            }
        } else {
            self.shuffle_order.clear();
            self.shuffle_pos = 0;
        }
    }

    /// These places of the context in the order they are played in, after those `before`.
    fn shuffled(&self, places: Vec<usize>, before: &[usize]) -> Vec<usize> {
        let seed = time_seed(places.len());
        self.freshness.order(&self.context_tracks, places, before, now_secs(), seed)
    }

    /// What was heard, and what the listener wants of it. `anew` puts what is still to come in another order.
    pub fn set_freshness(&mut self, to: Freshness, anew: bool) {
        self.freshness = to;
        if anew {
            let similar = self.autoplay_tracks.split_off(self.autoplay_next.min(self.autoplay_tracks.len()));
            self.autoplay_tracks.extend(self.freshness.leave_out(similar, now_secs()))
        }
        if anew && self.shuffle && self.shuffle_order.len() == self.context_tracks.len() {
            let rest = self.shuffle_order.split_off((self.shuffle_pos + 1).min(self.shuffle_order.len()));
            let before = &self.shuffle_order[self.shuffle_order.len().saturating_sub(2)..];
            let rest = self.shuffled(rest, before);
            self.shuffle_order.extend(rest)
        }
    }

    pub fn current_track(&self) -> Option<Track> {
        if let Some(t) = self
            .autoplay_current
            .and_then(|i| self.autoplay_tracks.get(i))
        {
            return Some(t.clone());
        }
        self.context_tracks.get(self.context_index).cloned()
    }

    /// The song to play when the current one has to be loaded again: also one that is not of the context.
    fn playing_track(&self) -> Option<Track> {
        self.aside.clone().or_else(|| self.current_track())
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.smart &= on;
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        self.guests.leave();
        self.reset_shuffle(self.context_index);
    }

    pub fn toggle_shuffle(&mut self) {
        self.set_shuffle(!self.shuffle);
    }

    pub fn cycle_repeat(&mut self) -> RepeatMode {
        self.repeat = match self.repeat {
            RepeatMode::Off => RepeatMode::Context,
            RepeatMode::Context => RepeatMode::Track,
            RepeatMode::Track => RepeatMode::Off,
        };
        self.repeat
    }

    /// The next place of the context, as long as it is not over.
    fn next_in_round(&mut self) -> Option<usize> {
        let len = self.context_tracks.len();
        if self.shuffle {
            if self.shuffle_order.len() != len {
                self.reset_shuffle(self.context_index);
            }
            let n = (self.shuffle_pos + 1..self.shuffle_order.len()).find(|n| self.shuffle_order[*n] < len)?;
            self.shuffle_pos = n;
            Some(self.shuffle_order[n])
        } else {
            Some(self.context_index + 1).filter(|n| *n < len)
        }
    }

    /// The first place of a context that starts again.
    fn start_over(&mut self) -> Option<usize> {
        let len = self.context_tracks.len();
        if len == 0 || self.repeat != RepeatMode::Context {
            return None;
        }
        if !self.shuffle {
            return Some(0);
        }
        let now = self.context_index;
        self.shuffle_order = self.shuffled((0..len).collect(), &[now]);
        // The song that just ended does not play twice in a row.
        if self.shuffle_order[0] == now {
            self.shuffle_order.rotate_left(1)
        }
        self.shuffle_pos = 0;
        Some(self.shuffle_order[0])
    }

    /// Takes the next song out of a list of the listener: the one to play next, or the one for later.
    fn next_aside(&mut self, after: bool) -> Option<Track> {
        let mut list = std::mem::take(if after { &mut self.after } else { &mut self.up_next });
        let n = list.iter().position(|t| t.is_playable() && !self.is_blocked(t));
        for t in &list[..n.unwrap_or(list.len())] {
            if let Some(why) = self.why_not(t) {
                self.pass(why, t)
            }
        }
        let n = n?;
        let rest = list.split_off(n + 1);
        *(if after { &mut self.after } else { &mut self.up_next }) = rest;
        self.aside = list.pop();
        self.guests.now = false;
        self.aside.clone()
    }

    /// The next song of the context that can be played. `again` starts it over at its end if it repeats.
    fn next_of_context(&mut self, again: bool) -> Option<Track> {
        for _ in 0..self.context_tracks.len() {
            let mut next = self.next_in_round();
            if next.is_none() && again {
                next = self.start_over()
            }
            self.context_index = next?;
            let track = &self.context_tracks[self.context_index];
            if self.has_turn(track) && !(self.skip_dj_speech && track.narration.is_some()) {
                let track = track.clone();
                self.autoplay_current = None;
                self.aside = None;
                self.guests.turn();
                return Some(track);
            }
            self.pass_context()
        }
        None
    }

    /// Returns the next playable track, taking the user queue first.
    pub fn next_track(&mut self, _auto: bool) -> Option<Track> {
        let current = self.context_index;
        let next = self.next_aside(false).or_else(|| self.next_guest()).or_else(|| self.next_of_context(false));
        if let Some(track) = next.or_else(|| self.next_aside(true)).or_else(|| self.next_of_context(true)) {
            return Some(track);
        }
        // Previous starts from the last song that played, also after an end that cannot be played.
        self.context_index = current;
        if self.shuffle && self.shuffle_order.get(self.shuffle_pos) != Some(&current) {
            if let Some(place) = self.shuffle_order.iter().position(|i| *i == current) {
                self.shuffle_pos = place
            }
        }
        // Previous should start from the last song played, even after skipping an unavailable tail.
        self.context_index = current;
        if self.shuffle && self.shuffle_order.get(self.shuffle_pos) != Some(&current) {
            if let Some(pos) = self.shuffle_order.iter().position(|&i| i == current) {
                self.shuffle_pos = pos;
            }
        }
        while self.autoplay_next < self.autoplay_tracks.len() {
            let idx = self.autoplay_next;
            self.autoplay_next += 1;
            if let Some(track) = self.autoplay_tracks.get(idx).cloned() {
                if track.is_playable() && !self.is_blocked(&track) && !self.is_out(&track) {
                    if self.autoplay_current.is_none() {
                        self.whys.push(Why::Similar)
                    }
                    self.autoplay_current = Some(idx);
                    self.aside = None;
                    return Some(track);
                }
            }
        }
        None
    }

    /// What `next_track` is about to return. `None` also when that is up to chance, as when a
    /// shuffled context starts over.
    fn peek_next(&self) -> Option<&Track> {
        let plays = |t: &&Track| t.is_playable() && !self.is_blocked(t);
        if let Some(track) = self.up_next.iter().find(plays).or_else(|| self.guest_due()) {
            return Some(track);
        }
        let len = self.context_tracks.len();
        if self.shuffle && self.shuffle_order.len() != len {
            return None;
        }
        let song = |i: usize| {
            self.context_tracks.get(i).filter(|t| self.has_turn(t) && !(self.skip_dj_speech && t.narration.is_some()))
        };
        if let Some(track) = self.rest_of_round().find_map(song).or_else(|| self.after.iter().find(plays)) {
            return Some(track);
        }
        if self.repeat == RepeatMode::Context {
            if self.shuffle {
                return None;
            }
            if let Some(track) = (0..len.min(self.context_index + 1)).find_map(song) {
                return Some(track);
            }
        }
        self.autoplay_tracks.iter().skip(self.autoplay_next).find(|t| plays(t) && !self.is_out(t))
    }

    /// The song `current` is to be blended into, and how.
    fn next_blend(&self, current: &Track) -> Option<(&Track, Blend)> {
        if !self.auto_advance || self.repeat == RepeatMode::Track
            || self.blends.is_empty() || self.context_uri != self.mix_context {
            return None;
        }
        let next = self.peek_next().filter(|t| t.narration.is_none())?;
        let blend = self.blends.get(&(current.uri.clone(), next.uri.clone()))?;
        Some((next, self.marks.fit(*blend, &current.uri, &next.uri)))
    }

    /// Advances to a song that already plays. The queue may have changed since it was chosen.
    fn advance_to(&mut self, uri: &str) {
        if self.peek_next().is_some_and(|t| t.uri == uri) {
            self.next_track(true);
        } else if let Some(u) = self.upcoming(usize::MAX).iter().find(|u| u.track.uri == uri) {
            self.select(u.source);
        }
    }

    /// Returns the previous track (caller handles >3s restart behavior itself).
    pub fn previous_track(&mut self) -> Option<Track> {
        let len = self.context_tracks.len();
        if len == 0 {
            return None;
        }
        // Before a song that was put in between there is the one that it came after.
        if self.aside.take().is_some() {
            self.guests.since = self.guests.since.max(1);
            if let Some(t) = self.current_track().filter(|t| t.is_playable() && !self.is_blocked(t)) {
                return Some(t);
            }
        }
        if let Some(mut cur) = self.autoplay_current {
            while cur > 0 {
                cur -= 1;
                if let Some(t) = self.autoplay_tracks.get(cur) {
                    if t.is_playable() && !self.is_blocked(t) {
                        self.autoplay_current = Some(cur);
                        self.autoplay_next = cur + 1;
                        return Some(t.clone());
                    }
                }
            }
            self.autoplay_current = None;
            self.autoplay_next = 0;
            if let Some(t) = self.context_tracks.get(self.context_index) {
                if t.is_playable() && !self.is_blocked(t) {
                    return Some(t.clone());
                }
            }
        }
        if self.shuffle {
            if self.shuffle_order.len() != len {
                self.reset_shuffle(self.context_index.min(len - 1));
                return None;
            }
            while self.shuffle_pos > 0 {
                self.shuffle_pos -= 1;
                let idx = self.shuffle_order[self.shuffle_pos];
                if let Some(t) = self.context_tracks.get(idx) {
                    if self.has_turn(t) {
                        self.context_index = idx;
                        let t = t.clone();
                        self.guests_back();
                        return Some(t);
                    }
                }
            }
            None
        } else if self.skip_dj_speech && self.before_dj.is_some() {
            let idx = (0..self.context_index).rev().find(|i| {
                let t = &self.context_tracks[*i];
                t.narration.is_none() && !self.is_blocked(t)
            })?;
            self.context_index = idx;
            self.context_tracks.get(idx).cloned()
        } else {
            if self.context_index > 0 {
                for idx in (0..self.context_index).rev() {
                    if let Some(t) = self.context_tracks.get(idx) {
                        if self.has_turn(t) {
                            self.context_index = idx;
                            let t = t.clone();
                            self.guests_back();
                            return Some(t);
                        }
                    }
                }
            }
            if self.repeat == RepeatMode::Context {
                for idx in (0..len).rev() {
                    if let Some(t) = self.context_tracks.get(idx) {
                        if self.has_turn(t) {
                            self.context_index = idx;
                            let t = t.clone();
                            self.guests.leave();
                            return Some(t);
                        }
                    }
                }
            }
            None
        }
    }

    pub fn play_context_index(&mut self, idx: usize) -> Option<Track> {
        let track = self.context_tracks.get(idx)?.clone();
        self.context_index = idx;
        self.autoplay_current = None;
        self.aside = None;
        if self.shuffle {
            self.reset_shuffle(idx);
        }
        Some(track)
    }

    pub fn add_to_queue(&mut self, track: Track) {
        self.up_next.push(track);
    }

    pub fn play_next(&mut self, track: Track) {
        self.up_next.insert(0, track);
    }

    /// Takes away what the listener added to play next, or `after` the context.
    pub fn clear(&mut self, after: bool) {
        let list = std::mem::take(if after { &mut self.after } else { &mut self.up_next });
        if !list.is_empty() {
            self.cleared = Some((after, list))
        }
    }

    /// Puts back what was cleared last, in front of what was added since.
    pub fn undo_clear(&mut self) -> bool {
        let Some((after, list)) = self.cleared.take() else { return false };
        (if after { &mut self.after } else { &mut self.up_next }).splice(0..0, list);
        true
    }

    /// Whether a song is left out of what comes.
    fn is_passed_over(&self, t: &Track) -> bool {
        !t.is_playable() || self.is_blocked(t) || self.skip_dj_speech && t.narration.is_some()
    }

    /// The places of the context that did not have their turn yet, in the order they are played in.
    fn rest_of_round(&self) -> impl Iterator<Item = usize> + '_ {
        let len = self.context_tracks.len();
        let shuffled = self.shuffle && self.shuffle_order.len() == len;
        let order = if shuffled { &self.shuffle_order[(self.shuffle_pos + 1).min(len)..] } else { &[] };
        let list = if shuffled { 0..0 } else { (self.context_index + 1).min(len)..len };
        order.iter().copied().chain(list).filter(move |i| *i < len)
    }

    /// Everything that comes, once: a context that repeats has its songs in here only as far as this round goes.
    fn to_come(&self) -> impl Iterator<Item = &Track> + '_ {
        let context = self.round().map(|s| s.1);
        let similar = self.autoplay_tracks.iter().skip(self.autoplay_next).filter(|t| !self.is_out(t));
        let all = self.up_next.iter().chain(context).chain(&self.after).chain(similar);
        all.filter(|t| !self.is_passed_over(t))
    }

    /// How many songs before the end of the context a list of `limit` has no room for.
    fn hidden(&self, limit: usize) -> usize {
        let context = self.round().map(|s| s.1);
        self.up_next.iter().chain(context).filter(|t| !self.is_passed_over(t)).count().saturating_sub(limit)
    }

    /// How many songs of the context are still to come that only the rules leave out.
    fn left_out(&self) -> usize {
        if self.left_out.is_empty() {
            return 0;
        }
        self.rest_of_round().filter(|i| self.left_out.contains(&self.context_tracks[*i].uri)).count()
    }

    /// How long that lasts after the song that plays, which is `now`. A podcast goes at `pace`, and only the part of a
    /// song counts that the listener wants to hear.
    fn length(&self, now: Option<&Track>, pace: f32) -> Option<u64> {
        if self.repeat != RepeatMode::Off || self.before_dj.is_some() {
            return None;
        }
        let mixes = self.auto_advance && !self.blends.is_empty() && self.context_uri == self.mix_context;
        let mut sum = 0u64;
        // The length of the song that plays is cut where the next one takes over. That is known for it already.
        let pace_of = |t: &Track| if is_speech(t) { pace } else { self.paces.pace(t) } as f64;
        let mut last = now.map(|t| (t, 0u64));
        for t in self.to_come().filter(|t| t.is_playable() && !self.broken.contains(&t.uri)) {
            if t.duration_ms == 0 {
                return None;
            }
            let (from, to) = self.marks.part(&t.uri, t.duration_ms);
            let mut ms = to - from;
            if let Some((before, end)) = last.filter(|_| mixes) {
                if let Some(blend) = self.blends.get(&(before.uri.clone(), t.uri.clone())) {
                    let blend = self.marks.fit(*blend, &before.uri, &t.uri);
                    sum = sum.saturating_sub((end.saturating_sub(blend.leave_ms) as f64 / pace_of(before)) as u64);
                    ms = to.saturating_sub(blend.enter_ms)
                }
            }
            sum += (ms as f64 / pace_of(t)) as u64;
            last = Some((t, to))
        }
        Some(sum)
    }

    /// Upcoming list: user queue first, then context order (respecting shuffle), then what waits for its end,
    /// and after that the context from its start if it repeats, or similar songs. What waits is there also when
    /// what is before it has more than `limit` songs. It has room for as many again.
    pub fn upcoming(&self, limit: usize) -> Vec<UpcomingItem> {
        use UpcomingSource::*;
        let wraps = self.repeat == RepeatMode::Context;
        let len = self.context_tracks.len();
        let shuffled = self.shuffle && self.shuffle_order.len() == len;
        // The rest of this round is there already.
        let again = len.min(1 + if shuffled { self.shuffle_pos } else { self.context_index });
        let again = (0..if wraps { again } else { 0 }).map(|n| if shuffled { self.shuffle_order[n] } else { n });
        let of_context = |i: usize| Some((Context(i), self.context_tracks.get(i).filter(|t| !self.left_out.contains(&t.uri))?));
        let similar = self.autoplay_tracks.iter().enumerate().skip(if wraps { usize::MAX } else { self.autoplay_next }).filter(|(_, t)| !self.is_out(t));
        let item = |(source, t): (UpcomingSource, &Track)| (!self.is_passed_over(t)).then(|| UpcomingItem { source, track: t.clone() });

        let own = self.up_next.iter().enumerate().map(|(i, t)| (UserQueue(i), t));
        let mut out: Vec<_> = own.chain(self.round()).filter_map(item).take(limit).collect();
        out.extend(self.after.iter().enumerate().map(|(i, t)| (After(i), t)).filter_map(item).take(limit));
        let room = limit.saturating_sub(out.len());
        out.extend(again.filter_map(of_context).chain(similar.map(|(i, t)| (Autoplay(i), t))).filter_map(item).take(room));
        out
    }

    /// Reorders an item inside the current upcoming snapshot. Tracks can move
    /// within the user queue, the context order, the songs after it or the autoplay tail.
    pub fn move_upcoming(&mut self, from: usize, to: usize) -> bool {
        if from == to {
            return false;
        }
        let items = self.upcoming(SHOWN);
        let (Some(a), Some(b)) = (items.get(from), items.get(to)) else {
            return false;
        };
        use UpcomingSource::{Context, Guest};
        let (mut a, mut b) = (a.source, b.source);
        if items.iter().any(|i| matches!(i.source, Guest(_))) && matches!((a, b), (Context(_) | Guest(_), Context(_) | Guest(_))) {
            // Without one only guests have other places.
            let Some((from, to)) = self.move_guests(&items, from, to) else { return true };
            (a, b) = (Context(from), Context(to))
        }
        match (a, b) {
            (UpcomingSource::UserQueue(fi), UpcomingSource::UserQueue(ti)) => {
                if fi >= self.up_next.len() || ti >= self.up_next.len() {
                    return false;
                }
                let track = self.up_next.remove(fi);
                self.up_next.insert(ti, track);
                true
            }
            (UpcomingSource::Context(fi), UpcomingSource::Context(ti)) => {
                if fi == ti {
                    return false;
                }
                if self.shuffle {
                    let Some(fp) = self.shuffle_order.iter().position(|x| *x == fi) else {
                        return false;
                    };
                    let Some(tp) = self.shuffle_order.iter().position(|x| *x == ti) else {
                        return false;
                    };
                    if fp <= self.shuffle_pos || tp <= self.shuffle_pos {
                        return false;
                    }
                    let idx = self.shuffle_order.remove(fp);
                    self.shuffle_order.insert(tp, idx);
                    true
                } else {
                    if fi >= self.context_tracks.len()
                        || ti >= self.context_tracks.len()
                        || fi == self.context_index
                        || ti == self.context_index
                    {
                        return false;
                    }
                    let current = self.context_index;
                    let list = Arc::make_mut(&mut self.context_tracks);
                    let track = list.remove(fi);
                    list.insert(ti, track);
                    let mut c = current;
                    if fi < c {
                        c -= 1;
                    }
                    if ti <= c {
                        c += 1;
                    }
                    self.context_index = c.min(self.context_tracks.len().saturating_sub(1));
                    true
                }
            }
            (UpcomingSource::After(fi), UpcomingSource::After(ti)) => {
                let track = self.after.remove(fi);
                self.after.insert(ti, track);
                true
            }
            (UpcomingSource::Autoplay(fi), UpcomingSource::Autoplay(ti)) => {
                if fi >= self.autoplay_tracks.len()
                    || ti >= self.autoplay_tracks.len()
                    || fi == ti
                    || self.autoplay_current == Some(fi)
                    || self.autoplay_current == Some(ti)
                {
                    return false;
                }
                let track = self.autoplay_tracks.remove(fi);
                self.autoplay_tracks.insert(ti, track);
                if let Some(cur) = self.autoplay_current {
                    let mut c = cur;
                    if fi < c {
                        c -= 1;
                    }
                    if ti <= c {
                        c += 1;
                    }
                    self.autoplay_current = Some(c);
                }
                true
            }
            _ => false,
        }
    }

    /// Drops one song of the listener: one to play next, or one for after the context. Others stay.
    pub fn remove_upcoming(&mut self, upcoming_index: usize) -> bool {
        let items = self.upcoming(SHOWN);
        let (list, i) = match items.get(upcoming_index).map(|item| item.source) {
            Some(UpcomingSource::UserQueue(i)) => (&mut self.up_next, i),
            Some(UpcomingSource::After(i)) => (&mut self.after, i),
            _ => return false,
        };
        if i >= list.len() {
            return false;
        }
        list.remove(i);
        true
    }

    /// Puts tracks in front of the item at `at` in the current upcoming snapshot. They go where the item
    /// before them comes from: the user queue, the context, the songs after it or the autoplay tail. In front of
    /// all of them that is the user queue.
    pub fn insert_upcoming(&mut self, at: usize, tracks: Vec<Track>) -> bool {
        if tracks.is_empty() {
            return false;
        }
        let items = self.upcoming(SHOWN);
        let many = tracks.len();
        let before = at.min(items.len()).checked_sub(1).map(|i| match items[i].source {
            UpcomingSource::Context(_) | UpcomingSource::Guest(_) => UpcomingSource::Context(self.guests_make_room(&items, i, many)),
            source => source,
        });
        match before {
            None => {
                self.up_next.splice(0..0, tracks);
            }
            Some(UpcomingSource::UserQueue(i)) => {
                self.up_next.splice(i + 1..i + 1, tracks);
            }
            Some(UpcomingSource::Context(i)) if self.shuffle && self.shuffle_order.len() == self.context_tracks.len() => {
                let Some(place) = self.shuffle_order.iter().position(|x| *x == i) else { return false };
                let from = self.context_tracks.len();
                Arc::make_mut(&mut self.context_tracks).extend(tracks);
                self.shuffle_order.splice(place + 1..place + 1, from..from + many);
                // One of a context that starts over.
                if place < self.shuffle_pos {
                    self.shuffle_pos += many
                }
            }
            Some(UpcomingSource::Context(i) | UpcomingSource::Guest(i)) => {
                Arc::make_mut(&mut self.context_tracks).splice(i + 1..i + 1, tracks);
                if i < self.context_index {
                    self.context_index += many
                }
            }
            Some(UpcomingSource::After(i)) => {
                self.after.splice(i + 1..i + 1, tracks);
            }
            Some(UpcomingSource::Autoplay(i)) => {
                self.autoplay_tracks.splice(i + 1..i + 1, tracks);
            }
        }
        true
    }

    /// Selects an item from the current upcoming snapshot by index.
    pub fn select_upcoming(&mut self, upcoming_index: usize) -> Option<Track> {
        let source = self.upcoming(SHOWN).get(upcoming_index)?.source;
        self.select(source)
    }

    fn select(&mut self, source: UpcomingSource) -> Option<Track> {
        match source {
            UpcomingSource::UserQueue(i) | UpcomingSource::After(i) => {
                let list = if matches!(source, UpcomingSource::After(_)) { &mut self.after } else { &mut self.up_next };
                if i < list.len() {
                    self.aside = Some(list.remove(i));
                    self.guests.now = false
                }
                self.aside.clone()
            }
            UpcomingSource::Guest(n) => self.select_guest(n),
            UpcomingSource::Context(idx) => {
                self.guests_on(idx);
                // Further on in the same order, so that nothing comes again that played already.
                let later = self.shuffle_order.iter().skip(self.shuffle_pos + 1).position(|i| *i == idx);
                let (true, Some(more)) = (self.shuffle, later) else { return self.play_context_index(idx) };
                self.shuffle_pos += 1 + more;
                self.context_index = idx;
                self.autoplay_current = None;
                self.aside = None;
                self.context_tracks.get(idx).cloned()
            }
            UpcomingSource::Autoplay(idx) => {
                if idx >= self.autoplay_tracks.len() {
                    return None;
                }
                self.autoplay_current = Some(idx);
                self.autoplay_next = idx + 1;
                self.aside = None;
                self.autoplay_tracks.get(idx).cloned()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Background engine

struct AutoplayJob {
    key: (String, String),
    rx: Receiver<Result<Vec<Track>, String>>,
}

/// The song that is to be mixed into the end of the current one.
struct ComingSong {
    track: Track,
    blend: Blend,
    stage: ComingStage,
}

enum ComingStage {
    /// Waits for its time, or for the download.
    Fetching,
    Opening(Receiver<Result<(u32, StreamDecoder), String>>),
    /// The output has it. Holds the format label, format number and sample rate.
    Ready(String, u32, Source),
    /// The current song ends the normal way.
    Failed,
}

struct Engine {
    output: Option<String>,
    shared: Arc<Mutex<Arc<PlayerState>>>,
    playback_wake: PlaybackWake,
    rx: Receiver<PlayerCommand>,
    loader: Loader,
    /// The download behind the current track, if it did not come from the cache.
    active: Option<Arc<Load>>,
    cache: AudioCache,
    queue: QueueModel,
    state: PlayerState,
    player: Option<AudioOutput>,
    pending: Option<Track>,
    pending_seek: Option<u64>,
    /// A delayed user seek must not be reported before the selected track accepts it.
    pending_seek_notify: bool,
    /// The pending track is being reloaded where it was paused.
    pending_paused: bool,
    transfer_sync: Option<(Instant, u64, String)>,
    stop_requested: bool,
    autoplay: Option<AutoplayJob>,
    autoplay_suppress: Option<(String, String)>,
    eq: Arc<EqShared>,
    transpose: Transpose,
    voice: f32,
    paces: Arc<Paces>,
    normalize: Option<VolumeLevel>,
    levels: Arc<Levels>,
    /// What the gain was set for: the state of `levels`, and whether songs are shuffled.
    levels_seen: (u64, bool),
    /// Songs whose loudness was or is being measured since the start.
    measured: HashSet<String>,
    /// One song is measured at a time.
    measuring: Arc<Mutex<()>>,
    /// The playback whose song was looked at once it was there as a whole.
    measured_whole: Option<u64>,
    ends: marks::Ends,
    quiet: quiet::Quiet,
    /// The pending track was chosen by playback finishing, not by a user action.
    pending_auto: bool,
    auto_skips: u8,
    way: away::Way,
    load_timeout: Duration,
    dj_levels: Vec<f32>,
    device_losses: Vec<Instant>,
    outputs: outputs::Outputs,
    past: past::Kept,
    rest: rest::Rest,
    making: make_room::Making,
    watch: watch::Watch,
    on_beat: on_beat::OnBeat,
    coming: Option<ComingSong>,
    bypassed_from: Option<String>,
    lengthening: longer::Lengthening,
    preview: Option<preview::Preview>,
    clip: Option<preview::Clip>,
    taste: taste::Taste,
    /// The preview paused the main output and has not resumed it yet.
    preview_holds_main: bool,
}

/// Changes that a system media client needs to hear even when the window gets no frames.
fn clock_rate(a: &PlayerState) -> f32 {
    if a.is_playing() { a.speed() } else { 0. }
}

fn transport_changed(old: &PlayerState, next: &PlayerState) -> bool {
    old.playback_generation != next.playback_generation
        || old.seek_serial != next.seek_serial
        || old.now_playing.as_ref().map(|t| &t.uri) != next.now_playing.as_ref().map(|t| &t.uri)
        || (old.playing, old.paused, old.audio_loading) != (next.playing, next.paused, next.audio_loading)
        || (old.shuffle, old.repeat, old.duration_ms) != (next.shuffle, next.repeat, next.duration_ms)
        || old.volume != next.volume
        || old.speed() != next.speed()
        || old.position_ms.abs_diff(next.position_ms) > 1500
}

impl Engine {
    fn new(
        shared: Arc<Mutex<Arc<PlayerState>>>,
        rx: Receiver<PlayerCommand>,
        loader: Loader,
        cache: AudioCache,
        eq: Arc<EqShared>,
    ) -> Self {
        let state = PlayerState {
            auto_advance: true,
            ..Default::default()
        };
        Self {
            output: None,
            shared,
            playback_wake: PlaybackWake::default(),
            rx,
            loader,
            active: None,
            levels: cache.levels(),
            levels_seen: (0, false),
            measured: HashSet::new(),
            normalize: Some(VolumeLevel::default()),
            cache,
            queue: QueueModel::new(),
            state,
            player: None,
            pending: None,
            pending_seek: None,
            pending_seek_notify: false,
            pending_paused: false,
            transfer_sync: None,
            stop_requested: false,
            autoplay: None,
            autoplay_suppress: None,
            eq,
            transpose: Transpose::default(),
            voice: 1.,
            paces: Default::default(),
            measuring: Default::default(),
            measured_whole: None,
            ends: Default::default(),
            quiet: Default::default(),
            pending_auto: false,
            auto_skips: 0,
            way: Default::default(),
            load_timeout: TRACK_LOAD_TIMEOUT,
            dj_levels: Vec::new(),
            device_losses: Vec::new(),
            outputs: Default::default(),
            past: Default::default(),
            rest: Default::default(),
            making: Default::default(),
            watch: Default::default(),
            on_beat: Default::default(),
            coming: None,
            bypassed_from: None,
            lengthening: Default::default(),
            preview: None,
            clip: None,
            taste: Default::default(),
            preview_holds_main: false,
        }
    }

    fn can_autoplay(&self) -> bool {
        self.state.autoplay && self.queue.before_dj.is_none() && self.queue.auto_advance && self.queue.repeat == RepeatMode::Off
    }

    /// Playback context used for autoplay resolution: the real context URI,
    /// or the track itself for single-track playback.
    fn autoplay_seed(&self) -> Option<(String, String)> {
        let seed = self.state.now_playing.as_ref()?;
        if !seed.uri.starts_with("spotify:track:") {
            return None;
        }
        let context = if self.queue.context_uri.is_empty() {
            seed.uri.clone()
        } else {
            self.queue.context_uri.clone()
        };
        if !context.starts_with("spotify:") || rustify_core::local_files::is_local_uri(&context) {
            return None;
        }
        let context = if context == catalog::COLLECTION_TRACKS_URI {
            catalog::LIKED_SONGS_URI.to_string()
        } else {
            context
        };
        Some((context, seed.uri.clone()))
    }

    /// Fetch the autoplay continuation in the background while the last
    /// context track is still playing, so the transition stays gapless.
    fn maybe_prefetch_autoplay(&mut self) {
        if !self.can_autoplay() || !self.queue.upcoming(1).is_empty() {
            return;
        }
        let Some((context, recent)) = self.autoplay_seed() else {
            return;
        };
        let key = (context.clone(), recent.clone());
        if self.autoplay_suppress.as_ref() == Some(&key) {
            return;
        }
        if self.autoplay.as_ref().is_some_and(|j| j.key == key) {
            return;
        }
        self.autoplay = Some(self.request_similar(key));
    }

    /// Asks for songs that go with a context and one of its songs.
    fn request_similar(&self, key: (String, String)) -> AutoplayJob {
        let (context, recent) = key.clone();
        let (tx, rx) = mpsc::channel();
        let (sp, api) = (self.loader.sp.clone(), self.loader.api.clone());
        let seen = self.queue.seen_uris.clone();
        self.loader.spawn(async move {
            let mut res = catalog::load_autoplay(&sp, &api, &context, &recent).await;
            // Where the context leads to nothing new, the radio of its last song goes on.
            let new = res.as_ref().is_ok_and(|ts| ts.iter().any(|t| !seen.contains(&t.uri)));
            if !new && context != recent {
                res = catalog::load_autoplay(&sp, &api, &recent, &recent).await;
            }
            let res = res.map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        AutoplayJob { key, rx }
    }

    /// Moves a finished autoplay prefetch into the queue while the last context
    /// track is still playing. This makes manual Next work at the end and lets
    /// `upcoming` show the continuation immediately.
    fn absorb_autoplay(&mut self) {
        let fetched = match self.autoplay.as_ref() {
            Some(job) => Some((job.key.clone(), job.rx.try_recv())),
            None => None,
        };
        let Some((key, res)) = fetched else {
            return;
        };
        match res {
            Ok(Ok(tracks)) => {
                self.autoplay = None;
                if self.queue.append_autoplay(tracks) > 0 {
                    self.sync_queue_state();
                    self.publish();
                    if self.state.playing && self.queue.auto_advance {
                        self.prefetch_next();
                    }
                } else {
                    // Asking again would bring the same songs.
                    self.autoplay_suppress = Some(key);
                }
            }
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                self.autoplay = None;
                self.autoplay_suppress = Some(key);
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn empty_next(&mut self) {
        self.state.empty_next_serial = self.state.empty_next_serial.wrapping_add(1);
        self.publish();
    }

    /// Manual Next at the end of a context: fetch/attach autoplay and start it.
    fn next_from_autoplay(&mut self) -> bool {
        if !self.can_autoplay() || self.autoplay_seed().is_none() {
            self.empty_next();
            return false;
        }
        self.state.playing = false;
        self.state.paused = false;
        self.state.audio_loading = true;
        self.state.format_label = "Finding more music…".into();
        self.state.stream_format = None;
        self.state.source = None;
        self.state.sample_rate = 0;
        self.publish();
        self.fade_player();
        self.player = None;
        self.maybe_prefetch_autoplay();
        if let Some(tracks) = self.wait_for_autoplay() {
            if self.stop_requested || self.pending.is_some() {
                return true;
            }
            if self.queue.append_autoplay(tracks) > 0 {
                if let Some(t) = self.queue.next_track(true) {
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    self.pending_auto = false;
                    self.auto_skips = 0;
                    return true;
                }
            }
        }
        if self.pending.is_some() || self.stop_requested {
            return true;
        }
        self.state.audio_loading = false;
        self.state.format_label.clear();
        self.state.stream_format = None;
        self.state.source = None;
        self.state.sample_rate = 0;
        self.empty_next();
        true
    }

    /// Waits for the prefetched autoplay batch while keeping player commands
    /// responsive. Returns `None` on stop/context change/error.
    fn wait_for_autoplay(&mut self) -> Option<Vec<Track>> {
        let started = Instant::now();
        loop {
            while let Ok(cmd) = self.rx.try_recv() {
                match cmd {
                    PlayerCommand::Stop => {
                        self.pending = None;
                        self.defer_seek(None, false);
                        self.stop_requested = true;
                        self.state.playing = false;
                        self.state.paused = false;
                        self.state.audio_loading = false;
                        self.state.position_ms = 0;
                        self.state.format_label.clear();
                        self.state.stream_format = None;
                        self.state.source = None;
                        self.state.sample_rate = 0;
                        self.autoplay = None;
                        self.publish();
                        return None;
                    }
                    PlayerCommand::TogglePause => {}
                    other => {
                        self.keep_past(&other);
                        let changes = self.apply_meta_command(other);
                        if changes {
                            self.autoplay = None;
                            self.state.audio_loading = false;
                            self.state.format_label.clear();
                            self.state.stream_format = None;
                            self.state.source = None;
                            self.state.sample_rate = 0;
                            return None;
                        }
                    }
                }
            }
            let result = match self.autoplay.as_ref() {
                Some(job) => match job.rx.try_recv() {
                    Ok(res) => Some(res),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        Some(Err("autoplay worker stopped".to_string()))
                    }
                },
                None => return None,
            };
            if let Some(res) = result {
                self.autoplay = None;
                return match res {
                    Ok(tracks) if !tracks.is_empty() => Some(tracks),
                    _ => None,
                };
            }
            if started.elapsed() > Duration::from_secs(20) {
                self.autoplay = None;
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn prefetch_uri(&mut self, uri: &str) {
        self.measure(uri);
        if uri.is_empty()
            || self.is_away()
            || rustify_core::local_files::is_local_uri(uri)
            || self.cache.open(uri).is_some()
        {
            return;
        }
        if self.state.is_playing()
            && self.state.now_playing.as_ref().is_some_and(|t| t.uri == uri)
        {
            return;
        }
        self.loader.open(uri, false);
    }

    /// Warm the shared in-memory/disk cache for the next queue item in the
    /// background so auto-advance can start without a network round trip.
    fn prefetch_next(&mut self) {
        if !self.queue.auto_advance || self.queue.repeat == RepeatMode::Track {
            return;
        }
        let Some(next) = self
            .queue
            .upcoming(4)
            .into_iter()
            .map(|u| u.track)
            .find(|t| t.narration.is_none())
        else {
            return;
        };
        if next.duration_ms > 10 * 60 * 1000 {
            return;
        }
        self.prefetch_uri(&next.uri);
    }

    fn publish(&self) {
        let song_pace = self.state.now_playing.as_ref().map_or(1., |t| self.pace(t));
        let mut next = PlayerState { song_pace, ..self.state.clone() };
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        next.clock_serial = g.clock_serial.wrapping_add(u64::from(clock_rate(&g) != clock_rate(&next)));
        let wake = self.playback_wake.callback.get().is_some() && transport_changed(&g, &next);
        *g = Arc::new(next);
        drop(g);
        if wake { self.playback_wake.notify() }
    }

    /// Replace a pending position and its provenance together. A play/next/reload
    /// that supersedes a seek must not inherit its notification.
    fn defer_seek(&mut self, position: Option<u64>, notify: bool) {
        self.pending_seek = position;
        self.pending_seek_notify = notify && position.is_some();
    }

    fn accept_seek(&mut self, position: u64, result: Result<(), String>, notify: bool) -> bool {
        if result.is_err() { return false }
        if notify {
            self.state.seek_serial = self.state.seek_serial.wrapping_add(1);
        }
        self.state.position_ms = position;
        true
    }

    fn sync_queue_state(&mut self) {
        self.tell_queue();
        self.state.context_uri = self.queue.context_uri.clone();
        self.state.context_label = self.queue.context_label.clone();
        self.state.context_len = self.queue.context_tracks.len();
        self.state.context_revision = self.queue.revision;
        self.state.context_index = self.queue.context_index;
        let song = self.queue.context_tracks.get(self.queue.context_index).filter(|_| self.queue.autoplay_current.is_none());
        self.state.context_song = song.map_or(String::new(), |t| t.uri.clone());
        self.state.shuffle = self.queue.shuffle;
        self.state.smart_shuffle = self.queue.shuffle && self.queue.smart;
        self.state.guests = self.queue.guest_state();
        self.state.repeat = self.queue.repeat;
        self.state.auto_advance = self.queue.auto_advance;
        self.state.upcoming = Arc::new(self.queue.upcoming(SHOWN));
        self.state.upcoming_more = self.queue.hidden(SHOWN);
        self.state.upcoming_left_out = self.queue.left_out();
        self.state.upcoming_ms = self.queue.length(self.state.now_playing.as_ref(), self.state.pace);
        self.refresh_duration();
    }

    fn fade_player(&mut self) {
        // The next track can load while the old one fades out.
        let next = self.pending.as_ref().filter(|t| t.narration.is_none());
        if let Some(uri) = next.map(|t| t.uri.clone()) {
            self.start_load(&uri);
        }
        if self.state.ab_repeat_available || self.state.ab_repeat != AbRepeat::Off {
            self.state.ab_repeat_available = false;
            self.state.ab_repeat.clear();
            self.publish();
        }
        if let Some(player) = self.player.take() {
            player.fade_out(Duration::from_millis(190));
        }
        self.end_blend();
    }

    /// How long the player bar shows for a song: cut at the point where a mix takes over, so
    /// the outgoing song's scale ends when the incoming one starts, while its tail blends under.
    fn display_duration(&self, track: &Track, full: u64) -> u64 {
        if full == 0 || self.state.ab_repeat != AbRepeat::Off
            || !self.queue.current_track().is_some_and(|c| c.uri == track.uri) {
            return full;
        }
        self.queue.next_blend(track).map_or(full, |(_, blend)| blend.leave_ms.clamp(1, full))
    }

    /// The length the bar should show now, when it differs from the one it has.
    fn shown_duration(&self) -> Option<u64> {
        let track = self.state.now_playing.as_ref()?;
        let full = if track.duration_ms == 0 {
            self.player.as_ref().map_or(0, |p| p.total_ms())
        } else {
            track.duration_ms
        };
        let shown = self.display_duration(track, full);
        (shown > 0 && shown != self.state.duration_ms).then_some(shown)
    }

    /// Keeps the shown length equal to the transition the queue would take from here.
    fn refresh_duration(&mut self) -> bool {
        if let Some(shown) = self.shown_duration() {
            self.state.duration_ms = shown;
            return true;
        }
        false
    }

    /// Starts downloading a track that is neither local nor cached.
    fn start_load(&mut self, uri: &str) {
        self.release_load(Some(uri));
        if self.active.is_none()
            && !self.is_away()
            && uri.starts_with("spotify:")
            && !rustify_core::local_files::is_local_uri(uri)
            && self.cache.open(uri).is_none()
        {
            self.active = Some(self.loader.open(uri, true));
        }
    }

    /// Stops the current track's download unless it is `keep`.
    fn release_load(&mut self, keep: Option<&str>) {
        if let Some(load) = self.active.take() {
            if keep == Some(load.uri.as_str()) && !load.is_done() {
                self.active = Some(load);
            } else {
                self.loader.cancel(&load);
            }
        }
    }

    /// Opens a finished download. A file that does not play is deleted, so the
    /// track is fetched again instead of failing every time.
    fn open_cached(&self, uri: &str) -> Option<(u32, StreamDecoder)> {
        let (format, file) = self.cache.open(uri)?;
        self.cache.touch(uri);
        match StreamDecoder::cached(file) {
            Ok(decoder) => {
                Some((format, decoder))
            }
            Err(e) => {
                eprintln!("dropping broken cache entry {uri}: {e}");
                self.cache.remove(uri);
                self.cache.remove_pin(uri);
                None
            }
        }
    }

    /// Waits for a download to become playable while commands keep working.
    /// `None` means another command took over.
    fn wait_for_load(
        &mut self,
        load: &Load,
    ) -> Option<Result<Loaded, SpotifyError>> {
        let started = Instant::now();
        loop {
            if self.drain_during_load() {
                return None;
            }
            if let Some(res) = load.wait(Duration::from_millis(15)) {
                return Some(res);
            }
            // Only time spent waiting for this track to start counts: a prefetch that
            // was early, or a download kept while paused, must not use up the timeout.
            if started.elapsed() >= self.load_timeout {
                self.release_load(None);
                return Some(Err(SpotifyError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "track load timed out",
                ))));
            }
        }
    }

    /// Tells the UI that the current song was skipped while the next one loads.
    fn announce_skip(&mut self) {
        self.state.notice = Some("Skipped track: took too long to load".into());
        self.state.notice_serial = self.state.notice_serial.wrapping_add(1);
        self.publish();
    }

    /// Picks the track after one that cannot be played. Only for tracks the
    /// player chose itself: a track the user picked should report its error.
    fn skip_broken(&mut self, auto: bool, track: &Track) -> Option<Track> {
        if !auto || !self.queue.auto_advance {
            return None;
        }
        if !track.playable {
            // It was only a try. Not again, and any number of these may follow each other.
            self.queue.broken.insert(track.uri.clone());
        } else if self.auto_skips >= MAX_AUTO_SKIPS {
            return None;
        } else {
            self.auto_skips += 1;
        }
        let next = self.queue.next_track(true)?;
        self.tell_broken();
        self.sync_queue_state();
        Some(next)
    }

    /// Forgets the coming song once the output that was to play it is gone.
    fn end_blend(&mut self) {
        self.call_off();
        self.coming = None;
        self.bypassed_from = None;
        self.state.mixing_from = None;
        if self.state.mixing {
            self.state.mixing = false;
            self.publish();
        }
    }

    /// Gets the next song ready for its blend, and takes it back when that is no longer wanted.
    fn prepare_blend(&mut self, pos: u64) {
        if self.joins() {
            return self.prepare_joining(pos);
        }
        let Some(player) = &self.player else { return };
        // A speaker in the network plays one file after the other.
        if self.state.mixing || self.bypassed_from.is_some() || self.is_away() {
            return;
        }
        let wanted = self.state.now_playing.as_ref()
            .filter(|_| self.state.ab_repeat == AbRepeat::Off && !self.has_leaps_ahead())
            .and_then(|current| self.queue.next_blend(current))
            // At `leave_ms` itself the output is just about to begin.
            .filter(|(_, blend)| pos <= blend.leave_ms && blend.leave_ms - pos <= BLEND_FETCH_MS);
        let same = match (&mut self.coming, &wanted) {
            (Some(coming), Some((track, blend))) if coming.track.uri == track.uri => {
                if coming.blend == *blend {
                    true
                } else if matches!(coming.stage, ComingStage::Fetching | ComingStage::Opening(_))
                    || matches!(coming.stage, ComingStage::Ready(..)) && player.update_blend(*blend, false)
                {
                    coming.blend = *blend;
                    true
                } else {
                    false
                }
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            let wanted = wanted.map(|(track, blend)| (track.clone(), blend));
            if !player.drop_next() {
                // It began just now, and runs to its end.
                return;
            }
            self.coming = None;
            if let Some((track, blend)) = wanted {
                self.prefetch_uri(&track.uri);
                self.coming = Some(ComingSong { track, blend, stage: ComingStage::Fetching });
            }
        }
        if self.coming.as_ref().is_some_and(|c| c.blend.leave_ms - pos <= BLEND_OPEN_MS || !matches!(c.stage, ComingStage::Fetching)) {
            self.open_coming(None)
        }
    }

    /// Opens the coming song and gives it to the output. It may also come from a download that still runs.
    fn open_coming(&mut self, load: Option<&Load>) {
        let (gain, pace, way) = self.coming.as_ref().map_or((1., 1., rustify_audio::Way::Music), |c| (self.gain(&c.track.uri), self.pace(&c.track), self.paces.way()));
        let (Some(coming), Some(player)) = (&mut self.coming, &self.player) else { return };
        match &coming.stage {
            ComingStage::Fetching => {
                let uri = coming.track.uri.clone();
                let cached = self.cache.open(&uri).or_else(|| self.cache.open(&known_relink(&uri)?));
                let mut stream = None;
                if cached.is_none() && !rustify_core::local_files::is_local_uri(&uri) {
                    match load.and_then(|load| load.wait(Duration::ZERO)) {
                        Some(Ok(Loaded::Stream(format, audio))) => stream = Some((format, audio)),
                        Some(Err(_)) => return coming.stage = ComingStage::Failed,
                        _ => return,
                    }
                }
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let opened = match (cached, stream) {
                        (Some((format, file)), _) => StreamDecoder::cached(file).map(|audio| (format, audio)),
                        (None, Some((format, audio))) => StreamDecoder::growing(audio).map(|audio| (format, audio)),
                        (None, None) => rustify_core::local_files::path_for_uri(&uri)
                            .ok_or_else(|| "local file is not registered".to_string())
                            .and_then(|path| StreamDecoder::file(&path))
                            .map(|audio| (100, audio)),
                    };
                    let _ = tx.send(opened);
                });
                coming.stage = ComingStage::Opening(rx);
            }
            ComingStage::Opening(rx) => match rx.try_recv() {
                Ok(Ok((_, audio))) if is_other_song(&coming.track, &audio) => coming.stage = ComingStage::Failed,
                Ok(Ok((format, audio))) => {
                    let source = audio.source;
                    let label = Self::audio_format_label(format, source.rate);
                    let audio = audio.transposed(self.transpose.shift(&coming.track)).without_voice(transpose::voice_off(self.voice, &coming.track)).paced(pace, way).levelled(gain);
                    coming.stage = if player.blend_into(audio, coming.track.duration_ms, coming.blend) {
                        ComingStage::Ready(label, format, source)
                    } else {
                        ComingStage::Failed
                    };
                }
                Err(TryRecvError::Empty) => {}
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => coming.stage = ComingStage::Failed,
            },
            _ => {}
        }
    }

    /// Keeps up with a blend in the output. `true` when the incoming song has become the current one.
    fn follow_blend(&mut self) -> bool {
        let Some(player) = &self.player else { return false };
        let coming = if player.take_handover() { self.coming.take() } else { None };
        let mixing = player.is_mixing();
        if self.bypassed_from.is_some() {
            if mixing {
                return false;
            }
            self.bypassed_from = None;
        }
        let mut changed = self.state.mixing != mixing;
        if !mixing && self.state.mixing {
            // A seek ended it, and the way there may lead to it once more.
            self.coming = None;
            self.state.mixing_from = None;
        }
        self.state.mixing = mixing;
        let handed_over = coming.is_some();
        if let Some(ComingSong { track, blend, stage: ComingStage::Ready(format_label, format, source) }) = coming {
            let by_hand = self.joined();
            let Some(player) = &self.player else { return false };
            self.state.mixing_from = self.state.now_playing.as_ref().filter(|_| mixing && !by_hand).map(|a| (a.uri.clone(), blend));
            // Whoever asked for it has it in the queue already, and has not heard the other one to its end.
            if !by_hand {
                self.queue.advance_to(&track.uri);
                self.state.finished_serial = self.state.finished_serial.wrapping_add(1);
            }
            self.auto_skips = 0;
            self.state.playback_generation = self.state.playback_generation.wrapping_add(1);
            self.state.position_ms = player.position_ms();
            self.state.now_playing = Some(track.clone());
            let full = if track.duration_ms == 0 { player.total_ms() } else { track.duration_ms };
            self.state.duration_ms = self.display_duration(&track, full);
            self.state.ab_repeat.clear();
            self.end_length();
            self.state.ab_repeat_available = self.state.ab_output_available(self.state.duration_ms);
            self.state.format_label = format_label;
            self.state.stream_format = Some(format);
            self.state.sample_rate = source.rate;
            self.state.source = Some(source);
            self.state.error = None;
            self.sync_queue_state();
            changed = true;
            self.ends = Default::default();
            self.show_skips();
            // It may have been changed while the output went over to this song.
            self.apply_transpose();
            self.apply_paces();
            self.apply_gain();
        }
        if changed {
            self.publish();
        }
        handed_over
    }

    fn apply_transpose(&self) {
        let (Some(player), Some(now)) = (&self.player, &self.state.now_playing) else { return };
        let next = self.coming.as_ref().map_or(0., |c| self.transpose.shift(&c.track));
        player.transpose(self.transpose.shift(now), next);
        let off = |track| transpose::voice_off(self.voice, track);
        player.quiet_voice(off(now), self.coming.as_ref().map_or(0., |c| off(&c.track)))
    }

    fn fail(&mut self, message: String) {
        self.pending_paused = false;
        self.state.ab_repeat_available = false;
        self.state.ab_repeat.clear();
        self.state.audio_loading = false;
        self.state.playing = false;
        self.state.paused = false;
        self.state.error = Some(message);
        self.state.error_serial = self.state.error_serial.wrapping_add(1);
        self.player = None;
        self.publish();
    }

    /// Takes a track queued by a command received while the previous load was
    /// in flight. Returns `false` when loading should stop.
    fn take_loaded_pending(&mut self, track: &mut Track, auto: &mut bool) -> bool {
        match self.pending.take() {
            Some(next) => {
                *auto = self.pending_auto;
                self.pending_auto = false;
                *track = next;
                true
            }
            None => false,
        }
    }

    fn start_pending(&mut self, mut track: Track) {
        // Load/decrypt/decode with command draining between blocking stages.
        let mut auto = self.pending_auto;
        self.pending_auto = false;
        'load: loop {
            let Some(goes) = self.goes_away(track, &mut auto) else { return };
            track = self.begin_track(goes);
            self.release_load(Some(&track.uri));
            if let Some(clip) = &track.narration {
                match clip.decode() {
                    Ok(audio) => {
                        let window = (audio.sample_rate as usize / 40 * audio.channels as usize).max(1);
                        self.dj_levels = audio.samples.chunks(window).map(|samples| {
                            let energy = samples.iter().map(|s| s*s).sum::<f32>() / samples.len() as f32;
                            (energy.sqrt() * 5.).min(1.)
                        }).collect();
                        self.play_audio(track, 101, audio)
                    }
                    Err(_) => {
                        if let Some(next) = self.queue.next_track(true) {
                            self.sync_queue_state();
                            track = next;
                            continue 'load;
                        }
                        self.fail("DJ voice unavailable".into());
                    }
                }
                return;
            }
            if rustify_core::local_files::is_local_uri(&track.uri) {
                self.state.format_label = "Decoding local file…".into();
                self.state.stream_format = None;
                self.state.source = None;
                self.state.sample_rate = 0;
                self.publish();
                let decoded = match rustify_core::local_files::path_for_uri(&track.uri) {
                    Some(path) => StreamDecoder::file(&path),
                    None => Err("local file is not registered (run local-scan)".into()),
                };
                if self.drain_during_load() {
                    if self.take_loaded_pending(&mut track, &mut auto) {
                        continue 'load;
                    }
                    return;
                }
                match decoded {
                    Ok(audio) => self.play_stream(track, 100, audio),
                    Err(e) => {
                        // A moved or deleted file must not stop the queue.
                        if let Some(next) = self.skip_broken(auto, &track) {
                            track = next;
                            continue 'load;
                        }
                        self.fail(format!("Decode error: {e}"))
                    }
                }
                return;
            }
            let mut opened: Option<Result<(u32, StreamDecoder), SpotifyError>> =
                self.open_cached(&track.uri).map(Ok);
            if matches!(&opened, Some(Ok((_, audio))) if is_other_song(&track, audio)) {
                opened = None;
                self.cache.remove(&track.uri);
                self.cache.remove_pin(&track.uri);
            }
            if opened.is_none() {
                self.start_load(&track.uri);
                // Finished between the two checks above.
                opened = self.open_cached(&track.uri).map(Ok);
            }
            let load = self.active.clone();
            let interrupted = match (&opened, load) {
                (None, Some(load)) => match self.wait_for_load(&load) {
                    Some(res) => {
                        opened = Some(match res {
                            Ok(Loaded::Cached(uri)) => self.open_cached(&uri).map(Ok).unwrap_or_else(|| {
                                Err(SpotifyError::Io(std::io::Error::other(
                                    "cache entry is not playable",
                                )))
                            }),
                            Ok(Loaded::Stream(format, audio)) => match StreamDecoder::growing(audio) {
                                Ok(decoder) => Ok((format, decoder)),
                                Err(e) => {
                                    // The stream cannot be decoded; stop feeding it.
                                    self.release_load(None);
                                    self.cache.remove(&track.uri);
                                    self.cache.remove_pin(&track.uri);
                                    self.fail(format!("Decode error: {e}"));
                                    return;
                                }
                            },
                            Err(e) => Err(e),
                        });
                        false
                    }
                    None => true,
                },
                _ => self.drain_during_load(),
            };
            if interrupted {
                if self.take_loaded_pending(&mut track, &mut auto) {
                    continue 'load;
                }
                // A paused load goes on so that resuming is quick.
                if self.stop_requested {
                    self.release_load(None);
                }
                return;
            }
            match opened {
                Some(Ok((format, decoder))) => self.play_stream(track, format, decoder),
                Some(Err(e)) => {
                    // A license-restricted or stalled track must not halt auto-advance:
                    // skip it and try the following queue/autoplay entry.
                    let timed_out = load_timed_out(&e);
                    if license_restricted(&e) || !track.playable || timed_out {
                        if let Some(next) = self.skip_broken(auto, &track) {
                            if timed_out {
                                self.announce_skip();
                            }
                            track = next;
                            continue 'load;
                        }
                    }
                    self.fail(format!("Playback error: {e}"));
                }
                None => {
                    if let Some(next) = self.skip_broken(auto, &track) {
                        track = next;
                        continue 'load;
                    }
                    self.fail("Playback error: this track cannot be played".into());
                }
            }
            return;
        }
    }

    fn audio_format_label(format: u32, sample_rate: u32) -> String {
        let label = match format {
            0 => "Ogg Vorbis 96 kbps",
            1 => "Ogg Vorbis 160 kbps",
            2 => "Ogg Vorbis 320 kbps",
            16 => "FLAC 16-bit",
            22 => "FLAC 24-bit",
            100 => "Local file",
            101 => "Spotify DJ",
            _ => "Audio",
        };
        if sample_rate > 0 {
            format!("{} · {:.1} kHz", label, sample_rate as f32 / 1000.0)
        } else {
            label.to_string()
        }
    }

    fn play_stream(&mut self, track: Track, format: u32, audio: StreamDecoder) {
        let source = audio.source;
        self.measure(&track.uri);
        let output = AudioOutput::play_decoder(
            audio.transposed(self.transpose.shift(&track)).without_voice(transpose::voice_off(self.voice, &track)).paced(self.pace(&track), self.paces.way()).levelled(self.gain(&track.uri)), track.duration_ms, self.output.as_deref(), self.eq.clone(), self.state.volume, &stream_title(&track),
        );
        self.start_output(output, track.duration_ms, format, source);
    }

    fn start_output(&mut self, output: Result<AudioOutput, String>, duration_ms: u64, format: u32, source: Source) {
        let player = match output {
            Ok(p) => p,
            Err(e) => {
                self.fail(format!("Audio output error: {e}"));
                return;
            }
        };
        if self.left_while_loading(&player) {
            drop(player);
            let at = *self.pending_seek.get_or_insert(0);
            self.wait_for_output(at);
            return;
        }
        let paused = std::mem::take(&mut self.pending_paused);
        if paused {
            player.pause();
        }
        self.meet_output(&player);
        self.rise_again(&player);
        let duration_ms = if duration_ms == 0 { player.total_ms() } else { duration_ms };
        let shown_ms = self
            .state
            .now_playing
            .as_ref()
            .map(|track| self.display_duration(track, duration_ms))
            .filter(|ms| *ms > 0)
            .unwrap_or(duration_ms);
        self.auto_skips = 0;
        self.tell_quality(format);
        self.state.audio_loading = false;
        self.state.playing = !paused;
        self.state.paused = paused;
        self.state.position_ms = 0;
        self.state.duration_ms = shown_ms;
        // Actual playable outputs share the existing seek API, regardless of source.
        // Spoken DJ transitions are not tracks, and unknown/short durations cannot form A/B.
        self.state.ab_repeat_available = self.state.ab_output_available(duration_ms);
        self.state.format_label = Self::audio_format_label(format, source.rate);
        self.state.stream_format = Some(format);
        self.state.sample_rate = source.rate;
        self.state.source = Some(source);
        self.state.audio_backend = player.backend();
        self.state.exclusive = player.exclusive();
        self.state.one_sided = self.voice < 1. && player.is_one_sided();
        self.state.level = self.shown_level();
        self.state.error = None;
        if let Some((at, base, uri)) = self.transfer_sync.take() {
            if self.state.now_playing.as_ref().is_some_and(|t| t.uri == uri)
                && !self.pending_seek_notify && self.pending_seek.unwrap_or(0) == base
            {
                self.defer_seek(Some(
                    base.saturating_add(at.elapsed().as_millis() as u64)
                        .min(duration_ms),
                ), false);
            }
        }
        self.begin_at_speed(&player);
        self.ends = Default::default();
        let notify_seek = std::mem::take(&mut self.pending_seek_notify);
        if let Some(ms) = self.pending_seek.take() {
            let target = ms.min(duration_ms);
            let _ = self.accept_seek(target, player.seek_ms(target), notify_seek);
        }
        self.player = Some(player);
        let first = self.lengthening.first.take();
        if self.state.longer.is_some() {
            self.plan_length(first)
        }
        self.publish();
        self.run_active(duration_ms);
        self.end_blend();
    }

    fn begin_track(&mut self, track: Track) -> Track {
        self.state.playback_generation = self.state.playback_generation.wrapping_add(1);
        self.song_asked();
        let anew = self.pending_seek.is_none();
        if anew {
            self.defer_seek(self.start_of(&track).filter(|ms| *ms > 0), false)
        }
        self.keep_again();
        self.state.ab_repeat_available = false;
        self.state.ab_repeat.clear();
        self.dj_levels.clear();
        self.state.dj_level = 0.;
        // Another output or quality goes on with the same song where it was.
        if anew || self.state.longer.as_ref().is_some_and(|l| l.uri != track.uri) {
            self.end_length()
        }
        self.state.now_playing = Some(track.clone());
        self.show_skips();
        self.state.audio_loading = true;
        self.state.playing = false;
        self.state.paused = false;
        self.state.position_ms = self.pending_seek.unwrap_or_default().min(track.duration_ms);
        self.state.duration_ms = self.display_duration(&track, track.duration_ms);
        self.state.error = None;
        self.state.format_label.clear();
        self.state.stream_format = None;
        self.state.source = None;
        self.state.sample_rate = 0;
        self.stop_requested = false;
        self.end_wait();
        self.publish();
        track
    }

    /// Drains commands while a track is loading. Returns `true` if the current
    /// load was superseded by a new playback request or a stop.
    fn drain_during_load(&mut self) -> bool {
        self.watch();
        let mut interrupted = false;
        // The track that was paused before it started.
        let mut held: Option<Track> = None;
        while let Ok(cmd) = self.rx.try_recv() {
            self.before_command(&cmd);
            match cmd {
                PlayerCommand::PlayContext {
                    label,
                    uri,
                    tracks,
                    start,
                } => {
                    self.queue.set_context(label, uri, tracks, start);
                    self.autoplay = None;
                    self.autoplay_suppress = None;
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    self.sync_queue_state();
                    if let Some(t) = self.queue.current_track() {
                        self.pending = Some(t);
                        self.defer_seek(None, false);
                        interrupted = true;
                    }
                }
                PlayerCommand::PlayTrack(t) => {
                    self.queue.set_single(t.clone());
                    self.autoplay = None;
                    self.autoplay_suppress = None;
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    interrupted = true;
                }
                PlayerCommand::Next => {
                    if let Some(t) = self.queue.next_track(false) {
                        self.sync_queue_state();
                        self.pending = Some(t);
                        self.defer_seek(None, false);
                        self.auto_skips = 0;
                        self.pending_auto = false;
                        interrupted = true;
                    } else {
                        self.empty_next();
                    }
                }
                PlayerCommand::Previous => {
                    if let Some(t) = self.queue.previous_track() {
                        self.sync_queue_state();
                        self.pending = Some(t);
                        self.defer_seek(None, false);
                        self.auto_skips = 0;
                        self.pending_auto = false;
                        interrupted = true;
                    }
                }
                PlayerCommand::PlayOnce(t) => {
                    self.queue.play_once(t.clone());
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    interrupted = true
                }
                PlayerCommand::PlayUpcoming(i) => {
                    if let Some(t) = self.queue.select_upcoming(i) {
                        self.sync_queue_state();
                        self.pending = Some(t);
                        self.defer_seek(None, false);
                        self.auto_skips = 0;
                        self.pending_auto = false;
                        interrupted = true;
                    }
                }
                // Pausing a track that has not started yet keeps it from
                // starting; pressing again continues.
                PlayerCommand::TogglePause | PlayerCommand::SetPaused(false)
                    if held.is_some() =>
                {
                    self.pending = held.take();
                    self.pending_auto = false;
                    self.state.paused = false;
                    self.state.audio_loading = true;
                }
                cmd @ (PlayerCommand::Transfer { .. } | PlayerCommand::BringBack { .. }) => {
                    self.apply_meta_command(cmd);
                    interrupted = true;
                }
                PlayerCommand::ReloadAudio => {
                    // Drop the old quality's download and start this track again.
                    if let Some(t) = self.queue.playing_track().or_else(|| self.state.now_playing.clone()) {
                        self.pending_paused = self.state.paused;
                        self.pending = Some(t);
                        self.pending_auto = false;
                        self.auto_skips = 0;
                        self.release_load(None);
                        self.loader.cancel_all();
                        interrupted = true;
                    }
                }
                PlayerCommand::TogglePause | PlayerCommand::SetPaused(true) => {
                    held = self.pending.take().or_else(|| self.state.now_playing.clone());
                    self.state.now_playing = held.clone();
                    self.state.duration_ms = held.as_ref().map_or(0, |t| t.duration_ms);
                    self.state.playing = false;
                    self.state.paused = true;
                    self.state.audio_loading = false;
                    let target = self.pending_seek.unwrap_or_default();
                    let notify = std::mem::take(&mut self.pending_seek_notify);
                    // A paused pending track can accept its cursor without opening an output.
                    let _ = self.accept_seek(target, Ok(()), notify);
                    interrupted = true;
                }
                PlayerCommand::Stop => {
                    self.pending = None;
                    self.defer_seek(None, false);
                    self.autoplay = None;
                    self.state.audio_loading = false;
                    self.state.playing = false;
                    self.state.paused = false;
                    self.stop_requested = true;
                    self.publish();
                    interrupted = true;
                }
                PlayerCommand::SeekMs(ms) => {
                    self.defer_seek(Some(ms), true);
                }
                other => {
                    self.apply_meta_command(other);
                }
            }
        }
        if interrupted {
            self.publish();
        }
        interrupted
    }

    /// Applies commands that don't need an active audio stream. Returns true if
    /// the command changed playback context / requested a new track.
    fn apply_meta_command(&mut self, cmd: PlayerCommand) -> bool {
        if !matches!(&cmd, PlayerCommand::Transfer { .. }) {
            self.transfer_sync = None;
        }
        match cmd {
            PlayerCommand::PreviewMix { songs, blend } => self.cue_preview(songs, blend, true),
            PlayerCommand::EditMix { context_uri, songs, blend, audition } => {
                self.edit_mix(context_uri, songs, blend, audition);
            }
            PlayerCommand::StopMixPreview => self.stop_preview(),
            PlayerCommand::HoldMixPreview => self.hold_preview(),
            PlayerCommand::PlayClip { uri, data, muted } => self.play_clip(uri, data, muted),
            PlayerCommand::MuteClip(muted) => self.mute_clip(muted),
            PlayerCommand::StopClip => self.stop_clip(),
            PlayerCommand::Taste { uri, data, at } => self.taste(uri, data, at),
            PlayerCommand::Swallow => self.swallow(),
            PlayerCommand::EndTaste => self.end_taste(),
            PlayerCommand::Prefetch(uri) => self.prefetch_uri(&uri),
            PlayerCommand::SkipDjSpeech(skip) => {
                self.queue.skip_dj_speech = skip;
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::AppendDj { revision, tracks } => {
                if self.queue.revision != revision || self.queue.before_dj.is_none() {
                    return false;
                }
                self.queue.append_dj(revision, tracks);
                self.sync_queue_state();
                self.publish();
                if self.player.is_none() && self.pending.is_none() && !self.state.paused
                    && !self.state.audio_loading && self.state.duration_ms > 0
                    && self.state.position_ms >= self.state.duration_ms {
                    return self.apply_meta_command(PlayerCommand::Next);
                }
            }
            PlayerCommand::ToggleShuffle | PlayerCommand::SetShuffle(_) | PlayerCommand::Guests(Guest::Smart(_))
            | PlayerCommand::SetRepeat(_) | PlayerCommand::CycleRepeat | PlayerCommand::SetAutoAdvance(_)
                if self.queue.before_dj.is_some() => {}
            PlayerCommand::SetBlockedArtists(artists) => {
                self.queue.set_blocked_artists(artists);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetRules(rules) => {
                self.queue.set_rules(rules);
                self.sync_queue_state();
                self.publish();
                if self.state.playing {
                    self.prefetch_next();
                }
            }
            PlayerCommand::SetVolume(v) => self.set_volume(v),
            PlayerCommand::SetVolumes(volumes) => self.set_volumes(volumes),
            PlayerCommand::GoOnElsewhere(on) => self.go_on_elsewhere(on),
            PlayerCommand::MakeRoom { on, loud } => self.set_make_room(on, loud),
            PlayerCommand::SetEqualizer { enabled, gains } => {
                self.eq.set(enabled, &gains);
            }
            PlayerCommand::Normalize(level) => self.set_normalize(level),
            PlayerCommand::SetTranspose(transpose) => {
                self.transpose = transpose;
                self.apply_transpose();
            }
            PlayerCommand::SetVoice(voice) => {
                self.voice = if voice.is_finite() { voice.clamp(0., 1.) } else { 1. };
                self.apply_transpose()
            }
            PlayerCommand::Guests(what) => self.guests(what),
            PlayerCommand::SetPaces(paces) => self.set_paces(paces),
            PlayerCommand::ToggleShuffle => {
                self.queue.toggle_shuffle();
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetFreshness { to, anew } => {
                self.queue.set_freshness(to, anew);
                if anew {
                    self.sync_queue_state();
                    self.publish();
                }
            }
            PlayerCommand::CycleRepeat => {
                self.queue.cycle_repeat();
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetRepeat(mode) => {
                self.queue.repeat = mode;
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::ClearQueue { after } => {
                self.queue.clear(after);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::UndoClear => {
                if self.queue.undo_clear() {
                    self.sync_queue_state();
                    self.publish();
                }
            }
            PlayerCommand::PlayAfter(tracks) => {
                self.queue.after.extend(tracks);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetPace(pace) => {
                self.state.pace = if pace.is_finite() { pace.clamp(0.5, 3.) } else { 1. };
                self.pace_speech();
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetMarks(marks) => self.set_marks(marks),
            PlayerCommand::SkipQuiet(on) => self.skip_quiet(on),
            PlayerCommand::SetOutput(id) => {
                if self.output == id { return false; }
                let goes = is_away(id.as_deref());
                if goes && !self.is_away() {
                    self.leave_home();
                    self.end_length()
                }
                self.output = id;
                self.state.away = goes;
                self.queue.paces = if goes { Default::default() } else { self.paces.clone() };
                let sink = if goes { None } else { self.state.sink.take() };
                if self.state.exclusive.take().is_some() || sink.is_some() {
                    self.publish()
                }
                if self.output_chosen() {
                    return true;
                }
                if let Some(stream) = self.player.take() {
                    self.defer_seek(Some(stream.position_ms()), false);
                    stream.fade_out(Duration::from_millis(120));
                    if self.state.playing {
                        self.pending = self.state.now_playing.clone();
                        self.pending_auto = false;
                    }
                    return true;
                }
            }
            PlayerCommand::SetMix { context_uri, mut blends } => {
                // NaN equals nothing, so it would look like a change all the time.
                blends.values_mut().filter(|b| b.speed.is_nan()).for_each(|b| b.speed = 1.);
                self.queue.mix_context = context_uri;
                self.queue.blends = blends;
                let left = self.queue.length(self.state.now_playing.as_ref(), self.state.pace);
                let other = std::mem::replace(&mut self.state.upcoming_ms, left) != left;
                if self.refresh_duration() | other {
                    self.publish();
                }
            }
            PlayerCommand::SetAutoAdvance(on) => {
                self.queue.auto_advance = on;
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::SetAutoplay(on) => {
                self.state.autoplay = on;
                self.autoplay_suppress = None;
                if !on {
                    self.autoplay = None;
                    self.queue.drop_autoplay();
                }
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::AddToQueue(t) => {
                self.queue.add_to_queue(t);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::PlayNext(t) => {
                self.queue.play_next(t);
                self.sync_queue_state();
                self.publish();
            }
            PlayerCommand::PlayContext {
                label,
                uri,
                tracks,
                start,
            } => {
                self.queue.set_context(label, uri, tracks, start);
                self.autoplay = None;
                self.autoplay_suppress = None;
                self.auto_skips = 0;
                self.pending_auto = false;
                self.sync_queue_state();
                self.pending = self.queue.current_track();
                self.defer_seek(None, false);
                return true;
            }
            PlayerCommand::PlayTrack(t) => {
                self.queue.set_single(t.clone());
                self.autoplay = None;
                self.autoplay_suppress = None;
                self.auto_skips = 0;
                self.pending_auto = false;
                self.sync_queue_state();
                self.pending = Some(t);
                self.defer_seek(None, false);
                return true;
            }
            PlayerCommand::BringBack { id, undo } => return self.bring_back(id, undo),
            PlayerCommand::GoOnFrom(_) => (),
            PlayerCommand::Watch(tell) => self.watch.set(tell),
            PlayerCommand::SetGrids(grids) => self.on_beat.grids = grids,
            #[cfg(feature = "lab")]
            PlayerCommand::RestLong => self.rest_long(),
            PlayerCommand::Next => {
                if let Some(t) = self.queue.next_track(false) {
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    return true;
                }
            }
            PlayerCommand::Previous => {
                if let Some(t) = self.queue.previous_track() {
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    return true;
                }
            }
            PlayerCommand::PlayOnce(t) => {
                self.queue.play_once(t.clone());
                self.sync_queue_state();
                self.pending = Some(t);
                self.defer_seek(None, false);
                self.auto_skips = 0;
                self.pending_auto = false;
                return true;
            }
            PlayerCommand::PlayUpcoming(i) => {
                if let Some(t) = self.queue.select_upcoming(i) {
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.defer_seek(None, false);
                    self.auto_skips = 0;
                    self.pending_auto = false;
                    return true;
                }
            }
            PlayerCommand::MoveUpcoming { from, to } => {
                if self.queue.move_upcoming(from, to) {
                    self.sync_queue_state();
                    self.publish();
                }
            }
            PlayerCommand::FindPlaces { uri, beats, found } => self.find_places(uri, beats, found),
            PlayerCommand::SetLength { generation, places, length, without } => self.set_length(generation, places, length, without),
            PlayerCommand::HearLeap { generation, leap } => self.hear_leap(generation, leap),
            PlayerCommand::WholeQueue(reply) => {
                let now = self.state.now_playing.iter().chain(self.queue.to_come());
                _ = reply.send(now.filter(|t| t.narration.is_none()).cloned().collect())
            }
            PlayerCommand::InsertUpcoming { at, tracks } => {
                if self.queue.insert_upcoming(at, tracks) {
                    self.sync_queue_state();
                    self.publish();
                }
            }
            PlayerCommand::RemoveUpcoming(i) => {
                if self.queue.remove_upcoming(i) {
                    self.sync_queue_state();
                    self.publish();
                }
            }
            PlayerCommand::Stop => {
                self.pending = None;
                self.defer_seek(None, false);
                self.autoplay = None;
                self.stop_requested = true;
                self.state.ab_repeat_available = false;
                self.state.ab_repeat.clear();
                self.end_length();
                self.state.playing = false;
                self.state.paused = false;
                self.state.audio_loading = false;
                self.state.position_ms = 0;
                self.publish();
            }
            PlayerCommand::SetPaused(false) if !self.state.playing && !self.state.audio_loading => {
                self.pending = self.state.now_playing.clone();
                self.pending_auto = false;
                return self.pending.is_some();
            }
            PlayerCommand::TogglePause | PlayerCommand::SetPaused(_) => {
                // Handled by the active/idle loops.
            }
            PlayerCommand::ReloadAudio => {}
            PlayerCommand::SeekMs(_) | PlayerCommand::SetAbRepeat { .. } => {}
            PlayerCommand::Transfer { label, uri, tracks, index, position_ms, paused } => {
                if tracks.is_empty() {
                    return false;
                }
                self.state.playing = false;
                self.state.paused = paused;
                self.state.audio_loading = !paused;
                self.state.error = None;
                self.state.format_label.clear();
                self.state.stream_format = None;
                self.state.source = None;
                self.state.sample_rate = 0;
                self.apply_meta_command(PlayerCommand::Restore {
                    label, uri, tracks, index, position_ms, volume: self.state.volume,
                });
                self.pending = if paused { None } else { self.queue.current_track() };
                if !paused {
                    if let Some(uri) = self.queue.current_track().map(|t| t.uri) {
                        self.transfer_sync = Some((Instant::now(), position_ms, uri));
                    }
                }
                return true;
            }
            PlayerCommand::Restore {
                label,
                uri,
                tracks,
                index,
                position_ms,
                volume,
            } => {
                self.queue.set_context(label, uri, tracks, index);
                self.autoplay = None;
                self.autoplay_suppress = None;
                self.auto_skips = 0;
                self.pending_auto = false;
                self.state.volume = volume.clamp(0.0, 1.5);
                self.state.position_ms = position_ms;
                self.state.now_playing = self.queue.current_track();
                self.state.duration_ms = self.state.now_playing.as_ref().map_or(0, |t| {
                    let full = if t.duration_ms == 0 { self.player.as_ref().map_or(0, |p| p.total_ms()) } else { t.duration_ms };
                    self.display_duration(t, full)
                });
                self.state.ab_repeat_available = false;
                self.state.ab_repeat.clear();
                self.end_length();
                self.refresh_duration();
                self.state.playback_generation = self.state.playback_generation.wrapping_add(1);
                self.defer_seek((position_ms > 0).then_some(position_ms), false);
                self.sync_queue_state();
                self.publish();
            }
        }
        false
    }

    fn play_audio(&mut self, track: Track, format: u32, mut audio: DecodedAudio) {
        // Level DJ narration before master volume, outside music EQ/effects.
        level_narration(&mut audio.samples);
        let gain = self.voice_gain();
        audio.samples.iter_mut().for_each(|x| *x *= gain);
        let output = AudioOutput::play_owned(audio.samples, audio.sample_rate, audio.channels,
            self.output.as_deref(), Arc::new(self.eq.for_speech()), self.state.volume, &stream_title(&track));
        let source = Source { codec: "", rate: audio.sample_rate, channels: audio.channels as u32, ..Default::default() };
        self.start_output(output, track.duration_ms, format, source);
    }

    fn run_active(&mut self, mut duration_ms: u64) {
        let mut warmed = false;
        loop {
            // Drain pending commands.
            loop {
                let cmd = match self.rx.try_recv() {
                    Ok(cmd) => cmd,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.stop_preview();
                        self.fade_player();
                        return;
                    }
                };
                self.before_command(&cmd);
                if self.follow_blend() {
                    duration_ms = self
                        .state
                        .now_playing
                        .as_ref()
                        .map_or(duration_ms, |t| if t.duration_ms > 0 { t.duration_ms } else { self.player.as_ref().map_or(duration_ms, |p| p.total_ms()) });
                    warmed = false;
                }
                let Some(cmd) = self.while_joining(cmd) else {
                    if self.pending.is_some() {
                        self.fade_player();
                        return;
                    }
                    continue;
                };
                match cmd {
                    PlayerCommand::SetPaused(paused) => {
                        if let Some(player) = self.player.as_ref() {
                            if paused { player.pause(); } else { player.resume(); }
                            self.state.paused = paused;
                            self.state.playing = !paused;
                            self.publish();
                        }
                    }
                    PlayerCommand::TogglePause => {
                        let toggled = if let Some(player) = self.player.as_ref() {
                            Some(player.toggle_pause())
                        } else {
                            None
                        };
                        if let Some(running) = toggled {
                            self.state.paused = !running;
                            self.state.playing = running;
                            self.publish();
                        }
                    }
                    PlayerCommand::SetAbRepeat { generation, action } => {
                        if generation == self.state.playback_generation && self.state.ab_repeat_available {
                            if let Some(player) = self.player.as_ref() {
                                let position = player.position_ms();
                                if self.state.ab_repeat.apply(action, position, duration_ms) {
                                    if self.state.longer.is_some() {
                                        player.set_leaps(&[]);
                                        self.state.longer = None
                                    }
                                    // Apply B immediately, even while paused. Don't toggle playback. Bounds
                                    // that move around the place that is heard leave it alone.
                                    let stays = matches!(action, AbRepeatAction::Span { .. });
                                    if let Some((start, _)) = self.state.ab_repeat.bounds().filter(|(a, b)| !(stays && (*a..*b).contains(&position))) {
                                        let result = player.seek_ms(start);
                                        if !self.accept_seek(start, result, true) {
                                            self.state.ab_repeat.clear();
                                        }
                                    }
                                    self.refresh_duration();
                                    self.publish();
                                }
                            }
                        }
                    }
                    PlayerCommand::SeekMs(ms) => {
                        self.ends = Default::default();
                        let target = self.state.ab_repeat.seek_target(ms.min(self.state.duration_ms).min(duration_ms));
                        if target == self.state.duration_ms && target < duration_ms && self.state.ab_repeat == AbRepeat::Off {
                            if let Some((_, blend)) = self.state.now_playing.as_ref().and_then(|t| self.queue.next_blend(t)) {
                                if let Some(next) = self.queue.next_track(true) {
                                    self.pending = Some(next);
                                    self.defer_seek(Some(blend.enter_ms), false);
                                    self.sync_queue_state();
                                    self.fade_player();
                                    return;
                                }
                            }
                        }
                        let Some(player) = self.player.as_ref() else { continue };
                        let result = player.seek_ms(target);
                        if !self.accept_seek(target, result, true) {
                            if self.state.ab_repeat != AbRepeat::Off {
                                self.state.ab_repeat.clear();
                                self.refresh_duration();
                                self.publish();
                            }
                            continue;
                        }
                        self.length_after_seek(false);
                        self.publish();
                    }
                    PlayerCommand::Stop => {
                        self.stop_requested = true;
                        self.pending_paused = false;
                        self.autoplay = None;
                        self.state.playing = false;
                        self.state.paused = false;
                        self.state.audio_loading = false;
                        self.state.position_ms = 0;
                        self.state.format_label.clear();
                        self.state.stream_format = None;
                        self.state.source = None;
                        self.state.sample_rate = 0;
                        self.state.ab_repeat_available = false;
                        self.state.ab_repeat.clear();
                        self.end_length();
                        self.publish();
                        self.fade_player();
                        self.release_load(None);
                        return;
                    }
                    PlayerCommand::ReloadAudio => {
                        if let Some(player) = self.player.as_ref() {
                            self.defer_seek(Some(player.position_ms()), false);
                            self.pending_paused = self.state.paused;
                            self.pending = self.queue.playing_track().or_else(|| self.state.now_playing.clone());
                            self.pending_auto = false;
                            self.auto_skips = 0;
                            self.release_load(None);
                            self.loader.cancel_all();
                            self.fade_player();
                            return;
                        }
                    }
                    PlayerCommand::Next => {
                        let before = self.before();
                        if let Some(t) = self.queue.next_track(false) {
                            self.sync_queue_state();
                            self.pending = Some(t);
                            self.defer_seek(None, false);
                            self.auto_skips = 0;
                            self.pending_auto = false;
                            if self.wait_for_bar(before) {
                                continue;
                            }
                            self.fade_player();
                            return;
                        } else if self.next_from_autoplay() {
                            return;
                        }
                    }
                    PlayerCommand::Previous => {
                        self.state.ab_repeat.clear();
                        let pos = self
                            .player
                            .as_ref()
                            .map(|p| p.position_ms())
                            .unwrap_or(0);
                        let start = self.start_of_this();
                        if pos > start + 3000 {
                            if let Some(player) = self.player.as_ref() {
                                let result = player.seek_ms(start);
                                if self.accept_seek(start, result, true) {
                                    self.length_after_seek(true);
                                    self.publish()
                                }
                            }
                        } else if let Some(t) = self.queue.previous_track() {
                            self.sync_queue_state();
                            self.pending = Some(t);
                            self.defer_seek(None, false);
                            self.auto_skips = 0;
                            self.pending_auto = false;
                            self.fade_player();
                            return;
                        } else {
                            if let Some(player) = self.player.as_ref() {
                                let result = player.seek_ms(start);
                                if self.accept_seek(start, result, true) {
                                    self.length_after_seek(true);
                                    self.publish()
                                }
                            }
                        }
                    }
                    other => {
                        let asked = matches!(&other, PlayerCommand::PlayContext { .. } | PlayerCommand::PlayTrack(_) | PlayerCommand::PlayOnce(_) | PlayerCommand::PlayUpcoming(_));
                        let before = asked.then(|| self.before());
                        let changes_track = self.apply_meta_command(other);
                        if changes_track && before.is_some_and(|before| self.wait_for_bar(before)) {
                            continue;
                        }
                        if changes_track {
                            self.fade_player();
                            return;
                        }
                    }
                }
            }
            if self.stop_requested || self.pending.is_some() {
                self.fade_player();
                return;
            }
            self.watch();
            if self.preview_tick() && self.preview.as_ref().is_some_and(|p| p.running) {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            self.make_room();
            // The queue and the song that is heard may not belong together until the next one is there.
            if !self.joins() {
                self.absorb_autoplay();
                self.maybe_prefetch_autoplay();
            }
            let Some(player) = self.player.as_ref() else {
                return;
            };
            let mut pos = player.position_ms();
            if self.follow_blend() {
                duration_ms = self
                    .state
                    .now_playing
                    .as_ref()
                    .map_or(duration_ms, |t| if t.duration_ms > 0 { t.duration_ms } else { self.player.as_ref().map_or(duration_ms, |p| p.total_ms()) });
                warmed = false;
                pos = self.state.position_ms;
            }
            self.follow_leaps();
            self.prepare_blend(pos);
            if self.pending.is_some() {
                continue;
            }
            self.go_around(pos);
            if let Some(to) = self.over_quiet(pos) {
                pos = to
            }
            let cut = self.at_its_end(pos);
            let moved = self.output_moved();
            let Some(player) = self.player.as_ref() else {
                return;
            };
            // Open the output again at the same place: now, or on the next press of play.
            if player.is_lost() || moved {
                let pos = if self.begin_unheard() { 0 } else { pos };
                self.reopen_output(pos);
                return;
            }
            if cut {
                player.fade_out(Duration::from_millis(150))
            }
            let finished = cut || player.is_finished();
            // The volume of the system is a part of it.
            let (exclusive, one_sided) = (player.exclusive(), self.voice < 1. && player.is_one_sided());
            if (self.state.exclusive, self.state.one_sided) != (exclusive, one_sided) {
                (self.state.exclusive, self.state.one_sided) = (exclusive, one_sided);
                self.publish()
            }
            let Some(player) = self.player.as_ref() else { return };
            if self.state.ab_repeat != AbRepeat::Off && player.stream_error().is_some() {
                self.state.ab_repeat.clear();
                self.state.ab_repeat_available = false;
                if let Some(shown) = self.shown_duration() {
                    self.state.duration_ms = shown;
                }
                self.publish();
            }
            if let Some(target) = self.state.ab_repeat.loop_target(pos, duration_ms, self.state.is_playing(), finished) {
                if player.stream_error().is_none() && player.seek_ms(target).is_ok() {
                    player.resume();
                    // Even a 500 ms A/B loop is an actual discontinuity.
                    let _ = self.accept_seek(target, Ok(()), true);
                    self.publish();
                    std::thread::sleep(Duration::from_millis(25));
                    continue;
                }
                // Failed loop seeks must not trap the player in a retry cycle.
                self.state.ab_repeat.clear();
                if let Some(shown) = self.shown_duration() {
                    self.state.duration_ms = shown;
                }
                self.publish();
            }
            if finished {
                if let Some(error) = player.stream_error() {
                    let interrupted = self.active.as_ref().and_then(|l| l.interrupted());
                    // A broken stream or cache file must not keep downloading.
                    self.release_load(None);
                    let error = match interrupted {
                        Some(reason) => format!("Playback error: {reason}"),
                        None => {
                            // Do not play the same broken file again next time.
                            if let Some(track) = &self.state.now_playing {
                                self.cache.remove(&track.uri);
                                self.cache.remove_pin(&track.uri);
                            }
                            format!("Decode error: {error}")
                        }
                    };
                    self.fail(error);
                    // Pressing play continues from here.
                    self.defer_seek(Some(pos), false);
                    return;
                }
                // Repeat-one restarts in place.
                let start = self.start_of_this();
                if self.queue.auto_advance && self.queue.repeat == RepeatMode::Track && player.seek_ms(start).is_ok() {
                    player.resume();
                    self.ends = Default::default();
                    let _ = self.accept_seek(start, Ok(()), true);
                    self.state.playing = true;
                    self.state.paused = false;
                    self.state.finished_serial = self.state.finished_serial.wrapping_add(1);
                    self.length_after_seek(true);
                    self.publish();
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                let next = if self.queue.auto_advance {
                    self.queue.next_track(true)
                } else {
                    None
                };
                let want_autoplay =
                    next.is_none() && self.can_autoplay() && self.autoplay_seed().is_some();
                self.state.ab_repeat_available = false;
                self.state.ab_repeat.clear();
                self.state.playing = false;
                self.state.paused = false;
                self.state.position_ms = if cut { pos } else { duration_ms };
                self.state.duration_ms = duration_ms;
                self.state.finished_serial = self.state.finished_serial.wrapping_add(1);
                if want_autoplay {
                    self.state.audio_loading = true;
                    self.state.format_label = "Finding more music…".into();
                    self.state.stream_format = None;
                    self.state.source = None;
                    self.state.sample_rate = 0;
                    self.publish();
                    self.player = None;
                    self.maybe_prefetch_autoplay();
                    if let Some(tracks) = self.wait_for_autoplay() {
                        if self.stop_requested || self.pending.is_some() {
                            return;
                        }
                        if self.queue.append_autoplay(tracks) > 0 {
                            if let Some(t) = self.queue.next_track(true) {
                                self.sync_queue_state();
                                self.pending = Some(t);
                                self.pending_auto = true;
                                return;
                            }
                        }
                    }
                    if self.pending.is_some() || self.stop_requested {
                        return;
                    }
                    self.state.audio_loading = false;
                    self.state.format_label.clear();
                    self.state.stream_format = None;
                    self.state.source = None;
                    self.state.sample_rate = 0;
                    self.publish();
                    return;
                }
                if next.is_none() {
                    self.tell_end()
                }
                self.publish();
                if let Some(t) = next {
                    self.sync_queue_state();
                    self.pending = Some(t);
                    self.pending_auto = true;
                }
                self.player = None;
                return;
            }
            let mut changed = self.state.position_ms != pos;
            self.state.position_ms = pos;
            // If the next file was unavailable at the handover, the outgoing song continues.
            if pos > self.state.duration_ms && self.state.duration_ms < duration_ms {
                self.state.duration_ms = duration_ms;
                changed = true;
            } else if pos < self.state.duration_ms && self.state.duration_ms == duration_ms
                && !self.queue.blends.is_empty() && self.state.ab_repeat == AbRepeat::Off
            {
                if let Some((_, b)) = self.state.now_playing.as_ref().and_then(|t| self.queue.next_blend(t)) {
                    if pos <= b.leave_ms && b.leave_ms < duration_ms {
                        self.state.duration_ms = b.leave_ms.max(1);
                        changed = true;
                    }
                }
            }
            if !self.dj_levels.is_empty() {
                self.state.dj_level = self.dj_levels.get((pos / 25) as usize).copied().unwrap_or_default();
            }
            // Wait out rapid skips, then warm the next track early enough to
            // cover slower links (especially Linux/WSL) before this one ends.
            // Its download comes first: two at a time are slower, and need more memory.
            let arrived = self.active.as_ref().is_none_or(|load| load.is_done());
            self.follow_levels(arrived);
            self.follow_quiet(arrived);
            if !warmed && self.state.playing && self.queue.auto_advance
                && self.queue.repeat != RepeatMode::Track
                && (pos >= 1500 && arrived || duration_ms.saturating_sub(pos) <= 12000) {
                warmed = true;
                self.prefetch_next();
            }
            if changed {
                self.publish();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Continues on the device that is there now after the output was unplugged
    /// or reconfigured, while refusing to loop on a device that keeps vanishing.
    fn reopen_output(&mut self, position_ms: u64) {
        const WINDOW: Duration = Duration::from_secs(15);
        self.player = None;
        self.defer_seek(Some(position_ms), false);
        self.device_losses.retain(|at| at.elapsed() < WINDOW);
        self.device_losses.push(Instant::now());
        if !self.state.playing {
            // Paused: the next resume opens the output again.
            self.lost_in_silence();
            return;
        }
        if self.device_losses.len() > 4 {
            self.fail("Audio output error: the output device keeps disconnecting".into());
            return;
        }
        // It left in a pause, when nobody could notice. The listener knows, and has pressed play.
        if self.woke_just_now() {
            self.lost_in_silence();
            self.pending = self.state.now_playing.clone();
            self.pending_auto = false;
            return;
        }
        if self.wait_for_output(position_ms) {
            return;
        }
        // Mostly it was a restart, which takes the server a moment.
        if !cfg!(test) {
            std::thread::sleep(Duration::from_secs(1));
        }
        self.pending = self.state.now_playing.clone();
        self.pending_auto = false;
    }

    fn run(mut self) {
        loop {
            // Wait for work while idle.
            if self.player.is_none() && self.pending.is_none() {
                self.end_room();
                let look = self.look_for_output();
                self.watch();
                if self.pending.is_some() {
                    continue;
                }
                let wait = if self.preview_tick() { Some(Duration::from_millis(20)) } else { look };
                let command = if let Some(wait) = wait {
                    match self.rx.recv_timeout(wait) {
                        Ok(cmd) => cmd,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                } else {
                    let Ok(cmd) = self.rx.recv() else { return };
                    cmd
                };
                self.before_command(&command);
                if self.while_away(&command) {
                    continue;
                }
                match command {
                    PlayerCommand::TogglePause => {
                        if let Some(track) = self.state.now_playing.clone() {
                            self.pending = Some(track);
                        } else if let Some(track) = self.queue.current_track() {
                            self.pending = Some(track);
                        }
                        self.auto_skips = 0;
                        self.pending_auto = false;
                        continue;
                    }
                    PlayerCommand::SeekMs(ms) if self.state.paused => {
                        if self.state.now_playing.is_some() {
                            let position = ms.min(self.state.duration_ms);
                            let _ = self.accept_seek(position, Ok(()), true);
                            self.defer_seek(Some(position), false);
                            self.length_after_seek(false);
                            self.publish();
                        }
                        continue;
                    }
                    PlayerCommand::SeekMs(ms) => {
                        // If a track is loaded but currently idle (e.g. finished),
                        // restart it from the requested position.
                        if let Some(track) = self.state.now_playing.clone() {
                            self.pending = Some(track);
                            self.defer_seek(Some(ms), true);
                        }
                        self.auto_skips = 0;
                        self.pending_auto = false;
                        continue;
                    }
                    PlayerCommand::ReloadAudio => {
                        // A paused track may still be loading. Start it again
                        // for the new quality and stay paused where it was.
                        if self.state.paused {
                            if let Some(track) = self.queue.playing_track().or_else(|| self.state.now_playing.clone()) {
                                self.defer_seek(Some(self.pending_seek.unwrap_or(self.state.position_ms)), false);
                                self.pending_paused = true;
                                self.pending = Some(track);
                                self.pending_auto = false;
                                self.auto_skips = 0;
                                self.release_load(None);
                                self.loader.cancel_all();
                                continue;
                            }
                        }
                        continue;
                    }
                    PlayerCommand::Next => {
                        // Advance the existing queue first; only ask autoplay for
                        // a continuation when the queue is exhausted.
                        let changes = self.apply_meta_command(PlayerCommand::Next);
                        if !changes {
                            let _ = self.next_from_autoplay();
                        }
                        continue;
                    }
                    cmd => {
                        let changes = self.apply_meta_command(cmd);
                        if !changes && self.pending.is_none() {
                            continue;
                        }
                    }
                }
            }
            // Start pending tracks; commands received during loading can queue
            // another pending track.
            while let Some(track) = self.pending.take() {
                self.stop_requested = false;
                self.start_pending(track);
            }
        }
    }
}

fn level_narration(samples: &mut [f32]) {
    // One gain per clip avoids pumping between words. Target -16 dBFS RMS,
    // with at most +12 dB of boost for very quiet recordings.
    const TARGET: f32 = 0.1585;
    let energy = samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
    if energy == 0.0 {
        return;
    }
    let rms = (energy / samples.len() as f64).sqrt() as f32;
    if rms >= TARGET {
        return;
    }
    let gain = (TARGET / rms).min(4.0);
    for sample in samples {
        let x = *sample * gain;
        // Soft-limit only the peaks above 80% of full scale.
        *sample = if x.abs() > 0.8 {
            x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) / 0.2).tanh())
        } else {
            x
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustify_core::catalog::Track;

    #[test]
    fn narration_levels_quiet_clips_and_limits_peaks() {
        let mut speech = [0.08, -0.08];
        level_narration(&mut speech);
        assert!((speech[0] - 0.1585).abs() < 1e-5);
        assert_eq!(speech[0], -speech[1]);

        let mut quiet = [0.01; 1024];
        quiet[0] = -0.75;
        level_narration(&mut quiet);
        assert_eq!(quiet[1], 0.04);
        assert!((-1.0..-0.8).contains(&quiet[0]));
    }

    #[test]
    fn narration_preserves_silence_and_loud_clips() {
        level_narration(&mut []);
        for mut clip in [[0.0; 2], [0.95, -0.3]] {
            let original = clip;
            level_narration(&mut clip);
            assert_eq!(clip, original);
        }
    }

    fn track(id: &str) -> Track {
        Track {
            uri: format!("spotify:track:{id}"),
            title: id.into(),
            artist_names: "Artist".into(),
            playable: true,
            ..Default::default()
        }
    }

    fn artist_track(id: &str, artist: &str) -> Track {
        let mut t = track(id);
        t.artists = vec![rustify_core::catalog::ArtistRef {
            uri: format!("spotify:artist:{artist}"),
            name: artist.into(),
        }];
        t
    }

    #[test]
    fn a_song_that_loads_is_not_stopped() {
        let state = |playing, audio_loading, paused| PlayerState { playing, audio_loading, paused, now_playing: Some(Track::default()), ..Default::default() };
        assert!(state(true, false, false).is_on());
        assert!(state(false, true, false).is_on() && !state(false, true, false).is_playing());
        assert!(!state(false, true, true).is_on() && !state(true, false, true).is_on(), "paused, also while it loads");
        assert!(!state(false, false, false).is_on());
        assert!(!PlayerState { audio_loading: true, ..Default::default() }.is_on(), "nothing to play");
    }
    #[test]
    fn blocked_artists_are_skipped_everywhere() {
        let mut q = QueueModel::new();
        q.set_blocked_artists(vec!["spotify:artist:a".into()]);
        let tracks = vec![
            artist_track("1", "a"),
            artist_track("2", "b"),
            artist_track("3", "a"),
            artist_track("4", "c"),
        ];
        q.set_context("Mix".into(), "spotify:playlist:1".into(), tracks, 1);
        q.add_to_queue(artist_track("q1", "a"));
        q.add_to_queue(artist_track("q2", "c"));
        let up: Vec<_> = q.upcoming(10).into_iter().map(|u| u.track.title).collect();
        assert_eq!(up, ["q2", "4"]);
        assert_eq!(q.next_track(true).unwrap().title, "q2");
        assert_eq!(q.next_track(true).unwrap().title, "4");
        assert!(q.next_track(true).is_none());
        assert_eq!(q.previous_track().unwrap().title, "2");
        assert!(q.previous_track().is_none());
        q.set_single(artist_track("5", "b"));
        assert_eq!(q.append_autoplay(vec![artist_track("x", "a"), artist_track("y", "b")]), 1);
        assert_eq!(q.next_track(true).unwrap().title, "y");
        q.set_blocked_artists(vec![]);
        q.set_context("Mix".into(), "spotify:playlist:1".into(), vec![artist_track("1", "a"), artist_track("2", "b")], 0);
        assert_eq!(q.next_track(true).unwrap().title, "2");
    }

    #[test]
    fn rules_leave_songs_out_that_nobody_picked() {
        let titles = |q: &QueueModel| q.upcoming(10).into_iter().map(|u| u.track.title).collect::<Vec<_>>();
        let list = || ["a", "b - Live", "c", "d - Live", "e", "f"].map(track).to_vec();
        let rules = |uri: Option<&str>| Rules { kinds: Kinds::LIVE, list: uri.map(|u| (u.into(), false)), ..Default::default() };
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), "spotify:playlist:1".into(), list(), 0);
        q.set_rules(rules(Some("spotify:playlist:1")));
        // What the listener put there stays.
        q.add_to_queue(track("g - Live"));
        q.after.push(track("h - Live"));
        assert_eq!(titles(&q), ["g - Live", "c", "e", "f", "h - Live"]);
        assert_eq!((q.left_out(), q.hidden(2)), (2, 2));
        assert_eq!(q.append_autoplay(["i - Live", "j"].map(track).to_vec()), 1);
        let played: Vec<_> = std::iter::from_fn(|| {
            let expected = q.peek_next().map(|t| t.title.clone());
            let next = q.next_track(true).map(|t| t.title);
            assert_eq!(next, expected);
            next
        }).collect();
        assert_eq!(played, ["g - Live", "c", "e", "f", "h - Live", "j"]);

        // One that is picked plays, and the way back leaves the others out as well.
        q.set_context("Mix".into(), "spotify:playlist:1".into(), list(), 3);
        assert_eq!(q.current_track().unwrap().title, "d - Live");
        assert_eq!(q.next_track(true).unwrap().title, "e");
        assert_eq!(q.previous_track().unwrap().title, "c");
        q.repeat = RepeatMode::Context;
        assert_eq!(titles(&q), ["e", "f", "a", "c"]);
        q.set_shuffle(true);
        assert!(titles(&q).iter().all(|t| !t.contains("Live")));
        q.set_shuffle(false);

        // An album is played as it is. Once the listener wants all songs again they are back.
        q.set_context("Album".into(), "spotify:album:1".into(), list(), 0);
        q.repeat = RepeatMode::Off;
        assert_eq!(titles(&q).len(), 5);
        q.append_autoplay(vec![track("k")]);
        q.set_rules(rules(Some("spotify:album:1")));
        assert_eq!(titles(&q), ["c", "e", "f", "k"]);
        q.set_rules(Rules::default());
        assert_eq!(titles(&q), ["b - Live", "c", "d - Live", "e", "f", "k"]);
    }

    #[test]
    fn dj_auto_skip_applies_to_start_paging_and_rewind() {
        let mut q = QueueModel::new();
        let mut voice = track("intro");
        voice.narration = Some(rustify_core::dj::Clip::from_mp3(vec![], "Hello".into()));
        q.skip_dj_speech = true;
        let set = vec![voice.clone(), voice.clone(), track("a")];
        q.set_context("DJ".into(), rustify_core::dj::URI.into(), set.clone(), 0);
        let old = q.revision;
        q.set_context("DJ".into(), rustify_core::dj::URI.into(), set, 0);
        q.append_dj(old, vec![track("stale")]);
        assert_eq!(q.current_track().unwrap().title, "a");
        assert!(q.previous_track().is_none());
        q.append_dj(q.revision, vec![voice, track("b")]);
        assert_eq!(q.upcoming(10).len(), 1);
        assert_eq!(q.next_track(true).unwrap().title, "b");
        assert_eq!(q.previous_track().unwrap().title, "a");
        q.skip_dj_speech = false;
        assert_eq!(q.next_track(true).unwrap().title, "intro");
    }

    #[test]
    fn dj_pages_keep_order_and_restore_playback_options() {
        let mut q = QueueModel::new();
        q.repeat = RepeatMode::Track;
        q.set_shuffle(true);
        q.auto_advance = false;
        q.set_context("DJ".into(), rustify_core::dj::URI.into(), vec![track("speech"), track("a")], 0);
        assert!(q.auto_advance && !q.shuffle);
        assert_eq!(q.repeat, RepeatMode::Off);
        let revision = q.revision;
        q.append_dj(revision, vec![track("b")]);
        q.append_dj(revision, vec![track("stale")]);
        assert_eq!(q.current_track().unwrap().title, "speech");
        assert_eq!(q.select_upcoming(0).unwrap().title, "a");
        assert_eq!(q.next_track(true).unwrap().title, "b");
        assert!(q.next_track(true).is_none());
        q.set_single(track("other"));
        q.append_dj(q.revision, vec![track("stale")]);
        assert_eq!(q.context_tracks.len(), 1);
        assert!(q.shuffle && !q.auto_advance);
        assert_eq!(q.repeat, RepeatMode::Track);
    }

    #[test]
    fn license_restricted_is_only_403() {
        let status = |code| SpotifyError::Status {
            status: code,
            body: String::new(),
        };
        assert!(license_restricted(&status(403)));
        assert!(!license_restricted(&status(401)));
        assert!(!license_restricted(&status(429)));
        assert!(!license_restricted(&SpotifyError::MissingToken));
    }

    #[test]
    fn context_next_previous_and_repeat() {
        let mut q = QueueModel::new();
        let tracks: Vec<Track> = (0..3).map(|i| track(&i.to_string())).collect();
        q.set_context("ctx".into(), "spotify:playlist:p".into(), tracks, 0);
        assert_eq!(q.next_track(true).unwrap().uri, "spotify:track:1");
        assert_eq!(q.next_track(true).unwrap().uri, "spotify:track:2");
        assert!(q.next_track(true).is_none());
        q.repeat = RepeatMode::Context;
        assert_eq!(q.next_track(true).unwrap().uri, "spotify:track:0");
        assert_eq!(q.previous_track().unwrap().uri, "spotify:track:2");
        assert_eq!(q.previous_track().unwrap().uri, "spotify:track:1");
        let up = q.upcoming(10);
        assert_eq!(up.len(), 3);
        assert_eq!(up[0].track.uri, "spotify:track:2");
        assert_eq!(up[1].track.uri, "spotify:track:0");
        assert_eq!(up[2].track.uri, "spotify:track:1");
    }

    #[test]
    fn tracks_are_put_between_what_comes() {
        let names = |q: &QueueModel| q.upcoming(20).iter().map(|u| u.track.uri[14..].to_string()).collect::<Vec<_>>().join(" ");
        let new = || vec![track("x"), track("y")];
        let queue = || {
            let mut q = QueueModel::new();
            q.set_context("ctx".into(), "c".into(), ["a", "b", "c", "d"].map(track).into(), 1);
            q.add_to_queue(track("q"));
            q.autoplay_tracks = vec![track("r"), track("s")];
            q
        };
        let mut q = queue();
        assert_eq!(names(&q), "q c d r s");
        for (at, wanted) in [(0, "x y q c d r s"), (1, "q x y c d r s"), (2, "q c x y d r s"), (3, "q c d x y r s"), (4, "q c d r x y s"), (99, "q c d r s x y")] {
            let mut q = queue();
            assert!(q.insert_upcoming(at, new()));
            assert_eq!(names(&q), wanted, "{at}");
            // The song that plays stays the same, and so does what was before it.
            assert_eq!(q.context_tracks[q.context_index].uri, "spotify:track:b");
            let played: Vec<_> = std::iter::from_fn(|| q.next_track(true)).map(|t| t.uri[14..].to_string()).collect();
            assert_eq!(played.join(" "), wanted);
        }
        assert!(!q.insert_upcoming(0, Vec::new()));
        // Shuffled, the order of the songs is another one than that of the list.
        q.shuffle = true;
        q.shuffle_order = vec![2, 1, 3, 0];
        q.shuffle_pos = 1;
        assert_eq!(names(&q), "q d a r s");
        assert!(q.insert_upcoming(2, new()));
        assert_eq!(names(&q), "q d x y a r s");
        assert_eq!(q.context_tracks[q.shuffle_order[q.shuffle_pos]].uri, "spotify:track:b");
        // Over and over, songs that were there already come again.
        q.repeat = RepeatMode::Context;
        assert_eq!(names(&q), "q d x y a c b");
        assert!(q.insert_upcoming(6, vec![track("z")]));
        assert_eq!(names(&q), "q d x y a c z b");
        assert_eq!(q.context_tracks[q.shuffle_order[q.shuffle_pos]].uri, "spotify:track:b");
        // Without anything they are what plays next.
        let mut q = QueueModel::new();
        assert!(q.insert_upcoming(3, new()));
        assert_eq!(names(&q), "x y");
    }

    #[test]
    fn previous_after_an_unplayable_tail() {
        for shuffle in [false, true] {
            let mut q = QueueModel::new();
            q.set_context("ctx".into(), "c".into(), vec![track("a"), track("b"), track("c")], 0);
            q.set_shuffle(shuffle);
            let last = if shuffle { q.shuffle_order[2] } else { 2 };
            Arc::make_mut(&mut q.context_tracks)[last].playable = false;
            let current = q.next_track(true).unwrap();
            assert!(q.next_track(true).is_none());
            assert_eq!(q.current_track().unwrap().uri, current.uri);
            assert_eq!(q.previous_track().unwrap().title, "a");
        }
    }

    #[test]
    fn user_queue_wins_over_context() {
        let mut q = QueueModel::new();
        q.set_context("ctx".into(), "c".into(), vec![track("a"), track("b")], 0);
        q.play_next(track("q1"));
        q.add_to_queue(track("q2"));
        let up = q.upcoming(10);
        assert_eq!(up[0].track.title, "q1");
        assert_eq!(up[1].track.title, "q2");
        assert_eq!(up[2].track.title, "b");
        assert_eq!(q.next_track(true).unwrap().title, "q1");
        assert_eq!(q.next_track(true).unwrap().title, "q2");
        assert_eq!(q.next_track(true).unwrap().title, "b");
        assert_eq!(q.context_index, 1);
    }

    #[test]
    fn shuffle_visits_every_track_once() {
        let mut q = QueueModel::new();
        q.set_shuffle(true);
        let tracks: Vec<Track> = (0..8).map(|i| track(&i.to_string())).collect();
        q.set_context("ctx".into(), "c".into(), tracks, 3);
        let mut seen = vec![3usize];
        for _ in 0..7 {
            let t = q.next_track(true).unwrap();
            let idx: usize = t.title.parse().unwrap();
            assert!(!seen.contains(&idx), "duplicate {idx}");
            seen.push(idx);
        }
        assert!(q.next_track(true).is_none());
        seen.sort();
        assert_eq!(seen, (0..8).collect::<Vec<_>>());
    }

    fn titles(q: &QueueModel) -> Vec<String> {
        q.upcoming(usize::MAX).into_iter().map(|u| u.track.title).collect()
    }

    #[test]
    fn shuffle_repeat_previews_one_pass() {
        let mut q = QueueModel::new();
        q.set_shuffle(true);
        q.set_context("ctx".into(), "c".into(), vec![track("a"), track("b"), track("c")], 0);
        q.repeat = RepeatMode::Context;
        for _ in 0..3 {
            let mut shown = titles(&q);
            shown.sort();
            assert_eq!(shown, ["a", "b", "c"]);
            assert_eq!(q.upcoming(1).len(), 1);
            q.next_track(true).unwrap();
        }
    }

    #[test]
    fn a_shuffled_context_goes_on_in_its_order() {
        let mut q = QueueModel::new();
        q.set_shuffle(true);
        q.repeat = RepeatMode::Context;
        q.set_context("ctx".into(), "c".into(), (0..9).map(|i| track(&i.to_string())).collect(), 4);
        let uris = |q: &QueueModel| q.upcoming(20).iter().take(8 - q.shuffle_pos).map(|u| u.track.uri.clone()).collect::<Vec<_>>();
        let before = uris(&q);
        // One from further down plays, and what comes after it stays as it was.
        assert_eq!(q.select_upcoming(2).unwrap().uri, before[2]);
        assert_eq!(uris(&q), before[3..]);
        assert_eq!(q.previous_track().unwrap().uri, before[1]);
        // Another way to treat what was heard only changes what is still to come.
        let played = q.shuffle_order[..=q.shuffle_pos].to_vec();
        let mut heard = Heard::default();
        let last = q.context_tracks[q.shuffle_order[q.shuffle_pos + 1]].clone();
        heard.note(&last.uri, "", "", now_secs());
        let fresh = Freshness { heard: Arc::new(heard), ..Default::default() };
        q.set_freshness(fresh.clone(), false);
        assert_eq!(uris(&q)[0], last.uri);
        q.set_freshness(fresh, true);
        assert_eq!(q.shuffle_order[..=q.shuffle_pos], played);
        assert_eq!(*uris(&q).last().unwrap(), last.uri);
        // Over and over, no song plays twice in a row.
        let mut song = q.current_track().unwrap().uri;
        for _ in 0..200 {
            let next = q.next_track(true).unwrap().uri;
            assert_ne!(next, song);
            song = next
        }
    }

    #[test]
    fn remove_upcoming_drops_only_user_queue_items() {
        let mut q = QueueModel::new();
        q.set_context("ctx".into(), "c".into(), vec![track("a"), track("b"), track("c")], 0);
        q.add_to_queue(track("u1"));
        q.add_to_queue(track("u2"));
        q.append_autoplay(vec![track("x")]);
        let titles = |q: &QueueModel| q.upcoming(usize::MAX).into_iter().map(|u| u.track.title).collect::<Vec<_>>();
        assert_eq!(titles(&q), ["u1", "u2", "b", "c", "x"]);
        assert!(q.remove_upcoming(1));
        assert_eq!(titles(&q), ["u1", "b", "c", "x"]);
        assert!(!q.remove_upcoming(1), "context");
        assert!(!q.remove_upcoming(3), "autoplay");
        assert!(!q.remove_upcoming(9), "out of range");
        assert_eq!(titles(&q), ["u1", "b", "c", "x"]);
        assert!(q.remove_upcoming(0));
        assert!(!q.remove_upcoming(0), "context");
        assert_eq!(titles(&q), ["b", "c", "x"]);
        assert!(q.up_next.is_empty());
    }

    #[test]
    fn upcoming_skips_the_same_unplayable_tracks_as_next() {
        let mut q = QueueModel::new();
        let unavailable = Track { playable: false, ..track("unavailable") };
        q.set_context("ctx".into(), "c".into(), vec![track("a"), unavailable.clone(), track("b")], 0);
        q.add_to_queue(unavailable);
        q.append_autoplay(vec![Track { playable: false, ..track("other") }, track("c")]);
        assert_eq!(titles(&q), ["b", "c"]);
        for _ in 0..2 {
            assert_eq!(q.upcoming(1)[0].track.uri, q.next_track(true).unwrap().uri);
        }
    }

    #[test]
    fn select_upcoming_user_and_context() {
        let mut q = QueueModel::new();
        q.set_context("ctx".into(), "c".into(), vec![track("a"), track("b"), track("c")], 0);
        q.add_to_queue(track("u"));
        let up = q.upcoming(10);
        assert_eq!(up.len(), 3); // u, b, c (context index 0 => next b)
        let picked = q.select_upcoming(0).unwrap();
        assert_eq!(picked.title, "u");
        assert!(q.up_next.is_empty());
        let picked = q.select_upcoming(1).unwrap(); // after removal upcoming = b, c
        assert_eq!(picked.title, "c");
        assert_eq!(q.context_index, 2);
    }

    #[test]
    fn autoplay_is_visible_without_a_context() {
        let mut q = QueueModel::new();
        q.append_autoplay(vec![track("a")]);
        q.add_to_queue(track("first"));
        assert_eq!(titles(&q), ["first", "a"]);
        assert_eq!(q.upcoming(1).len(), 1);
        assert_eq!(q.next_track(true).unwrap().title, "first");
        assert_eq!(q.next_track(true).unwrap().title, "a");
        q.repeat = RepeatMode::Context;
        assert!(q.upcoming(1).is_empty());
    }

    #[test]
    fn autoplay_continues_after_context_end() {
        let mut q = QueueModel::new();
        q.set_context("ctx".into(), "spotify:playlist:p".into(), vec![track("a"), track("b")], 0);
        assert_eq!(q.next_track(true).unwrap().title, "b");
        assert!(q.next_track(true).is_none());
        assert_eq!(q.append_autoplay(vec![track("x"), track("y")]), 2);
        assert_eq!(q.append_autoplay(vec![track("x"), track("z")]), 1);
        let up = q.upcoming(10);
        assert_eq!(up.len(), 3);
        assert_eq!(up[0].track.title, "x");
        assert!(matches!(up[0].source, UpcomingSource::Autoplay(0)));
        assert_eq!(q.next_track(true).unwrap().title, "x");
        assert_eq!(q.current_track().unwrap().title, "x");
        assert_eq!(q.next_track(true).unwrap().title, "y");
        assert_eq!(q.previous_track().unwrap().title, "x");
        assert_eq!(q.previous_track().unwrap().title, "b");
        assert_eq!(q.current_track().unwrap().title, "b");
        assert_eq!(q.next_track(true).unwrap().title, "x");
        assert_eq!(q.next_track(true).unwrap().title, "y");
        assert_eq!(q.next_track(true).unwrap().title, "z");
        assert!(q.next_track(true).is_none());
    }

    #[test]
    fn autoplay_leaves_out_what_was_heard_lately() {
        let mut heard = Heard::default();
        for (id, days) in [("x", 1), ("z", 3)] {
            heard.note(&track(id).uri, "", "", now_secs() - days * 86_400 - 60);
        }
        let week = Freshness { days: 7, heard: Arc::new(heard), ..Default::default() };
        let similar = |ids: &[&str]| ids.iter().map(|id| track(id)).collect::<Vec<_>>();
        let names = |q: &QueueModel| q.upcoming(10).iter().map(|u| u.track.title.clone()).collect::<Vec<_>>().join(" ");
        let queue = || {
            let mut q = QueueModel::new();
            q.set_context("ctx".into(), "spotify:playlist:p".into(), vec![track("a")], 0);
            q
        };
        let mut q = queue();
        q.set_freshness(week.clone(), true);
        assert_eq!(q.append_autoplay(similar(&["x", "y", "a", "y", "z", "w"])), 2);
        assert_eq!(names(&q), "y w");
        // Nothing else is there, so they play after all, the one that was heard longest ago first.
        assert_eq!(q.append_autoplay(similar(&["x", "y", "z"])), 2);
        assert_eq!(names(&q), "y w z x");
        // It also counts for songs that wait already, but not for the one that plays.
        let mut q = queue();
        q.append_autoplay(similar(&["x", "y", "z", "w"]));
        assert_eq!(q.next_track(true).unwrap().title, "x");
        q.set_freshness(week, true);
        assert_eq!((q.current_track().unwrap().title.as_str(), names(&q).as_str()), ("x", "y w"));
        assert_eq!(q.next_track(true).unwrap().title, "y");
    }

    #[test]
    fn shuffle_then_autoplay_keeps_context_order_intact() {
        let mut q = QueueModel::new();
        q.set_shuffle(true);
        let tracks: Vec<Track> = (0..4).map(|i| track(&i.to_string())).collect();
        q.set_context("ctx".into(), "spotify:playlist:p".into(), tracks, 0);
        for _ in 0..3 {
            assert!(q.next_track(true).is_some());
        }
        assert!(q.next_track(true).is_none());
        assert_eq!(q.append_autoplay(vec![track("x"), track("y")]), 2);
        let up = q.upcoming(10);
        assert_eq!(up.len(), 2);
        assert_eq!(up[0].track.title, "x");
        assert!(matches!(up[0].source, UpcomingSource::Autoplay(0)));
        assert_eq!(q.next_track(true).unwrap().title, "x");
        assert_eq!(q.next_track(true).unwrap().title, "y");
        assert!(q.next_track(true).is_none());
    }

    #[test]
    fn select_upcoming_autoplay_track() {
        let mut q = QueueModel::new();
        q.set_context("ctx".into(), "spotify:playlist:p".into(), vec![track("a")], 0);
        q.append_autoplay(vec![track("x"), track("y"), track("z")]);
        let up = q.upcoming(10);
        assert_eq!(up[0].track.title, "x");
        assert_eq!(up[1].track.title, "y");
        let picked = q.select_upcoming(1).unwrap();
        assert_eq!(picked.title, "y");
        assert_eq!(q.current_track().unwrap().title, "y");
        assert_eq!(q.next_track(true).unwrap().title, "z");
        assert_eq!(q.previous_track().unwrap().title, "y");
    }
}

#[cfg(test)]
mod blends {
    use super::*;

    const CONTEXT: &str = "spotify:playlist:p";

    pub(crate) fn blend(leave_ms: u64) -> Blend {
        Blend {
            leave_ms, enter_ms: 500, length_ms: 800, speed: 1.,
            volume: VolumeBlend::Smooth, eq: EqBlend::None, filter: FilterBlend::None,
            ..Default::default()
        }
    }
    fn pairs(tracks: &[Track]) -> HashMap<(String, String), Blend> {
        tracks.windows(2).map(|t| ((t[0].uri.clone(), t[1].uri.clone()), blend(1500))).collect()
    }
    pub(crate) fn mix(tracks: &[Track]) -> PlayerCommand {
        PlayerCommand::SetMix { context_uri: CONTEXT.into(), blends: pairs(tracks) }
    }
    pub(crate) fn track(id: &str) -> Track {
        Track { uri: format!("spotify:track:{id}"), title: id.into(), playable: true, ..Default::default() }
    }

    #[test]
    fn a_blend_needs_auto_advance_its_context_and_a_known_pair() {
        let tracks: Vec<Track> = ["a", "b", "c", "d"].map(track).into();
        let a = tracks[0].clone();
        let queue = || {
            let mut q = QueueModel::new();
            q.set_context("Mix".into(), CONTEXT.into(), tracks.clone(), 0);
            q.mix_context = CONTEXT.into();
            q.blends = pairs(&tracks);
            q
        };
        let next = |q: &QueueModel, current: &Track| q.next_blend(current).map(|(t, _)| t.title.clone());
        let mut q = queue();
        assert_eq!(next(&q, &a).as_deref(), Some("b"));
        assert_eq!(next(&q, &tracks[1]), None, "not the current song");
        q.auto_advance = false;
        assert_eq!(next(&q, &a), None);
        q.auto_advance = true;
        q.repeat = RepeatMode::Track;
        assert_eq!(next(&q, &a), None);
        q.repeat = RepeatMode::Context;
        assert_eq!(next(&q, &a).as_deref(), Some("b"));
        q.mix_context = "spotify:playlist:other".into();
        assert_eq!(next(&q, &a), None);
        let mut q = queue();
        q.blends.clear();
        assert_eq!(next(&q, &a), None);
        let mut q = queue();
        q.play_next(track("x"));
        assert_eq!(next(&q, &a), None, "the user queue comes first");
        q.blends.insert((a.uri.clone(), "spotify:track:x".into()), blend(1500));
        assert_eq!(next(&q, &a).as_deref(), Some("x"));
        let mut q = queue();
        Arc::make_mut(&mut q.context_tracks)[1].playable = false;
        assert_eq!(next(&q, &a), None, "c comes next, and nothing is known about that");
        q.blends.insert((a.uri.clone(), tracks[2].uri.clone()), blend(1500));
        assert_eq!(next(&q, &a).as_deref(), Some("c"));
        // After the last song it goes on into what autoplay found.
        let mut q = queue();
        q.context_index = 3;
        q.append_autoplay(vec![track("more"), track("and more")]);
        q.blends = pairs(&[tracks[3].clone(), track("more"), track("and more")]);
        assert_eq!(next(&q, &tracks[3]).as_deref(), Some("more"));
        q.advance_to("spotify:track:more");
        assert_eq!(next(&q, &track("more")).as_deref(), Some("and more"));
    }

    #[test]
    fn the_queue_knows_what_comes_next() {
        for shuffle in [false, true] {
            for repeat in [RepeatMode::Off, RepeatMode::Context] {
                let mut q = QueueModel::new();
                q.repeat = repeat;
                q.set_shuffle(shuffle);
                let mut tracks: Vec<Track> = ["a", "b", "c", "d", "e", "f"].map(track).into();
                tracks[2].playable = false;
                tracks[4].artists = vec![catalog::ArtistRef { uri: "spotify:artist:x".into(), name: "X".into() }];
                q.set_blocked_artists(vec!["spotify:artist:x".into()]);
                q.set_context("Mix".into(), CONTEXT.into(), tracks.clone(), 1);
                q.add_to_queue(tracks[2].clone());
                q.add_to_queue(track("queued"));
                q.append_autoplay(vec![track("more"), tracks[4].clone(), track("and more")]);
                for _ in 0..12 {
                    let expected = q.peek_next().map(|t| t.title.clone());
                    let wraps = shuffle && repeat == RepeatMode::Context && expected.is_none();
                    let next = q.next_track(true).map(|t| t.title);
                    assert!(wraps || next == expected, "{next:?} instead of {expected:?}");
                }
            }
        }
    }

    #[test]
    fn the_queue_knows_how_long_it_goes_on() {
        let song = |id: &str, seconds: u64| Track { duration_ms: seconds * 1000, ..track(id) };
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), CONTEXT.into(), vec![song("a", 100), song("b", 10), song("c", 20), song("d", 40)], 0);
        let now = song("a", 100);
        assert_eq!(q.length(Some(&now), 1.), Some(70_000));
        q.add_to_queue(song("x", 300));
        q.append_autoplay(vec![song("y", 1000)]);
        assert_eq!(q.length(Some(&now), 1.), Some(1_370_000));
        assert_eq!(q.to_come().count(), 5);
        // What cannot be played takes no time, and a podcast less when it goes faster.
        q.add_to_queue(song("z", 500));
        q.broken.insert(song("z", 500).uri);
        q.add_to_queue(Track { uri: "spotify:episode:e".into(), ..song("e", 60) });
        assert_eq!(q.length(Some(&now), 2.), Some(1_400_000));
        q.up_next.clear();
        // Songs that go over into each other share some of it. That of the current one is known already.
        q.mix_context = CONTEXT.into();
        let over = Blend { leave_ms: 8_000, enter_ms: 1_000, ..blend(0) };
        q.blends = [("a", "b"), ("b", "c")].map(|(a, b)| ((track(a).uri, track(b).uri), over)).into();
        assert_eq!(q.length(Some(&now), 1.), Some(1_070_000 - 1_000 - 2_000 - 1_000));
        q.blends.clear();
        // Over and over there is no end, and neither is one known with a song of unknown length.
        q.repeat = RepeatMode::Context;
        assert_eq!((q.length(Some(&now), 1.), q.to_come().count()), (None, 4));
        q.repeat = RepeatMode::Off;
        q.add_to_queue(track("unknown"));
        assert_eq!(q.length(Some(&now), 1.), None);
        assert_eq!(QueueModel::new().length(None, 1.), Some(0));
    }

    #[test]
    fn songs_wait_for_the_end_of_the_context() {
        let ids = |q: &QueueModel| q.upcoming(SHOWN).iter().map(|u| u.track.title.clone()).collect::<Vec<_>>().join(" ");
        let next = |q: &mut QueueModel| q.next_track(true).map(|t| t.title);
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), CONTEXT.into(), ["a", "b", "c"].map(track).into(), 0);
        q.after.extend(["y", "z"].map(track));
        q.append_autoplay(vec![track("s")]);
        q.add_to_queue(track("x"));
        assert_eq!(ids(&q), "x b c y z s");
        assert_eq!(q.to_come().count(), 6);
        // What the queue shows is what plays, to the last song.
        for id in ["x", "b", "c", "y", "z", "s"] {
            assert_eq!(q.peek_next().map(|t| t.title.clone()).as_deref(), Some(id));
            assert_eq!(next(&mut q).as_deref(), Some(id));
        }
        assert_eq!(next(&mut q), None);

        // A context that repeats begins again once they had their turn, in its order and shuffled.
        for shuffle in [false, true] {
            q.set_context("Mix".into(), CONTEXT.into(), ["a", "b", "c"].map(track).into(), 1);
            assert!(q.after.is_empty(), "they belong to the context that played");
            q.repeat = RepeatMode::Context;
            q.set_shuffle(shuffle);
            q.after.push(track("y"));
            let rest = if shuffle { 2 } else { 1 };
            assert_eq!(q.upcoming(SHOWN).iter().position(|u| u.source == UpcomingSource::After(0)), Some(rest));
            for _ in 0..rest {
                assert_ne!(next(&mut q).as_deref(), Some("y"));
            }
            assert_eq!(next(&mut q).as_deref(), Some("y"));
            assert!(["a", "b", "c"].contains(&next(&mut q).unwrap().as_str()));
            assert_eq!(q.upcoming(SHOWN).len(), 3, "every song once");
        }
    }

    #[test]
    fn before_a_song_in_between_there_is_the_one_it_came_after() {
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), CONTEXT.into(), ["a", "b"].map(track).into(), 1);
        q.after.extend(["y", "z"].map(track));
        q.next_track(false);
        q.next_track(false);
        assert_eq!(q.playing_track().unwrap().title, "z");
        assert_eq!(q.previous_track().unwrap().title, "b");
        assert_eq!(q.previous_track().unwrap().title, "a");
        // Picked by hand it plays at once, and the context goes on after it.
        q.add_to_queue(track("x"));
        q.after.push(track("w"));
        assert_eq!(q.select_upcoming(2).unwrap().title, "w");
        assert_eq!((q.playing_track().unwrap().title.as_str(), q.current_track().unwrap().title.as_str()), ("w", "a"));
        assert_eq!(q.next_track(false).unwrap().title, "x");
        assert_eq!(q.next_track(false).unwrap().title, "b");
        assert_eq!(q.playing_track().unwrap().title, "b");
    }

    #[test]
    fn what_waits_is_seen_behind_a_long_context() {
        let mut q = QueueModel::new();
        let songs: Vec<Track> = (0..200).map(|n| track(&n.to_string())).collect();
        q.set_context("Mix".into(), CONTEXT.into(), songs, 0);
        q.after.extend(["x", "y", "z"].map(track));
        q.append_autoplay(vec![track("s")]);
        let shown = q.upcoming(SHOWN);
        assert_eq!((shown.len(), q.hidden(SHOWN)), (SHOWN + 3, 199 - SHOWN));
        assert_eq!(shown[SHOWN].source, UpcomingSource::After(0));
        // The places of that list count for everything that is done in it.
        assert!(q.move_upcoming(SHOWN + 2, SHOWN));
        assert!(q.insert_upcoming(SHOWN + 1, vec![track("new")]));
        assert!(!q.move_upcoming(SHOWN, 0), "each part stays for itself");
        assert_eq!(q.after.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["z", "new", "x", "y"]);
        assert_eq!(q.select_upcoming(SHOWN).unwrap().title, "z");
        assert_eq!(q.context_index, 0);
    }

    #[test]
    fn a_cleared_part_of_the_queue_comes_back() {
        let mut q = QueueModel::new();
        q.set_context("Mix".into(), CONTEXT.into(), ["a", "b"].map(track).into(), 0);
        q.after.extend(["y", "z"].map(track));
        q.add_to_queue(track("x"));
        q.clear(true);
        q.after.push(track("w"));
        assert!(q.undo_clear() && !q.undo_clear());
        assert_eq!(q.after.len(), 3);
        assert_eq!((q.after[0].title.as_str(), q.up_next.len()), ("y", 1));
        q.clear(false);
        q.set_context("Mix".into(), CONTEXT.into(), ["a", "b"].map(track).into(), 0);
        assert!(!q.undo_clear() && q.up_next.is_empty(), "another context has a queue of its own");
    }

    #[test]
    fn the_queue_follows_a_song_that_already_plays() {
        let mut q = QueueModel::new();
        let tracks: Vec<Track> = ["a", "b", "c"].map(track).into();
        q.set_context("Mix".into(), CONTEXT.into(), tracks.clone(), 0);
        q.advance_to(&tracks[1].uri);
        assert_eq!(q.context_index, 1);
        // Queued while c was already mixed in.
        q.play_next(track("x"));
        q.advance_to(&tracks[2].uri);
        assert_eq!((q.context_index, q.peek_next().unwrap().title.as_str()), (2, "x"));
    }

    /// Half a second of sound, four of silence and one of sound again. The registry knows it, and no list has it.
    pub(crate) const GAP: &str = "spotify:local:x:x:gap:5";

    fn no_cache() -> AudioCache {
        AudioCache::new(std::env::current_exe().unwrap().with_extension("no-cache"), 0)
    }

    /// Four local songs of three seconds, and a player that is neither heard nor signed in.
    pub(crate) fn play(start: usize) -> (Player, Vec<Track>) {
        static SONGS: std::sync::LazyLock<Vec<Track>> = std::sync::LazyLock::new(|| {
            let dir = std::env::current_exe().unwrap().with_extension("songs");
            for name in ["HOME", "XDG_DATA_HOME", "LOCALAPPDATA", "SPOTIFY_DBRTS"] {
                std::env::set_var(name, &dir);
            }
            std::env::set_var("SPOTIFY_ACCESS_TOKEN", "none");
            std::env::set_var("RUSTIFY_FIXTURE", &dir);
            std::fs::create_dir_all(&dir).unwrap();
            let _ = std::fs::remove_dir_all(no_cache().dir());
            let mut files: Vec<_> = ["a", "b", "c", "d", "gap"].map(|title| {
                let path = dir.join(format!("{title}.wav"));
                let (uri, frames, silent) = if title == "gap" { (GAP.into(), 44_000, 4_000..36_000) } else { (format!("spotify:local:x:x:{title}:3"), 24_000, 0..0) };
                let mut wav = b"RIFF".to_vec();
                wav.extend((frames as u32 * 2 + 36).to_le_bytes());
                wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
                wav.extend([8000u32, 16_000].map(u32::to_le_bytes).concat());
                wav.extend(b"\x02\0\x10\0data");
                wav.extend((frames as u32 * 2).to_le_bytes());
                wav.extend((0..frames).flat_map(|n| if silent.contains(&n) { [0; 2] } else { ((n % 80 - 40) as i16 * 200).to_le_bytes() }));
                std::fs::write(&path, wav).unwrap();
                rustify_core::local_files::LocalFile {
                    uri, path, title: title.into(),
                    artist: String::new(), album: String::new(), duration_ms: frames as u64 / 8, playable: true, disk: None,
                }
            }).into();
            files.push(longer::tests::song(&dir));
            rustify_core::local_files::save_registry(&files).unwrap();
            files.iter().take(4).map(|f| f.as_track()).collect()
        });
        let tracks = SONGS.clone();
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let session = rt.block_on(AuthSession::from_default()).unwrap();
        let player = Player::spawn_with(session, no_cache());
        player.play_context("Mix".into(), CONTEXT.into(), tracks.clone(), start);
        until(&player, "the start", |s| s.playing);
        assert_eq!(player.snapshot().audio_backend, "silent lab output");
        (player, tracks)
    }
    pub(crate) fn until(player: &Player, what: &str, mut done: impl FnMut(&PlayerState) -> bool) -> Arc<PlayerState> {
        let start = Instant::now();
        loop {
            let state = player.snapshot();
            if done(&state) {
                return state;
            }
            assert!(state.error.is_none(), "{:?}", state.error);
            assert!(start.elapsed() < Duration::from_secs(10), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub(crate) fn title(state: &PlayerState) -> &str {
        &state.now_playing.as_ref().unwrap().title
    }

    #[test]
    fn songs_on_this_computer_are_measured_when_they_play_and_when_they_are_next() {
        let (player, tracks) = play(0);
        let levels = no_cache().levels();
        until(&player, "both levels", |_| tracks[..2].iter().all(|t| levels.get(&t.uri).is_some()));
        let song = levels.get(&tracks[0].uri).unwrap().song;
        // A saw of 100 Hz with peaks at a quarter of full scale.
        assert!((-20. ..-14.).contains(&song.level) && (song.peak + 12.2).abs() < 0.1, "{song:?}");
        assert_eq!(levels.get(&tracks[1].uri).unwrap().song, song);
    }

    #[test]
    fn preview_does_not_replace_the_queue_or_resume_a_paused_song() {
        let (player, tracks) = play(0);
        player.set_repeat(RepeatMode::Track);
        player.set_shuffle(true);
        player.send(PlayerCommand::SetPaused(true));
        let before = until(&player, "paused", |s| s.paused && s.shuffle && s.repeat == RepeatMode::Track);
        let preview = || PlayerCommand::PreviewMix {
            songs: [1, 2].map(|i| (tracks[i].uri.clone(), tracks[i].duration_ms)),
            blend: blend(100),
        };
        player.send(preview());
        let during = until(&player, "overlap", |s| s.mix_preview.is_some_and(|p| p > 0.1));
        assert_eq!(title(&during), "a");
        assert_eq!(during.playback_generation, before.playback_generation);
        assert_eq!(during.finished_serial, before.finished_serial);
        assert!(during.paused && during.shuffle && during.repeat == RepeatMode::Track);
        player.send(PlayerCommand::StopMixPreview);
        let after = until(&player, "stop preview", |s| s.mix_preview.is_none());
        assert!(after.paused && !after.playing);
        assert_eq!(after.context_revision, before.context_revision);
        assert_eq!(after.upcoming.iter().map(|u| &u.track.uri).collect::<Vec<_>>(),
            before.upcoming.iter().map(|u| &u.track.uri).collect::<Vec<_>>());
        player.send(PlayerCommand::SetPaused(false));
        until(&player, "playing", |s| s.is_playing() && !s.held);
        player.send(preview());
        let overlap = until(&player, "another preview", |s| s.mix_preview.is_some_and(|p| p > 0.1));
        assert!(overlap.held);
        let done = until(&player, "automatic stop", |s| s.mix_preview.is_none() && s.position_ms > overlap.position_ms);
        assert_eq!(title(&done), "a");
        assert!(!done.held);
        assert_eq!(done.playback_generation, before.playback_generation);
    }

    #[test]
    fn a_clip_plays_over_and_over_next_to_a_paused_song() {
        let (player, tracks) = play(0);
        player.send(PlayerCommand::SetPaused(true));
        let before = until(&player, "paused", |s| s.paused);
        let path = rustify_core::local_files::path_for_uri(&tracks[1].uri).unwrap();
        let data = Arc::new(std::fs::read(path).unwrap());
        let clip = |muted| PlayerCommand::PlayClip { uri: tracks[1].uri.clone(), data: data.clone(), muted };
        player.send(clip(true));
        until(&player, "the clip", |s| s.clip.is_some_and(|c| c > 0.5));
        let again = until(&player, "its start again", |s| s.clip.is_some_and(|c| c < 0.3));
        assert!(again.paused && again.position_ms < before.position_ms + 300 && title(&again) == "a");
        assert_eq!((again.playback_generation, again.finished_serial), (before.playback_generation, before.finished_serial));
        player.send(PlayerCommand::StopClip);
        assert!(until(&player, "silence", |s| s.clip.is_none()).paused);
        // To play the song again ends the clip, and so does its own command.
        player.send(clip(false));
        until(&player, "the clip once more", |s| s.clip.is_some());
        player.send(PlayerCommand::TogglePause);
        until(&player, "the song", |s| s.clip.is_none() && s.is_playing());
    }

    #[test]
    fn a_taste_of_another_song_lets_the_playing_one_wait() {
        let (player, tracks) = play(0);
        let taste = |n: usize, at| PlayerCommand::Taste { uri: tracks[n].uri.clone(), data: None, at };
        let before = until(&player, "some of the song", |s| s.position_ms > 200);
        player.send(PlayerCommand::Taste { uri: "spotify:track:nowhere".into(), data: None, at: 0.5 });
        until(&player, "the song to go on", |s| s.taste.is_none() && s.position_ms > before.position_ms + 100);
        // They are three seconds long, which is all they have: every place is the start.
        player.send(taste(1, 0.5));
        let during = until(&player, "the other song", |s| s.taste.is_some_and(|(at, all)| at > 400 && all == 3000));
        std::thread::sleep(Duration::from_millis(100));
        let later = player.snapshot();
        assert!(later.is_playing() && title(&later) == "a" && later.position_ms <= during.position_ms + 30, "it waits, and still counts as playing");
        assert!(later.held && !before.held);
        assert_eq!((later.playback_generation, later.finished_serial, later.context_revision), (before.playback_generation, before.finished_serial, before.context_revision));
        // Between two songs, and at another place of its own.
        player.send(PlayerCommand::Swallow);
        let between = until(&player, "silence", |s| s.taste.is_none());
        std::thread::sleep(Duration::from_millis(60));
        assert!(player.snapshot().held && player.snapshot().position_ms <= between.position_ms + 30);
        player.send(taste(0, 0.));
        until(&player, "its own beginning", |s| s.taste.is_some_and(|t| t.0 < 300));
        player.seek_ms(1500);
        player.send(PlayerCommand::EndTaste);
        let after = until(&player, "the song again", |s| s.taste.is_none() && s.position_ms > 1600);
        assert!(after.is_playing() && title(&after) == "a" && !after.held);

        // A song that stood still does so afterwards, and to play it ends the taste.
        player.send(PlayerCommand::SetPaused(true));
        let paused = until(&player, "a pause", |s| s.paused);
        player.send(taste(2, 1.));
        until(&player, "the third song", |s| s.taste.is_some());
        player.send(PlayerCommand::EndTaste);
        let still = until(&player, "the end of it", |s| s.taste.is_none());
        std::thread::sleep(Duration::from_millis(60));
        assert!(still.paused && player.snapshot().position_ms <= paused.position_ms + 130);
        player.send(taste(2, 0.));
        until(&player, "the third song again", |s| s.taste.is_some());
        player.send(PlayerCommand::TogglePause);
        until(&player, "the song", |s| s.taste.is_none() && s.is_playing());
    }

    #[test]
    fn a_preview_sounds_the_way_the_song_does() {
        let (player, tracks) = play(0);
        player.send(PlayerCommand::SetPaused(true));
        until(&player, "paused", |s| s.paused);
        let mut keys = Transpose::default();
        keys.set(&tracks[1].uri, 3);
        player.set_transpose(keys);
        // Only that song has this key, so it is not the paused one that tells.
        let as_set = |what: &str, on: &dyn Fn(&PlayerState) -> bool| {
            until(&player, what, |s| {
                let live = player.equalizer().live();
                on(s) && live.shift == 3. && live.level != 1.
            });
        };
        let data = Arc::new(std::fs::read(rustify_core::local_files::path_for_uri(&tracks[1].uri).unwrap()).unwrap());
        player.send(PlayerCommand::PlayClip { uri: tracks[1].uri.clone(), data, muted: false });
        as_set("a clip", &|s| s.clip.is_some());
        player.send(PlayerCommand::Taste { uri: tracks[0].uri.clone(), data: None, at: 0. });
        until(&player, "a song in its own key", |s| s.taste.is_some() && player.equalizer().live().shift == 0.);
        player.send(PlayerCommand::Taste { uri: tracks[1].uri.clone(), data: None, at: 0. });
        as_set("a taste", &|s| s.taste.is_some());
        player.send(PlayerCommand::EndTaste);
        player.send(PlayerCommand::PreviewMix { songs: [2, 1].map(|i| (tracks[i].uri.clone(), tracks[i].duration_ms)), blend: blend(100) });
        as_set("a transition", &|s| s.mix_preview.is_some_and(|p| p > 0.));
    }

    #[test]
    fn live_drafts_follow_the_audible_pair_after_the_bar_changes_song() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks[..2]));
        let before = until(&player, "overlap", |s| s.mixing && s.position_ms >= 300);
        let edit = |blend, audition| PlayerCommand::EditMix {
            context_uri: CONTEXT.into(), songs: [0, 1].map(|i| (tracks[i].uri.clone(), tracks[i].duration_ms)),
            blend, audition,
        };
        // The UI can already have scheduled B -> C. A -> B is still editable.
        player.send(mix(&tracks[1..]));
        let changed = Blend { enter_ms: 900, loop_ms: 100, filter: FilterBlend::HighPass, ..blend(1500) };
        player.send(edit(Some(changed), true));
        let after = until(&player, "live timing", |s| {
            assert!(s.mix_preview.is_none());
            s.mixing_from.as_ref().is_some_and(|(a, b)| a == &tracks[0].uri && *b == changed) && s.position_ms >= 700
        });
        assert_eq!(title(&after), "b");
        assert_eq!(before.playback_generation, after.playback_generation);
        assert_eq!(before.finished_serial, after.finished_serial);
        assert_eq!(after.duration_ms, 1500);
        player.send(edit(Some(blend(1500)), false));
        until(&player, "discard", |s| s.mixing_from.as_ref().is_some_and(|(_, b)| *b == blend(1500)));
        player.send(edit(None, true));
        let dry = until(&player, "no transition", |s| !s.mixing);
        assert!(dry.mixing_from.is_none() && dry.mix_preview.is_none() && dry.is_playing());
        assert_eq!(dry.playback_generation, before.playback_generation);
        player.send(edit(Some(blend(1500)), false));
        let restored = until(&player, "discard no transition", |s| s.mixing && s.position_ms > dry.position_ms);
        assert!(restored.mix_preview.is_none() && restored.is_playing());
        assert_eq!(restored.playback_generation, before.playback_generation);
    }

    #[test]
    fn editing_an_audition_keeps_its_clock_and_main_transport() {
        let (player, tracks) = play(0);
        let edit = |b| PlayerCommand::EditMix {
            context_uri: CONTEXT.into(), songs: [1, 2].map(|i| (tracks[i].uri.clone(), tracks[i].duration_ms)),
            blend: Some(b), audition: true,
        };
        let b = Blend { length_ms: 2000, ..blend(500) };
        player.send(edit(b));
        let started = until(&player, "audition", |s| s.mix_preview.is_some_and(|p| p > 0.15));
        let before = started.mix_preview.unwrap();
        for i in 1..=12 {
            player.send(edit(Blend { enter_ms: b.enter_ms + i * 10, loop_ms: 100, ..b }));
        }
        until(&player, "continued audition", |s| {
            assert!(s.mix_preview.is_some_and(|p| p + 0.001 >= before), "restarted: {:?}", s.mix_preview);
            assert_eq!(s.position_ms, started.position_ms);
            s.mix_preview.unwrap() > before + 0.1
        });
        player.send(PlayerCommand::StopMixPreview);
        let resumed = until(&player, "resume", |s| s.mix_preview.is_none() && s.position_ms > started.position_ms);
        assert!(resumed.is_playing());
        assert_eq!(resumed.playback_generation, started.playback_generation);
    }

    #[test]
    fn seeking_to_the_end_of_the_mix_scale_cues_the_next_song() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks));
        let shortened = until(&player, "the shortened scale", |s| s.duration_ms == 1500);
        player.seek_ms(shortened.duration_ms);
        let next = until(&player, "the incoming song", |s| title(s) == "b" && s.playing && !s.audio_loading);
        assert_eq!(next.playback_generation, shortened.playback_generation + 1);
        assert!((500..800).contains(&next.position_ms), "{}", next.position_ms);
    }

    #[test]
    fn a_blend_cuts_the_outgoing_scale_and_hands_over_at_its_start() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks[..2]));
        let before = until(&player, "the shortened first song", |s| {
            assert!(!s.audio_loading && title(s) == "a");
            s.duration_ms == 1500
        });
        assert!(before.position_ms < 1500, "{}", before.position_ms);
        let after = until(&player, "the blend", |s| {
            assert!(!s.audio_loading && s.playing);
            if title(s) != "b" {
                return false;
            }
            assert!(s.mixing, "handed over without a blend");
            true
        });
        assert!((500..1500).contains(&after.position_ms), "{}", after.position_ms);
        assert_eq!(after.playback_generation, before.playback_generation + 1);
        assert_eq!(after.finished_serial, before.finished_serial + 1);
        assert_eq!((after.context_index, after.upcoming.len(), after.duration_ms), (1, 2, 3000));
        assert_eq!(after.format_label, "Local file · 8.0 kHz");
        assert!(after.ab_repeat_available);
        until(&player, "the end of the blend", |s| {
            assert!(!s.audio_loading && title(s) == "b");
            !s.mixing
        });
        // Nothing is known about b and c.
        let end = until(&player, "the next song", |s| {
            assert!(!s.mixing);
            title(s) == "c" && s.playing
        });
        assert_eq!(end.playback_generation, after.playback_generation + 1);
        assert_eq!(end.finished_serial, after.finished_serial + 1);
    }

    #[test]
    fn a_short_seek_and_loop_notify_after_the_output_accepts_them() {
        let (player, _) = play(0);
        player.send(PlayerCommand::SetPaused(true));
        let paused = until(&player, "pause", |s| s.paused && s.ab_repeat_available);
        player.seek_ms(200);
        let a = until(&player, "short seek", |s| s.seek_serial != paused.seek_serial);
        assert_eq!((a.position_ms, a.playback_generation), (200, paused.playback_generation));
        player.send(PlayerCommand::SetAbRepeat { generation: a.playback_generation, action: AbRepeatAction::SetStart });
        let marked = until(&player, "A", |s| matches!(s.ab_repeat, AbRepeat::Start(_)));
        player.seek_ms(850);
        let b = until(&player, "B position", |s| s.seek_serial != marked.seek_serial);
        assert_eq!(b.position_ms, 850);
        player.send(PlayerCommand::SetAbRepeat { generation: b.playback_generation, action: AbRepeatAction::SetEnd });
        let looping = until(&player, "loop markers", |s| s.ab_repeat.bounds().is_some() && s.seek_serial != b.seek_serial);
        let (start, end) = looping.ab_repeat.bounds().unwrap();
        assert!((500..1500).contains(&(end - start)));
        assert!(looping.paused);
        player.send(PlayerCommand::SetPaused(false));
        let looped = until(&player, "short loop jump", |s| s.seek_serial != looping.seek_serial);
        assert!(looped.is_playing() && looped.position_ms < end);
    }

    #[test]
    fn a_seek_another_output_or_next_leaves_a_blend_cleanly() {
        let (player, tracks) = play(0);
        player.send(mix(&tracks));
        until(&player, "the blend", |s| s.mixing);
        player.seek_ms(200);
        let state = until(&player, "the seek", |s| !s.mixing);
        assert!(title(&state) == "b" && state.position_ms < 1500, "{} at {}", title(&state), state.position_ms);
        until(&player, "the blend again", |s| s.mixing);
        until(&player, "the handover", |s| title(s) == "c" && s.mixing);
        player.send(PlayerCommand::SetOutput(Some("Speakers".into())));
        let state = until(&player, "the other output", |s| !s.mixing && s.playing && !s.audio_loading);
        assert!(title(&state) == "c" && state.position_ms >= 500 && state.position_ms < 2500, "{} at {}", title(&state), state.position_ms);
        player.next();
        let state = until(&player, "next", |s| title(s) == "d" && s.playing);
        assert!(!state.mixing && state.position_ms < 1500);
    }

    #[test]
    fn a_song_goes_on_when_its_output_becomes_ours_alone() {
        let (player, _) = play(0);
        let state = until(&player, "half a second", |s| s.position_ms > 500);
        assert_eq!(state.exclusive, None);
        let (own, taken) = (exclusive_id(Some("Headphones")), exclusive_id(Some("Speakers")));
        player.send(PlayerCommand::SetOutput(Some(own)));
        let state = until(&player, "the output of its own", |s| s.exclusive.is_some() && !s.audio_loading);
        assert!(matches!(state.exclusive, Some(Exclusive::Held { rate: 44_100, .. })), "{:?}", state.exclusive);
        let state = until(&player, "the same place", |s| s.playing && s.position_ms > 0);
        assert!(title(&state) == "a" && state.position_ms > 400, "{} at {}", title(&state), state.position_ms);
        // Another program was there first, and the music plays all the same.
        player.send(PlayerCommand::SetOutput(Some(taken)));
        until(&player, "a no", |s| s.exclusive == Some(Exclusive::Refused(Refusal::InUse)) && s.playing && s.position_ms > 600);
        player.send(PlayerCommand::SetOutput(None));
        until(&player, "the shared one", |s| s.exclusive.is_none() && s.playing);
    }

    #[test]
    fn a_song_goes_on_as_far_as_the_speaker_that_plays_it() {
        let (player, tracks) = play(0);
        until(&player, "half a second", |s| s.position_ms > 500);
        let jumps = CLOCK.jumps();
        CLOCK.hold(true);
        player.send(PlayerCommand::SetOutput(Some(AWAY.into())));
        let state = until(&player, "the speaker", |s| s.audio_backend == "a speaker in the network" && s.playing);
        assert!(CLOCK.jumps() > jumps, "it is told where to begin");
        let from = state.position_ms;
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(player.snapshot().position_ms, from, "it waits for the speaker");
        player.set_volume(0.15);
        let state = until(&player, "the volume of the speaker", |s| s.volume == 0.15);
        assert!(state.volumes.values().all(|v| *v != 0.15), "no device here gets that: {:?}", state.volumes);
        CLOCK.hold(false);
        // On a busy computer the song may be far along by now, and it is short.
        let far = 3000u64.saturating_sub(from).min(2000) / 2;
        CLOCK.differs(far as i64);
        let state = until(&player, "the place of the speaker", |s| title(s) != "a" || s.position_ms > from + far);
        assert!(title(&state) == "a" && state.position_ms < from + far + 900, "{from}, {far}, {}", state.position_ms);
        // A song of Spotify cannot follow, and the queue goes past it.
        let song = |uri: &str| Track { uri: uri.into(), title: uri.into(), playable: true, duration_ms: 3000, ..Default::default() };
        player.play_next(song("spotify:track:x"));
        player.next();
        until(&player, "the next file", |s| title(s) == "b" && s.playing);
        player.play_track(song("spotify:track:x"));
        let start = Instant::now();
        let refused = |is: bool| {
            while (player.snapshot().error.as_deref() == Some(ONLY_FILES)) != is {
                assert!(start.elapsed() < Duration::from_secs(10), "refused: {is}");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        refused(true);
        assert!(!player.snapshot().is_on());
        player.play_context("Mix".into(), CONTEXT.into(), tracks, 2);
        refused(false);
        until(&player, "a file again", |s| title(s) == "c" && s.playing);
        player.send(PlayerCommand::SetOutput(None));
        until(&player, "this computer", |s| title(s) == "c" && s.audio_backend == "silent lab output" && s.playing);
    }

    #[test]
    fn a_song_goes_on_when_its_voice_is_turned_down() {
        let (player, _) = play(0);
        until(&player, "half a second", |s| s.position_ms > 500);
        player.send(PlayerCommand::SetVoice(0.));
        let state = until(&player, "word that there is only a middle", |s| s.one_sided && s.position_ms > 900);
        assert!(title(&state) == "a" && state.playing);
        assert_eq!(player.equalizer().live().voice, 0., "so nothing is taken away");
        player.send(PlayerCommand::SetVoice(f32::NAN));
        let state = until(&player, "the next song", |s| title(s) == "b" && s.playing);
        assert!(state.error.is_none());
    }

    #[test]
    fn a_blend_can_be_called_off_until_it_begins() {
        let (player, tracks) = play(0);
        // It is ready by then.
        let ready = |player: &Player| until(player, "a second", |s| s.position_ms > 1000);
        let no_blend = |player: &Player, next: &str| {
            let state = until(player, "the next song", |s| {
                assert!(!s.mixing);
                title(s) == next && s.playing
            });
            assert!(state.position_ms < 500, "from its start");
        };
        player.send(mix(&tracks));
        ready(&player);
        player.send(PlayerCommand::SetMix { context_uri: CONTEXT.into(), blends: HashMap::new() });
        no_blend(&player, "b");
        // A file that is not there.
        let mut gone = tracks[2].clone();
        gone.uri.push('x');
        player.play_next(gone.clone());
        player.send(mix(&[tracks[1].clone(), gone, tracks[3].clone()]));
        ready(&player);
        until(&player, "the end", |s| {
            assert!(!s.mixing);
            s.position_ms > 2500 && s.duration_ms == 3000
        });
        player.send(PlayerCommand::ClearQueue { after: false });
        no_blend(&player, "c");
        player.send(mix(&tracks));
        ready(&player);
        let generation = player.snapshot().playback_generation;
        player.send(PlayerCommand::SetAbRepeat { generation, action: AbRepeatAction::SetStart });
        no_blend(&player, "d");
    }

    pub(crate) fn engine() -> (Engine, Sender<PlayerCommand>) {
        let (tx, rx) = mpsc::channel();
        let dir = std::env::temp_dir().join(format!("rustify-engine-{}", std::process::id()));
        let cache = AudioCache::new(dir, 1 << 20);
        let loader = Loader::new(ApiClient::new("test"), cache.clone()).unwrap();
        let engine = Engine::new(Default::default(), rx, loader, cache, Arc::new(EqShared::new()));
        (engine, tx)
    }

    #[test]
    fn published_transport_changes_wake_without_a_playback_timer() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut engine, _) = engine();
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let snapshot = engine.shared.clone();
        let _ = engine.playback_wake.callback.set(Box::new(move || {
            // Callbacks must see the published state and not hold its mutex.
            assert!(snapshot.try_lock().is_ok());
            seen.fetch_add(1, Ordering::Relaxed);
        }));
        engine.state.now_playing = Some(track("a"));
        engine.state.playing = true;
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
        engine.playback_wake.acknowledge();
        for _ in 0..500 {
            engine.state.position_ms += 25;
            engine.publish();
        }
        assert_eq!(calls.swap(0, Ordering::Relaxed), 0);
        let clock_serial = engine.shared.lock().unwrap().clock_serial;
        engine.state.paused = true;
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
        // No unbounded queue of wakes, but preserve missed clock changes.
        engine.state.paused = false;
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 0);
        assert_eq!(engine.shared.lock().unwrap().clock_serial, clock_serial + 2);
        engine.playback_wake.acknowledge();
        assert!(!engine.accept_seek(engine.state.position_ms + 200, Err("failed".into()), true));
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 0, "failed seek");
        assert!(engine.accept_seek(engine.state.position_ms + 200, Ok(()), true));
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1, "short seek");
        engine.playback_wake.acknowledge();
        assert!(engine.accept_seek(engine.state.position_ms - 500, Ok(()), true));
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1, "short loop jump");
        engine.playback_wake.acknowledge();
        for n in 1..100 {
            engine.state.volume = n as f32 / 100.;
            engine.publish();
        }
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1, "slider burst coalesces");
        engine.playback_wake.acknowledge();
        engine.state.now_playing = Some(track("b"));
        engine.publish();
        assert_eq!(calls.swap(0, Ordering::Relaxed), 1);
    }

    /// A track that is loading and will never arrive.
    fn loading() -> (Engine, Sender<PlayerCommand>, Arc<Load>) {
        let (mut engine, tx) = engine();
        let tracks = vec![track("a"), track("b")];
        engine.queue.set_context("list".into(), "spotify:album:x".into(), tracks, 0);
        engine.begin_track(track("a"));
        let load = engine.loader.stalled("spotify:track:a");
        engine.active = Some(load.clone());
        (engine, tx, load)
    }

    #[test]
    fn commands_work_while_a_download_hangs() {
        let (mut engine, tx, load) = loading();
        tx.send(PlayerCommand::Next).unwrap();
        let start = Instant::now();
        assert!(engine.wait_for_load(&load).is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(engine.pending.as_ref().unwrap().title, "b");

        let (mut engine, tx, load) = loading();
        tx.send(PlayerCommand::Stop).unwrap();
        assert!(engine.wait_for_load(&load).is_none());
        assert!(engine.stop_requested && engine.pending.is_none());
        engine.release_load(None);
        assert!(load.is_done());
    }

    #[test]
    fn the_sleep_timer_can_pause_a_loading_track() {
        let (mut engine, tx, load) = loading();
        assert!(engine.state.is_on() && !engine.state.is_playing());
        tx.send(PlayerCommand::SetPaused(true)).unwrap();
        assert!(engine.wait_for_load(&load).is_none());
        assert!(engine.state.paused && !engine.state.is_on());
        assert!(engine.pending.is_none());
    }

    #[test]
    fn pausing_a_loading_track_holds_it_and_pausing_again_continues() {
        let (mut engine, tx, load) = loading();
        engine.pending_seek = Some(5000);
        tx.send(PlayerCommand::TogglePause).unwrap();
        assert!(engine.wait_for_load(&load).is_none());
        assert!(engine.pending.is_none());
        assert!(engine.state.paused && !engine.state.audio_loading);
        assert_eq!(engine.state.position_ms, 5000);
        assert_eq!(engine.pending_seek, Some(5000));
        assert!(!load.is_done(), "the download goes on");

        // Next and pause in one go: the new track is the one that is held.
        let (mut engine, tx, load) = loading();
        tx.send(PlayerCommand::Next).unwrap();
        tx.send(PlayerCommand::TogglePause).unwrap();
        assert!(engine.wait_for_load(&load).is_none());
        assert!(engine.pending.is_none() && engine.state.paused);
        assert_eq!(engine.state.now_playing.as_ref().unwrap().title, "b");

        // Two quick presses cancel each other out.
        let (mut engine, tx, load) = loading();
        tx.send(PlayerCommand::TogglePause).unwrap();
        tx.send(PlayerCommand::TogglePause).unwrap();
        assert!(engine.wait_for_load(&load).is_none());
        assert_eq!(engine.pending.as_ref().unwrap().title, "a");
        assert!(!engine.state.paused);
    }

    #[test]
    fn switching_tracks_drops_only_the_old_download() {
        let (mut engine, _tx, load) = loading();
        engine.release_load(Some("spotify:track:a"));
        assert!(!load.is_done() && engine.active.is_some());
        engine.release_load(Some("spotify:track:b"));
        assert!(load.is_done() && engine.active.is_none());
    }

    #[test]
    fn a_broken_cache_entry_is_removed() {
        let (engine, _tx) = engine();
        engine.cache.put("spotify:track:broken", 2, &[9; 500]).unwrap();
        assert!(engine.open_cached("spotify:track:broken").is_none());
        assert!(engine.cache.open("spotify:track:broken").is_none());
        let _ = std::fs::remove_dir_all(engine.cache.dir());
    }

    #[test]
    fn a_relink_that_could_not_be_asked_for_is_asked_again() {
        // Without a token the request fails before it is sent.
        let sp = SpClient::new(ApiClient::new(""));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let uri = "spotify:track:no-answer";
        assert_eq!(rt.block_on(resolve_track_uri(&sp, uri)), uri);
        assert_eq!(known_relink(uri), None);
    }

    #[test]
    fn a_song_that_is_gone_is_not_another_one() {
        // Two seconds of silence, 8 kHz mono.
        let mut wav = b"RIFF".to_vec();
        wav.extend(32_036u32.to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8_000u32.to_le_bytes());
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(32_000u32.to_le_bytes());
        wav.resize(44 + 32_000, 0);
        let audio = StreamDecoder::bytes(Arc::new(wav), "wav").unwrap();
        let song = |playable, duration_ms| Track { playable, duration_ms, ..track("a") };
        assert!(is_other_song(&song(false, 180_000), &audio));
        assert!(!is_other_song(&song(false, 3_000), &audio));
        assert!(!is_other_song(&song(false, 0), &audio));
        // One that plays as itself is left alone.
        assert!(!is_other_song(&song(true, 180_000), &audio));
    }

    #[test]
    fn a_timed_out_automatic_track_is_skipped_and_announced() {
        let (mut engine, _tx) = engine();
        engine.load_timeout = Duration::from_millis(60);
        let a = track("a");
        let mut b = track("b");
        b.uri = "local:file:b".into();
        engine.queue.auto_advance = true;
        engine.queue.set_context("list".into(), "spotify:album:x".into(), vec![a.clone(), b], 0);
        let load = engine.loader.stalled(&a.uri);
        engine.active = Some(load);
        engine.pending_auto = true;
        engine.start_pending(a);
        assert_eq!(engine.state.notice_serial, 1);
        assert!(engine.state.notice.as_deref().is_some_and(|n| n.starts_with("Skipped track")));
        assert_eq!(engine.auto_skips, 2, "both the stalled and the broken local track were skipped");
        assert!(engine.state.error.is_some());
    }

    #[test]
    fn a_timed_out_track_the_user_picked_reports_its_error() {
        let (mut engine, _tx) = engine();
        engine.load_timeout = Duration::from_millis(60);
        let a = track("a");
        engine.queue.auto_advance = true;
        engine.queue.set_context("list".into(), "spotify:album:x".into(), vec![a.clone(), track("b")], 0);
        let load = engine.loader.stalled(&a.uri);
        engine.active = Some(load);
        engine.start_pending(a);
        assert_eq!(engine.state.notice_serial, 0);
        assert!(engine.state.error.as_deref().is_some_and(|e| e.contains("track load timed out")));
        assert_eq!(engine.state.now_playing.as_ref().unwrap().title, "a");
        assert_eq!(engine.queue.peek_next().unwrap().title, "b", "a manual pick is not skipped");
    }

    #[test]
    fn stopping_or_pausing_a_stalled_load_does_not_skip_the_track() {
        let (mut stopped, stop_tx) = engine();
        stopped.load_timeout = Duration::from_millis(60);
        let a = track("a");
        stopped.queue.auto_advance = true;
        stopped.queue.set_context("list".into(), "spotify:album:x".into(), vec![a.clone(), track("b")], 0);
        let load = stopped.loader.stalled(&a.uri);
        stopped.active = Some(load);
        stopped.pending_auto = true;
        stop_tx.send(PlayerCommand::Stop).unwrap();
        stopped.start_pending(a.clone());
        assert_eq!(stopped.state.notice_serial, 0);
        assert!(stopped.state.error.is_none());
        assert!(stopped.state.now_playing.is_some() && !stopped.state.audio_loading && !stopped.state.playing);
        assert_eq!(stopped.auto_skips, 0);

        let (mut paused, pause_tx) = engine();
        paused.load_timeout = Duration::from_millis(60);
        paused.queue.auto_advance = true;
        paused.queue.set_context("list".into(), "spotify:album:x".into(), vec![a.clone(), track("b")], 0);
        let load = paused.loader.stalled(&a.uri);
        paused.active = Some(load);
        paused.pending_auto = true;
        pause_tx.send(PlayerCommand::TogglePause).unwrap();
        paused.start_pending(a);
        assert_eq!(paused.state.notice_serial, 0);
        assert!(paused.state.error.is_none());
        assert!(paused.state.paused && !paused.state.audio_loading);
        assert_eq!(paused.auto_skips, 0);
        assert!(paused.active.is_some(), "a paused download goes on");
    }

    #[test]
    fn a_broken_stream_releases_its_download() {
        let (mut engine, _tx) = engine();
        engine.queue.set_context(
            "list".into(),
            "spotify:album:x".into(),
            vec![track("a")],
            0,
        );
        let audio = rustify_audio::GrowingAudio::in_memory();
        audio
            .push(&vec![9; rustify_audio::growing::START_BYTES as usize])
            .unwrap();
        let load = engine.loader.stalled("spotify:track:a");
        load.ready(2, audio);
        engine.active = Some(load);
        engine.start_pending(track("a"));
        assert!(engine.active.is_none());
        assert!(engine
            .state
            .error
            .as_deref()
            .is_some_and(|e| e.contains("unrecognized cached audio")));
    }

    #[test]
    fn a_lost_output_resumes_at_the_same_place() {
        let (mut engine, _tx) = engine();
        engine.begin_track(track("a"));
        engine.state.playing = true;
        engine.reopen_output(42_000);
        assert_eq!(engine.pending.take().unwrap().title, "a");
        assert_eq!(engine.pending_seek, Some(42_000));
        for _ in 0..4 {
            engine.state.playing = true;
            engine.reopen_output(42_000);
        }
        assert!(engine.state.error.is_some() && !engine.state.playing);

        // A paused track stays paused.
        engine.device_losses.clear();
        engine.pending = None;
        engine.state.playing = false;
        engine.reopen_output(1_000);
        assert!(engine.pending.is_none());
    }

    #[test]
    fn only_automatic_tracks_are_skipped_when_broken() {
        let (mut engine, _tx) = engine();
        engine.queue.auto_advance = true;
        let tracks = vec![track("a"), track("b")];
        engine.queue.set_context("list".into(), "spotify:album:x".into(), tracks, 0);
        assert!(engine.skip_broken(false, &track("a")).is_none());
        assert_eq!(engine.skip_broken(true, &track("a")).unwrap().title, "b");
    }

    #[test]
    fn songs_that_may_have_another_edition_are_tried_once() {
        let (mut engine, _tx) = engine();
        engine.queue.auto_advance = true;
        engine.queue.repeat = RepeatMode::Context;
        let doubtful = |n: usize| Track { playable: false, duration_ms: 180_000, ..track(&format!("x{n}")) };
        let gone = Track { playable: false, duration_ms: 0, ..track("gone") };
        let mut tracks = vec![track("a"), gone];
        tracks.extend((0..12).map(doubtful));
        tracks.push(track("b"));
        engine.queue.set_context("list".into(), "spotify:playlist:x".into(), tracks, 0);
        let mut now = engine.queue.next_track(true).unwrap();
        assert_eq!(now.title, "x0", "tried, as a click on it would");
        for _ in 0..12 {
            now = engine.skip_broken(true, &now).unwrap();
        }
        assert_eq!(now.title, "b", "more of them than are skipped otherwise");
        assert_eq!(engine.queue.next_track(true).unwrap().title, "a");
        assert_eq!(engine.queue.peek_next().unwrap().title, "b", "not again");
    }

    #[test]
    fn without_autoplay_the_context_still_plays_to_its_end() {
        let (mut engine, _tx) = engine();
        engine.queue.set_context("artist".into(), "spotify:artist:x".into(), vec![track("a"), track("b")], 0);
        assert!(engine.can_autoplay());
        engine.queue.append_autoplay(vec![track("c"), track("d")]);
        engine.apply_meta_command(PlayerCommand::SetAutoplay(false));
        assert!(!engine.can_autoplay());
        assert!(engine.queue.auto_advance, "that is another setting");
        assert_eq!(engine.queue.next_track(true).unwrap().title, "b");
        assert!(engine.queue.next_track(true).is_none(), "the radio is gone from the queue");
        engine.apply_meta_command(PlayerCommand::SetAutoplay(true));
        assert_eq!(engine.queue.append_autoplay(vec![track("c")]), 1, "and may come back");
    }

    #[test]
    fn a_song_can_begin_in_the_middle() {
        let (mut engine, tx, _load) = loading();
        tx.send(PlayerCommand::PlayTrack(track("b"))).unwrap();
        tx.send(PlayerCommand::SeekMs(12_000)).unwrap();
        assert!(engine.drain_during_load());
        assert_eq!((engine.pending.as_ref().unwrap().title.as_str(), engine.pending_seek), ("b", Some(12_000)));
        assert!(engine.pending_seek_notify);
        // The outstanding seek belongs to b, not the a snapshot sent before b begins.
        assert_eq!(engine.shared.lock().unwrap().seek_serial, 0);
        engine.apply_meta_command(PlayerCommand::PlayTrack(track("c")));
        assert!(engine.pending_seek.is_none() && !engine.pending_seek_notify);
    }

    #[test]
    fn a_quality_reload_fetches_the_track_again_from_where_it_was() {
        let (mut engine, tx, load) = loading();
        engine.pending_seek = Some(1500);
        tx.send(PlayerCommand::ReloadAudio).unwrap();
        assert!(engine.drain_during_load());
        assert!(load.is_done(), "the old quality's download is dropped");
        assert_eq!(engine.pending.as_ref().unwrap().title, "a");
        assert_eq!(engine.pending_seek, Some(1500));
        assert!(!engine.pending_auto && !engine.pending_paused);
    }
}
