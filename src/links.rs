//! Web links in plain-text notes. All offsets refer to the original UTF-8 text.
use markdown::{ParseOptions, mdast::Node, to_mdast};
use std::ops::Range;
use url::{Host, Url};

/// Detect links without rewriting the editable note or contacting the destination.
pub fn ranges(text: &str) -> Vec<Range<usize>> {
    let mut links = Vec::new();
    let mut consumed = 0;
    for (start, _) in text.match_indices(['h', 'H']) {
        if start < consumed
            || text[..start]
                .ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '/'))
        {
            continue;
        }
        let rest = &text[start..];
        let Some(scheme) = rest
            .get(..8)
            .filter(|s| s.eq_ignore_ascii_case("https://"))
            .or_else(|| rest.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")))
        else {
            continue;
        };

        let tail = &rest[scheme.len()..];
        let end = tail.find(terminator()).unwrap_or(tail.len());
        let body = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        consumed = start + scheme.len() + end;
        let range = start..start + scheme.len() + body.len();

        // The URL parser tolerates extra slashes and userinfo. Require an explicit,
        // unambiguous authority so the displayed host matches what will open.
        let authority = body.split(['/', '?', '#']).next().unwrap();
        if !authority.is_empty()
            && !authority.contains('@')
            && let Ok(url) = Url::parse(&text[range.clone()])
            && let Some(host) = url.host()
            && valid_host(host)
        {
            links.push(range);
        }
    }
    links
}

fn valid_host(host: Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain.trim_end_matches('.').split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }),
        Host::Ipv4(_) | Host::Ipv6(_) => true,
    }
}

// Keep parentheses in paths and square brackets in IPv6 addresses, but don't
// swallow a closing delimiter that belongs to the surrounding sentence.
fn terminator() -> impl FnMut(char) -> bool {
    let (mut parentheses, mut brackets) = (0, 0);
    move |ch| {
        match ch {
            '(' => parentheses += 1,
            ')' if parentheses > 0 => parentheses -= 1,
            '[' => brackets += 1,
            ']' if brackets > 0 => brackets -= 1,
            _ => {
                return ch.is_whitespace()
                    || ch.is_control()
                    || r#"<>\`"'()[]{}“”‘’（）「」『』【】《》〈〉，。！？：；、…"#.contains(ch);
            }
        }
        false
    }
}

/// Emit CommonMark autolinks only in ordinary prose. Copy source slices verbatim
/// so existing links, reference definitions, code, and formatting survive export.
pub fn markdown(text: &str) -> String {
    fn write(node: &Node, text: &str, out: &mut String, cursor: &mut usize) {
        match node {
            Node::Link(_) | Node::LinkReference(_) => {}
            Node::Text(t) => {
                let pos = t.position.as_ref().unwrap();
                let start = pos.start.offset;
                for link in ranges(&text[start..pos.end.offset]) {
                    out.push_str(&text[*cursor..start + link.start]);
                    out.push('<');
                    out.push_str(&text[start + link.start..start + link.end]);
                    out.push('>');
                    *cursor = start + link.end;
                }
            }
            _ => {
                if let Some(children) = node.children() {
                    for child in children {
                        write(child, text, out, cursor);
                    }
                }
            }
        }
    }

    let tree = to_mdast(text, &ParseOptions::default()).expect("CommonMark always parses");
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    write(&tree, text, &mut out, &mut cursor);
    out.push_str(&text[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_multiple_web_links_without_sentence_punctuation() {
        let text = "參考「HTTPS://例子.台灣/筆記」，見(http://example.org/a_(b(c))?x=1&y=2#part).\n[http://[::1]:8080/].";
        let urls: Vec<_> = ranges(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(
            urls,
            [
                "HTTPS://例子.台灣/筆記",
                "http://example.org/a_(b(c))?x=1&y=2#part",
                "http://[::1]:8080/",
            ]
        );
    }

    #[test]
    fn ignores_non_web_schemes_malformed_hosts_and_credentials() {
        let text = "javascript:alert(1) mailto:test@example.org file:///tmp ftp://example.org \
                    xhttps://example.org https:// https:///host https://?x https://.. \
                    http://a..b https://-bad.host https://example.org:99999 \
                    https://user:password@example.org https://good.example@evil.example/";
        assert!(ranges(text).is_empty());
        assert_eq!(markdown(text), text);
    }

    #[test]
    fn export_preserves_existing_markdown_and_is_idempotent() {
        let original = "[https://one.example](https://two.example/a_(b) \"參考\")\n\n\
                        <https://three.example> `http://code.example` ![圖](https://image.example)\n\n\
                        [https://label.example][ref]\n\n[ref]: https://ref.example";
        let text = format!(
            "{original}\n\n參考：https://example.org/中文?a=1&b=2。 **http://localhost:8000/**"
        );
        let expected = format!(
            "{original}\n\n參考：<https://example.org/中文?a=1&b=2>。 **<http://localhost:8000/>**"
        );
        assert_eq!(markdown(&text), expected);
        assert_eq!(markdown(&expected), expected);
    }
}
