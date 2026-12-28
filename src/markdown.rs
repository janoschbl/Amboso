//! Forgejo's additions to Markdown, rewritten into plain links before rendering.

/// Turns `#12`, `owner/repo#12`, `@name` and site-relative links into full links. Code stays as it is.
pub fn prepare(source: &str, base: &str, repo: &str) -> String {
    let mut out = String::with_capacity(source.len() + 64);
    let mut fence: Option<(char, usize)> = None;
    // Not `lines()`: it would drop the difference between a missing and a present last newline.
    for line in source.replace("\r\n", "\n").split_inclusive('\n') {
        let trimmed = line.trim_start_matches([' ', '>']);
        let mark = trimmed.chars().next().filter(|mark| matches!(mark, '`' | '~'));
        let run = mark.map_or(0, |mark| trimmed.chars().take_while(|c| *c == mark).count());
        match fence {
            Some((open, length)) => {
                if mark == Some(open) && run >= length && trimmed[run..].trim().is_empty() {
                    fence = None;
                }
                out.push_str(line);
            }
            None if run >= 3 => {
                fence = mark.map(|mark| (mark, run));
                out.push_str(line);
            }
            None if line.starts_with("    ") || line.starts_with('\t') => out.push_str(line),
            None => inline(line, base, repo, &mut out, false),
        }
    }
    out
}

/// Whether `source` names `login` outside of code. Forgejo ignores case in names.
pub fn mentions(source: &str, login: &str) -> bool {
    // A base no text contains, so that only what `prepare` made counts.
    !login.is_empty()
        && source.contains('@')
        && prepare(source, "\u{1}", "")
            .to_lowercase()
            .contains(&format!("[@{0}](\u{1}/{0})", login.to_lowercase()))
}

/// Where `login` is named in rendered text. For marking it, `mentions` decides whether it counts.
pub fn mention_ranges(text: &str, login: &str) -> Vec<std::ops::Range<usize>> {
    let name = format!("@{login}");
    text.match_indices('@')
        .filter(|(at, _)| {
            let end = at + name.len();
            let before = text[..*at].chars().next_back();
            text.get(*at..end).is_some_and(|found| found.eq_ignore_ascii_case(&name))
                && name_prefix(&text[at + 1..]).len() == login.len()
                && !before.is_some_and(|c| c.is_alphanumeric())
        })
        .map(|(at, _)| at..at + name.len())
        .collect()
}

// GPUI dispatches clicks for linked images. Keep the image itself intact, including
// the dimensions Forgejo authors use for side-by-side screenshots.
pub const IMAGE_LINK: &str = "amboso-image:";

pub fn image_name(name: &str) -> bool {
    let path = name.split(['?', '#']).next().unwrap_or_default();
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "avif"
        )
    })
}

fn image_url(target: &str, base: &str) -> Option<String> {
    let url = if target.starts_with('/') && !target.starts_with("//") {
        format!("{base}{target}")
    } else {
        target.to_owned()
    };
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

fn inline(line: &str, base: &str, repo: &str, out: &mut String, linked: bool) {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at < line.len() {
        let rest = &line[at..];
        let before = line[..at].chars().next_back();
        let boundary = before.is_none_or(|c| {
            c.is_whitespace() || matches!(c, '(' | '[' | ',' | ';' | ':' | '"' | '\'' | '*' | '_')
        });
        match bytes[at] {
            b'\\' if rest.len() > 1 => {
                let end = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&rest[..end]);
                at += end;
                continue;
            }
            b'`' => {
                let run = rest.bytes().take_while(|b| *b == b'`').count();
                let end = closing_ticks(&rest[run..], run).map_or(run, |end| run + end);
                out.push_str(&rest[..end]);
                at += end;
                continue;
            }
            b'<' => {
                // An autolink or an HTML tag.
                if let Some(end) = rest.find('>') {
                    let tag = &rest[..=end];
                    static SRC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                        regex::Regex::new(r#"(?i)\ssrc\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s>]+))"#).unwrap()
                    });
                    if tag.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("<img"))
                        && let Some(attrs) = SRC.captures(tag)
                        && let Some(src) = attrs.iter().skip(1).flatten().next()
                        && let Some(url) = image_url(src.as_str(), base)
                    {
                        if !linked {
                            out.push('[');
                        }
                        out.push_str(&tag[..src.start()]);
                        out.push_str(&url);
                        out.push_str(&tag[src.end()..]);
                        if !linked {
                            out.push_str(&format!("](<{IMAGE_LINK}{url}>)"));
                        }
                    } else {
                        out.push_str(tag);
                    }
                    at += end + 1;
                    continue;
                }
            }
            b'!' if !linked && rest.starts_with("![") => {
                if let Some((label, target, end)) = link(&rest[1..])
                    && let Some(path) = target.split_whitespace().next()
                    && let Some(url) = image_url(path.trim_matches(['<', '>']), base)
                {
                    out.push_str(&format!(
                        "[![{label}]({})](<{IMAGE_LINK}{url}>)",
                        target.replacen(path, &url, 1)
                    ));
                    at += end + 1;
                    continue;
                }
            }
            b'[' => {
                if let Some((label, target, end)) = link(rest) {
                    // A picture inside a link needs its own address fixed as well.
                    out.push('[');
                    if label.contains("](") {
                        inline(label, base, repo, out, true)
                    } else {
                        out.push_str(label)
                    }
                    out.push_str("](");
                    if target.starts_with('/') && !target.starts_with("//") {
                        out.push_str(base);
                    }
                    out.push_str(target);
                    out.push(')');
                    at += end;
                    continue;
                }
            }
            b'h' if boundary && (rest.starts_with("https://") || rest.starts_with("http://")) => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                out.push_str(&rest[..end]);
                at += end;
                continue;
            }
            b'#' if boundary => {
                if let Some(number) = number_after_hash(rest) {
                    out.push_str(&format!("[#{number}]({base}/{repo}/issues/{number})"));
                    at += 1 + number.len();
                    continue;
                }
            }
            b'@' if boundary => {
                let name = name_prefix(&rest[1..]);
                if !name.is_empty() {
                    out.push_str(&format!("[@{name}]({base}/{name})"));
                    at += 1 + name.len();
                    continue;
                }
            }
            byte if boundary && byte.is_ascii_alphanumeric() => {
                let owner = name_prefix(rest);
                let name = rest[owner.len()..].strip_prefix('/').map_or("", name_prefix);
                let end = owner.len() + 1 + name.len();
                if !name.is_empty()
                    && let Some(number) = number_after_hash(&rest[end..])
                {
                    out.push_str(&format!(
                        "[{owner}/{name}#{number}]({base}/{owner}/{name}/issues/{number})"
                    ));
                    at += end + 1 + number.len();
                    continue;
                }
            }
            _ => {}
        }
        let length = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..length]);
        at += length;
    }
}

fn closing_ticks(text: &str, run: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(start) = text[at..].find('`') {
        let start = at + start;
        let length = text[start..].bytes().take_while(|b| *b == b'`').count();
        if length == run {
            return Some(start + length);
        }
        at = start + length;
    }
    None
}

/// `[label](target)` at the start of `text`: label, target with title, and the total length.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let mut depth = 0;
    let close = text.char_indices().find_map(|(index, c)| {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(index)
    })?;
    let target = text[close + 1..].strip_prefix('(')?;
    let mut depth = 1;
    let end = target.char_indices().find_map(|(index, c)| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(index)
    })?;
    Some((&text[1..close], &target[..end], close + 2 + end + 1))
}

fn name_prefix(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(text.len());
    text[..end].trim_end_matches(['.', '-', '_'])
}

fn number_after_hash(text: &str) -> Option<&str> {
    let digits = text.strip_prefix('#')?;
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let after = digits[end..].chars().next();
    (end > 0 && end < 10 && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')).then(|| &digits[..end])
}

#[cfg(test)]
mod tests {
    use super::{mention_ranges, mentions, prepare};

    fn run(source: &str) -> String {
        prepare(source, "https://g", "o/r")
    }

    #[test]
    fn references_and_mentions() {
        for (source, expected) in [
            ("siehe #12.", "siehe [#12](https://g/o/r/issues/12)."),
            ("#1", "[#1](https://g/o/r/issues/1)"),
            ("a/b#3 ok", "[a/b#3](https://g/a/b/issues/3) ok"),
            ("(@ada, @m.fox.)", "([@ada](https://g/ada), [@m.fox](https://g/m.fox).)"),
            ("**@ada**", "**[@ada](https://g/ada)**"),
            (
                "![x](/attachments/1)",
                "[![x](https://g/attachments/1)](<amboso-image:https://g/attachments/1>)",
            ),
            ("[![x](/a)](/b)", "[![x](https://g/a)](https://g/b)"),
            ("[a](https://x/y(z)) #2", "[a](https://x/y(z)) [#2](https://g/o/r/issues/2)"),
        ] {
            assert_eq!(run(source), expected, "{source}");
        }
    }

    #[test]
    fn html_screenshots_in_a_pull_request_table() {
        let tag = r#"<img src="https://g/attachments/a" alt="Startseite vorher" width="300">"#;
        assert_eq!(
            run(&format!("| {tag} |")),
            format!("| [{tag}](<amboso-image:https://g/attachments/a>) |")
        );
        assert_eq!(run(&format!("`{tag}`")), format!("`{tag}`"));
        assert_eq!(
            run("<img src='/attachments/a'>"),
            "[<img src='https://g/attachments/a'>](<amboso-image:https://g/attachments/a>)"
        );
    }

    #[test]
    fn who_is_mentioned() {
        for text in ["@m.fox", "hey @M.Fox, ok?", "(@m.fox.)", "**@m.fox**", "> @m.fox", "- @m.fox\n"] {
            assert!(mentions(text, "m.fox"), "{text}");
        }
        for text in
            ["m.fox", "`@m.fox`", "```\n@m.fox\n```", "x@m.fox", "@m.fox2", "@m", "[/m.fox](/m.fox)", ""]
        {
            assert!(!mentions(text, "m.fox"), "{text}");
        }
        assert!(!mentions("@", ""));
        assert_eq!(mention_ranges("ä @m.fox, @M.FOX. x@m.fox @m.fox2 @", "m.fox"), [3..9, 11..17]);
    }

    #[test]
    fn left_alone() {
        for source in [
            "# Titel",
            "## 12",
            "#abc",
            "#12a",
            "ä#1",
            "mail@x.org",
            "`#1 @ada`",
            "``a ` #1``",
            "```\n#1 @ada\n```\n",
            "~~~\n```\n#1\n~~~",
            "    #1",
            "https://x.org/a#1 b",
            "<https://x/#1>",
            "[a](//cdn/x)",
            "\\#1",
            "\\@ada",
            "[offen",
            "`offen",
            "<",
            "@",
            "#",
            "\\",
            "",
            "[#1](https://x)",
            "Größe: 5 m² 🚀",
            "- [ ] Safari",
        ] {
            assert_eq!(run(source), source, "{source}");
        }
    }

    #[test]
    fn code_ends_where_it_ends() {
        assert_eq!(run("```\n#1\n```\n#2"), "```\n#1\n```\n[#2](https://g/o/r/issues/2)");
        assert_eq!(run("`a` #2"), "`a` [#2](https://g/o/r/issues/2)");
    }

    #[test]
    fn never_panics_and_keeps_text_without_triggers() {
        // Every mix of the special characters up to length 6.
        let alphabet = ['`', '[', ']', '(', ')', '#', '1', '@', 'ä', '<', '\\', '\n', '/'];
        let mut state = 7_u64;
        for _ in 0..200_000 {
            let mut text = String::new();
            for _ in 0..8 {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                text.push(alphabet[(state >> 33) as usize % alphabet.len()]);
            }
            let out = run(&text);
            if !text.contains(['#', '@', '/']) {
                assert_eq!(out, text);
            }
        }
    }
}
