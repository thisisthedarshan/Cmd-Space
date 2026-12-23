//! What the user typed, turned into results. No operating system code in here.

pub mod apps;
pub mod math;

use crate::config::Usage;
use std::path::PathBuf;

pub const MAX_HITS: usize = 8;
/// Longest query considered, in characters. Anything beyond it is ignored.
pub const MAX_QUERY: usize = 256;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub generic: String,
    pub keywords: Vec<String>,
    /// Icon name or absolute path, resolved by `platform::apps::icon`.
    pub icon: String,
    /// What `platform::apps::open` opens.
    pub path: PathBuf,
    /// Started by a message on the session bus instead of its command line.
    pub by_message: bool,
    /// Tells the desktop when it has started, so it may be given the focus.
    pub takes_focus: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Open(App),
    Copy(String),
    Settings,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub title: String,
    pub label: String,
    pub unit: String,
    pub action: Action,
}

/// Results for a query, best first. `now` is in unix seconds.
pub fn search(query: &str, apps: &[App], usage: &Usage, now: u64) -> Vec<Hit> {
    let query = match query.char_indices().nth(MAX_QUERY) {
        Some((end, _)) => &query[..end],
        None => query,
    };
    combine(query, math::answers(query), apps, usage, now)
}

/// Math answers, then apps, then our own settings.
fn combine(query: &str, answers: Vec<math::Answer>, apps: &[App], usage: &Usage, now: u64) -> Vec<Hit> {
    let mut hits: Vec<Hit> = answers
        .into_iter()
        .map(|a| Hit { action: Action::Copy(a.value.clone()), title: a.value, label: a.label, unit: a.unit })
        .collect();
    let hit = |title: String, action| Hit { title, label: String::new(), unit: String::new(), action };
    hits.extend(
        apps::rank(query, apps, usage, now).into_iter().map(|app| hit(app.name.clone(), Action::Open(app))),
    );
    // Three letters at least, so that one or two do not bring it up all the time.
    let typed = query.trim().to_lowercase();
    let settings = typed.len() >= 3
        && ["settings", "cmdspace settings", "cmd+space settings"]
            .iter()
            .any(|name| name.starts_with(&typed));
    hits.truncate(MAX_HITS - usize::from(settings));
    if settings {
        hits.push(hit("Cmd+Space Settings".into(), Action::Settings));
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App { id: name.into(), name: name.into(), ..App::default() }
    }

    #[test]
    fn math_comes_first() {
        let answer = math::Answer { label: "Hex".into(), value: "0xff".into(), unit: "B".into() };
        let apps: Vec<App> = (0..10).map(|i| app(&format!("255 app {i}"))).collect();
        let hits = combine("255", vec![answer], &apps, &Usage::default(), 0);
        assert_eq!(hits.len(), MAX_HITS);
        assert_eq!(
            hits[0],
            Hit {
                title: "0xff".into(),
                label: "Hex".into(),
                unit: "B".into(),
                action: Action::Copy("0xff".into()),
            }
        );
        assert_eq!(hits[1].action, Action::Open(apps[0].clone()));
    }

    #[test]
    fn settings_entry() {
        // Eight apps that also match must not push it off the list.
        let apps: Vec<App> = (0..10).map(|i| app(&format!("Settings {i}"))).collect();
        for query in ["settings", "  SETT ", "cmd+space"] {
            let hits = search(query, &apps, &Usage::default(), 0);
            assert!(hits.len() <= MAX_HITS);
            let hit = hits.iter().find(|h| h.action == Action::Settings).expect(query);
            assert_eq!(hit.title, "Cmd+Space Settings");
        }
        for query in ["", "s", "fire"] {
            let hits = search(query, &[], &Usage::default(), 0);
            assert!(hits.is_empty(), "{query}");
        }
    }

    #[test]
    fn huge_paste_is_fast() {
        let apps: Vec<App> = (0..500).map(|i| app(&format!("Application {i}"))).collect();
        for text in ["a", "é", "设", "\u{301}"] {
            let paste = text.repeat(100_000);
            let start = std::time::Instant::now();
            search(&paste, &apps[..6], &Usage::default(), 0);
            assert!(start.elapsed().as_millis() < 50, "{text}: {:?}", start.elapsed());
        }
    }

    #[test]
    #[ignore = "timing: run with --release -- --ignored"]
    fn five_hundred_apps_under_30_ms() {
        let apps: Vec<App> = (0..500)
            .map(|i| App {
                generic: "Web Browser".into(),
                keywords: vec!["Internet".into(), "Network".into()],
                ..app(&format!("Some Application Number {i}"))
            })
            .collect();
        // A match, no match (typo pass) and the longest query.
        for query in ["app", "qzxv", &"some ".repeat(100)] {
            let start = std::time::Instant::now();
            search(query, &apps, &Usage::default(), 0);
            assert!(start.elapsed().as_millis() < 30, "{:?}", start.elapsed());
        }
    }
}
