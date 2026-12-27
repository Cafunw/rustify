//! Files of the listener in the playlists of Spotify, as `rustify_core::own_files` reads them. Those that this
//! computer has play from here, and the others say what they are missing.
use crate::*;

/// What a toast about such a file offers.
pub const FILES: u64 = u64::MAX - 7;

pub enum News {
    /// The song of this name was to be played.
    Away(String),
    /// Whether these can be played now.
    Here(HashMap<String, bool>),
}

/// Whether the song `t` of a list is a file that this computer does not have. On the page of the local files
/// those that cannot be played are damaged.
pub fn is_away(list: &str, t: &Track) -> bool {
    !t.playable && local_files::is_local_uri(&t.uri) && list != LOCAL
}
/// How much of its row is seen.
pub fn shown(list: &str, t: &Track) -> f32 {
    if is_away(list, t) { 0.5 } else { 1. }
}

impl Desk {
    /// Where a list begins that was to begin at `idx`: a file that is not here is passed over.
    pub fn first_here(&self, list: &str, ts: &[Track], idx: usize) -> Option<usize> {
        let away = ts.get(idx).filter(|t| is_away(list, t));
        let Some(first) = away else { return Some(idx) };
        let next = (idx..ts.len()).find(|i| ts[*i].is_playable() && !self.track_blocked(&ts[*i]));
        if next.is_none() {
            self.tell_away(first)
        }
        next
    }
    pub fn tell_away(&self, t: &Track) {
        self.jobs.send(Event::OwnFiles(News::Away(t.title.clone())))
    }
    pub fn own_files_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::Away(name) => {
                let words = tf("{name} is not on this computer. It plays here once its folder is in your local files.", &[("name", &name)]);
                ctx.toast_action(Some(Icon::Info), words, tr("Local files"), FILES)
            }
            News::Here(now) => {
                for page in self.pages.values_mut() {
                    let differs = |t: &Track| now.get(&t.uri).is_some_and(|here| *here != t.playable);
                    if !matches!(page.as_ref(), Page::List(l) if l.tracks.iter().any(differs)) {
                        continue;
                    }
                    if let Page::List(l) = Arc::make_mut(page) {
                        for t in &mut l.tracks {
                            t.playable = now.get(&t.uri).copied().unwrap_or(t.playable)
                        }
                    }
                }
                ctx.request_repaint()
            }
        }
    }
    /// The files of this computer are other ones than before, so some of a playlist may have come or gone.
    pub fn look_for_own_files(&self) {
        let lists = self.pages.values().filter_map(|p| if let Page::List(l) = p.as_ref() { Some(&l.tracks) } else { None });
        let mut own: Vec<Track> = lists.flatten().filter(|t| local_files::is_local_uri(&t.uri)).cloned().collect();
        if own.is_empty() {
            return;
        }
        let jobs = self.jobs.clone();
        tokio::task::spawn_blocking(move || {
            if rustify_core::own_files::look_here(&mut own) {
                jobs.send(Event::OwnFiles(News::Here(own.into_iter().map(|t| (t.uri, t.playable)).collect())))
            }
        });
    }
}
