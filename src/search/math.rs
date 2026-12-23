//! Sums, and conversions between number bases.

use super::MAX_QUERY;
use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Shown beside the value: `Hex`, `≈`, or nothing.
    pub label: String,
    /// Shown, and copied on Enter.
    pub value: String,
    /// Shown after the value, never copied.
    pub unit: String,
}

/// One deadline for every evaluation a query needs.
const DEADLINE: Duration = Duration::from_millis(100);
/// fend's parser backtracks: its time grows about threefold per bracket level and it cannot be
/// interrupted. With 256 characters, 4 levels finish in under 2 s (release), 5 take far longer.
const MAX_NESTING: i32 = 4;
/// fend recurses once or more per character; 256 of them overflow an 8 MB stack in debug builds.
const STACK: usize = 16 << 20;
/// Longest value shown or copied.
const MAX_VALUE: usize = 1000;

/// Label, the word fend converts to, and the prefix we add (fend leaves it off).
const BASES: [(&str, &str, &str); 4] =
    [("Decimal", "decimal", ""), ("Hex", "hex", "0x"), ("Binary", "binary", "0b"), ("Octal", "octal", "0o")];

/// Answers for a query. Empty unless it is a calculation, a conversion or a prefixed number.
pub fn answers(query: &str) -> Vec<Answer> {
    thread_local! {
        static STUCK: RefCell<Option<JoinHandle<()>>> = const { RefCell::new(None) };
    }
    let Some(query) = prepare(query) else {
        return Vec::new();
    };
    // Never more than one evaluation that outlived its deadline.
    if STUCK.with_borrow(|t| t.as_ref().is_some_and(|t| !t.is_finished())) {
        return Vec::new();
    }
    let (send, receive) = mpsc::channel();
    let spawned = thread::Builder::new().stack_size(STACK).spawn(move || {
        let _ = send.send(evaluate(&query));
    });
    let Ok(worker) = spawned else {
        return Vec::new();
    };
    match receive.recv_timeout(DEADLINE + Duration::from_millis(20)) {
        Ok(answers) => answers,
        Err(_) => {
            STUCK.set(Some(worker));
            Vec::new()
        }
    }
}

/// The query as fend should read it, or `None` if it must not be evaluated.
fn prepare(query: &str) -> Option<String> {
    // `<<` can abort the process on allocation; lambdas make the parser exponential.
    if query.chars().count() > MAX_QUERY || query.contains("<<") || query.contains(['\\', 'λ']) {
        return None;
    }
    let mut depth = 0;
    for c in query.chars() {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        if depth > MAX_NESTING {
            return None;
        }
    }
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            let keyword = matches!(lower.as_str(), "to" | "in" | "as" | "of")
                || BASES.iter().any(|b| b.1 == lower)
                || has_prefix(&lower);
            if keyword {
                lower
            } else {
                word.to_string()
            }
        })
        .collect();
    let query = words.join(" ");
    is_calculation(&query).then_some(query)
}

fn has_prefix(number: &str) -> bool {
    let number = number.strip_prefix('-').unwrap_or(number);
    ["0x", "0b", "0o"].iter().any(|p| number.starts_with(p))
}

fn is_single_number(query: &str) -> bool {
    let digits = query.strip_prefix('-').unwrap_or(query);
    digits.chars().all(|c| c.is_ascii_alphanumeric())
}

fn is_calculation(query: &str) -> bool {
    if !query.contains(|c: char| c.is_ascii_digit()) {
        return false;
    }
    if is_single_number(query) {
        return has_prefix(query);
    }
    let unsigned = query.strip_prefix('-').unwrap_or(query);
    let call = unsigned.as_bytes().windows(2).any(|w| w[0].is_ascii_alphabetic() && w[1] == b'(');
    let word = unsigned.split(' ').any(|w| matches!(w, "to" | "in" | "as" | "of" | "mod" | "xor"));
    call || word || unsigned.contains(['+', '-', '*', '/', '^', '%', '!', '&', '|', '×', '÷'])
}

struct Deadline(Instant);

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// fend's result for one line, split into (approximate, value, unit). `None` unless it is a
/// number on one line.
fn run(input: &str, prefix: &str, deadline: &Deadline) -> Option<(bool, String, String)> {
    let mut context = fend_core::Context::new();
    let result = fend_core::evaluate_with_interrupt(input, &mut context, deadline).ok()?;
    let text = result.get_main_result();
    let (approximate, text) = match text.strip_prefix("approx. ") {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (value, unit) = text.split_once(' ').unwrap_or((text, ""));
    let (sign, digits) = match value.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", value),
    };
    let prefix = if digits.starts_with(prefix) { "" } else { prefix };
    let value = format!("{sign}{prefix}{digits}");
    let number = value.starts_with(|c: char| c == '-' || c.is_ascii_digit());
    (number && text.len() <= MAX_VALUE && !text.contains('\n'))
        .then(|| (approximate, value, unit.to_string()))
}

fn evaluate(query: &str) -> Vec<Answer> {
    let deadline = Deadline(Instant::now() + DEADLINE);
    let answer = |label: &str, value, unit| Answer { label: label.to_string(), value, unit };

    let words: Vec<&str> = query.split(' ').collect();
    let target = match words[..] {
        [.., "to" | "in" | "as", last] => {
            BASES.iter().find(|b| b.1 == last || (b.1 == "hex" && last == "hexadecimal"))
        }
        _ => None,
    };
    let prefix = target.map_or("", |b| b.2);
    let Some((approximate, value, unit)) = run(query, prefix, &deadline) else {
        return Vec::new();
    };
    let label = match target {
        _ if approximate => "≈",
        Some(base) => base.0,
        None => "",
    };

    // A sum or a number written with a base prefix is shown in the other bases too.
    let converts = words.iter().any(|w| matches!(*w, "to" | "in" | "as"));
    let prefixed = query.split(|c: char| !c.is_ascii_alphanumeric()).any(has_prefix);
    // Fractions stay as fend wrote them.
    if prefixed && !converts && !approximate && unit.is_empty() && !value.contains('.') {
        let single = is_single_number(query);
        let written = query.trim_start_matches('-');
        return BASES
            .iter()
            .filter(|b| !(single && !b.2.is_empty() && written.starts_with(b.2)))
            .filter_map(|b| {
                let (approximate, value, unit) = run(&format!("{value} to {}", b.1), b.2, &deadline)?;
                (!approximate).then(|| answer(b.0, value, unit))
            })
            .collect();
    }
    vec![answer(label, value, unit)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(query: &str) -> Vec<(String, String, String)> {
        answers(query).into_iter().map(|a| (a.label, a.value, a.unit)).collect()
    }

    fn check(query: &str, want: &[(&str, &str, &str)]) {
        let want: Vec<_> =
            want.iter().map(|(l, v, u)| (l.to_string(), v.to_string(), u.to_string())).collect();
        assert_eq!(got(query), want, "{query}");
    }

    #[test]
    fn sums_and_conversions() {
        check("12*7+3", &[("", "87", "")]);
        check("15% of 200", &[("", "30", "")]);
        check("255 to hex", &[("Hex", "0xff", "")]);
        check("0xff to binary", &[("Binary", "0b11111111", "")]);
        check("0b1010 to decimal", &[("Decimal", "10", "")]);
        check("-255 to hex", &[("Hex", "-0xff", "")]);
        check(
            "0xff + 0b1",
            &[
                ("Decimal", "256", ""),
                ("Hex", "0x100", ""),
                ("Binary", "0b100000000", ""),
                ("Octal", "0o400", ""),
            ],
        );
        check("0xff", &[("Decimal", "255", ""), ("Binary", "0b11111111", ""), ("Octal", "0o377", "")]);
        check("1/3", &[("≈", "0.3333333333", "")]);
        check("5 km to miles", &[("≈", "3.1068559612", "miles")]);
        check("0.1+0.2", &[("", "0.3", "")]);
    }

    #[test]
    fn not_a_calculation() {
        for q in ["12*", "7zip", "2048", "-2048", "e", "pi", "firefox", "802.11", "", "5 usd to eur"] {
            check(q, &[]);
        }
    }

    #[test]
    fn every_base_converts_to_every_other() {
        let bases = [
            ("decimal", "Decimal", ""),
            ("hex", "Hex", "0x"),
            ("binary", "Binary", "0b"),
            ("octal", "Octal", "0o"),
        ];
        for n in [0u128, 1, 255, 4096, 1 << 64] {
            let written = [format!("{n}"), format!("0x{n:x}"), format!("0b{n:b}"), format!("0o{n:o}")];
            for from in &written {
                for ((word, label, _), want) in bases.iter().zip(&written) {
                    check(&format!("{from} to {word}"), &[(label, want, "")]);
                }
            }
        }
    }

    #[test]
    fn upper_case_and_spaces() {
        check("0XFF TO BINARY", &[("Binary", "0b11111111", "")]);
        check("0XFF to Binary", &[("Binary", "0b11111111", "")]);
        check("  255   to   hex ", &[("Hex", "0xff", "")]);
    }

    #[test]
    fn slow_input_stops() {
        // The last three are exponential in fend's parser or never check for interrupts.
        let backtracking = format!("{}{}", "2(2+".repeat(4), "2+".repeat(120));
        for q in ["9^9^9^9", "10^10^10", &backtracking, "1 << 10000000000", "1 << 1000000000000000"] {
            let start = Instant::now();
            check(q, &[]);
            assert!(start.elapsed() < Duration::from_millis(400), "{q}");
        }
    }

    #[test]
    fn deep_nesting_is_safe() {
        let inputs = [
            "(".repeat(256),
            format!("{}1", "(".repeat(255)),
            format!("{}1", "2(2+".repeat(60)),
            format!("{}1", "2\\x.".repeat(60)),
            format!("{}1", "2λx.".repeat(60)),
            // As long as a query gets, and allowed: they need a big stack.
            format!("{}1", "-".repeat(255)),
            format!("{}1", "1^".repeat(127)),
            format!("{}1", "1+".repeat(127)),
        ];
        std::thread::spawn(move || {
            for q in &inputs {
                answers(q);
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn huge_results_are_dropped() {
        check("2^20000 + 0", &[]);
    }
}
