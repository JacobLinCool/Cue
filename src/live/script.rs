//! Some transcribers write Mandarin in one script whatever they are asked for.
//! The characters are converted to the script of the note. Words are left as
//! they were said, so 软件 becomes 軟件 and not 軟體.
use ferrous_opencc::{OpenCC, config::BuiltinConfig};
use std::sync::OnceLock;

fn convert(
    cell: &'static OnceLock<Option<OpenCC>>,
    config: BuiltinConfig,
    text: &str,
) -> Option<String> {
    let converter = cell.get_or_init(|| OpenCC::from_config(config).ok());
    converter.as_ref().map(|c| c.convert(text))
}

/// Simplified if that is the only Chinese asked for, otherwise Traditional.
pub(crate) fn localize(text: String, langs: &[String]) -> String {
    static TO_TRADITIONAL: OnceLock<Option<OpenCC>> = OnceLock::new();
    static TO_SIMPLIFIED: OnceLock<Option<OpenCC>> = OnceLock::new();
    let mut chinese = langs
        .iter()
        .map(|l| l.to_ascii_lowercase())
        .filter(|l| l.starts_with("zh") || l.starts_with("cmn"))
        .peekable();
    let simplified = chinese.peek().is_some()
        && chinese.all(|l| l.contains("cn") || l.contains("hans") || l.contains("sg"));
    // The converter takes 么 for a Traditional character and writes 什幺, but it
    // is the usual Simplified one, in 什么 and 怎么.
    let short: Option<Vec<_>> = text
        .split('么')
        .map(|part| convert(&TO_SIMPLIFIED, BuiltinConfig::Tw2s, part))
        .collect();
    let short = short.map(|parts| parts.join("么"));
    if simplified {
        return short.unwrap_or(text);
    }
    // Text that has Traditional characters already must not be converted twice.
    if short.is_some_and(|short| short != text) {
        return text;
    }
    convert(&TO_TRADITIONAL, BuiltinConfig::S2tw, &text).unwrap_or(text)
}

/// Remove the spaces that the local model puts after Chinese punctuation.
pub(crate) fn close_up(text: &str) -> String {
    let wide = |c: char| "，。？！、；：".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        let after = out.chars().next_back().is_some_and(wide);
        let before = chars.peek().is_some_and(|&c| wide(c));
        if c != ' ' || !(after || before) {
            out.push(c);
        }
    }
    out
}

#[test]
fn text_follows_the_script_of_the_note() {
    let to = |text: &str, langs: &[&str]| {
        localize(
            text.into(),
            &langs.iter().map(|&l| l.into()).collect::<Vec<_>>(),
        )
    };
    assert_eq!(to("这个 model 之后再说", &[]), "這個 model 之後再說");
    assert_eq!(to("头发", &["zh-TW", "en-US"]), "頭髮");
    assert_eq!(to("头发", &["zh-CN", "zh-TW"]), "頭髮");
    assert_eq!(to("头发", &["zh-CN", "en"]), "头发");
    assert_eq!(to("皇后說好", &["zh-TW"]), "皇后說好");
    assert_eq!(to("这个为什么会这样", &["zh-TW"]), "這個為什麼會這樣");
    assert_eq!(to("怎么了", &["zh-CN"]), "怎么了");
    assert_eq!(to("這是什麼", &["zh-CN"]), "这是什么");
    // The other way.
    assert_eq!(to("這個 model 著重頭髮", &["zh-CN"]), "这个 model 着重头发");
    assert_eq!(to("軟體", &["zh-Hans"]), "软体");
    // Words stay as they were said.
    for (said, written) in [
        ("软件", "軟件"),
        ("视频", "視頻"),
        ("鼠标", "鼠標"),
        ("内存", "內存"),
        ("网络", "網絡"),
    ] {
        assert_eq!(to(said, &["zh-TW"]), written);
        assert_eq!(to(written, &["zh-CN"]), said);
    }
}

#[test]
fn only_spaces_around_chinese_punctuation_are_removed() {
    assert_eq!(
        close_up(" 这个 API 很好， CP 值高 。 So good, right? "),
        "这个 API 很好，CP 值高。So good, right?"
    );
}
