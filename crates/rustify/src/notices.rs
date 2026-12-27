//! Notes that the system shows outside of the window: what became of a key that was pressed in another
//! program. They are for a listener who does not look at the window, which has messages of its own.
use super::*;
use image::imageops::FilterType;

/// A square picture.
pub struct Picture {
    pub side: u32,
    pub rgba: Vec<u8>,
}
pub struct Note {
    pub title: String,
    pub text: String,
    pub cover: Option<Picture>,
}
/// Covers are shown about 48 points wide, on a screen with up to three pixels for each.
const SIDE: u32 = 144;

fn picture(file: &[u8]) -> Option<Picture> {
    let img = image::load_from_memory(file).ok()?.resize_to_fill(SIDE, SIDE, FilterType::Triangle);
    Some(Picture { side: SIDE, rgba: img.into_rgba8().into_raw() })
}

impl Desk {
    /// Says something about a song where the listener looks: in the window, or outside of it.
    pub fn answer(&mut self, ctx: &mut Context, t: Option<&Track>, text: &str) {
        if self.v.behind { self.note(t, text) } else { ctx.toast(Some(Icon::Info), text) }
    }
    /// Shows a note about a song.
    pub fn note(&mut self, t: Option<&Track>, text: &str) {
        let title = match t {
            Some(t) if t.title.is_empty() => tr("Untitled"),
            Some(t) => item_title(&t.uri, &t.title),
            None => tr("Rustify"),
        };
        let (title, text, url) = (title.to_owned(), text.to_owned(), t.and_then(|t| t.art.pick(SIDE)));
        #[cfg(feature = "lab")]
        self.v.notes.push((title.clone(), text.clone()));
        if !tray::NOTES || cfg!(test) {
            return;
        }
        let j = self.jobs.clone();
        tokio::spawn(async move {
            // It says something without its cover too, but nothing when it is late.
            let file = match url {
                Some(url) => tokio::time::timeout(Duration::from_secs(2), j.picture(&url)).await.ok().and_then(|p| p.0),
                None => None,
            };
            let show = move || tray::note(&Note { title, text, cover: file.as_deref().and_then(picture) });
            let _ = tokio::task::spawn_blocking(show).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_becomes_a_square() {
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(300, 200, image::Rgb([10, 200, 30])).write_to(&mut file, image::ImageFormat::Png).unwrap();
        let p = picture(file.get_ref()).unwrap();
        assert_eq!((p.side, p.rgba.len()), (SIDE, (SIDE * SIDE * 4) as usize));
        assert_eq!(&p.rgba[..4], [10, 200, 30, 255]);
        assert!(picture(b"no picture").is_none());
    }
}
