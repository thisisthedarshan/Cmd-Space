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
/// shortcut: deeper brackets get no answer, raise it when fend's parser can be interrupted.
const MAX_NESTING: u32 = 4;
/// fend recurses once or more per character; 256 of them overflow an 8 MB stack in debug builds.
const STACK: usize = 16 << 20;
/// Longest value shown or copied.
const MAX_VALUE: usize = 1000;

/// Everything a query may contain besides ASCII letters and digits. An allow list, because fend
/// has features that ignore the interrupt or abort the process: lambdas (`x:`, `=>`, `\`), dates
/// (`@`), left shift (`<<`), and quoted strings, which would also hide brackets from our count.
const SYMBOLS: &str = " +-*/^%!&|().,>×÷−°µπ²³";
/// The words that ask fend for a conversion.
const CONVERT: [&str; 3] = ["to", "in", "as"];
/// Label, the word fend converts to, and the prefix we add (fend leaves it off).
const BASES: [(&str, &str, &str); 4] =
    [("Decimal", "decimal", ""), ("Hex", "hex", "0x"), ("Binary", "binary", "0b"), ("Octal", "octal", "0o")];

thread_local! {
    static STUCK: RefCell<Option<JoinHandle<()>>> = const { RefCell::new(None) };
}

/// Answers for a query. Empty unless it is a calculation, a conversion or a prefixed number.
pub fn answers(query: &str) -> Vec<Answer> {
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
    let allowed = |c: char| c.is_ascii_alphanumeric() || c.is_whitespace() || SYMBOLS.contains(c);
    if query.chars().count() > MAX_QUERY || !query.chars().all(allowed) {
        return None;
    }
    let mut depth = 0u32;
    for c in query.chars() {
        match c {
            '(' => depth += 1,
            // fend adds the missing `(` itself, so a stray `)` still nests.
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if depth > MAX_NESTING {
            return None;
        }
    }
    let mut words: Vec<String> = Vec::new();
    // Brackets round a whole conversion change nothing; without them the base gets its prefix.
    let text = query.trim();
    let text = text
        .strip_prefix('(')
        .and_then(|t| t.strip_suffix(')'))
        .filter(|t| !t.contains(['(', ')']) && base_words(t) > 0)
        .unwrap_or(text);
    for word in text.replace('−', "-").split_whitespace() {
        let lower = word.to_ascii_lowercase();
        let converting = words.last().is_some_and(|w| CONVERT.contains(&w.as_str()));
        let base = full_name(&lower);
        words.push(if converting && BASES.iter().any(|b| b.1 == base) {
            base.to_string()
        } else if CONVERT.contains(&lower.as_str()) || lower == "of" {
            lower
        } else {
            lower_prefixes(word)
        });
    }
    let query = words.join(" ");
    // Anywhere else, fend converts part of the sum and we would copy digits without a prefix.
    let last = usize::from(target(&query).is_some());
    (base_words(&query) == last && !rolls_dice(&query) && is_calculation(&query)).then_some(query)
}

/// The other ways to write a base, as fend's name for it.
fn full_name(word: &str) -> &str {
    match word {
        "bin" => "binary",
        "oct" => "octal",
        "dec" => "decimal",
        "hexadecimal" => "hex",
        other => other,
    }
}

/// How often a base is named.
fn base_words(query: &str) -> usize {
    query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| {
            let word = word.to_ascii_lowercase();
            BASES.iter().any(|b| b.1 == full_name(&word))
        })
        .count()
}

/// The base a query ends by asking for.
fn target(query: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let mut words = query.rsplit(' ');
    let last = words.next()?;
    let convert = words.next()?;
    BASES.iter().find(|b| b.1 == last && CONVERT.contains(&convert))
}

/// `0XFF` to `0xFF`: fend only reads lower-case prefixes.
fn lower_prefixes(word: &str) -> String {
    let mut before = [' ', ' '];
    word.chars()
        .map(|c| {
            // `1.0B` is a byte count, not a prefix.
            let prefix =
                before[1] == '0' && !(before[0].is_ascii_alphanumeric() || matches!(before[0], '.' | ','));
            before = [before[1], c];
            if prefix && matches!(c, 'X' | 'B' | 'O') {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

/// Dice (`2d6`, `d6`) ignore the interrupt. In a hex number `d` is only a digit.
fn rolls_dice(query: &str) -> bool {
    query
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.starts_with("0x"))
        .any(|word| word.as_bytes().windows(2).any(|w| w[0] == b'd' && w[1].is_ascii_digit()))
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
    // `sqrt(`, `log2(`: a name before the bracket.
    let call = unsigned.match_indices('(').any(|(i, _)| {
        unsigned[..i].bytes().rev().take_while(u8::is_ascii_alphanumeric).any(|b| b.is_ascii_alphabetic())
    });
    let word = unsigned.split(' ').any(|w| {
        CONVERT.contains(&w) || matches!(w, "of" | "mod" | "xor" | "and" | "or" | "choose" | "permute")
    });
    call || word || unsigned.contains(['+', '-', '*', '/', '^', '%', '!', '&', '|', '>', '×', '÷'])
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
    // `3 + 6i`, `3 1/2`, `5 feet 10 inches`: copying the value alone would copy a wrong number.
    let partial =
        unit.split(' ').any(|w| w.starts_with(|c: char| c == '+' || c == '-' || c.is_ascii_digit()));
    (number && !partial && text.len() <= MAX_VALUE && !text.contains('\n'))
        .then(|| (approximate, value, unit.to_string()))
}

/// Splits a trailing `+ N%` or `- N%` off a query: (what comes before, sign, N).
fn split_percentage(query: &str) -> Option<(&str, char, &str)> {
    let rest = query.strip_suffix('%')?.trim_end();
    let head = rest.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ',');
    let number = &rest[head.len()..];
    let head = head.trim_end();
    let sign = head.chars().last().filter(|c| matches!(c, '+' | '-'))?;
    let amount = &head[..head.len() - 1];
    // `2e-5` is one number; in `0x1e+1` the `e` is a hex digit.
    let exponent = amount.strip_suffix(['e', 'E']).is_some_and(|a| {
        let digits = a.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '.');
        let mantissa = &a[digits.len()..];
        !mantissa.is_empty() && mantissa.chars().all(|c| c.is_ascii_digit() || c == '.')
    });
    let amount = amount.trim_end();
    let open = amount.matches('(').count() != amount.matches(')').count();
    let valid = !number.is_empty() && number.matches('.').count() <= 1 && !exponent && !open;
    valid.then_some((amount, sign, number))
}

/// `200 - 15%` as a desktop calculator reads it: 15% of what comes before, left to right. fend
/// would subtract 0.15. `None` unless the query ends this way after a complete expression.
fn percentage(query: &str, deadline: &Deadline) -> Option<String> {
    let mut start = query;
    let mut steps = Vec::new();
    // Each step shortens `start`, so the query length bounds them.
    while let Some((amount, sign, number)) = split_percentage(start) {
        steps.push(format!("; amount = amount {sign} amount * {number} / 100"));
        start = amount;
    }
    if steps.is_empty() {
        return None;
    }
    // Complete on its own, and not itself a percentage.
    let (_, value, unit) = run(start, "", deadline)?;
    if value.ends_with('%') || unit.contains('%') {
        return None;
    }
    steps.reverse();
    // A variable, not brackets: they would add a level of nesting.
    Some(format!("amount = {start}{}; amount", steps.concat()))
}

fn evaluate(query: &str) -> Vec<Answer> {
    let deadline = Deadline(Instant::now() + DEADLINE);
    let answer = |label: &str, value, unit| Answer { label: label.to_string(), value, unit };

    let words: Vec<&str> = query.split(' ').collect();
    let target = target(query);
    let prefix = target.map_or("", |b| b.2);
    let rewritten = percentage(query, &deadline);
    let input = rewritten.as_deref().unwrap_or(query);
    let Some((approximate, value, unit)) = run(input, prefix, &deadline) else {
        return Vec::new();
    };
    let label = match target {
        _ if approximate => "≈",
        Some(base) => base.0,
        None => "",
    };

    // A sum or a number written with a base prefix is shown in the other bases too.
    let converts = words.iter().any(|w| CONVERT.contains(w));
    // `5 in 1` answers 5: nothing was converted.
    let number = |text: &str| text.replace(',', "").parse::<f64>().ok();
    let echo = words.len() == 3
        && unit.is_empty()
        && (words[0] == value || number(words[0]).is_some_and(|n| number(&value) == Some(n)));
    if converts && target.is_none() && echo {
        return Vec::new();
    }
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
        let backtracking = format!("{}{}", "2(2+".repeat(4), "2+".repeat(120));
        for q in ["9^9^9^9", "10^10^10"] {
            let start = Instant::now();
            check_no_worker_left(q);
            assert!(start.elapsed() < Duration::from_millis(400), "{q}");
        }
        // Allowed, and may outlive its deadline: only the caller's wait is bounded. Last, because
        // the worker left behind holds back this thread's later queries.
        let start = Instant::now();
        check(&backtracking, &[]);
        assert!(start.elapsed() < Duration::from_millis(400));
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

    /// A worker that outlived its deadline is still burning a core, however fast `answers` returned.
    fn check_no_worker_left(query: &str) {
        check(query, &[]);
        let running = STUCK.with_borrow(|t| t.as_ref().is_some_and(|t| !t.is_finished()));
        assert!(!running, "worker still running: {query}");
    }

    #[test]
    fn input_that_cannot_be_stopped_is_never_evaluated() {
        for q in [
            // Functions: fend also writes them `x: ...` and `x => ...`.
            "(x: sqrt(x x))(x: sqrt(x x))+1",
            "(x => sqrt(x x))(x => sqrt(x x))+1",
            "f = (x: x x); f f + 1",
            // Dice and dates ignore the interrupt.
            "2d1000+1",
            "2d9999+1",
            "d9999+d9999",
            "0o7d7777+1",
            "0b1d1111111111+1",
            "0xff+2d9999",
            "1,000d9999+1",
            "@2020-01-01 + 100000000000000 days",
            // Extra `)` hide the depth, and fend adds the missing `(` itself.
            "1))))))))))))+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+1",
            // So do brackets inside strings.
            "\"))))))))))))\"+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+2(2+1",
            "(')' (')' (')' (')' (')' (')' 2(2+2(2+1",
            "1 << 10000000000",
        ] {
            assert_eq!(prepare(q), None, "{q}");
            check_no_worker_left(q);
        }
    }

    #[test]
    fn dice_look_alikes_stop() {
        // Dates need the current time, which fend is never given.
        check_no_worker_left("today + 100000000000000 days");
        for q in ["2d(9999999) + 1", "d 9999999 + 1", "fib(99999999999)", "1 >> 99999999999"] {
            answers(q);
            let running = STUCK.with_borrow(|t| t.as_ref().is_some_and(|t| !t.is_finished()));
            assert!(!running, "worker still running: {q}");
        }
    }

    #[test]
    fn digits_before_a_bracket_still_make_a_call() {
        check("log2(8)", &[("≈", "3", "")]);
        check("log10(1000)", &[("≈", "3", "")]);
    }

    #[test]
    fn a_number_that_is_only_part_of_the_result_is_not_offered() {
        for q in ["(1+2i)*3", "sqrt(-4)", "7/2 to mixed_fraction", "180 cm to feet and inches"] {
            check(q, &[]);
        }
    }

    #[test]
    fn base_names_and_prefixes_in_any_case() {
        for (word, label, value) in [
            ("bin", "Binary", "0b11111111"),
            ("OCT", "Octal", "0o377"),
            ("Dec", "Decimal", "255"),
            ("HexaDecimal", "Hex", "0xff"),
        ] {
            check(&format!("255 to {word}"), &[(label, value, "")]);
        }
        check("255 IN HEX", &[("Hex", "0xff", "")]);
        for q in ["1+0XFF", "(0XFF)+1"] {
            assert_eq!(got(q)[0], ("Decimal".into(), "256".into(), String::new()), "{q}");
        }
    }

    #[test]
    fn percentages_of_an_amount() {
        check("100 + 10%", &[("", "110", "")]);
        check("200 - 15%", &[("", "170", "")]);
        check("2*50 + 10%", &[("", "110", "")]);
        check("(20+30) - 10%", &[("", "45", "")]);
        check("10% of 50 + 10%", &[("", "5.5", "")]);
        check("100 km + 10%", &[("", "110", "km")]);
        check("100+10 %", &[("", "110", "")]);
        check("10% of 50", &[("", "5", "")]);
        // As fend gives them.
        for q in [
            "10%",
            "5% + 3%",
            "(100 + 10%",
            "2e-5%",
            "2 * -10%",
            "(100 + 10%)",
            "50% + 10% + 10%",
            "100 + 1.5.5%",
        ] {
            let deadline = Deadline(Instant::now() + Duration::from_secs(5));
            let plain = run(q, "", &deadline).map(|r| (r.1, r.2));
            let ours = got(q).into_iter().next().map(|r| (r.1, r.2));
            assert_eq!(ours, plain, "{q}");
        }
    }

    #[test]
    fn calculation_words_and_the_unicode_minus() {
        check("5 choose 2", &[("", "10", "")]);
        check("5 permute 2", &[("", "20", "")]);
        check("12 and 10", &[("", "8", "")]);
        check("12 or 3", &[("", "15", "")]);
        check("12−4", &[("", "8", "")]);
        check("−255 to hex", &[("Hex", "-0xff", "")]);
        check("1000 >> 2", &[("", "250", "")]);
    }

    #[test]
    fn app_names_give_nothing() {
        for q in [
            "7-zip",
            "mp3 to wav",
            "0 A.D.",
            "c++",
            "g++-12",
            "x-plane 12",
            "notepad++",
            "notepad++ 8",
            "Half-Life 2",
            "Half-Life 2: Episode 1",
            "C-3PO",
            "5 in 1",
            "2.0 in 1",
            "007 in 1",
            "1,000 in 1",
            "2 in 1",
            "1 to 1",
            "5'10\"",
        ] {
            check(q, &[]);
        }
    }

    #[test]
    fn bytes_after_a_decimal_stay_bytes() {
        check("1.0B to bits", &[("", "8", "bits")]);
        check("10.0B to bits", &[("", "80", "bits")]);
        check("5.0B * 3", &[("", "15", "B")]);
    }

    #[test]
    fn chained_percentages() {
        check("100 + 10% + 10%", &[("", "121", "")]);
        check("100 - 10% - 10%", &[("", "81", "")]);
        check("100 + 5% - 5%", &[("", "99.75", "")]);
        let longest = format!("100{}", " + 0%".repeat(50));
        check(&longest, &[("", "100", "")]);
    }

    #[test]
    fn hex_ending_in_e_is_not_an_exponent() {
        assert_eq!(got("0x1e+10%"), got("0x1e + 10%"));
        assert_eq!(got("0x1e+10%")[0].1, "33");
    }

    #[test]
    fn a_base_conversion_must_come_last() {
        for q in ["5 to binary + 1", "16 to hex + 1", "5 to BIN+1", "(5 to binary) + 1", "hex 5 + 1 to hex"] {
            check(q, &[]);
        }
        check("(5 to binary)", &[("Binary", "0b101", "")]);
        check("( 16 to HEX )", &[("Hex", "0x10", "")]);
    }

    #[test]
    fn superscripts() {
        check("2² + 1", &[("", "5", "")]);
        check("2³ + 1", &[("", "9", "")]);
    }

    #[test]
    fn a_conversion_of_a_sum_is_not_an_echo() {
        check("1/4 to %", &[("", "25%", "")]);
        check("1/4 in %", &[("", "25%", "")]);
        check("6/4 as fraction", &[("", "3/2", "")]);
        check("0xff+1 to fraction", &[("", "0x100", "")]);
    }

    #[test]
    fn huge_results_are_dropped() {
        check("2^20000 + 0", &[]);
    }
}
