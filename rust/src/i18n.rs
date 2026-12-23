//! The language of Androi's own texts, and the one iOS gets. The code holds English; assets/i18n/<code>.txt has the same
//! lines as en.txt in another language, and `tr` puts one for the other where a text is drawn. `{}` stands for what varies.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

/// `tag` as iOS's AppleLanguages names it; `texts` is empty where only iOS has the language: its script needs shaping,
/// which the app's text does not do, or nobody has translated it yet. `keyboard` is added to iOS's when it has a list.
pub struct Lang { pub tag: &'static str, pub name: &'static str, texts: &'static str, keyboard: &'static str }
impl Lang { pub fn ios_only(&self) -> bool { self.texts.is_empty() } }

const EN: &str = include_str!("../assets/i18n/en.txt");
macro_rules! texts { ($code:literal) => { include_str!(concat!("../assets/i18n/", $code, ".txt")) }; }
const fn l(tag: &'static str, name: &'static str, texts: &'static str, keyboard: &'static str) -> Lang { Lang { tag, name, texts, keyboard } }
pub static LANGS: [Lang; 39] = [
    l("en", "English", EN, "en_US"),
    l("id", "Bahasa Indonesia", texts!("id"), "id_ID"),
    l("ms", "Bahasa Melayu", texts!("ms"), "ms_MY"),
    l("de", "Deutsch", texts!("de"), "de_DE"),
    l("es", "Español", texts!("es"), "es_ES"),
    l("fr", "Français", texts!("fr"), "fr_FR"),
    l("it", "Italiano", texts!("it"), "it_IT"),
    l("pt-BR", "Português (Brasil)", texts!("pt"), "pt_BR"),
    l("ru", "Русский", texts!("ru"), "ru_RU"),
    l("tr", "Türkçe", texts!("tr"), "tr_TR"),
    l("vi", "Tiếng Việt", texts!("vi"), "vi_VN"),
    l("ja", "日本語", texts!("ja"), ""),
    l("ko", "한국어", texts!("ko"), ""),
    l("zh-Hans", "简体中文", texts!("zh-Hans"), ""),
    l("zh-Hant", "繁體中文", texts!("zh-Hant"), ""),
    // iOS only.
    l("ar", "Arabic", "", ""),
    l("bg", "Български", "", ""),
    l("ca", "Català", "", "ca_ES"),
    l("cs", "Čeština", "", "cs_CZ"),
    l("da", "Dansk", "", "da_DK"),
    l("el", "Ελληνικά", "", "el_GR"),
    l("en-GB", "English (UK)", "", "en_GB"),
    l("es-419", "Español (Latinoamérica)", "", "es_MX"),
    l("fi", "Suomi", "", "fi_FI"),
    l("fr-CA", "Français (Canada)", "", "fr_CA"),
    l("he", "Hebrew", "", ""),
    l("hi", "Hindi", "", ""),
    l("hr", "Hrvatski", "", "hr_HR"),
    l("hu", "Magyar", "", "hu_HU"),
    l("nb", "Norsk bokmål", "", "nb_NO"),
    l("nl", "Nederlands", "", "nl_NL"),
    l("pl", "Polski", "", "pl_PL"),
    l("pt-PT", "Português (Portugal)", "", "pt_PT"),
    l("ro", "Română", "", "ro_RO"),
    l("sk", "Slovenčina", "", "sk_SK"),
    l("sv", "Svenska", "", "sv_SE"),
    l("th", "Thai", "", ""),
    l("uk", "Українська", "", "uk_UA"),
    l("zh-HK", "繁體中文 (香港)", "", ""),
];

static NOW: AtomicUsize = AtomicUsize::new(0);

/// The language for a phone's (a BCP 47 tag), English where there is none.
fn nearest(tag: &str) -> usize {
    let mut parts = tag.split(['-', '_']);
    let base = parts.next().unwrap_or("").to_lowercase();
    let rest: Vec<String> = parts.map(str::to_uppercase).collect();
    let has = |s: &str| rest.iter().any(|r| r == s);
    let want = match &base[..] {
        "zh" | "yue" if has("HK") || has("MO") => "zh-HK",
        "zh" if has("HANT") || has("TW") => "zh-Hant",
        "zh" => "zh-Hans",
        "pt" if has("PT") => "pt-PT",
        "pt" => "pt-BR",
        "en" if has("GB") => "en-GB",
        "fr" if has("CA") => "fr-CA",
        "es" if !rest.is_empty() && !has("ES") => "es-419",
        "in" | "jv" | "jw" | "su" => "id", // Java's old code, Javanese, Sundanese
        "iw" => "he",
        "no" | "nn" => "nb",
        b => b,
    };
    LANGS.iter().position(|l| l.tag == want).unwrap_or(0)
}

/// The phone's language and country. Elsewhere ANDROI_LANGUAGE says them ("id ID"), for the tests.
fn phone() -> Option<(String, String)> {
    #[cfg(target_os = "android")]
    return Some((crate::android::language().unwrap_or_default(), crate::android::country().unwrap_or_default()));
    #[cfg(not(target_os = "android"))]
    std::env::var("ANDROI_LANGUAGE").ok().and_then(|v| v.split_once(' ').map(|(l, c)| (l.into(), c.into())))
}

fn file() -> std::path::PathBuf { crate::data_dir().join("language") }
/// The language chosen in Settings; None is the phone's.
pub fn chosen() -> Option<usize> {
    let t = std::fs::read_to_string(file()).ok()?;
    LANGS.iter().position(|l| l.tag == t.trim())
}
pub fn choose(l: Option<usize>) {
    let _ = std::fs::write(file(), l.map_or("", |i| LANGS[i].tag));
    load();
}
/// At the start, after a choice, and when the app comes to the front: the phone's language may have changed.
pub fn load() { NOW.store(chosen().unwrap_or_else(system), Relaxed); }
pub fn system() -> usize { phone().map_or(0, |p| nearest(&p.0)) }

/// What iOS gets at its start: language and country, if there is a phone.
pub fn for_ios() -> Option<(&'static Lang, String)> { Some((&LANGS[chosen().unwrap_or_else(system)], phone()?.1)) }

/// The face of a CJK font (Noto's collection: Japanese, Korean, simplified, traditional).
pub fn cjk_face() -> u32 { match LANGS[NOW.load(Relaxed)].tag { "ko" => 1, "zh-Hans" => 2, "zh-Hant" | "zh-HK" => 3, _ => 0 } }

struct Table { whole: HashMap<&'static str, &'static str>, parts: Vec<(Vec<&'static str>, &'static str)> }
impl Table {
    fn new(texts: &'static str) -> Self {
        let (with, whole): (Vec<_>, Vec<_>) = EN.lines().zip(texts.lines()).partition(|(e, _)| e.contains("{}"));
        Table { whole: whole.into_iter().collect(), parts: with.into_iter().map(|(e, t)| (e.split("{}").collect(), t)).collect() }
    }
    fn get(&self, s: &str) -> Option<Cow<'static, str>> {
        if let Some(t) = self.whole.get(s) { return Some(Cow::Borrowed(t)); }
        self.parts.iter().find_map(|(p, t)| {
            let mut args = filled(p, s)?.into_iter();
            let mut out = String::new();
            for (i, piece) in t.split("{}").enumerate() {
                if i > 0 { let a = args.next()?; out += self.whole.get(a).copied().unwrap_or(a); }
                out += piece;
            }
            Some(Cow::Owned(out))
        })
    }
}

/// What stands in `s` for each `{}` between `parts`; None when it is another text.
fn filled<'a>(parts: &[&str], s: &'a str) -> Option<Vec<&'a str>> {
    let mut s = s.strip_prefix(parts[0])?.strip_suffix(parts[parts.len() - 1])?;
    let mut out = vec![];
    for p in &parts[1..parts.len() - 1] { let (a, rest) = s.split_once(p)?; out.push(a); s = rest; }
    out.push(s);
    Some(out)
}

/// The text in the app's language, or as it is.
pub fn tr(s: &str) -> Cow<'_, str> {
    static TABLES: [OnceLock<Table>; LANGS.len()] = [const { OnceLock::new() }; LANGS.len()];
    let i = NOW.load(Relaxed);
    if i == 0 || LANGS[i].ios_only() { return Cow::Borrowed(s); }
    TABLES[i].get_or_init(|| Table::new(LANGS[i].texts)).get(s).unwrap_or(Cow::Borrowed(s))
}

/// Writes language and country into iOS's settings, when they are others than Androi last wrote: what is chosen in iOS's
/// own Settings stays. en_US for everyone led TikTok to its servers for the USA, which have nothing for other countries.
/// After iDroid's locale step (GPL-3.0).
pub fn set_ios(root: &std::path::Path, lang: &Lang, country: &str) -> std::io::Result<()> {
    let country = if country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase()) { country } else { "" };
    let mark = root.join("private/var/androi/region");
    let now = format!("{} {country}", lang.tag);
    if std::fs::read_to_string(&mark).is_ok_and(|c| c == now) { return Ok(()); }
    let p = root.join("private/var/mobile/Library/Preferences/.GlobalPreferences.plist");
    let mut d = plist::Value::from_file(&p).ok().and_then(plist::Value::into_dictionary).unwrap_or_default();
    // AppleLocale is "en_US", "zh-Hans_CN" or "en_US@calendar=buddhist".
    let was = d.get("AppleLocale").and_then(plist::Value::as_string).unwrap_or("en_US").to_owned();
    let (was, more) = was.split_at(was.find('@').unwrap_or(was.len()));
    let country = if country.is_empty() { was.rsplit_once('_').map_or("US", |w| w.1) } else { country };
    // "pt-BR" and "es-419" name a region themselves; the script of "zh-Hans" belongs to the language.
    let own = lang.tag.split_once('-').is_some_and(|(_, r)| r.len() < 4);
    let base = if own { &lang.tag[..2] } else { lang.tag };
    let mut languages = vec![plist::Value::from(if own { lang.tag.to_owned() } else { format!("{}-{country}", lang.tag) })];
    if base != "en" { languages.push(format!("en-{country}").into()); } // for apps without the first
    d.insert("AppleLanguages".into(), plist::Value::Array(languages));
    d.insert("AppleLocale".into(), format!("{base}_{country}{more}").into());
    // Without a list iOS makes one for its language.
    if let Some(k) = d.get_mut("AppleKeyboards").and_then(plist::Value::as_array_mut) {
        if !lang.keyboard.is_empty() && !k.iter().any(|k| k.as_string().is_some_and(|k| k.starts_with(lang.keyboard))) { k.insert(0, lang.keyboard.into()); }
    }
    std::fs::create_dir_all(p.parent().unwrap())?;
    plist::Value::Dictionary(d).to_file_binary(&p).map_err(|e| std::io::Error::other(e.to_string()))?;
    std::fs::create_dir_all(mark.parent().unwrap())?;
    std::fs::write(mark, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text() {
        for l in LANGS.iter().filter(|l| !l.ios_only()) {
            assert_eq!(l.texts.lines().count(), EN.lines().count(), "{}", l.tag);
            for (i, (e, t)) in EN.lines().zip(l.texts.lines()).enumerate() {
                assert!(!t.trim().is_empty() && t.trim() == t && e.matches("{}").count() == t.matches("{}").count(), "{} line {}: {t}", l.tag, i + 1);
                // Numbers and commands are the same in all of them.
                for n in ["18.7.2", "1.", "2.", "8.7", "4.19", "ElleKit", "IPSW"] { assert!(!(if n.len() == 2 { e.starts_with(n) } else { e.contains(n) }) || t.contains(n) || t.contains(&n.replace('.', ",")), "{} line {}: {t}", l.tag, i + 1); }
            }
        }
    }

    #[test]
    fn a_text_with_something_in_it_is_found() {
        let t = Table { whole: [("Auto", "Otomatis")].into(), parts: vec![(vec!["", " needs iOS ", ", this is 18"], "{} butuh iOS {}, ini 18"), (vec!["Driver: ", "."], "Driver {}.")] };
        assert_eq!(t.get("A needs B needs iOS 19, this is 18").unwrap(), "A needs B butuh iOS 19, ini 18");
        assert_eq!(t.get("Driver: Auto.").unwrap(), "Driver Otomatis.");
        assert_eq!(t.get("Driver: Auto"), None);
    }

    #[test]
    fn the_phones_language_is_found() {
        for (phone, want) in [("id-ID", "id"), ("in", "id"), ("jv-Latn-ID", "id"), ("en-US", "en"), ("en-GB", "en-GB"), ("zh-Hant-TW", "zh-Hant"), ("zh-CN", "zh-Hans"), ("zh-Hant-HK", "zh-HK"),
            ("es-ES", "es"), ("es-MX", "es-419"), ("pt", "pt-BR"), ("pt-PT", "pt-PT"), ("nb-NO", "nb"), ("fil-PH", "en"), ("", "en")] {
            assert_eq!(LANGS[nearest(phone)].tag, want, "{phone}");
        }
    }

    #[test]
    fn ios_gets_it_until_it_has_another() {
        let root = std::env::temp_dir().join(format!("androi-lang-{}", std::process::id()));
        let p = root.join("private/var/mobile/Library/Preferences/.GlobalPreferences.plist");
        let read = |key: &str| match plist::Value::from_file(&p).unwrap().as_dictionary().unwrap().get(key) {
            Some(plist::Value::Array(a)) => a.iter().map(|v| v.as_string().unwrap()).collect::<Vec<_>>().join(","),
            Some(v) => v.as_string().unwrap().into(),
            None => String::new(),
        };
        let set = |tag: &str, c: &str| set_ios(&root, LANGS.iter().find(|l| l.tag == tag).unwrap(), c).unwrap();
        set("id", "ID");
        assert_eq!((read("AppleLanguages"), read("AppleLocale"), read("AppleKeyboards")), ("id-ID,en-ID".into(), "id_ID".into(), String::new()));
        // Chosen in iOS: the next start with the same phone leaves it.
        let mut d = plist::Dictionary::new();
        d.insert("AppleLocale".into(), "ja_JP@calendar=japanese".into());
        d.insert("AppleKeyboards".into(), plist::Value::Array(vec!["en_US".into()]));
        plist::Value::Dictionary(d).to_file_binary(&p).unwrap();
        set("id", "ID");
        assert_eq!(read("AppleLocale"), "ja_JP@calendar=japanese");
        set("pt-BR", "ID");
        assert_eq!((read("AppleLanguages"), read("AppleLocale"), read("AppleKeyboards")), ("pt-BR,en-ID".into(), "pt_ID@calendar=japanese".into(), "pt_BR,en_US".into()));
        set("zh-Hans", "../");
        assert_eq!((read("AppleLanguages"), read("AppleLocale")), ("zh-Hans-ID,en-ID".into(), "zh-Hans_ID@calendar=japanese".into()));
        std::fs::remove_dir_all(root).unwrap();
    }
}
