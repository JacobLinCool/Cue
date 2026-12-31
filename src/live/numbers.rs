//! The local model spells out what it hears. English numbers become digits, as
//! dates and amounts are hard to read in words. Anything unclear stays as it is.

fn unit(word: &str) -> Option<u64> {
    const WORDS: [&str; 10] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    WORDS.iter().position(|w| *w == word).map(|n| n as u64)
}

fn teen(word: &str) -> Option<u64> {
    const WORDS: [&str; 10] = [
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    WORDS.iter().position(|w| *w == word).map(|n| n as u64 + 10)
}

fn tens(word: &str) -> Option<u64> {
    const WORDS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    WORDS
        .iter()
        .position(|w| *w == word)
        .map(|n| n as u64 * 10 + 20)
}

/// "second" is missing on purpose: "twenty second" may be a length of time.
fn small_ordinal(word: &str) -> Option<u64> {
    const WORDS: [(&str, u64); 8] = [
        ("first", 1),
        ("third", 3),
        ("fourth", 4),
        ("fifth", 5),
        ("sixth", 6),
        ("seventh", 7),
        ("eighth", 8),
        ("ninth", 9),
    ];
    WORDS.iter().find(|w| w.0 == word).map(|w| w.1)
}

fn large_ordinal(word: &str) -> Option<u64> {
    match word {
        "twelfth" => Some(12),
        _ => match word.strip_suffix("ieth") {
            Some(stem) => tens(&format!("{stem}y")),
            None => word.strip_suffix("th").and_then(teen),
        },
    }
}

fn scale(word: &str) -> Option<u64> {
    match word {
        "thousand" => Some(1_000),
        "million" => Some(1_000_000),
        "billion" => Some(1_000_000_000),
        _ => None,
    }
}

fn is_number(word: &str) -> bool {
    unit(word).is_some()
        || teen(word).is_some()
        || tens(word).is_some()
        || scale(word).is_some()
        || small_ordinal(word).is_some()
        || large_ordinal(word).is_some()
        || matches!(word, "hundred" | "second")
}

fn zero(word: &str) -> bool {
    matches!(word, "oh" | "o" | "zero")
}

/// A number from the start of `words`, and how many words it takes.
type Read<T> = Option<(T, usize)>;

/// 1 to 99
fn below_hundred(words: &[&str]) -> Read<u64> {
    let first = words.first()?;
    if let Some(n) = unit(first).or_else(|| teen(first)) {
        return Some((n, 1));
    }
    let n = tens(first)?;
    match words.get(1).and_then(|w| unit(w)).filter(|&u| u > 0) {
        Some(u) => Some((n + u, 2)),
        None => Some((n, 1)),
    }
}

fn below_thousand(words: &[&str]) -> Read<u64> {
    let (n, used) = below_hundred(words)?;
    if n == 0 || words.get(used) != Some(&"hundred") {
        return Some((n, used));
    }
    let (n, used) = (n * 100, used + 1);
    Some(match rest(&words[used..], below_hundred) {
        Some((more, len)) => (n + more, used + len),
        None => (n, used),
    })
}

/// What follows "hundred" or "thousand", with or without "and". In "one hundred
/// and two hundred" the second number is one of its own.
fn rest(words: &[&str], read: fn(&[&str]) -> Read<u64>) -> Read<u64> {
    let and = usize::from(words.first() == Some(&"and"));
    let (n, len) = read(&words[and..])?;
    let next = words.get(and + len);
    let own = next.is_some_and(|w| *w == "hundred" || scale(w).is_some());
    (n > 0 && !own).then_some((n, and + len))
}

fn year(words: &[&str]) -> Read<String> {
    let century = match *words.first()? {
        w @ ("seventeen" | "eighteen" | "nineteen") => teen(w)?,
        "twenty" => 20,
        _ => return None,
    };
    let (n, len) = if words.get(1).is_some_and(|w| zero(w)) {
        (unit(words.get(2)?).filter(|&n| n > 0)?, 2)
    } else {
        below_hundred(&words[1..]).filter(|r| r.0 >= 10)?
    };
    let next = words.get(1 + len);
    if next.is_some_and(|w| *w == "hundred" || scale(w).is_some()) {
        return None;
    }
    Some((format!("{century}{n:02}"), 1 + len))
}

fn ordinal(words: &[&str]) -> Read<String> {
    let first = words.first()?;
    if let Some(n) = large_ordinal(first) {
        return Some((format!("{n}th"), 1));
    }
    let n = tens(first)? + small_ordinal(words.get(1)?)?;
    let end = match n % 10 {
        1 => "st",
        3 => "rd",
        _ => "th",
    };
    Some((format!("{n}{end}"), 2))
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    if n < 10_000 {
        return digits;
    }
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn cardinal(words: &[&str]) -> Read<String> {
    let (first, mut used) = below_thousand(words)?;
    // 3.5, 2.0
    if words.get(used) == Some(&"point") {
        let digits: String = words[used + 1..]
            .iter()
            .map_while(|w| if zero(w) { Some(0) } else { unit(w) })
            .map(|n| n.to_string())
            .collect();
        if !digits.is_empty() {
            used += 1 + digits.len();
            let mut text = format!("{first}.{digits}");
            if let Some(word) = words.get(used).filter(|w| scale(w).is_some()) {
                text = format!("{text} {word}");
                used += 1;
            }
            return Some((text, used));
        }
    }
    let (mut total, mut part, mut last) = (0, first, u64::MAX);
    while let Some(size) = words.get(used).and_then(|w| scale(w)) {
        if size >= last || part == 0 {
            break;
        }
        // "25 million" reads better than its zeros.
        let word = words[used];
        total += part * size;
        (part, last, used) = (0, size, used + 1);
        // The next group may have a scale of its own, but only a smaller one.
        let and = usize::from(words.get(used) == Some(&"and"));
        let next = below_thousand(&words[used + and..]).filter(|&(n, len)| {
            let scale = words.get(used + and + len).and_then(|w| scale(w));
            n > 0 && scale.is_none_or(|s| s < size)
        });
        match next {
            Some((n, len)) => (part, used) = (n, used + and + len),
            None if size >= 1_000_000 && total == first * size => {
                return Some((format!("{first} {word}"), used));
            }
            None => break,
        }
    }
    Some((grouped(total + part), used))
}

/// Digits for a run of number words, or nothing if it should stay as it is.
fn digits(words: &[&str]) -> Option<String> {
    // A phone number or a code.
    if words.len() >= 3 && words.iter().all(|w| unit(w).is_some() || zero(w)) {
        return Some(
            words
                .iter()
                .map(|w| unit(w).unwrap_or(0).to_string())
                .collect(),
        );
    }
    let (mut out, mut at) = (Vec::new(), 0);
    while at < words.len() {
        let left = &words[at..];
        let (text, used) = year(left)
            .or_else(|| ordinal(left))
            .or_else(|| cardinal(left))?;
        let percent = left.get(used) == Some(&"percent");
        // A single small number reads well as a word. Next to another number it
        // may be a time or a name, such as "eight thirty" or "seven eleven".
        if used == 1 && unit(left[0]).is_some() && !percent {
            return None;
        }
        out.push(if percent { text + "%" } else { text });
        at += used + usize::from(percent);
    }
    Some(out.join(" "))
}

pub(crate) fn to_digits(text: &str) -> String {
    // Words with their places in the text.
    let mut words: Vec<(usize, usize, String)> = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if c.is_ascii_alphanumeric() || c == '\'' {
            start.get_or_insert(i);
        } else if let Some(from) = start.take() {
            words.push((from, i, text[from..i].to_ascii_lowercase()));
        }
    }
    let joined =
        |i: usize| i + 1 < words.len() && matches!(&text[words[i].1..words[i + 1].0], " " | "-");
    let (mut out, mut copied, mut i) = (String::new(), 0, 0);
    while i < words.len() {
        if !is_number(&words[i].2) {
            i += 1;
            continue;
        }
        // Words such as "and" belong to a number only in the middle of it.
        let (first, mut last) = (i, i);
        let mut j = i;
        while joined(j) {
            j += 1;
            let word = words[j].2.as_str();
            if is_number(word) || zero(word) || word == "percent" {
                last = j;
            }
            if word == "percent"
                || !(is_number(word) || zero(word) || matches!(word, "and" | "point"))
            {
                break;
            }
        }
        let mut run: Vec<&str> = words[first..=last].iter().map(|w| w.2.as_str()).collect();
        i = last + 1;
        // "a hundred and fifty" is a number, "a hundred" is a way of speaking.
        if run[0] == "hundred" || scale(run[0]).is_some() {
            let one = first > 0 && joined(first - 1) && words[first - 1].2 == "a";
            run.insert(0, "one");
            if let Some(number) = digits(&run).filter(|_| one && run.len() > 2) {
                out.push_str(&text[copied..words[first - 1].0]);
                out.push_str(&number);
                copied = words[last].1;
            }
            continue;
        }
        // "and" may also join two numbers.
        let mut parts = vec![(first, last)];
        if digits(&run).is_none() && run.contains(&"and") {
            parts.clear();
            let mut from = first;
            for (k, _) in run.iter().enumerate().filter(|(_, w)| **w == "and") {
                parts.push((from, first + k - 1));
                from = first + k + 1;
            }
            parts.push((from, last));
        }
        for (a, b) in parts {
            if a > b {
                continue;
            }
            let run: Vec<&str> = words[a..=b].iter().map(|w| w.2.as_str()).collect();
            if let Some(number) = digits(&run) {
                out.push_str(&text[copied..words[a].0]);
                out.push_str(&number);
                copied = words[b].1;
            }
        }
    }
    out.push_str(&text[copied..]);
    out
}

#[test]
fn english_numbers_become_digits() {
    for (said, written) in [
        ("in eighteen eighty nine when", "in 1889 when"),
        ("since nineteen oh five", "since 1905"),
        ("Twenty twenty six, 我們", "2026, 我們"),
        ("two thousand and twenty six", "2026"),
        ("twenty five to thirty years", "25 to 30 years"),
        ("twenty-five", "25"),
        (
            "four hundred tigers and about thirty thousand deer",
            "400 tigers and about 30,000 deer",
        ),
        ("one hundred and twenty people", "120 people"),
        ("between one hundred and two hundred", "between 100 and 200"),
        ("ten and twenty", "10 and 20"),
        ("three million two hundred thousand", "3,200,000"),
        ("twenty five million", "25 million"),
        ("one point five billion", "1.5 billion"),
        ("成長 five percent 左右", "成長 5% 左右"),
        ("two point five percent of", "2.5% of"),
        ("version two point oh", "version 2.0"),
        (
            "the eleventh, twelfth and twenty first",
            "the 11th, 12th and 21st",
        ),
        ("the twentieth", "the 20th"),
        ("code one two three four", "code 1234"),
        ("fifteen hundred", "1500"),
        ("pay a hundred and fifty dollars", "pay 150 dollars"),
        ("a thousand two hundred", "1200"),
        ("a hundred percent", "100%"),
        ("我們有twenty five個", "我們有25個"),
    ] {
        assert_eq!(to_digits(said), written, "{said}");
    }
}

#[test]
fn unclear_numbers_stay_in_words() {
    for text in [
        "one of them",
        "one on one",
        "the first and second",
        "a hundred times",
        "a few hundred and fifty",
        "hundreds of thousands",
        "twenty second clip",
        "seven eleven",
        "at eight thirty",
        "two or three",
        "one and two",
        "a million reasons",
        "one third",
        "the point and",
        "someone often weighs",
        "oh no",
        "",
        "這個 API 很好。",
    ] {
        assert_eq!(to_digits(text), text);
    }
}

#[test]
fn any_order_of_number_words_is_safe() {
    let words = [
        "zero", "one", "ten", "twenty", "hundred", "thousand", "million", "billion", "point",
        "and", "percent", "oh", "first", "second", "twelfth",
    ];
    let mut n = 1_usize;
    for _ in 0..20_000 {
        let mut text = Vec::new();
        for _ in 0..7 {
            n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            text.push(words[(n >> 33) % words.len()]);
        }
        to_digits(&text.join(" "));
    }
}
