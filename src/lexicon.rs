//! The Persian word database: an embedded frequency lexicon plus a live,
//! self-learning user model (new words + word-pair statistics).
//!
//! Platform-independent and unit-tested.

use std::collections::HashMap;

use crate::text;

/// One suggestion shown in the popup.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub word: String,
    #[allow(dead_code)]
    pub score: u64,
    /// came from the user's learned vocabulary (not the base lexicon)
    pub learned: bool,
}

/// Base lexicon: words sorted bytewise + a ZWNJ-stripped index into it.
pub struct Lexicon {
    /// (word, freq) sorted by word bytes
    words: Vec<(String, u32)>,
    /// (zwnj-stripped word, index into `words`) sorted by stripped bytes
    stripped: Vec<(String, u32)>,
    /// word indices sorted by frequency (desc) — for empty-prefix predictions
    by_freq: Vec<u32>,
}

/// The live user model.
#[derive(Default)]
pub struct Learn {
    pub words: HashMap<String, u32>,
    /// prev word → next word → count
    pub bigrams: HashMap<String, HashMap<String, u32>>,
}

/// Deltas sent to the flusher thread.
pub enum LearnDelta {
    Word(String),
    Bigram(String, String),
}

const MAX_PREFIX_SCAN: usize = 4000;
const MAX_STRIPPED_SCAN: usize = 3000;
const MAX_LEARNED_SCAN: usize = 64;

impl Lexicon {
    /// Parse `word<TAB>freq` lines (freq optional → 1000).
    pub fn load(base: &str, extra: Option<&str>) -> Lexicon {
        let mut freq: HashMap<String, u32> = HashMap::new();
        let mut add = |line: &str| {
            let line = line.trim();
            if line.is_empty() {
                return;
            }
            let mut it = line.split('\t');
            let w = it.next().unwrap_or("").trim();
            let f: u32 = it
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(1000);
            let w = text::normalize_word(w);
            if text::is_persian_word(&w) && w.chars().count() >= 2 {
                *freq.entry(w).or_insert(0) += f;
            }
        };
        for line in base.lines() {
            add(line);
        }
        if let Some(ex) = extra {
            for line in ex.lines() {
                add(line);
            }
        }
        let mut words: Vec<(String, u32)> = freq.into_iter().collect();
        words.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

        let mut stripped: Vec<(String, u32)> = words
            .iter()
            .enumerate()
            .filter(|(_, (w, _))| w.contains('\u{200C}'))
            .map(|(i, (w, _))| (text::strip_zwnj(w), i as u32))
            .collect();
        stripped.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

        let mut by_freq: Vec<u32> = (0..words.len() as u32).collect();
        by_freq.sort_by(|&a, &b| words[b as usize].1.cmp(&words[a as usize].1));

        Lexicon {
            words,
            stripped,
            by_freq,
        }
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn freq(&self, word: &str) -> Option<u32> {
        let idx = self
            .words
            .binary_search_by(|(w, _)| w.as_bytes().cmp(word.as_bytes()))
            .ok()?;
        Some(self.words[idx].1)
    }

    /// Half-open range of entries whose key starts with `prefix`.
    fn prefix_range(list: &[(String, u32)], prefix: &str) -> (usize, usize) {
        let start = list.partition_point(|(w, _)| w.as_bytes() < prefix.as_bytes());
        let mut end_key = prefix.as_bytes().to_vec();
        end_key.last_mut().map(|b| *b += 1);
        let end_key = String::from_utf8_lossy(&end_key).into_owned();
        let end = list.partition_point(|(w, _)| w.as_bytes() < end_key.as_bytes());
        (start, end)
    }
}

pub struct Engine {
    pub lex: Lexicon,
    pub learn: Learn,
}

/// Scores collected during a scan. `src` encodes where the word lives:
/// 0.. = index into lexicon words, usize::MAX - k = index into learned cands.
struct Cand {
    score: u64,
    src: usize,
    learned: bool,
}

impl Engine {
    pub fn new(base: &str, extra: Option<&str>) -> Engine {
        Engine {
            lex: Lexicon::load(base, extra),
            learn: Learn::default(),
        }
    }

    fn bigram(&self, prev: &str, word: &str) -> u32 {
        if prev.is_empty() {
            return 0;
        }
        self.learn
            .bigrams
            .get(prev)
            .and_then(|m| m.get(word))
            .copied()
            .unwrap_or(0)
    }

    /// Prefix completions ranked by frequency + learned bigram context.
    pub fn suggest(&self, prefix: &str, prev: &str, n: usize) -> Vec<Suggestion> {
        let prefix = text::normalize_word(prefix);
        if prefix.is_empty() || !text::is_persian_word(&prefix) {
            return vec![];
        }
        let n = n.max(1);
        let mut cands: Vec<Cand> = Vec::with_capacity(64);

        // learned user words with this prefix (cloned, capped)
        let mut learned_cands: Vec<String> = Vec::new();
        for w in self.learn.words.keys() {
            if learned_cands.len() >= MAX_LEARNED_SCAN {
                break;
            }
            if w.starts_with(prefix.as_str()) {
                learned_cands.push(w.clone());
            }
        }

        let push = |cands: &mut Vec<Cand>, word: &str, src: usize, mut score: u64, learned: bool| {
            score += (self.bigram(prev, word) as u64).saturating_mul(50);
            cands.push(Cand { score, src, learned });
        };

        // 1) exact (ZWNJ-preserving) prefix matches
        let (s, e) = Lexicon::prefix_range(&self.lex.words, &prefix);
        let mut i = s;
        while i < e && i - s < MAX_PREFIX_SCAN {
            let (w, f) = &self.lex.words[i];
            push(&mut cands, w, i, *f as u64, false);
            i += 1;
        }

        // 2) ZWNJ-less prefix matches canonical words containing ZWNJ
        if !prefix.contains('\u{200C}') {
            let (s, e) = Lexicon::prefix_range(&self.lex.stripped, &prefix);
            let mut i = s;
            while i < e && i - s < MAX_STRIPPED_SCAN {
                let (_, idx) = &self.lex.stripped[i];
                let (w, f) = &self.lex.words[*idx as usize];
                // skip words that step 1 already matched (prefix is a
                // byte-prefix of the canonical form, e.g. «می» → «می‌روم»)
                if w.as_bytes().starts_with(prefix.as_bytes()) {
                    i += 1;
                    continue;
                }
                push(&mut cands, w, *idx as usize, (*f as u64) / 10 * 9, false);
                i += 1;
            }
        }

        // 3) genuinely new learned words (lexicon words are covered by 1/2)
        for (i, w) in learned_cands.iter().enumerate() {
            if self.lex.freq(w).is_some() {
                continue;
            }
            let base = self.lex.freq(w).unwrap_or(0) as u64;
            let user = self.learn.words.get(w).copied().unwrap_or(0) as u64;
            push(
                &mut cands,
                w,
                usize::MAX - i,
                base + user.saturating_mul(5),
                true,
            );
        }

        // rank: score desc, then shorter/lexicon first
        cands.sort_by(|a, b| b.score.cmp(&a.score).then(a.src.cmp(&b.src)));
        cands.truncate(n);

        cands
            .into_iter()
            .map(|c| {
                let word = if c.src >= usize::MAX - MAX_LEARNED_SCAN {
                    learned_cands[usize::MAX - c.src].clone()
                } else {
                    self.lex.words[c.src].0.clone()
                };
                Suggestion {
                    word,
                    score: c.score,
                    learned: c.learned,
                }
            })
            .collect()
    }

    /// Next-word predictions after a separator (uses learned bigrams, falls
    /// back to the most frequent words).
    pub fn predict_next(&self, prev: &str, n: usize) -> Vec<Suggestion> {
        let n = n.max(1);
        let mut out: Vec<Suggestion> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        if let Some(nexts) = self.learn.bigrams.get(prev) {
            let mut v: Vec<(&String, &u32)> = nexts.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            for (w, c) in v.into_iter().take(n) {
                seen.push(w.clone());
                out.push(Suggestion {
                    word: w.clone(),
                    score: (*c as u64) * 50 + self.lex.freq(w).unwrap_or(0) as u64,
                    learned: true,
                });
            }
        }
        if out.len() < n {
            for &idx in self.lex.by_freq.iter() {
                if out.len() >= n {
                    break;
                }
                let (w, f) = &self.lex.words[idx as usize];
                if seen.iter().any(|s| s == w) {
                    continue;
                }
                out.push(Suggestion {
                    word: w.clone(),
                    score: *f as u64,
                    learned: false,
                });
            }
        }
        out
    }

    /// Record a committed word into the live model, returning deltas for the
    /// flusher thread.
    pub fn record(&mut self, prev: &str, word: &str) -> Vec<LearnDelta> {
        let word = text::normalize_word(word);
        if !text::is_persian_word(&word) || word.chars().count() > 30 {
            return vec![];
        }
        let mut deltas = Vec::new();
        *self.learn.words.entry(word.clone()).or_insert(0) += 1;
        deltas.push(LearnDelta::Word(word.clone()));
        if !prev.is_empty() {
            let p = text::normalize_word(prev);
            if text::is_persian_word(&p) {
                *self
                    .learn
                    .bigrams
                    .entry(p.clone())
                    .or_default()
                    .entry(word.clone())
                    .or_insert(0) += 1;
                deltas.push(LearnDelta::Bigram(p, word));
            }
        }
        // bound growth
        if self.learn.words.len() > 15_000 {
            let mut v: Vec<(String, u32)> = self.learn.words.drain().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(12_000);
            self.learn.words = v.into_iter().collect();
        }
        if self.learn.bigrams.len() > 20_000 {
            let mut all: Vec<(String, u32)> = self
                .learn
                .bigrams
                .iter()
                .map(|(p, m)| (p.clone(), m.values().sum()))
                .collect();
            all.sort_by(|a, b| b.1.cmp(&a.1));
            all.truncate(16_000);
            let keep: std::collections::HashSet<String> = all.into_iter().map(|(p, _)| p).collect();
            self.learn.bigrams.retain(|p, _| keep.contains(p));
        }
        deltas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static str {
        "سلام\t900\nسلام\u{200C}علیکم\t100\nسفر\t50\nسلامی\t30\nس\u{200C}و\t5\nشلوغ\t40\nشلاق\t2\n"
    }

    #[test]
    fn loads_and_ranks() {
        let e = Engine::new(sample(), None);
        assert_eq!(e.lex.len(), 7);
        let s = e.suggest("سلا", "", 5);
        assert!(!s.is_empty());
        assert_eq!(s[0].word, "سلام");
    }

    #[test]
    fn zwnj_less_typing_finds_zwnj_words() {
        let e = Engine::new(sample(), None);
        // typed without ZWNJ
        let s = e.suggest("سلام", "", 5);
        assert!(s.iter().any(|x| x.word == "سلام\u{200C}علیکم"));
    }

    #[test]
    fn learns_and_predicts() {
        let mut e = Engine::new(sample(), None);
        e.record("", "سلام");
        e.record("سلام", "دوست");
        let s = e.predict_next("سلام", 3);
        assert!(s.iter().any(|x| x.word == "دوست"));
        let s2 = e.suggest("دوس", "سلام", 5);
        assert!(s2.iter().any(|x| x.word == "دوست" && x.learned));
    }

    #[test]
    fn latin_and_digits_give_no_suggestions() {
        let e = Engine::new(sample(), None);
        assert!(e.suggest("abc", "", 5).is_empty());
        assert!(e.suggest("۱۲", "", 5).is_empty());
    }
}
