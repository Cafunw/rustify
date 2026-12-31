//! Serialize dependent writes. Keep just the affected page Arcs for rollback.
use super::*;
pub use actions::PlaylistPosition as Position;
use actions::RootlistPosition as Root;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
#[derive(Clone)]
pub enum Change {
    Like(Track, bool),
    /// The same for several songs.
    Likes(Arc<[Track]>, bool),
    Save(LibraryItem, bool),
    Follow(String, bool),
    Pin(String, bool),
    Create(String, bool),
    Edit(String, String, String),
    Public(String, bool),
    Delete(String),
    Add(String, Arc<[Track]>),
    /// Rows of a playlist, by their ids.
    Remove(String, Vec<String>),
    /// Rows of a playlist by their ids, in the order they have there.
    Move(String, Vec<String>, Position),
    Place(String, Root),
    /// Takes an edit of the songs of a playlist back.
    Restore(String, Back),
    /// Makes a playlist have the first songs and no others, in this order. The second ones are those it had when that
    /// was decided: what was done to it somewhere else since then stays. The words tell that it is done.
    Put(String, Arc<[Track]>, Arc<[Track]>, &'static str),
}
use Change::*;
/// One request that edits the songs of a playlist.
#[derive(Clone)]
pub enum Step {
    Add(Vec<Track>, Position),
    Remove(Vec<String>),
    Move(Vec<String>, Position),
}
/// A row of a playlist as it was before an edit. A song that is added again gets a new id, so its uri and
/// its place tell where it is as well.
#[derive(Clone)]
pub struct Row {
    uid: String,
    uri: String,
    at: usize,
}
/// Songs that were one below the other, and the row above them.
#[derive(Clone)]
pub struct Run {
    after: Option<Row>,
    songs: Vec<(Row, Track)>,
}
/// What an edit has done to the songs of a playlist.
#[derive(Clone)]
pub enum Back {
    Added(Arc<[Track]>),
    Removed(Vec<Run>),
    Moved(Vec<Run>),
}
/// How many edits can be taken back.
const UNDOS: usize = 30;
/// Spotify takes no more songs for a playlist in one request.
const AT_ONCE: usize = 100;
/// And no more that are liked.
const LIKES_AT_ONCE: usize = 50;
pub struct Undo {
    what: Change,
    pages: Pages,
    keys: Vec<Route>,
    delete: Option<String>,
    pub message: &'static str,
    membership: Option<(String, bool)>,
    /// Which songs of the edit were liked before it.
    liked: Vec<(String, bool)>,
    /// What takes the edit back once it is saved.
    back: Option<Change>,
    /// The edit takes back another one, which stays there when it fails.
    undoes: Option<(u64, Change)>,
    /// Some of it is at Spotify already, however it ends.
    begun: Arc<AtomicBool>,
    /// Nobody asked for it just now, so what the listener does meanwhile waits for it.
    pub behind: bool,
    /// The songs that go into a new playlist once it has an address.
    adds: Option<Arc<[Track]>>,
}
/// Sends one request of an edit. When Spotify has enough of them for a moment, or there is no way to it, nothing of
/// this one was done yet, and it is sent again a little later.
async fn patient<F: std::future::Future<Output = Result<(), SpotifyError>>>(send: impl Fn() -> F) -> Result<(), SpotifyError> {
    for wait in [1, 3, 8] {
        match send().await {
            Err(SpotifyError::Status { status: 429, .. }) => (),
            Err(SpotifyError::Http(e)) if e.is_connect() => (),
            done => return done,
        }
        tokio::time::sleep(Duration::from_secs(wait)).await
    }
    send().await
}
/// The rows with these ids, those next to each other together.
fn runs(l: &PlaylistPage, ids: &[String]) -> Vec<Run> {
    let ids: HashSet<&str> = ids.iter().map(String::as_str).filter(|id| !id.is_empty()).collect();
    let row = |at: usize| Row { uid: l.uids[at].clone(), uri: l.tracks[at].uri.clone(), at };
    let mut out: Vec<Run> = Vec::new();
    let mut open = false;
    for at in 0..l.uids.len().min(l.tracks.len()) {
        if !ids.contains(l.uids[at].as_str()) {
            open = false;
            continue;
        }
        if !open {
            out.push(Run { after: at.checked_sub(1).map(row), songs: Vec::new() });
            open = true
        }
        if let Some(run) = out.last_mut() {
            run.songs.push((row(at), l.tracks[at].clone()))
        }
    }
    out
}
impl Back {
    fn message(&self) -> &'static str {
        match self {
            Back::Added(_) => tr("Removed from playlist"),
            Back::Removed(_) => tr("Added to playlist"),
            Back::Moved(_) => tr("Track moved"),
        }
    }
    /// What has to be done to the list as it is now. Nothing if its rows have no ids.
    fn steps(&self, l: &PlaylistPage) -> Vec<Step> {
        if l.uids.len() != l.tracks.len() {
            return Vec::new();
        }
        let find = |r: &Row, taken: &[String]| {
            let known = l.uids.iter().position(|u| !u.is_empty() && *u == r.uid);
            known.or_else(|| {
                let same = |i: &usize| l.tracks[*i].uri == r.uri && !l.uids[*i].is_empty() && !taken.contains(&l.uids[*i]);
                (0..l.tracks.len()).filter(same).min_by_key(|i| i.abs_diff(r.at))
            })
        };
        let place = |after: &Option<Row>| {
            let Some(r) = after else { return Position::Top };
            let at = find(r, &[]).or_else(|| Some(r.at.min(l.uids.len().checked_sub(1)?)));
            at.map(|i| l.uids[i].clone()).filter(|u| !u.is_empty()).map_or(Position::Bottom, Position::AfterUid)
        };
        match self {
            // They went to the end, and the same songs may have been in the list before.
            Back::Added(ts) => {
                let mut left: HashMap<&str, usize> = HashMap::new();
                for t in ts.iter() {
                    *left.entry(&t.uri).or_default() += 1
                }
                let mut ids = Vec::new();
                for (t, uid) in l.tracks.iter().zip(&l.uids).rev() {
                    if let Some(n) = left.get_mut(t.uri.as_str()).filter(|n| **n > 0) {
                        *n -= 1;
                        ids.push(uid.clone())
                    }
                }
                vec![Step::Remove(ids)]
            }
            Back::Removed(runs) => {
                runs.iter().map(|r| Step::Add(r.songs.iter().map(|s| s.1.clone()).collect(), place(&r.after))).collect()
            }
            Back::Moved(runs) => {
                let mut taken = Vec::new();
                let step = |r: &Run| {
                    let from = taken.len();
                    for (row, _) in &r.songs {
                        if let Some(i) = find(row, &taken) {
                            taken.push(l.uids[i].clone())
                        }
                    }
                    Step::Move(taken[from..].to_vec(), place(&r.after))
                };
                runs.iter().map(step).collect()
            }
        }
    }
}
impl Step {
    /// `begun` is set with the first request that was answered.
    async fn send(self, a: &ApiClient, u: &str, begun: &AtomicBool) -> Result<(), SpotifyError> {
        // Behind the same row the part that comes last has to be put there first.
        let parts = |len: usize, pos: &Position| {
            let mut parts: Vec<_> = (0..len).step_by(AT_ONCE).map(|i| i..len.min(i + AT_ONCE)).collect();
            if matches!(pos, Position::Top | Position::AfterUid(_)) {
                parts.reverse()
            }
            parts
        };
        match self {
            Step::Add(ts, pos) => {
                // Spotify takes no files of this computer, and would refuse the songs next to them too.
                let uris: Vec<String> = ts.into_iter().map(|t| t.uri).filter(|u| !local_files::is_local_uri(u)).collect();
                for part in parts(uris.len(), &pos) {
                    patient(|| actions::add_to_playlist(a, u, &uris[part.clone()], pos.clone(), None)).await?;
                    begun.store(true, Relaxed)
                }
            }
            Step::Remove(ids) => {
                for part in ids.chunks(AT_ONCE) {
                    patient(|| actions::remove_from_playlist(a, u, part)).await?;
                    begun.store(true, Relaxed)
                }
            }
            Step::Move(ids, pos) => {
                for part in parts(ids.len(), &pos) {
                    patient(|| actions::move_playlist_items(a, u, &ids[part.clone()], pos.clone())).await?;
                    begun.store(true, Relaxed)
                }
            }
        }
        Ok(())
    }
    /// The same on the page that shows the list.
    pub fn show(self, l: &mut PlaylistPage) {
        let place = |uids: &[String], pos: &Position| match pos {
            Position::Top => Some(0),
            Position::Bottom => Some(uids.len()),
            Position::BeforeUid(k) => uids.iter().position(|x| x == k),
            Position::AfterUid(k) => uids.iter().position(|x| x == k).map(|i| i + 1),
        };
        // Without ids there is no telling the rows apart, but songs can be added at the end.
        if l.uids.len() != l.tracks.len() && !matches!(self, Step::Add(_, Position::Bottom)) {
            return;
        }
        // Who added a song goes along with it, where that is known of all of them.
        let by = !l.added_by.is_empty() && l.added_by.len() == l.tracks.len();
        if !by {
            l.added_by.clear()
        }
        match self {
            Step::Add(ts, pos) => {
                let at = place(&l.uids, &pos).unwrap_or(l.uids.len());
                l.uids.splice(at..at, ts.iter().map(|_| String::new()));
                let at = if matches!(pos, Position::Bottom) { l.tracks.len() } else { at };
                if by {
                    let me = l.members.iter().chain(&l.added_by).find(|m| m.name == "You").cloned();
                    l.added_by.splice(at..at, ts.iter().map(|_| me.clone().unwrap_or_default()));
                }
                l.tracks.splice(at..at, ts);
            }
            Step::Remove(ids) => {
                for id in ids.iter().filter(|id| !id.is_empty()) {
                    if let Some(i) = l.uids.iter().position(|x| x == id) {
                        l.tracks.remove(i);
                        l.uids.remove(i);
                        if by {
                            l.added_by.remove(i);
                        }
                    }
                }
            }
            Step::Move(ids, pos) => {
                let known = |k: &String| l.uids.contains(k) && !ids.contains(k);
                if matches!(&pos, Position::BeforeUid(k) | Position::AfterUid(k) if !known(k)) {
                    return;
                }
                let mut rows = Vec::new();
                for id in ids.iter().filter(|id| !id.is_empty()) {
                    if let Some(i) = l.uids.iter().position(|x| x == id) {
                        rows.push((l.tracks.remove(i), (l.uids.remove(i), if by { l.added_by.remove(i) } else { Default::default() })))
                    }
                }
                let at = place(&l.uids, &pos).unwrap_or(l.uids.len());
                let (tracks, (uids, people)): (Vec<_>, (Vec<_>, Vec<_>)) = rows.into_iter().unzip();
                l.tracks.splice(at..at, tracks);
                l.uids.splice(at..at, uids);
                if by {
                    l.added_by.splice(at..at, people);
                }
            }
        }
    }
}
impl Change {
    /// What takes this back again, where that is possible. `pages` are those from before the edit.
    fn reversed(&self, pages: &Pages) -> Option<Self> {
        let list = |u: &str| match pages.get(&Route::item(u)).map(AsRef::as_ref) {
            Some(Page::List(l)) => Some(l),
            _ => None,
        };
        let rows = |u: &str, ids: &[String]| Some(runs(list(u)?, ids)).filter(|r| !r.is_empty());
        Some(match self {
            Like(t, on) => Like(t.clone(), !on),
            Likes(ts, on) => Likes(ts.clone(), !on),
            Save(i, on) => Save(i.clone(), !on),
            Follow(u, on) => Follow(u.clone(), !on),
            Pin(u, on) => Pin(u.clone(), !on),
            Public(u, on) => Public(u.clone(), !on),
            Edit(u, ..) if u.contains(":folder:") => match pages.get(&Route::library()).map(AsRef::as_ref) {
                Some(Page::Library(l)) => Edit(u.clone(), l.items.iter().find(|i| i.uri == *u)?.name.clone(), String::new()),
                _ => return None,
            },
            Edit(u, ..) => {
                let l = list(u)?;
                Edit(u.clone(), l.title.clone(), l.description.clone())
            }
            Add(u, ts) => Restore(u.clone(), Back::Added(ts.clone())),
            Remove(u, ids) => Restore(u.clone(), Back::Removed(rows(u, ids)?)),
            Move(u, ids, _) => Restore(u.clone(), Back::Moved(rows(u, ids)?)),
            Put(u, ts, ..) => Put(u.clone(), list(u)?.tracks.clone().into(), ts.clone(), tr("The playlist is as it was")),
            Create(..) | Delete(_) | Place(..) | Restore(..) => return None,
        })
    }
    /// The requests for the songs of a playlist that this comes to.
    fn steps(&self, l: &PlaylistPage) -> Vec<Step> {
        match self {
            Add(_, ts) => vec![Step::Add(ts.to_vec(), Position::Bottom)],
            Remove(_, ids) => vec![Step::Remove(ids.clone())],
            Move(_, ids, pos) => vec![Step::Move(ids.clone(), pos.clone())],
            Restore(_, back) => back.steps(l),
            Put(_, ts, ..) => versions::steps_to(l, ts),
            _ => Vec::new(),
        }
    }
    /// Whether it means the same when another edit is saved before it.
    fn can_wait(&self) -> bool {
        matches!(self, Like(..) | Likes(..) | Save(..) | Follow(..) | Pin(..) | Add(..) | Remove(..))
    }
    /// How many files of this computer it brings back into a playlist, which only Spotify itself can, and how many songs
    /// that are none.
    fn local(&self) -> (usize, usize) {
        let Restore(_, Back::Removed(runs)) = self else { return (0, 0) };
        let all = runs.iter().map(|r| r.songs.len()).sum::<usize>();
        let local = runs.iter().flat_map(|r| &r.songs).filter(|s| local_files::is_local_uri(&s.1.uri)).count();
        (local, all - local)
    }
    /// The rows of the list `l` that go somewhere else in it, by their ids.
    pub fn moved_rows(&self, l: &PlaylistPage) -> HashSet<String> {
        let ids = |s: Step| if let Step::Move(ids, _) = s { ids } else { Vec::new() };
        match self {
            Move(..) | Restore(_, Back::Moved(_)) | Put(..) => self.steps(l).into_iter().flat_map(ids).collect(),
            _ => HashSet::new(),
        }
    }
    fn message(&self) -> &'static str {
        match self {
            Like(_, true) | Likes(_, true) => tr("Added to Liked Songs"),
            Like(_, false) | Likes(_, false) => tr("Removed from Liked Songs"),
            Save(i, true) if i.kind == LibraryKind::Artist => tr("Following|done"),
            Save(i, false) if i.kind == LibraryKind::Artist => tr("Unfollowed"),
            Save(i, on) if rustify_core::prerelease::is_uri(&i.uri) => if *on { tr("Pre-saved") } else { tr("Pre-save removed") },
            Save(_, true) => tr("Saved to Your Library"),
            Save(_, false) => tr("Removed from Your Library"),
            Follow(_, true) => tr("Following|done"),
            Follow(_, false) => tr("Unfollowed"),
            Pin(_, true) => tr("Pinned"),
            Pin(_, false) => tr("Unpinned"),
            Create(_, true) => tr("Folder created"),
            Create(_, false) => tr("Playlist created"),
            Edit(..) => tr("Changes saved"),
            Public(_, true) => tr("Made public"),
            Public(_, false) => tr("Made private"),
            Delete(_) => tr("Removed from library"),
            Add(..) => tr("Added to playlist"),
            Remove(..) => tr("Removed from playlist"),
            Move(..) => tr("Track moved"),
            Place(..) => tr("Playlist moved"),
            Restore(_, back) => back.message(),
            Put(.., done) => done,
        }
    }
    async fn apply(self, j: &Jobs, begun: &AtomicBool) -> Result<Option<String>, SpotifyError> {
        let a = &j.api;
        let user = &j.user;
        match self {
            Like(t, true) => actions::like_tracks(a, &[t.uri]).await?,
            Like(t, false) => actions::unlike_tracks(a, &[t.uri]).await?,
            Likes(ts, on) => {
                let uris: Vec<String> = ts.iter().map(|t| t.uri.clone()).collect();
                for part in uris.chunks(LIKES_AT_ONCE) {
                    if on { actions::like_tracks(a, part).await? } else { actions::unlike_tracks(a, part).await? }
                }
            }
            Save(i, on) if rustify_core::prerelease::is_uri(&i.uri) => rustify_core::prerelease::pre_save(a, &i.uri, on).await?,
            Save(i, on) => match (i.kind, on) {
                (LibraryKind::Playlist, true) => {
                    actions::add_to_rootlist(a, user, &[i.uri], Root::Top).await?
                }
                (LibraryKind::Playlist, false) => {
                    actions::remove_from_rootlist(a, user, &[i.uri]).await?
                }
                (_, true) => actions::add_to_library(a, &[i.uri], None).await?,
                (_, false) => actions::remove_from_library(a, &[i.uri]).await?,
            },
            Follow(u, true) => actions::follow_users(a, &[u]).await?,
            Follow(u, false) => actions::unfollow_users(a, &[u]).await?,
            Pin(u, true) => actions::pin_library_item(a, &u).await?,
            Pin(u, false) => actions::unpin_library_item(a, &u).await?,
            Create(name, true) => {
                actions::create_folder(a, user, &name, Root::Top).await?;
            }
            Create(name, false) => {
                return Ok(Some(
                    actions::create_playlist(a, user, &name, Root::Top).await?,
                ))
            }
            Edit(u, n, _) if u.contains(":folder:") => {
                actions::rename_folder(a, user, &u, &n).await?
            }
            Edit(u, n, d) => {
                actions::update_playlist_metadata(
                    a,
                    &u,
                    actions::PlaylistMetadataUpdate {
                        name: Some(&n),
                        description: (!d.is_empty()).then_some(d.as_str()),
                        clear_description: d.is_empty(),
                    },
                )
                .await?
            }
            Public(u, on) => actions::set_playlist_public(a, user, &u, on).await?,
            Delete(u) if u.contains(":folder:") => actions::delete_folder(a, user, &u).await?,
            Delete(u) => actions::delete_playlist(a, user, &u).await?,
            Add(u, ts) => Step::Add(ts.to_vec(), Position::Bottom).send(a, &u, begun).await?,
            Remove(u, ids) => Step::Remove(ids).send(a, &u, begun).await?,
            Move(u, ids, pos) => Step::Move(ids, pos).send(a, &u, begun).await?,
            Restore(ref u, _) | Put(ref u, ..) => {
                // The page may be older than what is in the list by now.
                let l = rustify_core::catalog::load_playlist_for(&SpClient::new(a.clone()), a, u, None).await?;
                if l.uids.len() != l.tracks.len() {
                    return Err(SpotifyError::Status { status: 0, body: format!("the rows of {u} have no ids") });
                }
                let steps = if let Put(_, ts, from, _) = &self { versions::sent_to(&l, &versions::with_since(&l.tracks, from, ts)) } else { self.steps(&l) };
                for step in steps {
                    step.send(a, u, begun).await?
                }
            }
            Place(u, pos) => actions::move_in_rootlist(a, user, &[u], pos).await?,
        }
        Ok(None)
    }
    pub fn keys(&self) -> Vec<Route> {
        match self {
            Follow(u, _) => vec![Route::User(u.clone())],
            Like(..) | Likes(..) => vec![Route::item(LIKED), Route::library()],
            Add(u, _) | Remove(u, _) | Move(u, ..) | Restore(u, _) | Put(u, ..) | Edit(u, ..) | Public(u, _)
                if !u.contains(":folder:") =>
            {
                vec![Route::item(u), Route::library()]
            }
            _ => vec![Route::library()],
        }
    }
    fn preview(&self, p: &mut Page, root: bool) {
        match p {
            Page::User(p) => {
                if let Follow(_, value) = self {
                    p.is_following = *value
                }
            }
            Page::Library(lib) => {
                let items = &mut lib.items;
                match self {
                    Save(i, true) if root => items.insert(0, LibraryItem { added_at: session::iso(session::now_ms()), ..i.clone() }),
                    Save(i, false) => items.retain(|x| x.uri != i.uri),
                    Delete(u) => items.retain(|x| x.uri != *u),
                    Create(n, f) if root => items.insert(
                        0,
                        LibraryItem {
                            name: n.clone(),
                            kind: if *f {
                                LibraryKind::Folder
                            } else {
                                LibraryKind::Playlist
                            },
                            subtitle: tr("Saving…").into(),
                            added_at: session::iso(session::now_ms()),
                            ..Default::default()
                        },
                    ),
                    Edit(u, n, _) => {
                        if let Some(i) = items.iter_mut().find(|x| x.uri == *u) {
                            i.name = n.clone()
                        }
                    }
                    Pin(u, val) => {
                        if let Some(i) = items.iter_mut().find(|x| x.uri == *u) {
                            i.pinned = *val
                        }
                        items.sort_by_key(|x| !x.pinned)
                    }
                    Place(u, pos) => {
                        if let Some(i) = items.iter().position(|x| x.uri == *u) {
                            let x = items.remove(i);
                            match pos {
                                Root::Top if root => items.insert(0, x),
                                Root::Bottom if root => items.push(x),
                                _ => (),
                            }
                        }
                    }
                    _ => (),
                }
            }
            Page::List(l) => {
                // Spotify also counts entries that the track list leaves out.
                let hidden = l.total_tracks.saturating_sub(l.tracks.len() as u64);
                let mut like = |t: &Track, on: bool| {
                    if on {
                        if !l.added_by.is_empty() {
                            l.added_by.insert(0, PlaylistMember::default());
                        }
                        l.tracks.insert(0, t.clone());
                        l.uids.insert(0, String::new())
                    } else if let Some(i) = l.tracks.iter().position(|x| x.uri == t.uri) {
                        l.tracks.remove(i);
                        if i < l.added_by.len() {
                            l.added_by.remove(i);
                        }
                        if i < l.uids.len() {
                            l.uids.remove(i);
                        }
                    }
                };
                match self {
                    Like(t, on) => like(t, *on),
                    // The first one is on top again.
                    Likes(ts, on) => ts.iter().rev().for_each(|t| like(t, *on)),
                    Edit(_, n, d) => {
                        l.title = n.clone();
                        l.description = d.clone()
                    }
                    Put(_, ts, ..) => versions::show_as(l, ts),
                    _ => self.steps(l).into_iter().for_each(|step| step.show(l)),
                }
                l.total_tracks = hidden.saturating_add(l.tracks.len() as u64);
                l.total_ms = l.tracks.iter().map(|t| t.duration_ms).sum()
            }
            _ => (),
        }
    }
}
/// Whether the listener can like it: neither a file of this computer nor what the DJ says.
pub fn likeable(t: &Track) -> bool {
    t.narration.is_none() && (t.uri.starts_with("spotify:track:") || t.uri.starts_with("spotify:episode:"))
}
impl Desk {
    /// Whether an edit can begin now. Says so if another one has to be saved first.
    pub fn can_edit(&self, ctx: &mut Context) -> bool {
        if self.pending.is_some() {
            ctx.toast(Some(Icon::Clock), tr("Wait for the current edit to finish"))
        }
        self.pending.is_none()
    }
    /// Whether what is being saved is nothing that the listener did, and that can go on behind the next edit.
    pub fn edits_behind(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.behind)
    }
    pub fn change(&mut self, ctx: &mut Context, c: Change) {
        if self.edits_behind() && c.can_wait() {
            // The same heart once more takes that back.
            let same = |w: &Change| matches!((w, &c), (Like(a, _), Like(b, _)) if a.uri == b.uri) || matches!((w, &c), (Save(a, _), Save(b, _)) if a.uri == b.uri);
            match self.v.edits_wait.iter().position(same) {
                Some(at) => drop(self.v.edits_wait.remove(at)),
                None => {
                    self.v.edits_wait.push(c);
                    ctx.toast(Some(Icon::Clock), tr("Follows as soon as the playlist is updated"))
                }
            }
            return;
        }
        if !self.can_edit(ctx) {
            self.v.glide.by_hand = false;
            return;
        }
        self.go_to_pasted(ctx, &c);
        self.edit(c, None)
    }
    /// Takes back the edit with this number, or the last one, or what was played instead of it. One that is still being saved is taken back
    /// when it is.
    pub fn undo(&mut self, ctx: &mut Context, number: Option<u64>) {
        if self.undo_filter(ctx, number) || self.undo_smart(ctx, number) || self.undo_stars(ctx, number) || self.undo_note(ctx, number) || self.undo_forget(ctx, number) || self.undo_clear(ctx, number) || self.undo_guest(ctx, number) || self.undo_play(ctx, number) {
            return;
        }
        if self.pending.is_some() {
            self.v.undo_waits = Some(number);
            return;
        }
        let list = &mut self.v.undos;
        let at = match number {
            Some(n) => list.iter().position(|u| u.0 == n),
            None => list.len().checked_sub(1),
        };
        let Some(at) = at else { return };
        let (n, c) = list.remove(at);
        ctx.close_toast(n);
        match c.local() {
            (0, _) => (),
            (_, 0) => return ctx.toast(Some(Icon::Info), tr("Local files can’t be added to a playlist.")),
            (local, _) => ctx.toast(Some(Icon::Info), i18n::tn("{count} local file is left out.", "{count} local files are left out.", local as u64)),
        }
        self.edit(c.clone(), Some((n, c)))
    }
    fn edit(&mut self, c: Change, undoes: Option<(u64, Change)>) {
        let back = c.reversed(&self.pages).filter(|_| undoes.is_none());
        let mut keys = c.keys();
        if !matches!(c, Like(..) | Likes(..) | Follow(..) | Add(..) | Remove(..) | Move(..) | Restore(..) | Put(..)) {
            keys.extend(
                self.pages
                    .keys()
                    .filter(|r| matches!(r,Route::Library(u) if !u.is_empty()))
                    .cloned(),
            );
        }
        let mut old = Pages::new();
        for r in &keys {
            self.loading.remove(r);
            if let Some(p) = self.pages.get_mut(r) {
                old.insert(r.clone(), p.clone());
                c.preview(Arc::make_mut(p), r == &Route::library())
            }
        }
        self.v.glide.edited(&c, &old);
        let (songs, on) = match &c {
            Like(t, on) => (std::slice::from_ref(t), *on),
            Likes(ts, on) => (&ts[..], *on),
            _ => (&[][..], false),
        };
        if !songs.is_empty() {
            // A read started before this edit cannot undo its preview.
            self.v.liked_sync.in_flight = None
        }
        let mut liked = Vec::new();
        for t in songs {
            let was = if on { !self.likes.insert(t.uri.clone()) } else { self.likes.remove(&t.uri) };
            liked.push((t.uri.clone(), was))
        }
        self.v.edits += 1;
        let membership = if let Save(i, value) = &c {
            Some((
                i.uri.clone(),
                self.v
                    .membership
                    .insert(i.uri.clone(), *value)
                    .unwrap_or(!value),
            ))
        } else {
            None
        };
        let begun = Arc::new(AtomicBool::new(false));
        let adds = if let Create(_, false) = c { self.v.create_add_track.take() } else { None };
        #[cfg(feature = "lab")]
        let has_songs = adds.is_some();
        self.pending = Some(Undo {
            adds,
            begun: begun.clone(),
            behind: false,
            what: c.clone(),
            pages: old,
            keys,
            delete: if let Delete(u) = &c {
                Some(u.clone())
            } else {
                None
            },
            message: c.message(),
            membership,
            liked,
            back,
            undoes,
        });
        let j = self.jobs.clone();
        #[cfg(feature = "lab")]
        if self.v.edits_go_on {
            return;
        }
        #[cfg(feature = "lab")]
        if self.v.edits_are_saved {
            // A new playlist has an address only where something is done with it.
            let new = has_songs.then(|| "spotify:playlist:saved".to_owned());
            return j.send(Event::Changed(Ok(new.filter(|_| matches!(c, Create(_, false))))));
        }
        // Many songs are sent in many requests.
        let patience = 40
            + match &c {
                Add(_, ts) => ts.len() as u64 / 50,
                Put(_, ts, ..) => ts.len() as u64 / 2,
                _ => 0,
            };
        tokio::spawn(async move {
            let result = match tokio::time::timeout(Duration::from_secs(patience), c.apply(&j, &begun)).await {
                Ok(Ok(new)) => Ok(new),
                _ => Err(tr("Couldn’t save changes. Refreshing from Spotify.")),
            };
            j.send(Event::Changed(result));
            // Nobody else would tell a window that is hidden.
            tray::wake()
        });
    }
    pub fn finish_change(&mut self, ctx: &mut Context, res: Result<Option<String>, &'static str>) {
        let Some(mut undo) = self.pending.take() else {
            return;
        };
        let mut add_after: Option<(String, Arc<[Track]>)> = None;
        let mut undo_after = self.v.undo_waits.take();
        match res {
            Err(msg) => {
                self.smart_failed();
                if let Some((u, value)) = undo.membership {
                    self.v.membership.insert(u, value);
                }
                for (u, was) in undo.liked {
                    if was {
                        self.likes.insert(u);
                    } else {
                        self.likes.remove(&u);
                    }
                }
                self.v.glide.reverted(&undo.pages, &self.pages);
                self.pages.extend(undo.pages);
                // It would be the one before that now.
                undo_after = undo_after.filter(Option::is_some);
                // Songs are put in place in many requests. When only some of them got through, the way back is still known.
                let part = matches!(undo.what, Put(..)) && undo.begun.load(Relaxed);
                let again = undo.undoes.as_ref().map(|u| u.0);
                self.v.undos.extend(undo.undoes);
                let back = undo.back.filter(|_| part).map(|b| self.can_undo(b)).or(again.filter(|_| part));
                self.tell_liked(msg);
                if let Some(Page::List(l)) = self.pages.get(&Route::item(LIKED)).map(AsRef::as_ref)
                {
                    self.likes = l.tracks.iter().map(|t| t.uri.clone()).collect()
                }
                match back {
                    Some(n) => ctx.toast_action(Some(Icon::Warning), tr("Only a part of the changes was saved"), tr("Undo"), n),
                    None => ctx.toast(Some(Icon::Warning), msg),
                }
            }
            Ok(new) => {
                self.keep_edit(ctx, &undo.what);
                self.keep_coming(&undo.what);
                // Without its songs a playlist that was just made would be nothing.
                if self.v.smart.brings() {
                    undo.back = None
                }
                let said = self.smart_saved(&undo.what, undo.adds.is_some()).unwrap_or_else(|| undo.message.to_owned());
                self.open_brought(&undo.what);
                self.prompt_made(&undo.what);
                self.tell_liked(undo.message);
                if let Some(back) = undo.back {
                    let n = self.can_undo(back);
                    ctx.toast_action(Some(Icon::Check), said, tr("Undo"), n)
                } else if !said.is_empty() {
                    ctx.toast(Some(Icon::Check), said)
                }
                if let Some(u) = undo.delete {
                    self.pages.remove(&Route::item(&u));
                    self.pages.remove(&Route::Library(u.clone()));
                    if self.route.uri() == u {
                        self.go(Route::library())
                    }
                }
                if let Some(u) = new {
                    self.smart_born(&u, undo.adds.is_some());
                    if let Some(tracks) = undo.adds.take() {
                        add_after = Some((u, tracks));
                    } else {
                        self.go(Route::item(&u))
                    }
                }
            }
        }
        // The made-up Spotify of the tests saves nothing. This is as if it had, and gave new rows their ids.
        #[cfg(feature = "lab")]
        if self.v.edits_are_saved {
            for k in &undo.keys {
                if let Some(Page::List(l)) = self.pages.get_mut(k).map(Arc::make_mut) {
                    for uid in l.uids.iter_mut().filter(|u| u.is_empty()) {
                        self.v.undo_number += 1;
                        *uid = format!("saved-{}", self.v.undo_number)
                    }
                }
            }
            undo.keys.clear()
        }
        for k in undo.keys {
            if k == Route::library() || self.pages.contains_key(&k) {
                self.reload(k)
            }
        }
        if let Some((u, tracks)) = add_after {
            self.change(ctx, Change::Add(u, tracks));
        }
        if let Some(number) = undo_after {
            self.undo(ctx, number)
        }
        while self.pending.is_none() && !self.v.edits_wait.is_empty() {
            let c = self.v.edits_wait.remove(0);
            // It may have come to that in another way.
            if !matches!(&c, Like(t, on) if self.saved(&t.uri) == *on) {
                self.change(ctx, c)
            }
        }
        if let Some((t, on, tells)) = self.v.like_waits.take() {
            self.like_blind(ctx, t, on, tells)
        }
    }
    /// Remembers how to take the last edit back, and returns the number of that.
    fn can_undo(&mut self, back: Change) -> u64 {
        let n = self.v.undo_number;
        self.v.undo_number += 1;
        if self.v.undos.len() == UNDOS {
            self.v.undos.remove(0);
        }
        self.v.undos.push((n, back));
        n
    }
    /// Finishes an edit that was saved while the window is in no hurry to draw, or away.
    pub fn finish_behind(&mut self, ctx: &mut Context, away: bool) {
        if self.pending.is_none() {
            return;
        }
        self.drop_pictures();
        self.waiting.extend(self.rx.try_iter());
        while let Some(at) = self.waiting.iter().position(|e| matches!(e, Event::Changed(_))) {
            let Some(Event::Changed(result)) = self.waiting.remove(at) else { return };
            self.finish_change(ctx, result);
            // Its message would be the first thing to see when the window comes back, however late.
            if let Some((n, _)) = self.v.undos.last().filter(|_| away) {
                ctx.close_toast(*n)
            }
        }
    }
    /// Likes the song that plays. `takes` likes one no longer that was liked already.
    pub fn like_playing(&mut self, ctx: &mut Context, takes: bool) {
        // Without frames nobody has looked at the player since.
        let here = self.v.behind && self.v.connect_remote.is_empty();
        let song = if here { self.player.snapshot().now_playing.clone() } else { self.audio.now_playing.clone() };
        let Some(t) = song else { return self.answer(ctx, None, tr("Nothing is playing.")) };
        if !likeable(&t) {
            self.answer(ctx, Some(&t), tr("Only songs from Spotify can be liked"))
        } else if takes {
            self.like(ctx, &t)
        } else if self.saved(&t.uri) {
            // Nobody looks at the heart from there, so a second press takes nothing away.
            self.answer(ctx, Some(&t), tr("Already in Liked Songs"))
        } else {
            self.like_blind(ctx, t, true, self.v.behind)
        }
    }
    /// Likes a song or no longer does, once the edit before it is saved. The system `tells` what came of it.
    fn like_blind(&mut self, ctx: &mut Context, t: Track, on: bool, tells: bool) {
        if self.pending.is_some() {
            self.v.like_waits = Some((t, on, tells))
        } else if self.saved(&t.uri) != on {
            self.v.like_told = tells.then(|| t.clone());
            if t.uri.starts_with("spotify:track:") { self.change(ctx, Like(t, on)) } else { self.like(ctx, &t) }
        }
    }
    /// The same for an order from outside.
    pub fn like_ordered(&mut self, ctx: &mut Context, t: Track, on: bool) -> &'static str {
        match (self.saved(&t.uri) == on, on) {
            (true, true) => "Already in Liked Songs",
            (true, false) => "Not in Liked Songs",
            (_, on) => {
                self.like_blind(ctx, t, on, false);
                if on { "Added to Liked Songs" } else { "Removed from Liked Songs" }
            }
        }
    }
    /// Answers a like from another window with what became of it.
    fn tell_liked(&mut self, said: &str) {
        if let Some(t) = self.v.like_told.take() {
            self.note(Some(&t), said)
        }
    }
    pub fn like(&mut self, ctx: &mut Context, t: &Track) {
        if t.uri.starts_with("spotify:episode:") {
            self.change(
                ctx,
                Save(
                    LibraryItem {
                        uri: t.uri.clone(),
                        name: t.title.clone(),
                        art: t.art.clone(),
                        ..Default::default()
                    },
                    !self.saved(&t.uri),
                ),
            )
        } else if t.uri.starts_with("spotify:track:") {
            if !self.pages.contains_key(&Route::item(LIKED)) {
                self.reload(Route::item(LIKED));
                ctx.toast(Some(Icon::Clock), tr("Refreshing Liked Songs"));
                return;
            }
            self.change(ctx, Like(t.clone(), !self.saved(&t.uri)))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editing_a_playlist_preserves_unlisted_entries() {
        let mut p = Page::List(PlaylistPage {
            tracks: vec![Track::default()],
            uids: vec!["a".into()],
            total_tracks: 2,
            ..Default::default()
        });
        Edit("p".into(), "New".into(), String::new()).preview(&mut p, false);
        assert!(matches!(&p, Page::List(l) if l.total_tracks == 2));
        Remove("p".into(), vec!["a".into()]).preview(&mut p, false);
        assert!(matches!(&p, Page::List(l) if l.total_tracks == 1));
    }

    #[test]
    fn moving_duplicates_uses_row_ids() {
        let t = Track {
            uri: "same".into(),
            ..Default::default()
        };
        let mut p = Page::List(PlaylistPage {
            tracks: vec![t.clone(), t.clone(), t],
            uids: vec!["a".into(), "b".into(), "c".into()],
            added_by: ["A", "B", "C"].map(|name| PlaylistMember {
                name: name.into(),
                ..Default::default()
            }).to_vec(),
            ..Default::default()
        });
        Move("p".into(), vec!["a".into()], Position::AfterUid("b".into())).preview(&mut p, false);
        Remove("p".into(), vec!["c".into()]).preview(&mut p, false);
        let Page::List(l) = &p else { panic!() };
        assert_eq!(l.uids, ["b", "a"]);
        assert_eq!(l.added_by.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        assert_eq!(l.total_tracks, 2);
        // A row that is gone already does not take another one with it.
        Remove("p".into(), vec!["a".into(), "c".into(), String::new()]).preview(&mut p, false);
        let Page::List(l) = p else { panic!() };
        assert_eq!(l.uids, ["b"]);
        assert_eq!(l.total_tracks, 1);
    }
    /// A list with a song for every letter, whose rows have the letter and a number as their ids.
    fn list(songs: &str) -> PlaylistPage {
        let track = |c: char| Track { uri: c.to_string(), ..Default::default() };
        PlaylistPage {
            tracks: songs.chars().map(track).collect(),
            uids: songs.chars().enumerate().map(|(i, c)| format!("{c}{i}")).collect(),
            ..Default::default()
        }
    }
    fn songs(l: &PlaylistPage) -> String {
        assert_eq!(l.uids.len(), l.tracks.len());
        l.tracks.iter().map(|t| t.uri.as_str()).collect()
    }
    fn ids(l: &PlaylistPage, at: &[usize]) -> Vec<String> {
        at.iter().map(|i| l.uids[*i].clone()).collect()
    }
    /// Does it, and then takes it back in the list that Spotify returns after it.
    fn there_and_back(l: &PlaylistPage, c: Change) -> (String, String) {
        let pages = Pages::from([(Route::item("p"), Arc::new(Page::List(l.clone())))]);
        let back = c.reversed(&pages).unwrap();
        let run = |c: &Change, l: &PlaylistPage| {
            let mut l = l.clone();
            c.steps(&l).into_iter().for_each(|s| s.show(&mut l));
            for (n, uid) in l.uids.iter_mut().enumerate().filter(|u| u.1.is_empty()) {
                *uid = format!("new{n}")
            }
            l
        };
        let there = run(&c, l);
        (songs(&there), songs(&run(&back, &there)))
    }
    #[test]
    fn edits_of_a_list_are_taken_back() {
        let l = list("abacda");
        let p = || String::from("p");
        let add: Arc<[Track]> = list("ax").tracks.into();
        assert_eq!(there_and_back(&l, Add(p(), add)), ("abacdaax".into(), "abacda".into()));
        // Not next to each other, from the top on, and one song in three rows.
        assert_eq!(there_and_back(&l, Remove(p(), ids(&l, &[0, 1, 3, 5]))), ("ad".into(), "abacda".into()));
        assert_eq!(there_and_back(&l, Remove(p(), ids(&l, &[0, 1, 2, 3, 4, 5]))), ("".into(), "abacda".into()));
        let to = |i: usize| Position::AfterUid(l.uids[i].clone());
        assert_eq!(there_and_back(&l, Move(p(), ids(&l, &[0, 1, 4]), to(5))), ("acaabd".into(), "abacda".into()));
        assert_eq!(there_and_back(&l, Move(p(), ids(&l, &[5]), Position::Top)), ("aabacd".into(), "abacda".into()));
        // Next to a row that moves along there is no place.
        assert_eq!(there_and_back(&l, Move(p(), ids(&l, &[0, 1]), to(1))).0, "abacda");
    }
    #[test]
    fn an_older_edit_finds_rows_that_are_new_since() {
        let l = list("abcd");
        let pages = Pages::from([(Route::item("p"), Arc::new(Page::List(l.clone())))]);
        let back = Move("p".into(), ids(&l, &[1]), Position::Bottom).reversed(&pages).unwrap();
        // All of them were removed since and added again, so only the songs are the same.
        let mut now = list("acdb");
        now.uids = (0..4).map(|i| format!("new{i}")).collect();
        back.steps(&now).into_iter().for_each(|s| s.show(&mut now));
        assert_eq!(songs(&now), "abcd");
        // The song above is gone. The others keep close to where they were.
        let mut now = list("db");
        back.steps(&now).into_iter().for_each(|s| s.show(&mut now));
        assert_eq!(songs(&now), "db");
        // Without ids nothing is touched.
        let mut now = list("acdb");
        now.uids.clear();
        assert!(back.steps(&now).is_empty());
    }
    #[test]
    fn switches_and_names_are_taken_back() {
        let mut l = list("ab");
        l.title = "Old".into();
        l.description = "About".into();
        let pages = Pages::from([(Route::item("p"), Arc::new(Page::List(l)))]);
        assert!(matches!(Pin("p".into(), true).reversed(&pages), Some(Pin(_, false))));
        assert!(matches!(Like(Track::default(), false).reversed(&pages), Some(Like(_, true))));
        let back = Edit("p".into(), "New".into(), String::new()).reversed(&pages);
        assert!(matches!(back, Some(Edit(_, n, d)) if n == "Old" && d == "About"));
        assert!(Edit("q".into(), "New".into(), String::new()).reversed(&pages).is_none());
        assert!(Delete("p".into()).reversed(&pages).is_none());
    }
}
