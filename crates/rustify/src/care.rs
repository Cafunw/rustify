//! What the parts that look after playlists hear from their work in the background.
use super::*;
use std::sync::Arc;

pub enum News {
    /// The songs whose links were pasted into a playlist: its address, its name, and what Spotify knows of them.
    Pasted(String, String, Vec<Track>),
    /// The playlists as their files have them, and all addresses that are there by now.
    Held(Vec<keep::Held>),
    Own(Vec<String>),
    /// One of them was loaded, and what Spotify calls its state.
    Seen(Arc<Page>, Option<String>),
    /// The look at the playlists is over, and whether it got to its end.
    Looked(bool),
    /// The file of the playlist with this address.
    Kept(String, Box<keep::Kept>),
    /// What can take the place of a song that does not play, in the playlist with the first address, and whether
    /// Spotify has answered that.
    Instead(String, String, Option<Track>, bool),
    /// The order that was worked out for the songs of the playlist with this address, and whether its first one stays.
    Arranged(String, bool, Vec<usize>),
    /// What DJ picked for this playlist, and what it was asked for.
    Prompted(String, String, Result<Vec<Track>, &'static str>),
    /// Songs that fit the playlist with this address.
    Suggested(String, Vec<Track>),
    /// The files with playlists.
    Tables(tables::News),
    /// The page of a playlist that a song shall be taken out of.
    TakeOut(Route, Option<Arc<Page>>, String),
}
impl Desk {
    pub fn care_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::Pasted(uri, name, songs) => self.paste_songs(ctx, &uri, &name, songs),
            News::Held(held) => self.lists_read(held),
            News::Own(own) => self.only_lists(own),
            News::Seen(page, rev) => self.keep_page(&page, rev),
            News::Looked(all) => self.lists_looked(ctx, all),
            News::Kept(uri, kept) => self.versions_read(ctx, &uri, &kept),
            News::Instead(list, song, with, sure) => self.found_instead(&list, song, with, sure),
            News::Arranged(list, first, order) => self.arranged(ctx, &list, first, order),
            News::Prompted(list, text, songs) => self.prompt_answered(ctx, list, text, songs),
            News::Suggested(list, songs) => self.suggested(&list, songs),
            News::Tables(news) => self.tables_news(ctx, news),
            News::TakeOut(route, Some(page), song) => {
                self.pages.insert(route, page.clone());
                self.take_out_of(ctx, &page, &song)
            }
            News::TakeOut(_, None, _) => ctx.toast(Some(Icon::Warning), tr("Couldn’t save changes. Refreshing from Spotify.")),
        }
        ctx.request_repaint()
    }
}
