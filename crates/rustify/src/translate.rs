//! What the lines of a song say, in the language of the app and below the words. Spotify brings it along for
//! some songs. The others are asked for from DeepL, once the listener has given a key for it.
use super::*;
use rustify_core::lyrics::{Lyrics, Translation};
use rustify_core::translate::{self, same_language, Trouble, Usage};

/// Where people get a key.
const KEYS: &str = "https://www.deepl.com/your-account/keys";
/// Songs whose translations are at hand.
const MOST: usize = 24;
/// No answer is asked for again after this long, and after twice as long each time that there is none.
const AGAIN: Duration = Duration::from_secs(40);
const RARELY: Duration = Duration::from_secs(320);
/// A plan without a limit says that it has this many letters or more.
const ENDLESS: u64 = 1_000_000_000;

pub enum News {
    /// The lines of a song in a language.
    Lines(String, String, Result<Translation, Trouble>),
    /// What DeepL said to a key that was entered.
    Key(Result<Usage, Trouble>),
    /// The key is gone.
    Gone,
    /// The file with it could not be changed.
    Unsaved,
    Used(Option<Usage>),
}

enum Found {
    Asked,
    There(Arc<Translation>),
    Missed(std::time::Instant),
}

pub struct Translator {
    /// By song, in this language.
    songs: HashMap<String, Found>,
    language: String,
    /// There is a key.
    pub key: bool,
    /// Nothing more is asked for until the listener does something: the key is of no use at the moment.
    stopped: bool,
    /// How often in a row it went wrong, and what the listener was told about it.
    misses: u32,
    told: Option<Trouble>,
    draft: String,
    typing: bool,
    checking: bool,
    used: Option<Usage>,
    asked: bool,
}
impl Default for Translator {
    fn default() -> Self {
        Self { songs: HashMap::new(), language: String::new(), key: translate::has_key(), stopped: false, misses: 0, told: None, draft: String::new(), typing: false, checking: false, used: None, asked: false }
    }
}
impl Translator {
    /// The translation of a song that is there, and whether one is on its way.
    fn of(&self, uri: &str) -> (Option<&Arc<Translation>>, bool) {
        match self.songs.get(uri) {
            Some(Found::There(t)) => (Some(t).filter(|t| !is_empty(t)), false),
            found => (None, matches!(found, Some(Found::Asked))),
        }
    }
    /// How long to wait before the next try.
    fn pause(&self) -> Duration {
        (AGAIN * 2u32.pow(self.misses.saturating_sub(1).min(8))).min(RARELY)
    }
    /// It went wrong again. The listener hears of it once, and not each time that nobody is there: `true` if this is
    /// the time to say it.
    fn missed(&mut self, why: Trouble, shown: bool) -> bool {
        self.stopped |= why != Trouble::Other;
        self.misses += 1;
        shown && self.told.replace(why) != Some(why)
    }
    /// The listener did something about it, so that it is worth another try.
    fn anew(&mut self) {
        (self.stopped, self.misses, self.told) = (false, 0, None);
        self.songs.retain(|_, f| !matches!(f, Found::Missed(_)))
    }
    /// Whether there is something to switch on for these lyrics.
    fn can(&self, uri: &str, l: &Lyrics) -> bool {
        let known = l.translations.iter().any(|t| same_language(&t.language, &self.language));
        // What is in this language already has nothing to translate.
        let own = l.language.as_deref().is_some_and(|o| same_language(o, &self.language)) || matches!(self.songs.get(uri), Some(Found::There(t)) if is_empty(t));
        !own && (known || self.key)
    }
}

fn is_empty(t: &Translation) -> bool {
    t.lines.iter().all(|l| l.is_empty())
}
fn language() -> String {
    rustify_core::client::language_code().unwrap_or_else(|| "en".into())
}
fn says(t: Trouble) -> &'static str {
    match t {
        Trouble::Key => tr("DeepL does not accept this key. You can enter another one in Settings, under Lyrics."),
        Trouble::Spent => tr("Your DeepL key has no characters left for this month."),
        Trouble::Language => tr("DeepL does not translate into this language."),
        Trouble::Other => tr("DeepL did not answer. Try again in a moment."),
    }
}

impl Jobs {
    fn translation(&self, uri: String, lines: Vec<String>, language: String) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let t = Translation { lines: lab::fixture::meaning(&lines), language: language.clone() };
                return j.send(Event::Translation(News::Lines(uri, language, Ok(t))));
            }
            let words: Vec<&str> = lines.iter().map(String::as_str).collect();
            let found = translate::translate(&words, &language).await;
            j.send(Event::Translation(News::Lines(uri, language, found)))
        });
    }
    /// Keeps a key that DeepL knows.
    fn translation_key(&self, key: String) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                let known = if key.ends_with(":fx") { Ok(Usage { used: 1_200, most: 500_000 }) } else { Err(Trouble::Key) };
                return j.send(Event::Translation(News::Key(known)));
            }
            let known = translate::usage(&key).await;
            let kept = match known {
                Ok(_) => tokio::task::spawn_blocking(move || translate::set_key(&key).is_ok()).await.unwrap_or(false),
                Err(_) => true,
            };
            j.send(Event::Translation(if kept { News::Key(known) } else { News::Unsaved }))
        });
    }
    fn forget_translation_key(&self) {
        let j = self.clone();
        tokio::task::spawn_blocking(move || {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return j.send(Event::Translation(News::Gone));
            }
            j.send(Event::Translation(if translate::set_key("").is_ok() { News::Gone } else { News::Unsaved }))
        });
    }
    fn translation_use(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            #[cfg(feature = "lab")]
            if lab::fixture::active() {
                return j.send(Event::Translation(News::Used(Some(Usage { used: 1_900, most: 500_000 }))));
            }
            j.send(Event::Translation(News::Used(translate::usage(&translate::key()).await.ok())))
        });
    }
}

impl Desk {
    /// What the lines of a song say, if that is there, and whether it is shown. Asks for it when it is wanted.
    pub fn translation(&mut self, uri: &str, l: &Lyrics) -> (Option<Arc<Translation>>, bool) {
        let now = language();
        let t = &mut self.v.translator;
        if t.language != now {
            // Another language is another try.
            t.language = now;
            t.anew();
            t.songs.clear()
        }
        if self.extra.translate && t.can(uri, l) {
            let ask = match t.songs.get(uri) {
                None => true,
                Some(Found::Missed(at)) => at.elapsed() > t.pause(),
                Some(_) => false,
            };
            if ask {
                if t.songs.len() >= MOST {
                    t.songs.clear()
                }
                if let Some(own) = l.translations.iter().find(|o| same_language(&o.language, &t.language)) {
                    t.songs.insert(uri.to_owned(), Found::There(Arc::new(own.clone())));
                } else if t.key && !t.stopped {
                    t.songs.insert(uri.to_owned(), Found::Asked);
                    self.jobs.translation(uri.to_owned(), l.lines.iter().map(|l| l.words.clone()).collect(), t.language.clone())
                }
            }
        }
        (self.v.translator.of(uri).0.cloned(), self.extra.translate)
    }
    /// For the switch below the lyrics: whether it has something to do for them, and whether it is at it.
    pub fn translation_state(&self, uri: &str, l: &Lyrics) -> (bool, bool) {
        let t = &self.v.translator;
        (t.can(uri, l), self.extra.translate && t.of(uri).1)
    }
    pub fn toggle_translation(&mut self) {
        self.extra.translate ^= true;
        self.v.translator.anew();
        self.save()
    }
    pub fn translation_news(&mut self, ctx: &mut Context, news: News) {
        let t = &mut self.v.translator;
        match news {
            News::Lines(uri, language, found) => {
                // The app speaks another language by now.
                if t.language != language {
                    return;
                }
                let shown = self.audio.now_playing.as_ref().is_some_and(|s| s.uri == uri);
                // It counts the letters again when somebody looks.
                (t.used, t.asked) = (None, false);
                let found = match found {
                    Ok(found) => {
                        (t.misses, t.told) = (0, None);
                        if is_empty(&found) && shown {
                            ctx.toast(None, tr("These lyrics are in your language already."))
                        }
                        Found::There(Arc::new(found))
                    }
                    Err(why) => {
                        if t.missed(why, shown) {
                            ctx.toast(Some(Icon::Warning), says(why))
                        }
                        Found::Missed(std::time::Instant::now())
                    }
                };
                t.songs.insert(uri, found);
            }
            News::Key(known) => {
                t.checking = false;
                match known {
                    Ok(used) => {
                        (t.key, t.used) = (true, Some(used));
                        t.draft.clear();
                        t.anew()
                    }
                    Err(Trouble::Key) => ctx.toast(Some(Icon::Warning), tr("DeepL does not accept this key.")),
                    Err(why) => ctx.toast(Some(Icon::Warning), says(why)),
                }
            }
            News::Gone => (t.key, t.used, t.asked) = (false, None, false),
            News::Unsaved => {
                t.checking = false;
                ctx.toast(Some(Icon::Warning), tr("The key could not be saved. Check disk permissions."))
            }
            News::Used(used) => t.used = used,
        }
        ctx.request_repaint()
    }

    /// The switch and the key among the settings.
    pub fn translation_settings(&mut self, ui: &mut Ui) {
        let searching = !self.v.settings_query.trim().is_empty();
        if self.setting_switch(ui, tr("Translation below the lines"), self.extra.translate) {
            self.toggle_translation()
        }
        if !searching {
            let style = TextStyle::new(14.).wrap(ui.available_width());
            ui.styled_text(tr("Spotify has a translation for some songs. With a key of your own, the lyrics of the others are sent to DeepL."), style, muted_color());
        }
        let id = ui.make_id("translation-key");
        let there = ui.ctx.animate_bool(id, self.extra.translate || self.v.translator.key || searching, motion::tune(motion::Move::Panel, Tuning::SMOOTH)).clamp(0., 1.);
        if there < 0.01 {
            return;
        }
        let opacity = ui.opacity;
        ui.opacity *= there;
        self.translation_key(ui);
        ui.opacity = opacity
    }
    fn translation_key(&mut self, ui: &mut Ui) {
        let Some(b) = self.setting(ui, tr("DeepL key")) else { return };
        let t = &mut self.v.translator;
        if t.key {
            if !std::mem::replace(&mut t.asked, true) && t.used.is_none() {
                self.jobs.translation_use()
            }
            let words = match t.used {
                Some(u) if u.most == 0 || u.most >= ENDLESS => tf("{count} characters this month", &[("count", &format_count(u.used))]),
                Some(u) => tf("{count} of {total} characters this month", &[("count", &format_count(u.used)), ("total", &format_count(u.most))]),
                None => tr("Saved").into(),
            };
            let l = clamp(ui, &words, 12.5, Weight::Medium, b.width() - 40., 2);
            ui.painter().text(vec2(b.right() - 40. - l.size.x, (b.center().y - l.size.y * 0.5).round()), &l, muted_color());
            if icon(ui, "forget-translation-key", sub(b, b.width() - 32., 1., 32., 32.), Icon::Trash, tr("Delete the key"), false) {
                self.jobs.forget_translation_key()
            }
            return;
        }
        let words = if t.checking { "" } else { tr("Save") };
        let save = button_width(ui, tr("Save"), 13., 26., 0.);
        let field = sub(b, 0., 0., b.width() - save - 8., 34.);
        let theme = &mut ui.ctx.theme;
        let usual = (std::mem::replace(&mut theme.control_height, 34.), std::mem::replace(&mut theme.body_size, 14.));
        let typed = ui.in_rect("translation-key", field, |ui| ui.add(TextEdit::new(&mut t.draft).password().hint(tr("Key")).width(field.width())));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        ui.ctx.access_label(typed.id, tr("DeepL key"));
        // Enter takes the keyboard from the field before it gets here.
        let entered = std::mem::replace(&mut t.typing, typed.focused) && ui.ctx.input.take_key(Key::Enter);
        let a = sub(b, b.width() - save, 0., save, 34.);
        let ready = !t.draft.trim().is_empty() && !t.checking;
        ui.enabled &= ready;
        let opacity = ui.opacity;
        ui.opacity *= if ready || t.checking { 1. } else { 0.5 };
        let saved = button(ui, "save-translation-key", a, words, None, 13., Tone::Main, true);
        ui.opacity = opacity;
        ui.enabled = true;
        if t.checking {
            spinner(ui, a.center(), 0.5)
        }
        if ready && (saved || entered) {
            t.checking = true;
            self.jobs.translation_key(t.draft.trim().to_owned())
        }
        self.v.editing |= typed.focused;
        let a = row(ui, 22.);
        let label = tr("Get a key from DeepL");
        if link_text_ex(ui, "deepl-keys", sub(a, 15., 0., a.width() - 30., 22.), label, 13., Weight::Medium, muted_color()).0 {
            ui.ctx.host_commands.push(rust_glass::context::HostCommand::OpenUrl(KEYS.into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(language: Option<&str>, translations: &[&str]) -> Lyrics {
        let to = |l: &&str| Translation { language: l.to_string(), lines: vec!["Hola".into()] };
        Lyrics { language: language.map(Into::into), translations: translations.iter().map(to).collect(), ..Default::default() }
    }
    #[test]
    fn a_translation_is_offered_where_there_is_one_to_get() {
        let mut t = Translator { language: "es".into(), key: false, ..Default::default() };
        assert!(!t.can("a", &song(Some("en"), &[])), "no key, and Spotify has none");
        assert!(!t.can("a", &song(Some("en"), &["de"])), "of no use");
        assert!(t.can("a", &song(Some("en"), &["de", "es"])));
        t.key = true;
        assert!(t.can("a", &song(Some("en"), &[])) && t.can("a", &song(None, &[])));
        assert!(!t.can("a", &song(Some("es"), &[])), "it is in this language");
        // DeepL found the same.
        t.songs.insert("a".into(), Found::There(Arc::new(Translation { language: "es".into(), lines: vec![String::new(); 3] })));
        assert!(!t.can("a", &song(None, &[])) && t.can("b", &song(None, &[])));
        assert_eq!(t.of("a"), (None, false));
        t.songs.insert("b".into(), Found::Asked);
        assert_eq!(t.of("b"), (None, true));
    }
    #[test]
    fn a_service_that_is_away_is_told_of_once_and_asked_less_and_less() {
        let mut t = Translator { language: "es".into(), key: true, ..Default::default() };
        t.songs.insert("a".into(), Found::Missed(std::time::Instant::now()));
        assert!(!t.missed(Trouble::Other, false), "its song is over");
        assert!(t.missed(Trouble::Other, true) && !t.missed(Trouble::Other, true));
        assert_eq!(t.pause(), AGAIN * 4);
        (0..40).for_each(|_| assert!(!t.missed(Trouble::Other, true)));
        assert_eq!(t.pause(), RARELY);
        assert!(!t.stopped && t.missed(Trouble::Spent, true) && t.stopped, "that is something else");
        t.anew();
        assert!(!t.stopped && t.songs.is_empty() && t.pause() == AGAIN && t.missed(Trouble::Other, true));
    }
}
