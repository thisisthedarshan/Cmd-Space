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
pub fn search(_query: &str, _apps: &[App], _usage: &Usage, _now: u64) -> Vec<Hit> {
    Vec::new()
}
