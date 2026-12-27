//! What the parts that look after playlists hear from their work in the background.
use super::*;

pub enum News {
    /// The songs whose links were pasted into a playlist: its address, its name, and what Spotify knows of them.
    Pasted(String, String, Vec<Track>),
}
impl Desk {
    pub fn care_news(&mut self, ctx: &mut Context, news: News) {
        match news {
            News::Pasted(uri, name, songs) => self.paste_songs(ctx, &uri, &name, songs),
        }
        ctx.request_repaint()
    }
}
