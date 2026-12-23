//! Finds and orders apps for a query.

use super::{App, MAX_HITS, MAX_QUERY};
use crate::config::Usage;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Days for an earlier launch to count half as much.
const HALF_LIFE_DAYS: f64 = 14.0;
/// Shortest query, in characters, that may hold a typo.
const TYPO_MIN: usize = 4;
/// shortcut: later keywords are not searched, raise if a real app lists more.
const MAX_KEYWORDS: usize = 32;

/// Match level (lower is better) and tightness (the same).
type Match = (u8, usize);

/// Apps that match the query, best first, at most `MAX_HITS`.
pub fn rank(query: &str, apps: &[App], usage: &Usage, now: u64) -> Vec<App> {
    let query = fold(query);
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let folded: Vec<(&App, String)> = apps.iter().map(|app| (app, fold(&app.name))).collect();
    let mut found: Vec<_> =
        folded.iter().filter_map(|(app, name)| Some((matches(query, app, name)?, *app, name))).collect();
    if found.is_empty() && query.chars().count() >= TYPO_MIN {
        found = folded
            .iter()
            .filter(|(_, name)| one_typo(query, name))
            .map(|(app, name)| ((5, name.chars().count()), *app, name))
            .collect();
    }

    let score = |app: &App| {
        usage.0.get(&app.id).map_or(0.0, |used| {
            let days = now.saturating_sub(used.last) as f64 / 86_400.0;
            f64::from(used.count) * 0.5_f64.powf(days / HALF_LIFE_DAYS)
        })
    };
    found.sort_by(|((level_a, tight_a), a, name_a), ((level_b, tight_b), b, name_b)| {
        level_a
            .cmp(level_b)
            .then_with(|| score(b).total_cmp(&score(a)))
            .then_with(|| tight_a.cmp(tight_b))
            .then_with(|| name_a.cmp(name_b))
    });
    found.into_iter().take(MAX_HITS).map(|(_, app, _)| app.clone()).collect()
}

/// Lower case without accents, so that `ecran` and `Écran` are the same.
fn fold(text: &str) -> String {
    // Matching costs the square of the length, and a desktop file may hold a megabyte.
    // shortcut: only the first MAX_QUERY characters of a text are searched.
    let text = match text.char_indices().nth(MAX_QUERY) {
        Some((end, _)) => &text[..end],
        None => text,
    };
    text.to_lowercase().nfd().filter(|&c| !is_combining_mark(c)).collect()
}

/// The text from each word start to the end.
fn word_starts(text: &str) -> impl Iterator<Item = &str> {
    let mut in_word = false;
    text.char_indices().filter_map(move |(i, c)| {
        let starts = c.is_alphanumeric() && !in_word;
        in_word = c.is_alphanumeric();
        starts.then(|| &text[i..])
    })
}

fn matches(query: &str, app: &App, name: &str) -> Option<Match> {
    let level = if name.starts_with(query) {
        0
    } else if word_starts(name).any(|rest| rest.starts_with(query)) {
        1
    } else if name.contains(query) {
        2
    } else if std::iter::once(&app.generic)
        .chain(app.keywords.iter().take(MAX_KEYWORDS))
        .any(|text| word_starts(&fold(text)).any(|rest| rest.starts_with(query)))
    {
        3
    } else {
        // Letters in order: the tightest run of them that begins at a word start.
        return word_starts(name).filter_map(|rest| span(query, rest)).min().map(|span| (4, span));
    };
    Some((level, name.chars().count()))
}

/// How many characters of `text` it takes to meet every letter of the query in order,
/// if the first is right at the start.
fn span(query: &str, text: &str) -> Option<usize> {
    if text.chars().next() != query.chars().next() {
        return None;
    }
    let mut rest = text.chars().enumerate();
    let mut end = 0;
    for wanted in query.chars() {
        end = rest.find(|&(_, c)| c == wanted)?.0 + 1;
    }
    Some(end)
}

/// Whether the query is one edit away from the beginning of a word.
fn one_typo(query: &str, name: &str) -> bool {
    let length = query.chars().count();
    word_starts(name).any(|rest| {
        // One letter missing, none, or one too many.
        (length - 1..=length + 1).any(|wanted| {
            let end = rest.char_indices().nth(wanted).map_or(rest.len(), |(i, _)| i);
            let prefix = &rest[..end];
            // The distance is at least the difference in length: skip the costly comparison.
            prefix.chars().count() + 1 >= length && strsim::osa_distance(query, prefix) <= 1
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Use, search::MAX_HITS};

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_000 * DAY;

    fn app(name: &str) -> App {
        App { id: name.into(), name: name.into(), ..App::default() }
    }

    fn apps() -> Vec<App> {
        let firefox =
            App { generic: "Web Browser".into(), keywords: vec!["Internet".into()], ..app("Firefox") };
        let mut apps = vec![firefox];
        apps.extend(
            ["Files", "Firewall Configuration", "Text Editor", "Écran", "Настройки", "设置"].map(app),
        );
        apps
    }

    fn usage(entries: &[(&str, u32, u64)]) -> Usage {
        Usage(entries.iter().map(|&(id, count, last)| (id.into(), Use { count, last })).collect())
    }

    fn names(query: &str, apps: &[App], usage: &Usage) -> Vec<String> {
        rank(query, apps, usage, NOW).into_iter().map(|a| a.name).collect()
    }

    fn found(query: &str) -> Vec<String> {
        names(query, &apps(), &Usage::default())
    }

    #[test]
    fn prefix_beats_middle() {
        assert_eq!(found("fire"), ["Firefox", "Firewall Configuration"]);
        let apps = [app("Bonfire"), app("Campfire Tool"), app("Big Fire"), app("Firefox")];
        assert_eq!(
            names("fire", &apps, &Usage::default()),
            ["Firefox", "Big Fire", "Bonfire", "Campfire Tool"]
        );
    }

    #[test]
    fn word_start_matches() {
        assert_eq!(found("editor"), ["Text Editor"]);
        assert_eq!(found("text ed"), ["Text Editor"]);
    }

    #[test]
    fn skipped_letters_match() {
        assert_eq!(found("ffx"), ["Firefox"]);
        // The first letter has to start a word.
        assert!(found("refx").is_empty());
    }

    #[test]
    fn generic_and_keywords_match() {
        assert_eq!(found("browser"), ["Firefox"]);
        assert_eq!(found("internet"), ["Firefox"]);
    }

    #[test]
    fn accents_and_case_ignored() {
        assert_eq!(found("ecran"), ["Écran"]);
        assert_eq!(found("e\u{301}cran"), ["Écran"]);
        assert_eq!(found("НАСТРОЙКИ"), ["Настройки"]);
        assert_eq!(found("置"), ["设置"]);
    }

    #[test]
    fn one_typo_allowed_only_when_nothing_else_matches() {
        assert_eq!(found("fierfox"), ["Firefox"]);
        assert_eq!(found("edtor"), ["Text Editor"]);
        assert_eq!(found("настрайки"), ["Настройки"]);
        assert!(found("fle").iter().all(|n| n != "Firefox"));
        let apps = [app("Fire"), app("Fine")];
        assert_eq!(names("fire", &apps, &Usage::default()), ["Fire"]);
        assert!(found("fierfx").is_empty());
    }

    #[test]
    fn used_more_and_recently_comes_first_among_equal_matches() {
        let apps = [app("Note A"), app("Note B"), app("Note C")];
        let often = usage(&[("Note B", 2, NOW), ("Note C", 5, NOW)]);
        assert_eq!(names("note", &apps, &often), ["Note C", "Note B", "Note A"]);
        // Five opens ten weeks ago count for less than two today.
        let old = usage(&[("Note B", 2, NOW), ("Note C", 5, NOW - 70 * DAY)]);
        assert_eq!(names("note", &apps, &old), ["Note B", "Note C", "Note A"]);
        // A time in the future (the clock moved back) counts as now.
        let future = usage(&[("Note B", 2, u64::MAX), ("Note C", 3, NOW)]);
        assert_eq!(names("note", &apps, &future), ["Note C", "Note B", "Note A"]);
    }

    #[test]
    fn usage_never_beats_a_better_match() {
        let apps = [app("Bonfire"), app("Firefox")];
        let used = usage(&[("Bonfire", u32::MAX, NOW)]);
        assert_eq!(names("fire", &apps, &used), ["Firefox", "Bonfire"]);
    }

    #[test]
    fn at_most_eight() {
        let apps: Vec<App> = (0..20).map(|i| app(&format!("App {i:02}"))).collect();
        assert_eq!(names("app", &apps, &Usage::default()).len(), MAX_HITS);
    }

    #[test]
    fn blank_query_gives_nothing() {
        for query in ["", "   ", "\t\n", "\u{301}"] {
            assert!(found(query).is_empty(), "{query:?}");
        }
    }

    #[test]
    fn long_names_and_keyword_lists_are_fast() {
        let long = "a ".repeat(500_000);
        let apps =
            [app(&long), App { generic: long.clone(), keywords: vec!["a".into(); 100_000], ..app("Odd") }];
        // A missing letter, without and with the typo pass.
        for query in ["aq", "a a qq"] {
            let start = std::time::Instant::now();
            rank(query, &apps, &Usage::default(), NOW);
            assert!(start.elapsed().as_millis() < 50, "{query}: {:?}", start.elapsed());
        }
    }

    #[test]
    fn space_before_a_dropped_mark_is_trimmed() {
        assert_eq!(found("tor \u{301}"), ["Text Editor"]);
    }
}
