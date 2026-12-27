//! Lyrics in the language of the listener. Spotify sends some along with the lyrics. The others are asked for
//! from DeepL, for a listener who has a key for it, and kept, as every letter counts there.

use crate::error::SpotifyError;
use crate::login::{read_private, write_private};
use crate::lyrics::Translation;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::Duration;

/// What DeepL takes at once: this many texts, and a body of 128 KiB.
const TEXTS: usize = 50;
const LETTERS: usize = 40_000;
/// It is told so much of the song along with each part, which counts for nothing and makes "it" and "they" right.
const CONTEXT: usize = 4_000;
const TIMEOUT: Duration = Duration::from_secs(25);
/// Songs whose translations stay on this computer.
const KEPT: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It is none of DeepL.
    Key,
    /// All letters of this month are used up.
    Spent,
    /// DeepL does not know the language.
    Language,
    /// No answer, or one that makes no sense.
    Other,
}

/// Letters that were translated this month, and how many the key is good for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub used: u64,
    pub most: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Keys {
    deepl: String,
}

static KEY: LazyLock<RwLock<String>> = LazyLock::new(|| RwLock::new(read_private::<Keys>(&key_path()).map(|k| k.0.deepl).unwrap_or_default()));

fn key_path() -> PathBuf {
    crate::user_data::data_dir().join("translate.json")
}

/// The key of the listener, or nothing.
pub fn key() -> String {
    KEY.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn has_key() -> bool {
    !KEY.read().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// Keeps a key where only this user can read it, or forgets the one that is there.
pub fn set_key(key: &str) -> Result<(), SpotifyError> {
    let key = key.trim();
    if key.is_empty() {
        match fs::remove_file(key_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => (),
        }
    } else {
        write_private(&key_path(), &Keys { deepl: key.to_owned() })?;
    }
    *KEY.write().unwrap_or_else(|e| e.into_inner()) = key.to_owned();
    Ok(())
}

/// Keys that cost nothing have a server of their own.
fn server(key: &str) -> &'static str {
    if key.ends_with(":fx") { "https://api-free.deepl.com" } else { "https://api.deepl.com" }
}

/// What DeepL calls a language of [`crate::client::language_code`].
fn target(code: &str) -> String {
    match code.to_ascii_lowercase().as_str() {
        "en" => "EN-US".into(),
        "zh-cn" | "zh" => "ZH-HANS".into(),
        "zh-tw" => "ZH-HANT".into(),
        "fil" => "TL".into(),
        other => other.to_ascii_uppercase(),
    }
}

/// Whether two tags are one language. Those with two ways to write them are two.
pub fn same_language(a: &str, b: &str) -> bool {
    fn parts(tag: &str) -> (String, String) {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        let (first, rest) = tag.split_once('-').unwrap_or((&tag, ""));
        let first = match first {
            "no" => "nb",
            "iw" => "he",
            "in" => "id",
            "tl" => "fil",
            first => first,
        };
        let form = match (first, rest) {
            ("zh", "tw" | "hk" | "mo") => "hant",
            ("zh", rest) if rest.starts_with("hant") => "hant",
            ("zh", "cn" | "sg") => "hans",
            ("zh", rest) if rest.starts_with("hans") => "hans",
            _ => "",
        };
        (first.to_owned(), form.to_owned())
    }
    let ((a, form_a), (b, form_b)) = (parts(a), parts(b));
    a == b && (form_a == form_b || form_a.is_empty() || form_b.is_empty())
}

fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Each text once, in parts that DeepL takes. Songs repeat a lot, and every letter counts.
fn parts<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut letters = 0;
    for line in lines.iter().map(|l| l.trim()).filter(|l| l.chars().any(char::is_alphabetic) && seen.insert(*l)) {
        letters += line.len();
        if out.last().is_none_or(|p| p.len() == TEXTS) || letters > LETTERS {
            out.push(Vec::new());
            letters = line.len()
        }
        out.last_mut().expect("there is one now").push(line)
    }
    out
}

fn beginning(s: &str, most: usize) -> &str {
    let mut end = s.len().min(most);
    while !s.is_char_boundary(end) {
        end -= 1
    }
    &s[..end]
}

fn trouble(status: u16) -> Trouble {
    match status {
        401 | 403 => Trouble::Key,
        456 => Trouble::Spent,
        400 => Trouble::Language,
        _ => Trouble::Other,
    }
}

async fn ask(client: &reqwest::Client, server: &str, key: &str, path: &str, body: Option<&Value>) -> Result<Value, Trouble> {
    let mut wait = Duration::from_millis(700);
    loop {
        let url = format!("{server}{path}");
        let request = match body {
            Some(body) => client.post(url).json(body),
            None => client.get(url),
        };
        let answer = request.header("Authorization", format!("DeepL-Auth-Key {key}")).timeout(TIMEOUT).send().await.map_err(|_| Trouble::Other)?;
        match answer.status().as_u16() {
            200 => {
                let bytes = answer.bytes().await.map_err(|_| Trouble::Other)?;
                return serde_json::from_slice(&bytes).map_err(|_| Trouble::Other);
            }
            // It asks for patience, and gets it twice.
            429 | 529 if wait < Duration::from_secs(2) => {
                tokio::time::sleep(wait).await;
                wait *= 2
            }
            status => return Err(trouble(status)),
        }
    }
}

fn client() -> Result<reqwest::Client, Trouble> {
    crate::proxy::client_builder().user_agent(concat!("Rustify/", env!("CARGO_PKG_VERSION"))).build().map_err(|_| Trouble::Other)
}

/// What came of a song before something went wrong, by its file. Its letters are counted, so nobody asks for it again.
static HALF: Mutex<Option<(PathBuf, Told)>> = Mutex::new(None);
/// By the line. One that needs no translation has an empty one.
type Told = HashMap<String, String>;

async fn from_deepl(server: &str, key: &str, lines: &[&str], language: &str, told: &mut Told) -> Result<Translation, Trouble> {
    let client = client()?;
    let song = lines.join("\n");
    let left: Vec<&str> = lines.iter().copied().filter(|l| !told.contains_key(l.trim())).collect();
    for part in parts(&left) {
        let body = json!({"text": part, "target_lang": target(language), "context": beginning(&song, CONTEXT), "split_sentences": "0"});
        let answer = ask(&client, server, key, "/v2/translate", Some(&body)).await?;
        let texts = answer["translations"].as_array().filter(|t| t.len() == part.len()).ok_or(Trouble::Other)?;
        for (line, t) in part.into_iter().zip(texts) {
            let from = t["detected_source_language"].as_str().unwrap_or_default();
            let text = t["text"].as_str().ok_or(Trouble::Other)?.trim();
            // Nobody needs "La la la" twice, or a line that was in this language already.
            let new = !same_language(from, language) && plain(text) != plain(line);
            told.insert(line.to_owned(), if new { text.to_owned() } else { String::new() });
        }
    }
    let lines = lines.iter().map(|l| told.get(l.trim()).cloned().unwrap_or_default()).collect();
    Ok(Translation { language: language.to_owned(), lines })
}

fn folder() -> PathBuf {
    let cache = std::env::var_os("RUSTIFY_CACHE").map_or_else(|| crate::user_data::data_dir().join("cache"), PathBuf::from);
    cache.join("translations")
}

/// The same words have the same name, wherever they come from.
fn file(folder: &Path, lines: &[&str], language: &str) -> PathBuf {
    let mut all = ring::digest::Context::new(&ring::digest::SHA256);
    for part in lines.iter().copied().chain([language]) {
        all.update(part.as_bytes());
        all.update(b"\n")
    }
    let name: String = all.finish().as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect();
    folder.join(name + ".json")
}

fn kept(path: &Path, lines: usize) -> Option<Translation> {
    let t: Translation = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (t.lines.len() == lines).then_some(t)
}

fn keep(path: &Path, t: &Translation) {
    let Some(folder) = path.parent() else { return };
    let _ = fs::create_dir_all(folder);
    let tmp = path.with_extension("tmp");
    if serde_json::to_vec(t).is_ok_and(|bytes| fs::write(&tmp, bytes).is_ok()) {
        let _ = fs::rename(&tmp, path);
    }
    let mut all: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if all.len() > KEPT {
        all.sort();
        for (_, old) in &all[..all.len() - KEPT * 9 / 10] {
            let _ = fs::remove_file(old);
        }
    }
}

/// The translation of these lines that is on this computer.
pub fn known(lines: &[&str], language: &str) -> Option<Translation> {
    kept(&file(&folder(), lines, language), lines.len())
}

/// These lines in another language. An empty one needs none.
pub async fn translate(lines: &[&str], language: &str) -> Result<Translation, Trouble> {
    let path = file(&folder(), lines, language);
    if let Some(t) = kept(&path, lines.len()) {
        return Ok(t);
    }
    let key = key();
    if key.is_empty() {
        return Err(Trouble::Key);
    }
    let half = || HALF.lock().unwrap_or_else(|e| e.into_inner());
    let mut told = half().take_if(|h| h.0 == path).map(|h| h.1).unwrap_or_default();
    let t = from_deepl(server(&key), &key, lines, language, &mut told).await;
    match &t {
        Ok(t) => keep(&path, t),
        Err(_) if !told.is_empty() => *half() = Some((path, told)),
        Err(_) => (),
    }
    t
}

pub fn clear() -> std::io::Result<()> {
    match fs::remove_dir_all(folder()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What a key was used for this month, which also tells whether it is one.
pub async fn usage(key: &str) -> Result<Usage, Trouble> {
    usage_at(server(key), key).await
}

async fn usage_at(server: &str, key: &str) -> Result<Usage, Trouble> {
    let answer = ask(&client()?, server, key, "/v2/usage", None).await?;
    let count = |name: &str| answer[name].as_u64();
    Ok(Usage { used: count("character_count").ok_or(Trouble::Other)?, most: count("character_limit").unwrap_or(0) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// A server for so many requests, which gives back what they said.
    fn deepl(answers: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in answers {
                let (mut s, _) = listener.accept().unwrap();
                let mut bytes = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = s.read(&mut buf).unwrap();
                    bytes.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let Some((head, rest)) = text.split_once("\r\n\r\n") else { continue };
                    let length = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ").map(|n| n.parse::<usize>().unwrap())).unwrap_or(0);
                    if rest.len() >= length {
                        asked.push(text);
                        break;
                    }
                }
                write!(s, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            asked
        });
        (url, served)
    }
    fn said(texts: &[(&str, &str)]) -> String {
        json!({"translations": texts.iter().map(|(from, text)| json!({"detected_source_language": from, "text": text})).collect::<Vec<_>>()}).to_string()
    }

    #[tokio::test]
    async fn every_text_is_sent_once_and_comes_back_to_all_of_its_lines() {
        let (url, served) = deepl(vec![(429, String::new()), (200, said(&[("EN", "Su yolu uzun"), ("EN", "La, la la!"), ("TR", "Merhaba")]))]);
        let lines = ["A long way down", "", "La la la", " A long way down ", "♪", "Merhaba"];
        let t = from_deepl(&url, "secret:fx", &lines, "tr", &mut Told::new()).await.unwrap();
        assert_eq!(t.lines, ["Su yolu uzun", "", "", "Su yolu uzun", "", ""], "nothing for what stays the same or is Turkish already");
        assert_eq!(t.language, "tr");
        let asked = served.join().unwrap();
        assert!(asked[1].starts_with("POST /v2/translate ") && asked[1].to_lowercase().contains("authorization: deepl-auth-key secret:fx\r\n"));
        let body: Value = serde_json::from_str(asked[1].split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!((body["target_lang"].as_str(), body["text"].as_array().unwrap().len()), (Some("TR"), 3));
        assert!(body["context"].as_str().unwrap().contains("Merhaba"));
    }

    #[tokio::test]
    async fn what_was_translated_is_not_asked_for_again() {
        let lines: Vec<String> = (0..60).map(|n| format!("Line {n}")).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let back = |n: std::ops::Range<usize>| (200, said(&n.map(|_| ("EN", "Zeile")).collect::<Vec<_>>()));
        let (url, served) = deepl(vec![back(0..50), (500, String::new()), back(50..60)]);
        let mut told = Told::new();
        assert_eq!(from_deepl(&url, "key", &lines, "de", &mut told).await.err(), Some(Trouble::Other));
        assert_eq!(told.len(), 50);
        let t = from_deepl(&url, "key", &lines, "de", &mut told).await.unwrap();
        assert!(t.lines.len() == 60 && t.lines.iter().all(|l| l == "Zeile"));
        let last: Value = serde_json::from_str(served.join().unwrap()[2].split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!((last["text"].as_array().unwrap().len(), last["text"][0].as_str()), (10, Some("Line 50")));
    }

    #[tokio::test]
    async fn what_goes_wrong_has_a_name() {
        for (status, body, wrong) in [(403, "", Trouble::Key), (456, "", Trouble::Spent), (400, "", Trouble::Language), (500, "", Trouble::Other), (200, "no json", Trouble::Other), (200, "{\"translations\":[]}", Trouble::Other)] {
            let (url, _served) = deepl(vec![(status, body.into())]);
            assert_eq!(from_deepl(&url, "key", &["One"], "de", &mut Told::new()).await.err(), Some(wrong), "{status}");
        }
        assert_eq!(from_deepl("http://127.0.0.1:9", "key", &["One"], "de", &mut Told::new()).await.err(), Some(Trouble::Other), "offline");
        assert_eq!(from_deepl("http://127.0.0.1:9", "key", &["", "♪"], "de", &mut Told::new()).await.unwrap().lines, ["", ""], "nothing to ask for");
        let (url, served) = deepl(vec![(200, "{\"character_count\":1200,\"character_limit\":500000}".into())]);
        assert_eq!(usage_at(&url, "key").await, Ok(Usage { used: 1200, most: 500_000 }));
        assert!(served.join().unwrap()[0].starts_with("GET /v2/usage "));
    }

    #[test]
    fn songs_go_in_parts_that_fit() {
        let lines: Vec<String> = (0..120).map(|n| format!("Line {n}")).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(parts(&lines).iter().map(Vec::len).collect::<Vec<_>>(), [50, 50, 20]);
        let long: Vec<String> = (0..10).map(|n| format!("{n}{}", "я".repeat(9_000))).collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        assert_eq!(parts(&long).iter().map(Vec::len).collect::<Vec<_>>(), [2; 5]);
        assert_eq!(beginning("яя", 3), "я");
    }

    #[test]
    fn languages_are_named_as_deepl_does() {
        assert_eq!(["en", "pt-BR", "zh-CN", "zh-TW", "tr", "nb"].map(target), ["EN-US", "PT-BR", "ZH-HANS", "ZH-HANT", "TR", "NB"]);
        assert_eq!([server("a:fx"), server("a")], ["https://api-free.deepl.com", "https://api.deepl.com"]);
        for (a, b) in [("en", "en-US"), ("PT", "pt-BR"), ("zh", "zh-TW"), ("ZH-HANT", "zh-TW"), ("no", "nb"), ("zh_CN", "zh-Hans")] {
            assert!(same_language(a, b), "{a} {b}");
        }
        for (a, b) in [("en", "es"), ("zh-CN", "zh-TW"), ("", "en"), ("e", "en")] {
            assert!(!same_language(a, b), "{a} {b}");
        }
    }

    #[test]
    fn translations_are_kept_by_the_words() {
        let folder = std::env::temp_dir().join(format!("rustify-translations-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let t = Translation { language: "tr".into(), lines: vec!["Bir".into(), String::new()] };
        let path = file(&folder, &["One", "Two"], "tr");
        keep(&path, &t);
        assert_eq!(kept(&path, 2).unwrap().lines, t.lines);
        assert!(kept(&path, 3).is_none());
        assert!(file(&folder, &["One", "Three"], "tr") != path && file(&folder, &["One", "Two"], "de") != path);
        let _ = fs::remove_dir_all(&folder);
    }
}
