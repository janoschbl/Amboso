//! Forgejo's additions to Markdown, rewritten into plain links before rendering.

/// Turns `#12`, `owner/repo#12`, `@name` and site-relative links into full links. Code stays as it is.
pub fn prepare(source: &str, base: &str, repo: &str) -> String {
    let mut out = String::with_capacity(source.len() + 64);
    let mut fence: Option<(char, usize)> = None;
    // Not `lines()`: it would drop the difference between a missing and a present last newline.
    let source = source.replace("\r\n", "\n");
    let mut rest = source.as_str();
    while !rest.is_empty() {
        let mut line = &rest[..rest.find('\n').map_or(rest.len(), |end| end + 1)];
        if fence.is_none()
            && let Some(end) = open_video(line, rest)
        {
            line = &rest[..end];
        }
        rest = &rest[line.len()..];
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

/// The same for videos. In their place stands a picture, whose address says which video to take
/// it from.
pub const VIDEO_LINK: &str = "amboso-video:";
const POSTER: &str = "amboso-poster+";

/// The video behind the address of a preview picture.
pub fn poster_source(url: &str) -> Option<&str> {
    url.strip_prefix(POSTER)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Image,
    Video,
}

/// What a file is, going by its name.
pub fn media_name(name: &str) -> Option<Media> {
    let path = name.split(['?', '#']).next().unwrap_or_default();
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "avif" => Some(Media::Image),
        "mp4" | "m4v" | "webm" | "mov" | "mkv" | "ogv" | "avi" => Some(Media::Video),
        _ => None,
    }
}

pub fn image_name(name: &str) -> bool {
    media_name(name) == Some(Media::Image)
}

fn video_name(name: &str) -> bool {
    media_name(name) == Some(Media::Video)
}

fn find_ignoring_case(text: &str, what: &str) -> Option<usize> {
    text.as_bytes().windows(what.len()).position(|part| part.eq_ignore_ascii_case(what.as_bytes()))
}

const VIDEO_END: &str = "</video>";

/// A video may be written over several lines. Where the last of them ends in `rest`, which starts
/// with `line`.
fn open_video(line: &str, rest: &str) -> Option<usize> {
    let start = find_ignoring_case(line, "<video")?;
    if line[..start].contains('`') || line.starts_with("    ") || line.starts_with('\t') {
        return None;
    }
    let end = start + find_ignoring_case(&rest[start..], VIDEO_END)?;
    // Without its own end it would swallow everything up to the next video.
    let next = find_ignoring_case(&rest[start + 1..], "<video").map(|next| start + 1 + next);
    if end < line.len() || next.is_some_and(|next| next < end) {
        return None;
    }
    Some(rest[end..].find('\n').map_or(rest.len(), |newline| end + newline + 1))
}

/// Where the `src` of an HTML tag is.
fn source_attribute(tag: &str) -> Option<std::ops::Range<usize>> {
    static SRC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\ssrc\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s>]+))"#).unwrap()
    });
    SRC.captures(tag)?.iter().skip(1).flatten().next().map(|found| found.range())
}

/// A `<video>` at the start of `text` as a picture that opens it, and the length of the original.
fn video(text: &str, base: &str, linked: bool) -> Option<(String, usize)> {
    static WIDTH: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)\swidth\s*=\s*["']?(\d+(?:px|%)?)"#).unwrap());
    let name = text.get(..6).filter(|name| name.eq_ignore_ascii_case("<video"))?;
    if !text[name.len()..].starts_with(|c: char| c.is_whitespace() || c == '>') {
        return None;
    }
    let tag = &text[..=text.find('>')?];
    let next = find_ignoring_case(&text[1..], "<video").map_or(text.len(), |next| next + 1);
    let end = find_ignoring_case(&text[..next], VIDEO_END).map_or(tag.len(), |end| end + VIDEO_END.len());
    // The address is in the tag itself or in the first `<source>` in it.
    let range = source_attribute(tag).or_else(|| {
        let start = tag.len() + find_ignoring_case(text.get(tag.len()..end)?, "<source")?;
        let length = text[start..end].find('>')? + 1;
        let range = source_attribute(&text[start..start + length])?;
        Some(start + range.start..start + range.end)
    })?;
    let url = image_url(&text[range], base)?;
    let width = WIDTH.captures(tag).map_or(String::new(), |found| format!(" width=\"{}\"", &found[1]));
    let picture = format!("<img src=\"{POSTER}{url}\" alt=\"Video\"{width}>");
    let out = if linked { picture } else { format!("[{picture}](<{VIDEO_LINK}{url}>)") };
    Some((out, end))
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
                if let Some((picture, length)) = video(rest, base, linked) {
                    out.push_str(&picture);
                    at += length;
                    continue;
                }
                // An autolink or an HTML tag.
                if let Some(end) = rest.find('>') {
                    let tag = &rest[..=end];
                    if tag.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("<img"))
                        && let Some(src) = source_attribute(tag)
                        && let Some(url) = image_url(&tag[src.clone()], base)
                    {
                        if !linked {
                            out.push('[');
                        }
                        out.push_str(&tag[..src.start]);
                        out.push_str(&url);
                        out.push_str(&tag[src.end..]);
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
                    let (link, poster) = if video_name(&url) || video_name(label) {
                        (VIDEO_LINK, POSTER)
                    } else {
                        (IMAGE_LINK, "")
                    };
                    out.push_str(&format!(
                        "[![{label}]({})](<{link}{url}>)",
                        target.replacen(path, &format!("{poster}{url}"), 1)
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
    fn videos_get_a_picture_that_opens_them() {
        let shown = |url: &str, width: &str| {
            format!("[<img src=\"amboso-poster+{url}\" alt=\"Video\"{width}>](<amboso-video:{url}>)")
        };
        let a = shown("https://g/attachments/a", "");
        let wide = shown("https://g/attachments/a", " width=\"800\"");
        for (source, expected) in [
            ("<video src=\"https://g/attachments/a\" controls muted></video>", a.clone()),
            ("<video src=\"/attachments/a\" controls muted width=\"800\"></video>\n", format!("{wide}\n")),
            ("<VIDEO controls SRC='/attachments/a' WIDTH=800></VIDEO>", wide),
            ("<video src=/attachments/a>", a.clone()),
            ("| <video src=\"/attachments/a\"></video> | #2 |", format!("| {a} | [#2](https://g/o/r/issues/2) |")),
            ("<video src=\"/attachments/a\"></video><video src=\"/attachments/a\"></video>", format!("{a}{a}")),
            (
                "x\n<video controls>\n  <source src=\"/attachments/a\" type=\"video/mp4\">\n\n  No #1\n</video>\n#2",
                format!("x\n{a}\n[#2](https://g/o/r/issues/2)"),
            ),
            ("<video\n  src=\"/attachments/a\"\n  controls\n></video>\r\nä", format!("{a}\nä")),
            // One without its end does not take the next one with it.
            (
                "<video src=\"/attachments/a\">\ntext\n<video src=\"/attachments/a\"></video>",
                format!("{a}\ntext\n{a}"),
            ),
            (
                "![demo](/files/x.mp4)",
                "[![demo](amboso-poster+https://g/files/x.mp4)](<amboso-video:https://g/files/x.mp4>)".into(),
            ),
            (
                "![demo.webm](/attachments/a)",
                "[![demo.webm](amboso-poster+https://g/attachments/a)](<amboso-video:https://g/attachments/a>)".into(),
            ),
        ] {
            assert_eq!(run(source), expected, "{source}");
        }
        for source in [
            "`<video src=\"/a\"></video>`",
            "```\n<video src=\"/a\"></video>\n```",
            "```\n<video>\n#1\n</video>\n```",
            "    <video src=\"/a\"></video>",
            "<video controls></video>",
            "<video src=\"file:///etc/passwd\"></video>",
            "<videos src=\"/a\">",
            "<video",
            "<video ä",
            "<video src=\"/a\"",
        ] {
            assert_eq!(run(source), source, "{source}");
        }
        assert_eq!(super::poster_source("amboso-poster+https://g/a"), Some("https://g/a"));
        assert_eq!(super::poster_source("https://g/a"), None);
    }

    #[test]
    fn broken_video_tags_never_panic() {
        let parts = [
            "<video",
            " src=\"/a\"",
            " src=",
            ">",
            "</video>",
            "<source",
            "\n",
            "`",
            "ä",
            "\"",
            "'",
            " width=9",
            "![",
            "](",
            ")",
            "x.mp4",
        ];
        let mut state = 11_u64;
        for _ in 0..200_000 {
            let mut text = String::new();
            for _ in 0..9 {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                text.push_str(parts[(state >> 33) as usize % parts.len()]);
            }
            run(&text);
        }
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
