//! Persian text utilities: normalization, character classification, shaping of
//! small display strings. Platform-independent and unit-tested.

/// Arabic → Persian normalization map (per char).
pub fn normalize_char(c: char) -> Option<char> {
    Some(match c {
        'ي' => 'ی',
        'ك' => 'ک',
        'ة' => 'ه',
        'أ' | 'إ' | 'ٱ' => 'ا',
        'ؤ' => 'و',
        'ئ' => 'ی',
        'ۀ' => 'ه',
        'ى' => 'ی',
        // diacritics / tatweel — dropped
        '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}' => return None,
        _ => c,
    })
}

/// Normalize a typed word for lexicon lookup (Arabic variants → Persian,
/// diacritics removed).
pub fn normalize_word(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if let Some(n) = normalize_char(c) {
            out.push(n);
        }
    }
    out
}

/// Persian/Arabic block letter (used for suggestions)?
pub fn is_persian_letter(c: char) -> bool {
    matches!(c, '\u{0621}'..='\u{064A}' | 'پ' | 'چ' | 'ژ' | 'ک' | 'گ' | 'ی' | '\u{06C0}')
}

/// Characters that may be part of a word being typed.
/// Persian letters, ZWNJ (Shift+Space on the standard Persian layout) and
/// Latin letters (for language-switch mid-word detection).
pub fn is_word_char(c: char) -> bool {
    is_persian_letter(c) || c == '\u{200C}' || c.is_ascii_alphabetic()
}

/// True if the string consists of Persian word characters only
/// (at least one Persian letter).
pub fn is_persian_word(s: &str) -> bool {
    let mut has = false;
    for c in s.chars() {
        if is_persian_letter(c) {
            has = true;
        } else if c != '\u{200C}' {
            return false;
        }
    }
    has
}

/// Does the word contain Persian letters?
pub fn has_persian(s: &str) -> bool {
    s.chars().any(is_persian_letter)
}

/// Remove ZWNJ characters (for the fuzzy ZWNJ-free index).
pub fn strip_zwnj(s: &str) -> String {
    s.replace('\u{200C}', "")
}

const FA_DIGITS: [char; 10] = ['۰', '۱', '۲', '۳', '۴', '۵', '۶', '۷', '۸', '۹'];

/// Convert an integer to Persian digits.
pub fn fa_digits(n: usize) -> String {
    if n == 0 {
        return "۰".into();
    }
    let mut s = String::new();
    let mut n = n;
    while n > 0 {
        s.insert(0, FA_DIGITS[n % 10]);
        n /= 10;
    }
    s
}

/// Given a canonical lexicon word and the (possibly ZWNJ-less) prefix the user
/// typed, return the suffix of the canonical word that completes the prefix.
/// Walks the canonical word skipping ZWNJ so byte offsets stay on char
/// boundaries even when the typed prefix lacks the ZWNJ the canonical has.
pub fn aligned_suffix<'a>(canonical: &'a str, prefix: &str) -> &'a str {
    let (mut ci, mut pi) = (0usize, 0usize);
    while pi < prefix.len() {
        let c = match canonical[ci..].chars().next() {
            Some(c) => c,
            None => return "",
        };
        let cl = c.len_utf8();
        if c == '\u{200C}' {
            ci += cl;
            continue;
        }
        pi += cl;
        ci += cl;
    }
    &canonical[ci..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize() {
        assert_eq!(normalize_word("كتاب"), "کتاب");
        assert_eq!(normalize_word("مِن"), "من");
        assert_eq!(normalize_word("يكي"), "یکی");
    }

    #[test]
    fn classify() {
        assert!(is_persian_word("سلام"));
        assert!(is_persian_word("می\u{200C}روم"));
        assert!(!is_persian_word("abc"));
        assert!(!is_persian_word("۱۲۳"));
        assert!(is_word_char('\u{200C}'));
    }

    #[test]
    fn suffix_alignment() {
        // exact prefix
        assert_eq!(aligned_suffix("سلام‌ها", "سلام"), "‌ها");
        // ZWNJ-less prefix against canonical with ZWNJ
        assert_eq!(aligned_suffix("می\u{200C}روم", "میرو"), "م");
        assert_eq!(aligned_suffix("می\u{200C}روم", "میروم"), "");
        assert_eq!(aligned_suffix("خانه\u{200C}ها", "خانه"), "\u{200C}ها");
    }

    #[test]
    fn digits() {
        assert_eq!(fa_digits(3), "۳");
        assert_eq!(fa_digits(42), "۴۲");
    }
}
