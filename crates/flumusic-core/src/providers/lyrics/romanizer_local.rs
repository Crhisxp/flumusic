//! Deterministic offline romanizer for non-Latin scripts.
//!
//! Acts as the final zero-network fallback in the lyrics romanization cascade:
//! - Korean Hangul (`U+AC00..=U+D7A3` + Compatibility Jamo) -> Revised Romanization.
//! - Japanese Hiragana & Katakana -> Hepburn romanization (digraphs, sokuon `っ`/`ッ`,
//!   chōonpu `ー`, and syllabic `ん`/`ン`).
//! - Cyrillic & Greek -> standard Latin transliteration preserving letter case.

use super::translate::{has_non_latin_letters, is_skippable_lyric_line};

const HANGUL_SYLLABLE_BASE: u32 = 0xAC00;
const HANGUL_SYLLABLE_END: u32 = 0xD7A3;

const HANGUL_INITIALS: [&str; 19] = [
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];

const HANGUL_MEDIALS: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];

const HANGUL_FINALS: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "l", "l", "m", "p", "p",
    "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

/// Outcome of the offline deterministic romanizer across a full lyrics array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRomanizationOutcome {
    /// Romanized output aligned 1:1 with the input lines (skippable lines are `""`).
    pub lines: Vec<String>,
    /// `true` when all non-Latin characters were resolved with zero remaining Kanji/Hanzi
    /// or untransliterated non-Latin letters (safe for long-term SQLite caching).
    pub is_complete: bool,
    /// Best-effort ISO-639-1 script hint (`"ja"`, `"ko"`, `"ru"`, `"el"`), if detected.
    pub detected_lang: Option<String>,
}

/// Returns `true` when `text` contains CJK Unified Ideographs (Kanji / Hanzi) that
/// cannot be read unambiguously without dictionary/morphological analysis.
pub fn contains_kanji_or_hanzi(text: &str) -> bool {
    text.chars().any(is_kanji_or_hanzi_char)
}

fn is_kanji_or_hanzi_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B820..=0x2CEAF
            | 0x2F800..=0x2FA1F
    )
}

/// Romanizes a single lyric line deterministically for Hangul, Hiragana, Katakana,
/// Cyrillic, and Greek scripts while leaving Latin, punctuation, and Kanji intact.
pub fn romanize_line_local(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len().saturating_mul(2));
    let mut i = 0usize;

    while let Some(&ch) = chars.get(i) {
        // 1. Korean Hangul syllable block (U+AC00..=U+D7A3)
        let cp = ch as u32;
        if (HANGUL_SYLLABLE_BASE..=HANGUL_SYLLABLE_END).contains(&cp) {
            let s_idx = (cp - HANGUL_SYLLABLE_BASE) as usize;
            let initial = s_idx / 588;
            let medial = (s_idx % 588) / 28;
            let final_c = s_idx % 28;
            if let Some(part) = HANGUL_INITIALS.get(initial) {
                out.push_str(part);
            }
            if let Some(part) = HANGUL_MEDIALS.get(medial) {
                out.push_str(part);
            }
            if let Some(part) = HANGUL_FINALS.get(final_c) {
                out.push_str(part);
            }
            i += 1;
            continue;
        }

        // 2. Standalone Hangul compatibility jamo
        if let Some(jamo) = hangul_compat_jamo(ch) {
            out.push_str(jamo);
            i += 1;
            continue;
        }

        // 3. Japanese chōonpu (prolonged sound mark ー)
        if ch == 'ー' {
            if let Some(last_vowel) = last_ascii_vowel(&out) {
                out.push(last_vowel);
            }
            i += 1;
            continue;
        }

        // 4. Japanese Hiragana / Katakana
        if let Some(hira) = normalize_kana_to_hiragana(ch) {
            // Sokuon (っ / ッ): geminate next syllable's initial consonant
            if hira == 'っ' {
                if let Some((next_rom, _)) = peek_kana_romaji(&chars, i + 1) {
                    if let Some(first) = next_rom.chars().next() {
                        if first == 'c' {
                            out.push('t');
                        } else if first.is_ascii_alphabetic() && !is_ascii_vowel(first) {
                            out.push(first);
                        }
                    }
                }
                i += 1;
                continue;
            }

            // Syllabic nasal ん / ン
            if hira == 'ん' {
                out.push('n');
                if let Some((next_rom, _)) = peek_kana_romaji(&chars, i + 1) {
                    if let Some(first) = next_rom.chars().next() {
                        if is_ascii_vowel(first) || first == 'y' {
                            out.push('\'');
                        }
                    }
                }
                i += 1;
                continue;
            }

            if let Some((rom, consumed)) = peek_kana_romaji(&chars, i) {
                out.push_str(rom);
                i += consumed;
                continue;
            }
        }

        // 5. Cyrillic transliteration
        if let Some(cyr) = transliterate_cyrillic(ch) {
            out.push_str(cyr);
            i += 1;
            continue;
        }

        // 6. Greek transliteration
        if let Some(grk) = transliterate_greek(ch) {
            out.push_str(grk);
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}

/// Romanizes all non-skippable lines offline. Returns `None` when no non-Latin
/// characters could be transliterated (e.g. pure Hanzi or unsupported script).
pub fn romanize_lines_local(lines: &[String]) -> Option<LocalRomanizationOutcome> {
    let mut out = Vec::with_capacity(lines.len());
    let mut changed_any = false;
    let mut has_kanji = false;

    let mut kana_count = 0usize;
    let mut hangul_count = 0usize;
    let mut cyrillic_count = 0usize;
    let mut greek_count = 0usize;

    for line in lines {
        if is_skippable_lyric_line(line) {
            out.push(String::new());
            continue;
        }

        for ch in line.chars() {
            let cp = ch as u32;
            if is_kanji_or_hanzi_char(ch) {
                has_kanji = true;
            } else if normalize_kana_to_hiragana(ch).is_some() || ch == 'ー' {
                kana_count += 1;
            } else if (HANGUL_SYLLABLE_BASE..=HANGUL_SYLLABLE_END).contains(&cp)
                || hangul_compat_jamo(ch).is_some()
            {
                hangul_count += 1;
            } else if transliterate_cyrillic(ch).is_some() {
                cyrillic_count += 1;
            } else if transliterate_greek(ch).is_some() {
                greek_count += 1;
            }
        }

        if !has_non_latin_letters(std::slice::from_ref(line)) {
            out.push(String::new());
            continue;
        }

        let romanized = romanize_line_local(line.trim());
        if romanized != line.trim() {
            changed_any = true;
        }
        out.push(romanized);
    }

    if !changed_any {
        return None;
    }

    let detected_lang = [
        (kana_count, "ja"),
        (hangul_count, "ko"),
        (cyrillic_count, "ru"),
        (greek_count, "el"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .max_by_key(|(count, _)| *count)
    .map(|(_, lang)| lang.to_string());

    let is_complete = !has_kanji && !has_non_latin_letters(&out);

    Some(LocalRomanizationOutcome {
        lines: out,
        is_complete,
        detected_lang,
    })
}

fn is_ascii_vowel(ch: char) -> bool {
    matches!(ch.to_ascii_lowercase(), 'a' | 'i' | 'u' | 'e' | 'o')
}

fn last_ascii_vowel(s: &str) -> Option<char> {
    s.chars().next_back().filter(|&c| is_ascii_vowel(c))
}

fn normalize_kana_to_hiragana(ch: char) -> Option<char> {
    let cp = ch as u32;
    if (0x3041..=0x3096).contains(&cp) {
        Some(ch)
    } else if (0x30A1..=0x30F6).contains(&cp) {
        char::from_u32(cp - 0x60)
    } else {
        None
    }
}

fn peek_kana_romaji(chars: &[char], idx: usize) -> Option<(&'static str, usize)> {
    let first = normalize_kana_to_hiragana(*chars.get(idx)?)?;

    if let Some(second) = chars
        .get(idx + 1)
        .copied()
        .and_then(normalize_kana_to_hiragana)
    {
        if let Some(digraph) = kana_digraph_romaji(first, second) {
            return Some((digraph, 2));
        }
    }

    kana_single_romaji(first).map(|rom| (rom, 1))
}

fn kana_digraph_romaji(a: char, b: char) -> Option<&'static str> {
    match (a, b) {
        // Standard yōon
        ('き', 'ゃ') => Some("kya"),
        ('き', 'ゅ') => Some("kyu"),
        ('き', 'ょ') => Some("kyo"),
        ('ぎ', 'ゃ') => Some("gya"),
        ('ぎ', 'ゅ') => Some("gyu"),
        ('ぎ', 'ょ') => Some("gyo"),
        ('し', 'ゃ') => Some("sha"),
        ('し', 'ゅ') => Some("shu"),
        ('し', 'ょ') => Some("sho"),
        ('し', 'ぇ') => Some("she"),
        ('じ', 'ゃ') => Some("ja"),
        ('じ', 'ゅ') => Some("ju"),
        ('じ', 'ょ') => Some("jo"),
        ('じ', 'ぇ') => Some("je"),
        ('ち', 'ゃ') => Some("cha"),
        ('ち', 'ゅ') => Some("chu"),
        ('ち', 'ょ') => Some("cho"),
        ('ち', 'ぇ') => Some("che"),
        ('ぢ', 'ゃ') => Some("ja"),
        ('ぢ', 'ゅ') => Some("ju"),
        ('ぢ', 'ょ') => Some("jo"),
        ('に', 'ゃ') => Some("nya"),
        ('に', 'ゅ') => Some("nyu"),
        ('に', 'ょ') => Some("nyo"),
        ('ひ', 'ゃ') => Some("hya"),
        ('ひ', 'ゅ') => Some("hyu"),
        ('ひ', 'ょ') => Some("hyo"),
        ('び', 'ゃ') => Some("bya"),
        ('び', 'ゅ') => Some("byu"),
        ('び', 'ょ') => Some("byo"),
        ('ぴ', 'ゃ') => Some("pya"),
        ('ぴ', 'ゅ') => Some("pyu"),
        ('ぴ', 'ょ') => Some("pyo"),
        ('み', 'ゃ') => Some("mya"),
        ('み', 'ゅ') => Some("myu"),
        ('み', 'ょ') => Some("myo"),
        ('り', 'ゃ') => Some("rya"),
        ('り', 'ゅ') => Some("ryu"),
        ('り', 'ょ') => Some("ryo"),
        // Extended Katakana / modern Hepburn digraphs
        ('ふ', 'ぁ') => Some("fa"),
        ('ふ', 'ぃ') => Some("fi"),
        ('ふ', 'ぇ') => Some("fe"),
        ('ふ', 'ぉ') => Some("fo"),
        ('ふ', 'ゅ') => Some("fyu"),
        ('て', 'ぃ') => Some("ti"),
        ('て', 'ゅ') => Some("tyu"),
        ('で', 'ぃ') => Some("di"),
        ('で', 'ゅ') => Some("dyu"),
        ('と', 'ぅ') => Some("tu"),
        ('ど', 'ぅ') => Some("du"),
        ('う', 'ぃ') => Some("wi"),
        ('う', 'ぇ') => Some("we"),
        ('う', 'ぉ') => Some("wo"),
        ('つ', 'ぁ') => Some("tsa"),
        ('つ', 'ぃ') => Some("tsi"),
        ('つ', 'ぇ') => Some("tse"),
        ('つ', 'ぉ') => Some("tso"),
        ('ゔ', 'ぁ') => Some("va"),
        ('ゔ', 'ぃ') => Some("vi"),
        ('ゔ', 'ぇ') => Some("ve"),
        ('ゔ', 'ぉ') => Some("vo"),
        ('ゔ', 'ゅ') => Some("vyu"),
        _ => None,
    }
}

fn kana_single_romaji(ch: char) -> Option<&'static str> {
    match ch {
        'あ' | 'ぁ' => Some("a"),
        'い' | 'ぃ' => Some("i"),
        'う' | 'ぅ' => Some("u"),
        'え' | 'ぇ' => Some("e"),
        'お' | 'ぉ' => Some("o"),
        'か' | 'ゕ' => Some("ka"),
        'き' => Some("ki"),
        'く' => Some("ku"),
        'け' | 'ゖ' => Some("ke"),
        'こ' => Some("ko"),
        'が' => Some("ga"),
        'ぎ' => Some("gi"),
        'ぐ' => Some("gu"),
        'げ' => Some("ge"),
        'ご' => Some("go"),
        'さ' => Some("sa"),
        'し' => Some("shi"),
        'す' => Some("su"),
        'せ' => Some("se"),
        'そ' => Some("so"),
        'ざ' => Some("za"),
        'じ' => Some("ji"),
        'ず' => Some("zu"),
        'ぜ' => Some("ze"),
        'ぞ' => Some("zo"),
        'た' => Some("ta"),
        'ち' => Some("chi"),
        'つ' => Some("tsu"),
        'て' => Some("te"),
        'と' => Some("to"),
        'だ' => Some("da"),
        'ぢ' => Some("ji"),
        'づ' => Some("zu"),
        'で' => Some("de"),
        'ど' => Some("do"),
        'な' => Some("na"),
        'に' => Some("ni"),
        'ぬ' => Some("nu"),
        'ね' => Some("ne"),
        'の' => Some("no"),
        'は' => Some("ha"),
        'ひ' => Some("hi"),
        'ふ' => Some("fu"),
        'へ' => Some("he"),
        'ほ' => Some("ho"),
        'ば' => Some("ba"),
        'び' => Some("bi"),
        'ぶ' => Some("bu"),
        'べ' => Some("be"),
        'ぼ' => Some("bo"),
        'ぱ' => Some("pa"),
        'ぴ' => Some("pi"),
        'ぷ' => Some("pu"),
        'ぺ' => Some("pe"),
        'ぽ' => Some("po"),
        'ま' => Some("ma"),
        'み' => Some("mi"),
        'む' => Some("mu"),
        'め' => Some("me"),
        'も' => Some("mo"),
        'や' | 'ゃ' => Some("ya"),
        'ゆ' | 'ゅ' => Some("yu"),
        'よ' | 'ょ' => Some("yo"),
        'ら' => Some("ra"),
        'り' => Some("ri"),
        'る' => Some("ru"),
        'れ' => Some("re"),
        'ろ' => Some("ro"),
        'わ' | 'ゎ' => Some("wa"),
        'ゐ' => Some("wi"),
        'ゑ' => Some("we"),
        'を' => Some("wo"),
        'ん' => Some("n"),
        'ゔ' => Some("vu"),
        _ => None,
    }
}

fn hangul_compat_jamo(ch: char) -> Option<&'static str> {
    match ch {
        'ㄱ' => Some("g"),
        'ㄲ' => Some("kk"),
        'ㄴ' => Some("n"),
        'ㄷ' => Some("d"),
        'ㄸ' => Some("tt"),
        'ㄹ' => Some("r"),
        'ㅁ' => Some("m"),
        'ㅂ' => Some("b"),
        'ㅃ' => Some("pp"),
        'ㅅ' => Some("s"),
        'ㅆ' => Some("ss"),
        'ㅇ' => Some("ng"),
        'ㅈ' => Some("j"),
        'ㅉ' => Some("jj"),
        'ㅊ' => Some("ch"),
        'ㅋ' => Some("k"),
        'ㅌ' => Some("t"),
        'ㅍ' => Some("p"),
        'ㅎ' => Some("h"),
        'ㅏ' => Some("a"),
        'ㅐ' => Some("ae"),
        'ㅑ' => Some("ya"),
        'ㅒ' => Some("yae"),
        'ㅓ' => Some("eo"),
        'ㅔ' => Some("e"),
        'ㅕ' => Some("yeo"),
        'ㅖ' => Some("ye"),
        'ㅗ' => Some("o"),
        'ㅘ' => Some("wa"),
        'ㅙ' => Some("wae"),
        'ㅚ' => Some("oe"),
        'ㅛ' => Some("yo"),
        'ㅜ' => Some("u"),
        'ㅝ' => Some("wo"),
        'ㅞ' => Some("we"),
        'ㅟ' => Some("wi"),
        'ㅠ' => Some("yu"),
        'ㅡ' => Some("eu"),
        'ㅢ' => Some("ui"),
        'ㅣ' => Some("i"),
        _ => None,
    }
}

fn transliterate_cyrillic(ch: char) -> Option<&'static str> {
    match ch {
        'А' => Some("A"),
        'Б' => Some("B"),
        'В' => Some("V"),
        'Г' => Some("G"),
        'Д' => Some("D"),
        'Е' => Some("E"),
        'Ё' => Some("Yo"),
        'Ж' => Some("Zh"),
        'З' => Some("Z"),
        'И' => Some("I"),
        'Й' => Some("Y"),
        'К' => Some("K"),
        'Л' => Some("L"),
        'М' => Some("M"),
        'Н' => Some("N"),
        'О' => Some("O"),
        'П' => Some("P"),
        'Р' => Some("R"),
        'С' => Some("S"),
        'Т' => Some("T"),
        'У' => Some("U"),
        'Ф' => Some("F"),
        'Х' => Some("Kh"),
        'Ц' => Some("Ts"),
        'Ч' => Some("Ch"),
        'Ш' => Some("Sh"),
        'Щ' => Some("Shch"),
        'Ъ' | 'Ь' => Some(""),
        'Ы' => Some("Y"),
        'Э' => Some("E"),
        'Ю' => Some("Yu"),
        'Я' => Some("Ya"),
        'Є' => Some("Ye"),
        'І' => Some("I"),
        'Ї' => Some("Yi"),
        'Ґ' => Some("G"),
        'а' => Some("a"),
        'б' => Some("b"),
        'в' => Some("v"),
        'г' => Some("g"),
        'д' => Some("d"),
        'е' => Some("e"),
        'ё' => Some("yo"),
        'ж' => Some("zh"),
        'з' => Some("z"),
        'и' => Some("i"),
        'й' => Some("y"),
        'к' => Some("k"),
        'л' => Some("l"),
        'м' => Some("m"),
        'н' => Some("n"),
        'о' => Some("o"),
        'п' => Some("p"),
        'р' => Some("r"),
        'с' => Some("s"),
        'т' => Some("t"),
        'у' => Some("u"),
        'ф' => Some("f"),
        'х' => Some("kh"),
        'ц' => Some("ts"),
        'ч' => Some("ch"),
        'ш' => Some("sh"),
        'щ' => Some("shch"),
        'ъ' | 'ь' => Some(""),
        'ы' => Some("y"),
        'э' => Some("e"),
        'ю' => Some("yu"),
        'я' => Some("ya"),
        'є' => Some("ye"),
        'і' => Some("i"),
        'ї' => Some("yi"),
        'ґ' => Some("g"),
        _ => None,
    }
}

fn transliterate_greek(ch: char) -> Option<&'static str> {
    match ch {
        'Α' | 'Ά' => Some("A"),
        'Β' => Some("V"),
        'Γ' => Some("G"),
        'Δ' => Some("D"),
        'Ε' | 'Έ' => Some("E"),
        'Ζ' => Some("Z"),
        'Η' | 'Ή' => Some("I"),
        'Θ' => Some("Th"),
        'Ι' | 'Ί' | 'Ϊ' => Some("I"),
        'Κ' => Some("K"),
        'Λ' => Some("L"),
        'Μ' => Some("M"),
        'Ν' => Some("N"),
        'Ξ' => Some("X"),
        'Ο' | 'Ό' => Some("O"),
        'Π' => Some("P"),
        'Ρ' => Some("R"),
        'Σ' => Some("S"),
        'Τ' => Some("T"),
        'Υ' | 'Ύ' | 'Ϋ' => Some("Y"),
        'Φ' => Some("F"),
        'Χ' => Some("Ch"),
        'Ψ' => Some("Ps"),
        'Ω' | 'Ώ' => Some("O"),
        'α' | 'ά' => Some("a"),
        'β' => Some("v"),
        'γ' => Some("g"),
        'δ' => Some("d"),
        'ε' | 'έ' => Some("e"),
        'ζ' => Some("z"),
        'η' | 'ή' => Some("i"),
        'θ' => Some("th"),
        'ι' | 'ί' | 'ϊ' | 'ΐ' => Some("i"),
        'κ' => Some("k"),
        'λ' => Some("l"),
        'μ' => Some("m"),
        'ν' => Some("n"),
        'ξ' => Some("x"),
        'ο' | 'ό' => Some("o"),
        'π' => Some("p"),
        'ρ' => Some("r"),
        'σ' | 'ς' => Some("s"),
        'τ' => Some("t"),
        'υ' | 'ύ' | 'ϋ' | 'ΰ' => Some("y"),
        'φ' => Some("f"),
        'χ' => Some("ch"),
        'ψ' => Some("ps"),
        'ω' | 'ώ' => Some("o"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn romanizes_hangul_revised_romanization_deterministically() {
        assert_eq!(romanize_line_local("안녕하세요"), "annyeonghaseyo");
        assert_eq!(romanize_line_local("사랑해"), "saranghae");
        assert_eq!(romanize_line_local("ㅋㅋㅋ"), "kkk");

        let outcome = romanize_lines_local(&[
            "안녕하세요".to_string(),
            "•••".to_string(),
            "사랑해".to_string(),
        ])
        .expect("hangul should romanize locally");
        assert!(outcome.is_complete);
        assert_eq!(outcome.detected_lang.as_deref(), Some("ko"));
        assert_eq!(
            outcome.lines,
            vec![
                "annyeonghaseyo".to_string(),
                String::new(),
                "saranghae".to_string()
            ]
        );
    }

    #[test]
    fn romanizes_hiragana_and_katakana_hepburn_with_digraphs_sokuon_and_choonpu() {
        assert_eq!(romanize_line_local("しんじだい"), "shinjidai");
        assert_eq!(romanize_line_local("スマイル"), "sumairu");
        assert_eq!(romanize_line_local("きゃきゅきょ"), "kyakyukyo");
        assert_eq!(romanize_line_local("まって"), "matte");
        assert_eq!(romanize_line_local("こっち"), "kotchi");
        assert_eq!(romanize_line_local("スーパー"), "suupaa");
        assert_eq!(romanize_line_local("しんあい"), "shin'ai");
        assert_eq!(romanize_line_local("ファン"), "fan");

        let outcome = romanize_lines_local(&["しんじだい".to_string(), "スマイル".to_string()])
            .expect("kana should romanize locally");
        assert!(outcome.is_complete);
        assert_eq!(outcome.detected_lang.as_deref(), Some("ja"));
        assert_eq!(
            outcome.lines,
            vec!["shinjidai".to_string(), "sumairu".to_string()]
        );
    }

    #[test]
    fn romanizes_cyrillic_and_greek_preserving_case() {
        assert_eq!(romanize_line_local("Привет"), "Privet");
        assert_eq!(romanize_line_local("Спасибо"), "Spasibo");
        assert_eq!(romanize_line_local("Αθήνα"), "Athina");
    }

    #[test]
    fn marks_mixed_kanji_and_kana_as_partial_and_rejects_pure_hanzi() {
        assert!(contains_kanji_or_hanzi("新時代はこの未来だ"));
        assert!(!contains_kanji_or_hanzi("しんじだい"));

        let partial = romanize_lines_local(&["新時代はこの未来だ".to_string()])
            .expect("mixed kanji+kana produces partial kana romanization");
        assert!(!partial.is_complete);
        assert_eq!(partial.detected_lang.as_deref(), Some("ja"));
        assert_eq!(partial.lines, vec!["新時代hakono未来da".to_string()]);

        // Pure Hanzi without kana/hangul/cyrillic/greek has zero local transliteration.
        assert!(romanize_lines_local(&["新時代".to_string()]).is_none());
    }

    #[test]
    fn covers_all_kana_hangul_cyrillic_greek_tables_and_edge_cases() {
        // Every kana digraph in `kana_digraph_romaji`
        let all_digraphs = [
            ("きゃ", "kya"),
            ("きゅ", "kyu"),
            ("きょ", "kyo"),
            ("ぎゃ", "gya"),
            ("ぎゅ", "gyu"),
            ("ぎょ", "gyo"),
            ("しゃ", "sha"),
            ("しゅ", "shu"),
            ("しょ", "sho"),
            ("しぇ", "she"),
            ("じゃ", "ja"),
            ("じゅ", "ju"),
            ("じょ", "jo"),
            ("じぇ", "je"),
            ("ちゃ", "cha"),
            ("ちゅ", "chu"),
            ("ちょ", "cho"),
            ("ちぇ", "che"),
            ("ぢゃ", "ja"),
            ("ぢゅ", "ju"),
            ("ぢょ", "jo"),
            ("にゃ", "nya"),
            ("にゅ", "nyu"),
            ("にょ", "nyo"),
            ("ひゃ", "hya"),
            ("ひゅ", "hyu"),
            ("ひょ", "hyo"),
            ("びゃ", "bya"),
            ("びゅ", "byu"),
            ("びょ", "byo"),
            ("ぴゃ", "pya"),
            ("ぴゅ", "pyu"),
            ("ぴょ", "pyo"),
            ("みゃ", "mya"),
            ("みゅ", "myu"),
            ("みょ", "myo"),
            ("りゃ", "rya"),
            ("りゅ", "ryu"),
            ("りょ", "ryo"),
            ("ふぁ", "fa"),
            ("ふぃ", "fi"),
            ("ふぇ", "fe"),
            ("ふぉ", "fo"),
            ("ふゅ", "fyu"),
            ("てぃ", "ti"),
            ("てゅ", "tyu"),
            ("でぃ", "di"),
            ("でゅ", "dyu"),
            ("とぅ", "tu"),
            ("どぅ", "du"),
            ("うぃ", "wi"),
            ("うぇ", "we"),
            ("うぉ", "wo"),
            ("つぁ", "tsa"),
            ("つぃ", "tsi"),
            ("つぇ", "tse"),
            ("つぉ", "tso"),
            ("ゔぁ", "va"),
            ("ゔぃ", "vi"),
            ("ゔぇ", "ve"),
            ("ゔぉ", "vo"),
            ("ゔゅ", "vyu"),
        ];
        for (kana, expected) in all_digraphs {
            assert_eq!(romanize_line_local(kana), expected, "digraph {kana}");
        }

        // Every single kana in `kana_single_romaji` + edge cases (chōonpu without vowel,
        // sokuon before vowel/EOF, nasal before y/consonant/EOF)
        let all_single_kana = concat!(
            "あいうえおぁぃぅぇぉかきくけこゕゖがぎぐげご",
            "さしすせそざじずぜぞたちつてとだぢづでど",
            "なにぬねのはひふへほばびぶべぼぱぴぷぺぽ",
            "まみむめもやゆよゃゅょらりるれろわゎゐゑをんゔ"
        );
        let rom_kana = romanize_line_local(all_single_kana);
        assert!(rom_kana.is_ascii() && rom_kana.starts_with("aiueo"));
        assert_eq!(romanize_line_local("ー"), "");
        assert_eq!(romanize_line_local("っあ"), "a");
        assert_eq!(romanize_line_local("っ"), "");
        assert_eq!(romanize_line_local("んや"), "n'ya");
        assert_eq!(romanize_line_local("んか"), "nka");
        assert_eq!(romanize_line_local("ん"), "n");

        // Every Hangul compatibility jamo
        let all_jamo =
            "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ";
        let rom_jamo = romanize_line_local(all_jamo);
        assert!(rom_jamo.is_ascii() && rom_jamo.starts_with("gkkndtt"));

        // Every Cyrillic character (upper & lower + Ukrainian)
        let all_cyrillic = concat!(
            "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯЄІЇҐ",
            "абвгдеёжзийклмнопрстуфхцчшщъыьэюяєіїґ"
        );
        let rom_cyr = romanize_line_local(all_cyrillic);
        assert!(rom_cyr.is_ascii() && rom_cyr.contains("Shch") && rom_cyr.contains("shch"));

        // Every Greek character (upper & lower + accented + final sigma)
        let all_greek = concat!(
            "ΑΆΒΓΔΕΈΖΗΉΘΙΊΪΚΛΜΝΞΟΌΠΡΣΤΥΎΫΦΧΨΩΏ",
            "αάβγδεέζηήθιίϊΐκλμνξοόπρσςτυύϋΰφχψωώ"
        );
        let rom_grk = romanize_line_local(all_greek);
        assert!(rom_grk.is_ascii() && rom_grk.contains("Th") && rom_grk.contains("ps"));

        // `romanize_lines_local` language detection for Cyrillic, Greek, Hangul jamo,
        // plus skipping Latin-only lines in mixed songs.
        let cyr_out = romanize_lines_local(&["Hello world".to_string(), "Привет мир".to_string()])
            .expect("cyrillic lines");
        assert!(cyr_out.is_complete);
        assert_eq!(cyr_out.detected_lang.as_deref(), Some("ru"));
        assert_eq!(cyr_out.lines, vec![String::new(), "Privet mir".to_string()]);

        let grk_out = romanize_lines_local(&["Καλημέρα".to_string()]).expect("greek lines");
        assert!(grk_out.is_complete);
        assert_eq!(grk_out.detected_lang.as_deref(), Some("el"));

        let jamo_out = romanize_lines_local(&["ㅋㅋㅋ".to_string()]).expect("jamo lines");
        assert!(jamo_out.is_complete);
        assert_eq!(jamo_out.detected_lang.as_deref(), Some("ko"));
    }
}
