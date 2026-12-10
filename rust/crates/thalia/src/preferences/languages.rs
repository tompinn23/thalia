//! Language names and codes as they appear in file names and API requests (`en`, `eng`,
//! `fre`, `English`, `pt-BR`), to ISO 639-2/B: what Matroska files, and so most embedded streams,
//! carry (Thalia.Scanner.Languages).
//!
//! The table is ISO 639-2's own, limited to the languages with an ISO 639-1 code:
//! `(639-1, 639-2/B, 639-2/T, English names)`. The scanner owns the Elixir module; preferences
//! need the same mapping, so it lives here for both.

use std::collections::HashMap;
use std::sync::LazyLock;

type Language = (
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static [&'static str],
);

const LANGUAGES: &[Language] = &[
    ("aa", "aar", None, &["afar"]),
    ("ab", "abk", None, &["abkhazian"]),
    ("af", "afr", None, &["afrikaans"]),
    ("ak", "aka", None, &["akan"]),
    ("sq", "alb", Some("sqi"), &["albanian"]),
    ("am", "amh", None, &["amharic"]),
    ("ar", "ara", None, &["arabic"]),
    ("an", "arg", None, &["aragonese"]),
    ("hy", "arm", Some("hye"), &["armenian"]),
    ("as", "asm", None, &["assamese"]),
    ("av", "ava", None, &["avaric"]),
    ("ae", "ave", None, &["avestan"]),
    ("ay", "aym", None, &["aymara"]),
    ("az", "aze", None, &["azerbaijani"]),
    ("ba", "bak", None, &["bashkir"]),
    ("bm", "bam", None, &["bambara"]),
    ("eu", "baq", Some("eus"), &["basque"]),
    ("be", "bel", None, &["belarusian"]),
    ("bn", "ben", None, &["bengali"]),
    ("bi", "bis", None, &["bislama"]),
    ("bs", "bos", None, &["bosnian"]),
    ("br", "bre", None, &["breton"]),
    ("bg", "bul", None, &["bulgarian"]),
    ("my", "bur", Some("mya"), &["burmese"]),
    ("ca", "cat", None, &["catalan", "valencian"]),
    ("ch", "cha", None, &["chamorro"]),
    ("ce", "che", None, &["chechen"]),
    ("zh", "chi", Some("zho"), &["chinese"]),
    (
        "cu",
        "chu",
        None,
        &[
            "church slavic",
            "old slavonic",
            "church slavonic",
            "old bulgarian",
            "old church slavonic",
        ],
    ),
    ("cv", "chv", None, &["chuvash"]),
    ("kw", "cor", None, &["cornish"]),
    ("co", "cos", None, &["corsican"]),
    ("cr", "cre", None, &["cree"]),
    ("cs", "cze", Some("ces"), &["czech"]),
    ("da", "dan", None, &["danish"]),
    ("dv", "div", None, &["divehi", "dhivehi", "maldivian"]),
    ("nl", "dut", Some("nld"), &["dutch", "flemish"]),
    ("dz", "dzo", None, &["dzongkha"]),
    ("en", "eng", None, &["english"]),
    ("eo", "epo", None, &["esperanto"]),
    ("et", "est", None, &["estonian"]),
    ("ee", "ewe", None, &["ewe"]),
    ("fo", "fao", None, &["faroese"]),
    ("fj", "fij", None, &["fijian"]),
    ("fi", "fin", None, &["finnish"]),
    ("fr", "fre", Some("fra"), &["french"]),
    ("fy", "fry", None, &["western frisian"]),
    ("ff", "ful", None, &["fulah"]),
    ("ka", "geo", Some("kat"), &["georgian"]),
    ("de", "ger", Some("deu"), &["german"]),
    ("gd", "gla", None, &["gaelic", "scottish gaelic"]),
    ("ga", "gle", None, &["irish"]),
    ("gl", "glg", None, &["galician"]),
    ("gv", "glv", None, &["manx"]),
    ("el", "gre", Some("ell"), &["modern greek", "greek"]),
    ("gn", "grn", None, &["guarani"]),
    ("gu", "guj", None, &["gujarati"]),
    ("ht", "hat", None, &["haitian", "haitian creole"]),
    ("ha", "hau", None, &["hausa"]),
    ("he", "heb", None, &["hebrew"]),
    ("hz", "her", None, &["herero"]),
    ("hi", "hin", None, &["hindi"]),
    ("ho", "hmo", None, &["hiri motu"]),
    ("hr", "hrv", None, &["croatian"]),
    ("hu", "hun", None, &["hungarian"]),
    ("ig", "ibo", None, &["igbo"]),
    ("is", "ice", Some("isl"), &["icelandic"]),
    ("io", "ido", None, &["ido"]),
    ("ii", "iii", None, &["sichuan yi", "nuosu"]),
    ("iu", "iku", None, &["inuktitut"]),
    ("ie", "ile", None, &["interlingue", "occidental"]),
    ("ia", "ina", None, &["interlingua"]),
    ("id", "ind", None, &["indonesian"]),
    ("ik", "ipk", None, &["inupiaq"]),
    ("it", "ita", None, &["italian"]),
    ("jv", "jav", None, &["javanese"]),
    ("ja", "jpn", None, &["japanese"]),
    ("kl", "kal", None, &["kalaallisut", "greenlandic"]),
    ("kn", "kan", None, &["kannada"]),
    ("ks", "kas", None, &["kashmiri"]),
    ("kr", "kau", None, &["kanuri"]),
    ("kk", "kaz", None, &["kazakh"]),
    ("km", "khm", None, &["central khmer"]),
    ("ki", "kik", None, &["kikuyu", "gikuyu"]),
    ("rw", "kin", None, &["kinyarwanda"]),
    ("ky", "kir", None, &["kirghiz", "kyrgyz"]),
    ("kv", "kom", None, &["komi"]),
    ("kg", "kon", None, &["kongo"]),
    ("ko", "kor", None, &["korean"]),
    ("kj", "kua", None, &["kuanyama", "kwanyama"]),
    ("ku", "kur", None, &["kurdish"]),
    ("lo", "lao", None, &["lao"]),
    ("la", "lat", None, &["latin"]),
    ("lv", "lav", None, &["latvian"]),
    ("li", "lim", None, &["limburgan", "limburger", "limburgish"]),
    ("ln", "lin", None, &["lingala"]),
    ("lt", "lit", None, &["lithuanian"]),
    ("lb", "ltz", None, &["luxembourgish", "letzeburgesch"]),
    ("lu", "lub", None, &["luba-katanga"]),
    ("lg", "lug", None, &["ganda"]),
    ("mk", "mac", Some("mkd"), &["macedonian"]),
    ("mh", "mah", None, &["marshallese"]),
    ("ml", "mal", None, &["malayalam"]),
    ("mi", "mao", Some("mri"), &["maori"]),
    ("mr", "mar", None, &["marathi"]),
    ("ms", "may", Some("msa"), &["malay"]),
    ("mg", "mlg", None, &["malagasy"]),
    ("mt", "mlt", None, &["maltese"]),
    ("mn", "mon", None, &["mongolian"]),
    ("na", "nau", None, &["nauru"]),
    ("nv", "nav", None, &["navajo", "navaho"]),
    ("nr", "nbl", None, &["south ndebele"]),
    ("nd", "nde", None, &["north ndebele"]),
    ("ng", "ndo", None, &["ndonga"]),
    ("ne", "nep", None, &["nepali"]),
    ("nn", "nno", None, &["norwegian nynorsk"]),
    ("nb", "nob", None, &["norwegian bokmål"]),
    ("no", "nor", None, &["norwegian"]),
    ("ny", "nya", None, &["chichewa", "chewa", "nyanja"]),
    ("oc", "oci", None, &["occitan"]),
    ("oj", "oji", None, &["ojibwa"]),
    ("or", "ori", None, &["oriya"]),
    ("om", "orm", None, &["oromo"]),
    ("os", "oss", None, &["ossetian", "ossetic"]),
    ("pa", "pan", None, &["panjabi", "punjabi"]),
    ("fa", "per", Some("fas"), &["persian"]),
    ("pi", "pli", None, &["pali"]),
    ("pl", "pol", None, &["polish"]),
    ("pt", "por", None, &["portuguese"]),
    ("ps", "pus", None, &["pushto", "pashto"]),
    ("qu", "que", None, &["quechua"]),
    ("rm", "roh", None, &["romansh"]),
    (
        "ro",
        "rum",
        Some("ron"),
        &["romanian", "moldavian", "moldovan"],
    ),
    ("rn", "run", None, &["rundi"]),
    ("ru", "rus", None, &["russian"]),
    ("sg", "sag", None, &["sango"]),
    ("sa", "san", None, &["sanskrit"]),
    ("si", "sin", None, &["sinhala", "sinhalese"]),
    ("sk", "slo", Some("slk"), &["slovak"]),
    ("sl", "slv", None, &["slovenian"]),
    ("se", "sme", None, &["northern sami"]),
    ("sm", "smo", None, &["samoan"]),
    ("sn", "sna", None, &["shona"]),
    ("sd", "snd", None, &["sindhi"]),
    ("so", "som", None, &["somali"]),
    ("st", "sot", None, &["southern sotho"]),
    ("es", "spa", None, &["spanish", "castilian"]),
    ("sc", "srd", None, &["sardinian"]),
    ("sr", "srp", None, &["serbian"]),
    ("ss", "ssw", None, &["swati"]),
    ("su", "sun", None, &["sundanese"]),
    ("sw", "swa", None, &["swahili"]),
    ("sv", "swe", None, &["swedish"]),
    ("ty", "tah", None, &["tahitian"]),
    ("ta", "tam", None, &["tamil"]),
    ("tt", "tat", None, &["tatar"]),
    ("te", "tel", None, &["telugu"]),
    ("tg", "tgk", None, &["tajik"]),
    ("tl", "tgl", None, &["tagalog"]),
    ("th", "tha", None, &["thai"]),
    ("bo", "tib", Some("bod"), &["tibetan"]),
    ("ti", "tir", None, &["tigrinya"]),
    ("to", "ton", None, &["tonga"]),
    ("tn", "tsn", None, &["tswana"]),
    ("ts", "tso", None, &["tsonga"]),
    ("tk", "tuk", None, &["turkmen"]),
    ("tr", "tur", None, &["turkish"]),
    ("tw", "twi", None, &["twi"]),
    ("ug", "uig", None, &["uighur", "uyghur"]),
    ("uk", "ukr", None, &["ukrainian"]),
    ("ur", "urd", None, &["urdu"]),
    ("uz", "uzb", None, &["uzbek"]),
    ("ve", "ven", None, &["venda"]),
    ("vi", "vie", None, &["vietnamese"]),
    ("vo", "vol", None, &["volapük"]),
    ("cy", "wel", Some("cym"), &["welsh"]),
    ("wa", "wln", None, &["walloon"]),
    ("wo", "wol", None, &["wolof"]),
    ("xh", "xho", None, &["xhosa"]),
    ("yi", "yid", None, &["yiddish"]),
    ("yo", "yor", None, &["yoruba"]),
    ("za", "zha", None, &["zhuang", "chuang"]),
    ("zu", "zul", None, &["zulu"]),
];

/// Old codes still seen in file names.
const RETIRED: &[(&str, &str)] = &[("iw", "heb"), ("in", "ind"), ("ji", "yid")];

/// Every accepted spelling to its /B code. Codes are put last, so a name never hides one.
static CODES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut codes = HashMap::new();
    for (_, b, _, names) in LANGUAGES {
        for name in *names {
            codes.entry(*name).or_insert(*b);
        }
    }
    for (two, b, t, _) in LANGUAGES {
        codes.insert(*two, *b);
        codes.insert(*b, *b);
        if let Some(t) = t {
            codes.insert(*t, *b);
        }
    }
    for (old, b) in RETIRED {
        codes.insert(*old, *b);
    }
    codes
});

/// The ISO 639-2/B code, or None when `token` isn't a language. A region (`pt-BR`) is dropped.
pub fn code(token: &str) -> Option<&'static str> {
    let token = token.to_lowercase();
    let language = match token.split_once('-') {
        Some((language, _region)) if (2..=3).contains(&language.len()) => language,
        _ => token.as_str(),
    };
    CODES.get(language).copied()
}

#[cfg(test)]
mod tests {
    use super::code;

    #[test]
    fn codes_and_names_to_639_2_b() {
        assert_eq!(code("en"), Some("eng"));
        assert_eq!(code("fra"), Some("fre"));
        assert_eq!(code("pt-BR"), Some("por"));
        assert_eq!(code("Japanese"), Some("jpn"));
        assert_eq!(code("iw"), Some("heb"));
        assert_eq!(code("xx"), None);
    }
}
