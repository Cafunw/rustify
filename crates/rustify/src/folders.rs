//! A folder of the library opens when songs are held over it for a moment, so that they can be let go over a list
//! in it. It folds back once they are gone.
use super::*;
use std::rc::Rc;

/// How long songs are held over a folder until it opens, in seconds.
const OPENS: f64 = 0.6;
/// How long it stays open once nothing is dragged any more, and what was has landed.
const RESTS: f64 = 0.3;
/// How far the entries of a folder are to the right of it.
pub const INSIDE: f32 = 14.;

/// The folders that are open for what is dragged.
#[derive(Default)]
pub struct Folders {
    /// The one that songs are held over, since when, and in which frame they were last.
    over: Option<(String, f64, u64)>,
    open: Vec<String>,
    until: f64,
    /// How much of what is in them is seen. It is gone before they fold.
    pub shown: f32,
    inside: HashMap<String, Inside>,
    column: Option<Column>,
}
/// What is in a folder, for the page it is made of.
struct Inside {
    page: Arc<Page>,
    sort: LibrarySort,
    items: Rc<Vec<LibraryItem>>,
}
/// The entries of the column with those of the open folders, and how deep each of them is.
struct Column {
    from: Rc<Vec<LibraryItem>>,
    inside: Vec<(String, Option<Rc<Vec<LibraryItem>>>)>,
    items: Rc<Vec<LibraryItem>>,
    deep: Rc<Vec<u8>>,
}

impl Desk {
    /// Songs are held over the folder `uri` in this frame.
    pub fn hold_over_folder(&mut self, ctx: &mut Context, uri: &str) {
        let f = &mut self.v.folders;
        let since = match &f.over {
            Some((u, since, frame)) if u == uri && frame + 1 >= ctx.frame => *since,
            _ => ctx.time,
        };
        f.over = Some((uri.into(), since, ctx.frame));
        // It is there already when it opens, most of the time.
        let route = Route::Library(uri.into());
        self.ensure(&route);
        if !self.v.folders.open.iter().any(|o| o == uri) {
            if ctx.time - since > OPENS && self.pages.contains_key(&route) {
                self.v.folders.open.push(uri.into())
            }
            ctx.request_repaint()
        }
    }
    /// Whether folders are open for songs that are dragged. Those that are not needed any more are folded.
    pub fn folders_open(&mut self, ctx: &mut Context) -> bool {
        if self.v.folders.open.is_empty() {
            return false;
        }
        let busy = playback::songs_held(ctx) || self.v.landing.is_some() || self.v.gulp.is_some();
        if busy {
            self.v.folders.until = ctx.time + RESTS
        }
        let stays = ctx.time <= self.v.folders.until;
        let shown = ctx.animate_bool(Id::new("folders-shown"), stays, Tuning::new(0.18, 1.)).clamp(0., 1.);
        if !stays && (shown < 0.03 || ctx.dragged_id().is_some()) {
            self.v.folders = Folders::default();
            return false;
        }
        self.v.folders.shown = shown;
        if !busy {
            ctx.request_repaint()
        }
        true
    }
    /// The entries of the folder `uri`, if it is open.
    pub fn inside(&mut self, uri: &str) -> Option<Rc<Vec<LibraryItem>>> {
        let f = &mut self.v.folders;
        if !f.open.iter().any(|o| o == uri) {
            return None;
        }
        let page = self.pages.get(&Route::Library(uri.into()))?;
        let sort = self.extra.library_sort;
        if let Some(i) = f.inside.get(uri).filter(|i| Arc::ptr_eq(&i.page, page) && i.sort == sort) {
            return Some(i.items.clone());
        }
        let Page::Library(l) = &**page else { return None };
        let items = Rc::new(library::filter(l.items.iter(), None, "", sort));
        f.inside.insert(uri.into(), Inside { page: page.clone(), sort, items: items.clone() });
        Some(items)
    }
    /// `items` with what is in the folders that are open, and how deep each entry is. Without any there is
    /// nothing to say about that.
    pub fn unfolded(&mut self, ctx: &mut Context, items: Rc<Vec<LibraryItem>>) -> (Rc<Vec<LibraryItem>>, Rc<Vec<u8>>) {
        if !self.folders_open(ctx) {
            return (items, Rc::default());
        }
        let open = self.v.folders.open.clone();
        let inside: Vec<_> = open.into_iter().map(|u| (self.inside(&u), u)).map(|(i, u)| (u, i)).collect();
        let same = |a: &Option<Rc<Vec<LibraryItem>>>, b: &Option<Rc<Vec<LibraryItem>>>| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if let Some(c) = &self.v.folders.column {
            let still = Rc::ptr_eq(&c.from, &items) && c.inside.len() == inside.len() && c.inside.iter().zip(&inside).all(|(a, b)| a.0 == b.0 && same(&a.1, &b.1));
            if still {
                return (c.items.clone(), c.deep.clone());
            }
        }
        let (mut all, mut deep) = (Vec::new(), Vec::new());
        spread(&items, &inside, &mut |i, n| {
            all.push(i.clone());
            deep.push(n)
        });
        let (all, deep) = (Rc::new(all), Rc::new(deep));
        self.v.folders.column = Some(Column { from: items, inside, items: all.clone(), deep: deep.clone() });
        (all, deep)
    }
}
/// The entries around the one `n` that it comes out between: the folder it is in, and the one below that. `deep` is
/// how deep each of them is.
pub fn between(deep: &[u8], n: usize) -> (Option<usize>, Option<usize>) {
    let less = |m: &usize| deep[*m] < deep[n];
    ((0..n).rev().find(less), (n + 1..deep.len()).find(less))
}
/// Goes through `items` and what is `inside` the open folders among them, with how deep it is there. What is in
/// the list already, as after a search, is not in it twice.
fn spread(items: &[LibraryItem], inside: &[(String, Option<Rc<Vec<LibraryItem>>>)], each: &mut impl FnMut(&LibraryItem, u8)) {
    fn go<'a>(items: &'a [LibraryItem], inside: &'a [(String, Option<Rc<Vec<LibraryItem>>>)], deep: u8, seen: &mut HashSet<&'a str>, each: &mut impl FnMut(&LibraryItem, u8)) {
        for i in items {
            if deep > 0 && !seen.insert(&i.uri) {
                continue;
            }
            each(i, deep);
            if let Some((_, Some(more))) = inside.iter().find(|(u, _)| *u == i.uri) {
                go(more, inside, deep + 1, seen, each)
            }
        }
    }
    let mut seen = items.iter().map(|i| i.uri.as_str()).collect();
    go(items, inside, 0, &mut seen, each)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_folders_have_their_entries_below_them() {
        let list = |s: &str| s.chars().map(|c| LibraryItem { uri: c.into(), ..Default::default() }).collect::<Vec<_>>();
        let shown = |inside: &[(&str, &str)]| {
            let inside: Vec<_> = inside.iter().map(|(u, s)| (u.to_string(), Some(Rc::new(list(s))))).collect();
            let mut out = String::new();
            spread(&list("aFb"), &inside, &mut |i, n| out += &format!("{}{n}", i.uri));
            out
        };
        assert_eq!(shown(&[]), "a0F0b0");
        // One in another one, and what is there already stays where it is.
        assert_eq!(shown(&[("F", "xGa"), ("G", "yF")]), "a0F0x1G1y2b0");
        assert_eq!(shown(&[("G", "y")]), "a0F0b0");
        let deep = [0, 0, 1, 1, 2, 0];
        assert_eq!(between(&deep, 2), (Some(1), Some(5)));
        assert_eq!(between(&deep, 4), (Some(3), Some(5)));
        assert_eq!(between(&deep[..5], 3), (Some(1), None));
    }
}
