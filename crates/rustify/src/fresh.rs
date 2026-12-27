//! Keeps the same songs from coming again and again. The file with what was listened to says when a song was heard
//! last, and shuffle, radio and autoplay go by that. It knows this computer only.
use super::*;
use rustify_player::{now_secs, Freshness, Heard};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::sync::mpsc;

/// How far back the record goes: a little further than anything asks.
const BACK: u64 = 32 * 86_400;
/// No more than this of the end of the file is read. That is a year of listening, or more.
const MOST: u64 = 8 << 20;

/// For how many days the listener can be spared from a song.
const DAYS: [u32; 4] = [0, 1, 7, 30];

/// When each song was heard last.
#[derive(Default)]
pub struct Record {
    heard: Arc<Heard>,
    coming: Option<mpsc::Receiver<Heard>>,
}

/// What the lines of the file say about the time after `since`, in seconds since 1970.
fn read(file: PathBuf, since: u64) -> Heard {
    let mut heard = Heard::default();
    let Ok(mut file) = std::fs::File::open(file) else { return heard };
    let from = file.metadata().map_or(0, |m| m.len()).saturating_sub(MOST);
    // The rest of a line that began before is none, and is left out like one that was cut off by a crash.
    _ = file.seek(SeekFrom::Start(from));
    for line in std::io::BufReader::new(file.take(MOST)).split(b'\n').map_while(Result::ok) {
        let Ok(p) = serde_json::from_slice::<stats::Piece>(&line) else { continue };
        if p.play && !p.speech && p.at >= since {
            note(&mut heard, &p)
        }
    }
    heard
}
fn note(heard: &mut Heard, p: &stats::Piece) {
    heard.note(&p.uri, &p.title, p.by.first().map_or("", |a| &a.1), p.at)
}

#[cfg(test)]
impl Desk {
    /// Whether it is on record that a song was heard within a day.
    pub fn heard_lately(&self, t: &Track) -> bool {
        Freshness { days: 1, ..self.freshness() }.too_soon(t, now_secs())
    }
}
impl Desk {
    /// How the listener wants songs that were heard lately to be treated.
    fn freshness(&self) -> Freshness {
        Freshness { fewer: !self.extra.plain_shuffle, days: self.extra.spare_days, heard: self.v.fresh.heard.clone() }
    }
    pub fn send_freshness(&self, anew: bool) {
        self.player.send(PlayerCommand::SetFreshness { to: self.freshness(), anew })
    }
    /// Reads when songs were heard. Until that is done nothing counts as heard.
    pub fn read_heard(&mut self) {
        self.send_freshness(false);
        let Some(file) = self.v.meter.file.clone() else { return };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(read(file, now_secs().saturating_sub(BACK))));
        self.v.fresh.coming = Some(rx)
    }
    /// Takes over what was read, and each song that counts as played from then on.
    pub fn follow_heard(&mut self) {
        if let Some(coming) = &self.v.fresh.coming {
            match coming.try_recv() {
                Ok(heard) => {
                    self.v.fresh.coming = None;
                    Arc::make_mut(&mut self.v.fresh.heard).add(&heard);
                    self.send_freshness(true)
                }
                Err(mpsc::TryRecvError::Disconnected) => self.v.fresh.coming = None,
                Err(_) => (),
            }
        }
        if let Some(p) = self.v.meter.counted.take() {
            note(Arc::make_mut(&mut self.v.fresh.heard), &p);
            self.send_freshness(false)
        }
    }
    /// What was listened to is forgotten, and with it when.
    pub fn forget_heard(&mut self) {
        self.v.fresh = Record::default();
        self.send_freshness(false)
    }

    /// Plays a list from its button. With shuffle on it begins anywhere, and not with its first song each time.
    pub fn start_list(&mut self, label: &str, uri: &str, ts: &[Track]) {
        let at = if self.player.snapshot().shuffle && !uri.starts_with("spotify:show:") {
            self.anywhere(uri, ts)
        } else if self.is_radio(label, uri) {
            let (out, fresh, now) = (self.left_out(uri, ts), self.freshness(), now_secs());
            let plays = |t: &&Track| t.is_playable() && !self.track_blocked(t) && !out.contains(&t.uri);
            let first = ts.iter().position(|t| plays(&t) && !fresh.too_soon(t, now));
            first.or_else(|| ts.iter().position(|t| plays(&t))).unwrap_or(0)
        } else {
            let out = self.left_out(uri, ts);
            ts.iter().position(|t| !out.contains(&t.uri)).unwrap_or(0)
        };
        self.start(label, uri, ts, at)
    }
    /// Plays a list shuffled.
    pub fn start_shuffled(&mut self, label: &str, uri: &str, ts: &[Track]) {
        self.player.set_shuffle(true);
        let at = self.anywhere(uri, ts);
        self.start(label, uri, ts, at)
    }
    /// Where a shuffled list begins.
    pub fn anywhere(&mut self, uri: &str, ts: &[Track]) -> usize {
        let out = self.left_out(uri, ts);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        self.freshness().first(ts, now_secs(), nanos, |t| t.is_playable() && !self.track_blocked(t) && !out.contains(&t.uri))
    }

    /// A radio is a playlist that Spotify made. One that was not opened as a radio here is known by its name.
    fn is_radio(&self, label: &str, uri: &str) -> bool {
        self.v.radios.values().any(|r| r == uri) || uri.starts_with("spotify:playlist:37i9dQZF1E") && label.to_lowercase().contains("radio")
    }
    /// The songs of a radio behind the one at `start`, with those at the end that the listener wants to be spared
    /// from. Other lists stay in their order.
    pub fn radio_order(&self, label: &str, uri: &str, ts: Vec<Track>, start: usize) -> Vec<Track> {
        if self.is_radio(label, uri) { self.freshness().put_last(ts, start + 1, now_secs()) } else { ts }
    }

    /// The settings below the one for shuffle.
    pub fn fresh_settings(&mut self, ui: &mut Ui) {
        let modes = [tr("Fewer repeats"), tr("Standard")];
        if let Some(b) = self.setting_of(ui, tr("Shuffle mode"), &modes) {
            let mut mode = self.extra.plain_shuffle as usize;
            if ui.in_rect("shuffle-mode", b, |ui| ui.add(Segmented::new(&mut mode, &modes).width(b.width()))).changed() {
                self.extra.plain_shuffle = mode == 1;
                self.send_freshness(true);
                self.save()
            }
            let what = if self.extra.plain_shuffle {
                tr("Any order is as likely as any other.")
            } else {
                tr("Songs you heard lately come later, and songs by one artist are kept apart.")
            };
            if self.v.settings_query.trim().is_empty() {
                ui.styled_text(what, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
            }
        }
        let times = [tr("Off"), tr("1 day"), tr("1 week"), tr("1 month")];
        if let Some(b) = self.setting_of(ui, tr("Avoid recently heard songs"), &times) {
            let mut at = DAYS.iter().position(|d| *d == self.extra.spare_days).unwrap_or(0);
            if ui.in_rect("spare-days", b, |ui| ui.add(Segmented::new(&mut at, &times).width(b.width()))).changed() {
                self.extra.spare_days = DAYS[at];
                self.send_freshness(true);
                self.save()
            }
            if self.v.settings_query.trim().is_empty() {
                let s = tr("Shuffle and radio play them last, and autoplay leaves them out. Only what was played on this computer counts.");
                ui.styled_text(s, TextStyle::new(14.).wrap(ui.available_width()), muted_color());
            }
        }
    }
}
