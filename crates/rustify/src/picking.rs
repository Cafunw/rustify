//! Several songs of a list at once: all of them with a key, and what is done with those that are selected. The
//! bar for that floats over the page, so it is there however far a long list is scrolled.
use super::*;
use library::Rows;
use menus::Menu;
use rust_glass::geometry::{lerp, smoothstep};
use std::sync::Arc;

/// Something to do with a list of songs once it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowsAct {
    SelectAll,
    /// Takes the selected songs out of the list.
    Remove,
    Download,
    /// The same into a folder that the listener picks.
    DownloadTo,
    /// Adds the marked songs to the queue, or the one that the keyboard or the pointer is on.
    Queue,
    /// Puts links to the same songs on the clipboard.
    Copy,
    /// The stars and tags of the same songs.
    Stars,
    /// Copies the selected songs and takes them out of the list, if the listener can do that.
    Cut,
}
/// What the bar says about the songs that are selected. It keeps that while it leaves.
#[derive(Default)]
pub struct Picked {
    pub count: usize,
    /// Whether some of them can be downloaded, and whether they can leave their list.
    pub loads: bool,
    pub leaves: Option<&'static str>,
}
/// Height of the bar, and how far it is from what is below it.
const BAR: f32 = 48.;
const LIFT: f32 = 12.;

/// How the bar comes and goes in the version that is shown.
fn motion(comes: bool) -> Tuning {
    match (css::skin(), comes) {
        (Skin::Glass, true) => Tuning::new(0.46, 0.7),
        (Skin::Spotify, true) => Tuning::new(0.24, 1.),
        (Skin::Apple, true) => Tuning::new(0.5, 1.),
        (Skin::Apple, false) => Tuning::new(0.32, 1.),
        _ => Tuning::new(0.22, 1.),
    }
}
/// How the mark of a row comes when it is selected.
pub fn mark_motion() -> Tuning {
    match css::skin() {
        Skin::Glass => Tuning::new(0.34, 0.6),
        Skin::Spotify => Tuning::new(0.16, 1.),
        Skin::Apple => Tuning::new(0.3, 1.),
    }
}
/// The circle in front of a song that can be selected, `shown` of it. `picked` is how much of its check is there.
pub fn mark(ui: &mut Ui, at: Vec2, shown: f32, picked: f32, hover: f32, ink: Color) {
    if shown < 0.01 {
        return;
    }
    let (ring, there) = (shown * (1. - picked.clamp(0., 1.)), picked.clamp(0., 1.) * shown);
    if ring > 0.01 {
        let size = 18. * lerp(0.7, 1., shown);
        ui.painter().stroke(Rect::from_center_size(at, Vec2::splat(size)), Corner::Capsule, 1.6, ink.fade((0.4 + 0.35 * hover) * ring))
    }
    if there > 0.01 {
        ui.painter().icon(at, 19. * lerp(0.6, 1., picked.max(0.)), Icon::CheckCircle, accent_color().fade(there))
    }
}
/// Whether the song can be selected in `list`. Those that cannot be downloaded can still leave the list.
pub fn pickable(list: &Rows, t: &Track) -> bool {
    // Nobody knows how to put a file of the listener back into a playlist, so it cannot be taken out.
    offline::can_download(t) || !t.uri.is_empty() && !local_files::is_local_uri(&t.uri) && leaves(list).is_some()
}
/// What taking songs out of the list is called, if the listener can do that.
fn leaves(list: &Rows) -> Option<&'static str> {
    if pages::is_liked(list.uri) {
        Some(tr("Remove from Liked Songs"))
    } else {
        list.own.map(|_| tr("Remove from playlist"))
    }
}

impl Desk {
    /// Whether the songs of this list are being selected.
    pub fn choosing(&self, list: &Rows) -> bool {
        self.v.selecting && canonical_uri(list.uri) == self.v.selection_uri
    }
    /// Asks the list on the page to do something. Without one nobody does it.
    pub fn ask_rows(&mut self, ctx: &mut Context, act: RowsAct) {
        self.v.rows_act = Some((act, ctx.frame));
        ctx.request_repaint()
    }
    /// Does what was asked of the list on the page, before it is drawn.
    pub fn answer_rows(&mut self, ui: &mut Ui, list: &Rows) {
        if self.v.rendering_old || list.limit != usize::MAX || list.uri.is_empty() {
            return;
        }
        if let Some((act, asked)) = self.v.rows_act.take().filter(|a| a.1 + 1 >= ui.ctx.frame) {
            match act {
                RowsAct::SelectAll => self.select_all(ui.ctx, list),
                RowsAct::Remove => self.remove_selected(list),
                RowsAct::Download | RowsAct::DownloadTo => {
                    let mut tracks = self.selected_tracks_in(list);
                    tracks.retain(offline::can_download);
                    if !tracks.is_empty() {
                        let source = list.uri.to_string();
                        self.clear_track_selection();
                        if act == RowsAct::Download {
                            self.start_export(ui.ctx, tracks, source, None)
                        } else {
                            self.pick_download_folder(ui.ctx, Some(offline::ExportPick { tracks, source }))
                        }
                    }
                }
                RowsAct::Cut => {
                    let marked = self.marked_songs(list);
                    let goes = leaves(list).is_some();
                    if !marked.is_empty() && self.copy_songs(ui.ctx, marked, !goes) {
                        self.remove_selected(list)
                    }
                }
                RowsAct::Queue | RowsAct::Copy | RowsAct::Stars => {
                    let marked = self.marked_songs(list);
                    if !marked.is_empty() {
                        self.v.to_queue = marked
                    }
                    // The rest once there is everything else to point at, see `queue_asked`.
                    self.v.rows_act = Some((act, asked))
                }
            }
        }
        if self.choosing(list) {
            let selected = |t: &&Track| self.v.selected_tracks.contains(&t.uri);
            let loads = list.tracks.iter().filter(selected).any(offline::can_download);
            self.v.picked = Picked { count: self.v.selected_tracks.len(), loads, leaves: leaves(list) };
            self.v.picked_at = ui.ctx.frame
        }
    }
    fn select_all(&mut self, ctx: &mut Context, list: &Rows) {
        let shown = |n: &usize| list.tracks.get(*n);
        let all: HashSet<String> = match list.order {
            Some(order) => order.iter().filter_map(shown).filter(|t| pickable(list, t)).map(|t| t.uri.clone()).collect(),
            None => list.tracks.iter().filter(|t| pickable(list, t)).map(|t| t.uri.clone()).collect(),
        };
        if !all.is_empty() {
            self.v.selecting = true;
            self.v.selection_uri = canonical_uri(list.uri);
            self.v.selected_tracks = all;
            self.v.selection_anchor = None;
            ctx.request_repaint()
        }
    }
    /// Takes the selected songs out of the list, or the one line that is marked in Music.
    fn remove_selected(&mut self, list: &Rows) {
        if leaves(list).is_none() {
            return;
        }
        let place = |i: usize| list.order.map_or(i, |o| o.get(i).copied().unwrap_or(i));
        let len = list.order.map_or(list.tracks.len(), |o| o.len().min(list.tracks.len()));
        let line = self.v.apple.line.clone().filter(|l| css::apple() && l.0 == list.uri).map(|(_, uri, i)| (i, uri));
        let picked: Vec<usize> = if self.choosing(list) {
            (0..len).map(place).filter(|n| list.tracks.get(*n).is_some_and(|t| self.v.selected_tracks.contains(&t.uri))).collect()
        } else {
            line.into_iter().map(|(i, uri)| (place(i), uri)).filter(|(n, uri)| list.tracks.get(*n).is_some_and(|t| t.uri == *uri)).map(|l| l.0).collect()
        };
        let change = if pages::is_liked(list.uri) {
            let songs: Arc<[Track]> = picked.iter().map(|n| list.tracks[*n].clone()).collect();
            (!songs.is_empty()).then(|| changes::Change::Likes(songs, false))
        } else {
            // A song that was only just added has no id yet.
            let rows: Vec<String> = picked.iter().filter_map(|n| list.own?.uids.get(*n)).filter(|u| !u.is_empty()).cloned().collect();
            (!rows.is_empty()).then(|| changes::Change::Remove(list.uri.into(), rows))
        };
        let Some(change) = change else { return };
        if self.pending.is_none() {
            self.clear_track_selection()
        }
        self.v.rows_change = Some(change)
    }
    /// The selected songs of the list, or the one line that is marked in Music.
    fn marked_songs(&self, list: &Rows) -> Vec<Track> {
        if self.choosing(list) {
            return self.selected_tracks_in(list);
        }
        let Some((_, uri, i)) = self.v.apple.line.as_ref().filter(|l| css::apple() && l.0 == list.uri) else { return Vec::new() };
        let place = list.order.map_or(*i, |o| o.get(*i).copied().unwrap_or(*i));
        list.tracks.get(place).filter(|t| t.uri == *uri).cloned().into_iter().collect()
    }
    /// Queues or copies the songs, or opens their stars, as [`RowsAct`] has it, once everything is laid out.
    pub fn queue_asked(&mut self, ctx: &mut Context) {
        let Some((act, asked)) = self.v.rows_act.filter(|a| matches!(a.0, RowsAct::Queue | RowsAct::Copy | RowsAct::Stars)) else { return };
        let songs = std::mem::take(&mut self.v.to_queue);
        if songs.is_empty() && asked == ctx.frame && !self.v.selected_tracks.is_empty() {
            // Asked by the bar, which comes after the list.
            return ctx.request_repaint();
        }
        self.v.rows_act = None;
        if act == RowsAct::Copy && !songs.is_empty() {
            self.copy_songs(ctx, songs, true);
            return;
        }
        if act == RowsAct::Stars && !songs.is_empty() {
            return self.open_stars(ctx, songs);
        }
        let targets = &self.v.right_targets;
        let song = |m: &Menu| match m {
            Menu::Song(t, _) | Menu::Short(t, _) => Some((**t).clone()),
            _ => None,
        };
        if !songs.is_empty() {
            // From the row, or from the bar that counts them.
            let row = targets.iter().find(|(_, m)| song(m).is_some_and(|t| t.uri == songs[0].uri)).map(|t| t.0);
            let from = if songs.len() > 1 { Some(self.v.afloat[1]).filter(|a| a.is_positive()).or(row) } else { row };
            return self.queue_songs(ctx, songs, from);
        }
        let at = self.v.key_row.filter(|r| r.0 == ctx.frame).map(|r| r.1).or(ctx.input.pointer);
        let under = at.and_then(|p| {
            let covered = self.floats(p);
            targets[if covered { self.v.page_targets } else { 0 }..].iter().rev().find(|(r, _)| r.contains(p))
        });
        match under.and_then(|(r, m)| Some((*r, song(m)?))) {
            Some((_, t)) if act == RowsAct::Copy => {
                self.copy_songs(ctx, vec![t], true);
            }
            Some((_, t)) if act == RowsAct::Stars => self.open_stars(ctx, vec![t]),
            Some((r, t)) => self.queue_songs(ctx, vec![t], Some(r)),
            None if act == RowsAct::Stars => self.open_stars(ctx, self.audio.now_playing.iter().cloned().collect()),
            None => ctx.toast(Some(Icon::Info), tr("Point at a song or select some first")),
        }
    }
    /// Adds songs to the end of the queue. They fly there from the row or the bar at `from`.
    fn queue_songs(&mut self, ctx: &mut Context, mut songs: Vec<Track>, from: Option<Rect>) {
        songs.retain(|t| !self.track_blocked(t));
        let Some(first) = songs.first() else { return ctx.toast(Some(Icon::Warning), tr("This artist is blocked.")) };
        if let Some(from) = from {
            let name = if songs.len() == 1 { item_title(&first.uri, &first.title).to_string() } else { tf("{count} selected", &[("count", &songs.len().to_string())]) };
            self.fly_to_queue(ctx, from, &first.art, name)
        }
        songs.iter().for_each(|t| self.queue_track_active(t, false));
        if self.v.selecting {
            self.clear_track_selection()
        }
        ctx.toast(Some(Icon::Queue), tr("Added to queue"))
    }
    /// How much of the bar is there. The page leaves room for it below its last song.
    pub fn picked_room(&self) -> f32 {
        (BAR + LIFT) * self.v.picked_shown
    }
    /// The bar with what can be done with the selected songs, in the middle of `area` and above its lower edge.
    /// `shown` is how much of the page there is.
    pub fn picked_bar(&mut self, ctx: &mut Context, area: Rect, shown: f32) {
        self.v.afloat[1] = Rect::default();
        if let Some(change) = self.v.rows_change.take() {
            self.change(ctx, change)
        }
        // On another page there are none.
        let on = self.v.selecting && self.v.picked_at + 1 >= ctx.frame && shown > 0.5;
        let t = ctx.animate_bool(Id::new("picked-bar"), on, motion(on));
        self.v.picked_shown = t.clamp(0., 1.);
        if t < 0.004 && !on {
            return;
        }
        let p = &self.v.picked;
        let label = if p.count == 0 { tr("Select tracks").to_string() } else { tf("{count} selected", &[("count", &p.count.to_string())]) };
        let (some, loads, leaves) = (p.count > 0, p.loads, p.leaves);
        let words = ctx.measure(&label, 13.5, Weight::Semibold).x.ceil();
        // The buttons that fit, the most useful ones first. Without room for their words they are only symbols.
        let mut all: Vec<(RowsAct, &'static str, Icon, bool)> = Vec::new();
        all.extend(leaves.map(|l| (RowsAct::Remove, l, Icon::Trash, some)));
        all.push((RowsAct::Queue, tr("Add to queue"), Icon::Queue, some));
        all.push((RowsAct::Stars, tr("Stars and tags"), Icon::Star, some));
        all.push((RowsAct::Download, tr("Download"), Icon::Download, loads));
        all.push((RowsAct::DownloadTo, tr("Download to…"), Icon::Folder, loads));
        // Everybody knows a star, and the bar covers less of the songs.
        let mut wide: Vec<f32> = all.iter().map(|a| if a.0 == RowsAct::Stars { 36. } else { (ctx.measure(a.1, 14., Weight::Semibold).x + 51.).ceil() }).collect();
        let most = area.width() - 16.;
        let need = |wide: &[f32]| 20. + words + 16. + wide.iter().map(|w| w + 6.).sum::<f32>() + 36. + 8.;
        for n in (0..wide.len()).rev() {
            if need(&wide) > most {
                wide[n] = 36.
            }
        }
        let w = need(&wide).min(most);
        // It changes its width calmly when there is more to say.
        let w = if t < 0.05 { ctx.set(Id::new("picked-wide"), rust_glass::animation::Spring::new(w)); w } else { ctx.animate(Id::new("picked-wide"), w, motion::SWIFT) };
        let (grows, rise) = match css::skin() {
            Skin::Glass => (lerp(0.86, 1., t), 26.),
            Skin::Spotify => (1., 10.),
            Skin::Apple => (1., 30.),
        };
        let a = rect((area.center().x - w * 0.5).round(), area.bottom() - LIFT - BAR + (1. - t) * rise, w, BAR);
        self.v.afloat[1] = a;
        let glass = if css::spotify() {
            Material { tint: Some(spotify::card_color().lerp(WHITE, 0.06)), shadow: 0.4, ..Material::REGULAR }
        } else {
            Material { dark_range: (0.06, 0.24), ..ctx.theme.thick }
        };
        let corner = if css::spotify() { Corner::Radius(8.) } else { Corner::Capsule };
        let seen = smoothstep(0., 0.9, t) * shown;
        let mut act = None;
        Panel::new("picked-bar", a.scale_from_center(grows, grows)).padding(0.).corner(corner).material(glass).presence(seen).show(ctx, |ui| {
            ui.enabled &= on;
            ui.clip = ui.clip.intersect(a);
            text(ui, sub(a, 20., 0., words + 2., BAR), &label, 13.5, Weight::Semibold, WHITE);
            let mut x = a.width() - 8. - 32.;
            if icon(ui, "select-cancel", sub(a, x, 8., 32., 32.), Icon::Close, tr("Cancel"), false) {
                self.clear_track_selection();
                ui.ctx.request_repaint()
            }
            let old = ui.enabled;
            for ((what, label, i, can), w) in all.iter().zip(&wide).rev() {
                x -= w + 6.;
                let b = sub(a, x, 6., *w, 36.);
                ui.enabled = old && *can;
                if if *w > 36. { pill(ui, ("picked", label), b, label, Some(*i), false) } else { icon(ui, ("picked", label), b, *i, label, false) } {
                    act = Some(*what)
                }
            }
            ui.enabled = old
        });
        if let Some(act) = act {
            self.ask_rows(ctx, act)
        }
    }
}
