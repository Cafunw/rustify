//! Finding a song in the list that is open. Music has a field for that among its buttons. In the other versions it
//! comes out over the page when it is asked for, and leaves with the word that was looked for.
use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rust_glass::widgets::scroll::{restore_scroll_offset, scroll_on, scroll_position};

/// The field in Glass and in Spotify, and how far it is from the edge of the page.
const FIELD: Vec2 = vec2(268., 42.);
const EDGE: f32 = 14.;

fn motion(comes: bool) -> Tuning {
    match (css::spotify(), comes) {
        (false, true) => Tuning::new(0.44, 0.7),
        (true, true) => Tuning::new(0.22, 1.),
        _ => Tuning::new(0.2, 1.),
    }
}
/// What a page of songs shows of them, see [`Desk::found_in_page`].
#[derive(Clone, Default, PartialEq)]
pub struct Sieve {
    /// In small letters.
    pub word: String,
    /// Only songs that are liked.
    pub loved: bool,
    /// The filters of the page.
    pub rules: Arc<rules::Rules>,
}
impl Sieve {
    pub fn lets_all(&self) -> bool {
        self.word.is_empty() && !self.loved && self.rules.is_empty()
    }
}

impl Desk {
    /// What the songs of the page are filtered by.
    pub fn sieve(&self) -> Sieve {
        Sieve { word: self.v.apple.find.trim().to_lowercase(), loved: css::apple() && self.v.apple.loved, rules: self.focus_here() }
    }
    /// What the field says that finds something in this page. Nothing if there is nothing to find.
    pub fn find_hint(&self) -> &'static str {
        use apple::Place;
        match (Place::of(&self.route).filter(|_| css::apple()), self.pages.get(&self.route).map(AsRef::as_ref)) {
            (Some(Place::Artists), _) => tr("Find in artists"),
            (Some(Place::Albums), _) => tr("Find in albums"),
            (Some(Place::Playlists), _) => tr("Find in playlists"),
            (Some(Place::Songs), _) => tr("Find in songs"),
            (_, Some(Page::Album(_))) => tr("Find in album"),
            (_, Some(Page::List(_))) => tr("Find in playlist"),
            (_, Some(Page::Show(s, _))) if s.show.is_podcast => tr("Find in podcast"),
            _ => "",
        }
    }
    /// Opens the field, or gives it the keyboard. Returns whether the page has one.
    pub fn find_here(&mut self, ctx: &mut Context) -> bool {
        // The listener's own files have a field that is always there.
        if self.route == Route::Files && self.v.files_tab == 0 {
            self.v.local_focus = true
        } else if !self.find_hint().is_empty() {
            (self.v.apple.find_asked, self.v.apple.find_focus) = (true, true)
        } else {
            return false;
        }
        ctx.request_repaint();
        true
    }
    /// Closes the field, which shows all songs again.
    pub fn stop_finding(&mut self, ctx: &mut Context) {
        self.forget_find();
        ctx.set_focus(None);
        ctx.request_repaint()
    }
    pub fn forget_find(&mut self) {
        self.v.apple.find.clear();
        (self.v.apple.find_asked, self.v.apple.find_focus) = (false, false)
    }
    /// The field over the upper right corner of `area`, where a list is open in Glass or Spotify. `shown` is how
    /// much of the page there is.
    pub fn find_field(&mut self, ctx: &mut Context, area: Rect, shown: f32) {
        self.v.afloat[0] = Rect::default();
        let hint = self.find_hint();
        let on = self.v.apple.find_asked && !hint.is_empty() && shown > 0.5;
        let t = ctx.animate_bool(Id::new("find-in-list"), on, motion(on));
        if t < 0.004 && !on {
            return;
        }
        let flat = css::spotify();
        let whole = FIELD.x.min(area.width() - 2. * EDGE);
        // In Glass it grows out of its symbol, like a drop.
        let w = if flat { whole } else { lerp(FIELD.y, whole, t.max(0.)) };
        let a = rect(area.right() - EDGE - w, area.top() + EDGE - (1. - t) * if flat { 8. } else { 20. }, w, FIELD.y);
        self.v.afloat[0] = a;
        let glass = if flat {
            Material { tint: Some(spotify::card_color().lerp(WHITE, 0.06)), shadow: 0.4, ..Material::REGULAR }
        } else {
            Material { dark_range: (0.06, 0.24), ..ctx.theme.thick }
        };
        let corner = if flat { Corner::Radius(6.) } else { Corner::Capsule };
        Panel::new("find-in-list", a).padding(0.).corner(corner).material(glass).presence(smoothstep(0., 0.8, t) * shown).show(ctx, |ui| {
            ui.enabled &= on;
            ui.clip = ui.clip.intersect(a);
            let usual = std::mem::replace(&mut ui.ctx.theme.control_height, FIELD.y);
            // As wide as it will be, so that its words stay where they are on the way.
            let r = ui.in_rect("find", sub(a, 2., 0., whole - 4., FIELD.y), |ui| ui.add(TextEdit::new(&mut self.v.apple.find).search().bare().hint(hint).width(whole - 4.)));
            ui.ctx.theme.control_height = usual;
            ui.ctx.access_label(r.id, hint);
            if !on {
                return;
            }
            // The button that clears it gives the keyboard back to it within this frame.
            let typing = r.focused || ui.ctx.has_focus(r.id);
            self.v.editing |= typing;
            let sent = std::mem::take(&mut self.v.apple.find_focus);
            if sent {
                ui.ctx.set_focus(Some(r.id));
                ui.ctx.request_repaint()
            }
            // It stays for as long as it does something.
            self.v.apple.find_asked = sent || typing || !self.v.apple.find.is_empty()
        })
    }
    /// The button for it at the end of the line with the order of a list.
    pub fn find_button(&mut self, ui: &mut Ui, a: Rect) {
        let hint = self.find_hint();
        if hint.is_empty() || self.v.rendering_old {
            return;
        }
        if icon(ui, "find-here", a, Icon::Search, hint, self.v.apple.find_asked) {
            if self.v.apple.find_asked { self.stop_finding(ui.ctx) } else { _ = self.find_here(ui.ctx) }
        }
    }
    /// Scrolls the page in `area` up to its list when that gets short, and back again when it is whole. `top` is
    /// where the page begins to be seen.
    pub fn follow_find(&mut self, ui: &mut Ui, top: f32) {
        if self.v.rendering_old {
            return;
        }
        let now = self.sieve();
        // Another page begins at its own place.
        if self.v.sieve_on.as_ref() != Some(&self.route) {
            (self.v.sieve_on, self.v.sieve, self.v.find_from) = (Some(self.route.clone()), now, None);
            return;
        }
        if now == self.v.sieve {
            return;
        }
        let was = std::mem::replace(&mut self.v.sieve, now);
        let at = scroll_position(ui, "page").y;
        if was.lets_all() {
            self.v.find_from = Some(at)
        }
        let to = if self.v.sieve.lets_all() {
            self.v.find_from.take()
        } else {
            (self.v.rows_top < top).then(|| (at + self.v.rows_top - top).max(0.))
        };
        // From far away it would only rush by.
        match to {
            Some(y) if (y - at).abs() < ui.clip.height() => scroll_on(ui, "page", vec2(0., y)),
            Some(y) => restore_scroll_offset(ui, "page", vec2(0., y)),
            None => (),
        }
    }
    /// Says that nothing was found, below the list that is empty now.
    pub fn nothing_found(&mut self, ui: &mut Ui, found: Option<&[usize]>, tracks: &[Track]) {
        let word = self.v.apple.find.trim().to_owned();
        if found.is_some_and(<[usize]>::is_empty) && word.is_empty() && !self.focus_here().is_empty() {
            return self.none_fits(ui, tracks);
        }
        if found.is_some_and(<[usize]>::is_empty) && !word.is_empty() {
            state(ui, Icon::Search, &tf("Nothing found for “{query}”", &[("query", &ellipsize(&word, 40))]), "", None);
        }
    }
    /// Whether something that floats over the page is at `p`.
    pub fn floats(&self, p: Vec2) -> bool {
        self.v.floating.iter().chain(&self.v.afloat).any(|r| r.contains(p))
    }
}
