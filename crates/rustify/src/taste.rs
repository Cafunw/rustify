//! A taste of a song. With Alt held the row under the pointer is heard, from its beginning at the left to its end
//! at the right, and so is the line of the time while it is dragged. What plays waits meanwhile.
use super::*;
use rust_glass::animation::SpringRect;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::feed;
use rustify_player::{Bands, TASTE_END};
use std::time::Instant;

/// The pointer rests on a row for so long before its song is asked for, so a quick way over a list asks for none.
const RESTS: f64 = 0.15;
/// What plays goes on after so long beside all rows.
const LEAVES: f64 = 0.4;
/// Between two places of a song, which are pieces to hear and not a noise.
const PIECE: f64 = 0.12;
/// So far the pointer goes before Alt counts, which may have been pressed for something else.
const MOVED: f32 = 4.;
/// The sounds that are kept, of half a minute each.
const KEPT: usize = 8;
/// Afterwards they are kept for so long.
const FORGETS: f64 = 30.;
/// After so long a song that could not be loaded is asked for again.
const AGAIN: f64 = 10.;

/// Where the sound of a song comes from.
pub enum Sound {
    Disk,
    File(Arc<Vec<u8>>),
    /// There is none.
    Missing,
}
pub enum News {
    /// The addresses of previews. Those of songs without one are empty.
    Links(HashMap<String, String>),
    /// Nothing if it could not be loaded.
    Sound(String, Option<Sound>),
}
enum Known {
    Asked,
    Failed(f64),
    Is(Sound),
}
/// The row that the pointer is on.
struct Spot {
    uri: String,
    row: Rect,
    at: f32,
    since: f64,
}

#[derive(Default)]
pub struct Taste {
    /// Where the pointer was when Alt went down.
    from: Option<Vec2>,
    /// Alt belongs to a shortcut until it is let go.
    taken: bool,
    on: bool,
    /// The row under the pointer in the last frame, and the songs in sight.
    found: Option<(String, Rect, f32)>,
    near: Vec<String>,
    spot: Option<Spot>,
    known: HashMap<String, Known>,
    links: HashMap<String, String>,
    /// What the player was told last, and when.
    told: Option<(String, f32, f64)>,
    /// What plays waits.
    waits: bool,
    /// The last moment with a row, or with a change of the signs.
    last: f64,
    /// How far the song is, as it is shown.
    share: Spring,
    /// How much of the signs there is.
    shown: f32,
    lens: SpringRect,
    bands: Option<Box<Bands>>,
    loud: f32,
}
impl Taste {
    /// Whether there is something to draw or to ask the rows for.
    fn awake(&self) -> bool {
        self.on || self.shown > 0.
    }
    /// How many songs were asked for, and whether all of it is over.
    #[cfg(test)]
    pub fn asked(&self) -> usize {
        self.known.len()
    }
    #[cfg(test)]
    pub fn rests(&self) -> bool {
        !self.awake() && !self.waits
    }
    /// Whether this song is the one that is heard, or will be as soon as it is there.
    fn takes(&self, uri: &str, now: f64) -> bool {
        self.on && self.spot.as_ref().is_some_and(|s| s.uri == uri && now - s.since >= RESTS) && !self.missing(uri)
    }
    fn missing(&self, uri: &str) -> bool {
        matches!(self.known.get(uri), Some(Known::Is(Sound::Missing) | Known::Failed(_)))
    }
}
/// How far along a row of a song the pointer is. The ends are a little inside, where they are easy to reach.
fn along(b: Rect, x: f32) -> f32 {
    ((x - b.left()) / b.width().max(1.) * 1.04 - 0.02).clamp(0., 1.)
}
/// The place on the line of the time in the measure of the player, which leaves out the last seconds.
fn on_line(share: f32, shown_ms: u64, length_ms: u64) -> f32 {
    (share as f64 * shown_ms as f64 / length_ms.saturating_sub(TASTE_END).max(1) as f64).min(1.) as f32
}

impl Jobs {
    /// Finds the sound of a song. The addresses of others `near` it come with the same request.
    fn taste(&self, uri: String, link: Option<String>, near: Vec<String>) {
        let j = self.clone();
        let sp = rustify_core::SpClient::new(self.api.clone());
        tokio::spawn(async move {
            let song = uri.clone();
            let here = tokio::task::spawn_blocking(move || match local_files::is_local_uri(&song) {
                true => local_files::path_for_uri(&song).is_some_and(|p| p.exists()),
                // There every song is on the disk, and silent.
                #[cfg(feature = "lab")]
                false if lab::fixture::active() => false,
                false => AudioCache::default_dir().open(&song).is_some(),
            });
            let sound = if here.await.unwrap_or(false) {
                Some(Sound::Disk)
            } else if !uri.starts_with("spotify:track:") {
                Some(Sound::Missing)
            } else {
                j.preview(&sp, &uri, link, near).await.ok()
            };
            j.send(Event::Taste(News::Sound(uri, sound)))
        });
    }
    async fn preview(&self, sp: &rustify_core::SpClient, uri: &str, link: Option<String>, near: Vec<String>) -> Result<Sound, SpotifyError> {
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            return Ok(lab::fixture::taste(uri).map_or(Sound::Missing, |d| Sound::File(Arc::new(d))));
        }
        let link = match link {
            Some(link) => link,
            None => {
                let mut links = sp.previews(&near).await?;
                near.iter().for_each(|u| _ = links.entry(u.clone()).or_default());
                let own = links.get(uri).cloned().unwrap_or_default();
                self.send(Event::Taste(News::Links(links)));
                own
            }
        };
        Ok(if link.is_empty() { Sound::Missing } else { Sound::File(Arc::new(feed::load_preview(&self.api, &link).await?)) })
    }
}

impl Desk {
    pub fn taste_news(&mut self, ctx: &mut Context, news: News) {
        let t = &mut self.v.taste;
        match news {
            News::Links(links) => {
                if t.links.len() > 4000 {
                    t.links.clear()
                }
                t.links.extend(links)
            }
            News::Sound(uri, sound) => {
                let here = t.spot.as_ref().map(|s| s.uri.clone());
                // Half a minute of sound each, so only the last ones are kept.
                let files = |t: &Taste| t.known.values().filter(|k| matches!(k, Known::Is(Sound::File(_)))).count();
                if files(t) >= KEPT {
                    t.known.retain(|u, k| Some(u) == here.as_ref() || !matches!(k, Known::Is(Sound::File(_))))
                }
                t.known.insert(uri, sound.map_or(Known::Failed(ctx.time), Known::Is));
            }
        }
        ctx.request_repaint()
    }

    /// Follows the pointer and Alt, from what the rows of the last frame have found, and tells the player.
    pub fn taste_tick(&mut self, ctx: &mut Context) {
        let (now, off) = (ctx.time, self.extra.no_taste);
        let line = self.v.seek.filter(|_| !off && self.audio.is_playing() && self.remote_target().is_none());
        let line = line.zip(self.audio.now_playing.as_ref().filter(|t| t.narration.is_none()));
        let line = line.map(|(share, t)| (t.uri.clone(), on_line(share, self.audio.duration_ms, t.duration_ms.max(self.audio.duration_ms))));
        if !self.v.taste.on && !self.v.taste.known.is_empty() && now - self.v.taste.last > FORGETS {
            self.v.taste.known = HashMap::new()
        }
        let (dragging, input) = (ctx.dragged_id().is_some(), &ctx.input);
        let m = input.modifiers;
        let alt = m.alt && !(m.ctrl || m.shift || m.command || m.system) && input.focused && !off;
        let t = &mut self.v.taste;
        let (found, near) = (t.found.take(), std::mem::take(&mut t.near));
        if !alt {
            (t.from, t.taken, t.on) = (None, false, false)
        } else {
            t.taken |= !input.keys.is_empty() || dragging;
            match (t.from, input.pointer) {
                (Some(a), Some(b)) if (b - a).length() > MOVED => t.on = true,
                (None, p) => t.from = p,
                _ => (),
            }
            t.on &= !t.taken;
            #[cfg(windows)]
            chrome::alt_used(t.on)
        }
        match found.filter(|_| t.on) {
            Some((uri, row, at)) => {
                t.last = now;
                let since = t.spot.as_ref().filter(|s| s.uri == uri && (s.row.center() - row.center()).length() < row.height() * 0.5).map_or(now, |s| s.since);
                t.spot = Some(Spot { uri, row, at, since })
            }
            None => t.spot = None,
        }
        let want = line.or_else(|| t.spot.as_ref().filter(|s| now - s.since >= RESTS).map(|s| (s.uri.clone(), s.at)));
        let from_line = self.v.seek.is_some();
        // The pointer has left the song.
        if t.told.as_ref().is_some_and(|(uri, ..)| !from_line && t.spot.as_ref().is_none_or(|s| s.uri != *uri)) {
            t.told = None;
            self.player.send(PlayerCommand::Swallow)
        }
        if let Some((uri, at)) = want {
            if !from_line && matches!(t.known.get(&uri), Some(Known::Failed(when)) if now - when > AGAIN) {
                t.known.remove(&uri);
            }
            let data = match t.known.get(&uri) {
                _ if from_line => Some(None),
                Some(Known::Is(Sound::Disk)) => Some(None),
                Some(Known::Is(Sound::File(data))) => Some(Some(data.clone())),
                Some(_) => None,
                None => {
                    let mut ask: Vec<String> = near.into_iter().filter(|u| *u != uri && !t.links.contains_key(u)).take(feed::PREVIEWS_BATCH - 1).collect();
                    ask.push(uri.clone());
                    t.known.insert(uri.clone(), Known::Asked);
                    self.jobs.taste(uri.clone(), t.links.get(&uri).cloned(), ask);
                    None
                }
            };
            if let Some(data) = data {
                let (told, when) = t.told.as_ref().filter(|t| t.0 == uri).map_or((f32::MIN, f64::MIN), |t| (t.1, t.2));
                let least = if from_line { 0.001 } else { 0.006 };
                if (told - at).abs() > least {
                    if now - when >= PIECE {
                        self.player.send(PlayerCommand::Taste { uri: uri.clone(), data, at });
                        (t.told, t.waits) = (Some((uri, at, now)), true)
                    } else {
                        ctx.request_repaint_after(Duration::from_secs_f64(PIECE - (now - when)))
                    }
                }
            }
        } else if let Some(s) = &t.spot {
            ctx.request_repaint_after(Duration::from_secs_f64((RESTS - (now - s.since)).max(0.001)))
        } else if t.waits && !from_line {
            if t.on && now - t.last < LEAVES {
                ctx.request_repaint_after(Duration::from_secs_f64(LEAVES - (now - t.last)))
            } else {
                self.player.send(PlayerCommand::EndTaste);
                (t.told, t.waits) = (None, false)
            }
        }
        self.taste_signs(ctx)
    }

    /// Moves what is seen of it.
    fn taste_signs(&mut self, ctx: &mut Context) {
        let now = ctx.time;
        let heard = self.local.taste;
        let t = &mut self.v.taste;
        // From one row to the next it stays, so that nothing flickers on the way over a list.
        let on = t.spot.as_ref().is_some_and(|s| t.takes(&s.uri, now) || t.waits && !t.missing(&s.uri));
        t.shown = ctx.animate_bool(Id::new("taste-shown"), on, if on { Tuning::SNAP } else { Tuning::SMOOTH }).clamp(0., 1.);
        if t.shown < 0.002 && !on {
            t.shown = 0.;
            return;
        }
        let (Some(s), Some(p)) = (t.spot.as_ref().filter(|_| on), ctx.input.pointer) else { return };
        let to = heard.map_or(s.at, |(at, all)| (at as f32 / all.saturating_sub(TASTE_END).max(1) as f32).min(1.));
        // Another song, or another place of it, is gone to at once.
        if (t.share.value - to).abs() > 0.02 || t.shown < 0.1 {
            t.share.set(lerp(t.share.value, to, 0.6))
        }
        t.share.step(to, ctx.tuning(Tuning::SMOOTH), ctx.dt);
        let tall = s.row.height();
        let lens = Rect::from_center_size(vec2(p.x.clamp(s.row.left() + tall * 0.5, s.row.right() - tall * 0.5), s.row.center().y), vec2(tall * 2.1, tall + 10.));
        if t.shown < 0.05 || ctx.theme.reduce_motion {
            t.lens = SpringRect::new(lens)
        } else {
            let (go, grow) = (ctx.tuning(Tuning::new(0.2, 0.78)), ctx.tuning(Tuning::SNAP));
            t.lens.step(lens, go, grow, ctx.dt);
        }
        // The light goes with the sound. Until there is one it breathes.
        let loud = match heard.and_then(|_| t.bands.get_or_insert_default().read(self.player.equalizer(), Instant::now())) {
            Some(b) => (b[0] * 0.5 + b[1] * 0.2 + b[2] * 0.2 + b[3] * 0.1).min(1.),
            None if heard.is_none() => 0.3 + 0.2 * (now * 5.).sin() as f32,
            None => t.loud * 0.8,
        };
        t.loud = if ctx.theme.reduce_motion { 0.4 } else { t.loud + (loud - t.loud) * (1. - (-ctx.dt / if loud > t.loud { 0.03 } else { 0.14 }).exp()) };
        ctx.request_repaint_after(Duration::from_millis(if css::apple() { 125 } else if ctx.quality == Quality::Low { 66 } else { 33 }))
    }

    /// Every row of a song asks this before it is drawn: how far its cover comes forward, and how much of the
    /// row there is while another one is heard. What lies below its words is drawn here.
    pub fn taste_row(&mut self, ui: &mut Ui, id: Id, uri: &str, b: Rect, round: f32) -> (f32, f32) {
        if !self.v.taste.awake() || self.v.rendering_old {
            return (0., 1.);
        }
        let pointer = ui.ctx.input.pointer.filter(|_| self.v.taste.on && ui.enabled && ui.ctx.dragged_id().is_none() && self.over(ui, b));
        let now = ui.ctx.time;
        let t = &mut self.v.taste;
        if t.on && uri.starts_with("spotify:track:") {
            t.near.push(uri.to_owned())
        }
        if let Some(p) = pointer {
            t.found = Some((uri.to_owned(), b, along(b, p.x)))
        }
        let own = pointer.is_some() && t.takes(uri, now);
        if pointer.is_some() && t.missing(uri) {
            tooltip(ui.ctx, id, b, tr("There is no preview of this song"))
        }
        let k = ui.ctx.animate_bool(id.with("taste"), own, if own { Tuning::SNAP } else { Tuning::SMOOTH }).clamp(0., 1.);
        let t = &self.v.taste;
        if css::apple() {
            return (k, 1. - 0.55 * t.shown * (1. - k));
        }
        if css::spotify() && k > 0.01 {
            let w = b.width() * t.share.value.clamp(0., 1.);
            let color = accent_color();
            let mut p = ui.painter();
            p.fill(sub(b, 0., 0., w, b.height()), round, color.fade(0.2 * k));
            p.fill(sub(b, 0., b.height() - 2., w, 2.), 1., color.fade(k))
        }
        (0., 1.)
    }

    /// The lens over the row that is heard.
    pub fn taste_lens(&mut self, ctx: &mut Context) {
        let t = &self.v.taste;
        if t.shown <= 0. || css::apple() || css::spotify() {
            return;
        }
        let (a, light) = (t.lens.rect(), t.loud);
        let k = smoothstep(0., 1., t.shown);
        // The queue is on glass itself. A row of the page ends at the player, which floats over it.
        let layer = ctx.layer(Id::new("taste-lens"), Order::Bar);
        let bar = self.v.floating[0];
        let material = Material { rim: lerp(0.45, 1., light), inner_glow: lerp(0.06, 0.34, light), ..Material::LENS };
        let a = Rect::from_center_size(a.center(), a.size() * lerp(0.7, 1. + 0.04 * light, k));
        let mut g = Glass::new(a, Corner::Capsule, material).presence(k).glow(vec2(a.center().x, a.bottom()), (0.04 + 0.4 * light) * k);
        g.brightness = 0.04 * light * k;
        let mut clip = ctx.screen;
        if bar.is_positive() && a.center().y < bar.top() && a.right() > bar.left() {
            clip.max.y = bar.top()
        }
        ctx.painter(layer, clip).glass(&g)
    }

    pub fn taste_settings(&mut self, ui: &mut Ui) {
        if self.setting_switch(ui, tr("Listen under the pointer"), !self.extra.no_taste) {
            self.extra.no_taste ^= true;
            self.save()
        }
        if self.v.settings_query.trim().is_empty() {
            let style = TextStyle::new(14.).wrap(ui.available_width());
            let text = if cfg!(target_os = "macos") {
                tr("Hold Option over a song to hear it, farther right for later parts. The progress bar is heard while you drag it.")
            } else {
                tr("Hold Alt over a song to hear it, farther right for later parts. The progress bar is heard while you drag it.")
            };
            ui.styled_text(text, style, muted_color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_a_song_from_left_to_right() {
        let b = rect(100., 0., 400., 50.);
        for (x, at) in [(100., 0.), (104., 0.), (300., 0.5), (498., 1.), (700., 1.)] {
            assert!((along(b, x) - at).abs() < 1e-3, "{x}: {}", along(b, x))
        }
        // The line of the time is as long as the song, and the player leaves out the end.
        assert!((on_line(0.5, 200_000, 200_000) - 100. / 196.).abs() < 1e-3);
        assert_eq!((on_line(0., 200_000, 200_000), on_line(1., 200_000, 200_000)), (0., 1.));
        assert!((on_line(1., 98_000, 200_000) - 0.5).abs() < 1e-3, "a mix leaves the song early");
        assert_eq!(on_line(0.5, 0, 0), 0.);
    }
}
