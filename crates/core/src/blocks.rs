//! Markdown as a flat list of things to draw. Reading it here keeps the phone's UI thread free.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde::Serialize;

use crate::markdown::{IMAGE_LINK, VIDEO_LINK, mention_ranges, mentions, prepare};
use crate::{code, diff};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const STRIKE: u8 = 4;
pub const CODE: u8 = 8;
/// Your own name.
pub const MENTION: u8 = 16;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub t: String,
    #[serde(skip_serializing_if = "is_plain")]
    pub s: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub u: String,
}

fn is_plain(style: &u8) -> bool {
    *style == 0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    /// For a list of tasks.
    pub done: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CodeLine {
    pub t: String,
    pub s: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Block {
    Text {
        runs: Vec<Run>,
    },
    Head {
        level: u8,
        runs: Vec<Run>,
    },
    Code {
        lang: String,
        lines: Vec<CodeLine>,
    },
    Quote {
        blocks: Vec<Block>,
    },
    /// `start` is 0 for bullets.
    List {
        start: u64,
        items: Vec<Item>,
    },
    Table {
        rows: Vec<Vec<Vec<Run>>>,
    },
    Image {
        url: String,
    },
    Video {
        url: String,
    },
    Rule,
}

/// Something that is open while its content is read.
enum Open {
    Quote(Vec<Block>),
    List(u64, Vec<Item>),
    Item(Option<bool>, Vec<Block>),
}

#[derive(Default)]
struct Reader {
    done: Vec<Block>,
    open: Vec<Open>,
    runs: Vec<Run>,
    style: u8,
    links: Vec<String>,
    rows: Vec<Vec<Vec<Run>>>,
    in_table: bool,
}

impl Reader {
    fn push(&mut self, block: Block) {
        match self.open.last_mut() {
            Some(Open::Quote(blocks) | Open::Item(_, blocks)) => blocks.push(block),
            _ => self.done.push(block),
        }
    }

    fn text(&mut self, text: &str, style: u8) {
        if text.is_empty() {
            return;
        }
        let url = self.links.last().cloned().unwrap_or_default();
        match self.runs.last_mut() {
            Some(last) if last.s == style && last.u == url => last.t.push_str(text),
            _ => self.runs.push(Run { t: text.to_owned(), s: style, u: url }),
        }
    }

    /// Ends the paragraph that is being read.
    fn flush(&mut self) {
        let runs = trimmed(std::mem::take(&mut self.runs));
        if !runs.is_empty() {
            self.push(Block::Text { runs });
        }
    }

    /// A picture stands on its own, also in the middle of a sentence. A table has no room for it.
    fn media(&mut self, url: &str, video: bool) {
        if self.in_table {
            self.links.push(url.to_owned());
            self.text(if video { "Video" } else { "Image" }, self.style);
            self.links.pop();
            return;
        }
        self.flush();
        let url = url.to_owned();
        self.push(if video { Block::Video { url } } else { Block::Image { url } });
    }

    fn html(&mut self, html: &str) {
        let mut rest = html;
        loop {
            // `prepare` has turned every picture into a link that says what it is.
            let next = [IMAGE_LINK, VIDEO_LINK]
                .iter()
                .filter_map(|mark| rest.find(&format!("](<{mark}")).map(|at| (at, *mark)))
                .min();
            let Some((at, mark)) = next else { break };
            let start = rest[..at].rfind("[<img").unwrap_or(at);
            self.tags(&rest[..start]);
            let from = at + 3 + mark.len();
            let Some(end) = rest[from..].find(">)") else { break };
            let url = rest[from..from + end].to_owned();
            self.media(&url, mark == VIDEO_LINK);
            rest = &rest[from + end + 2..];
        }
        self.tags(rest);
    }

    /// The text of an HTML snippet and the few tags that matter in a comment.
    fn tags(&mut self, html: &str) {
        let mut rest = html;
        while let Some(at) = rest.find('<') {
            self.words(&rest[..at]);
            let tail = &rest[at..];
            if let Some(comment) = tail.strip_prefix("<!--") {
                rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
                continue;
            }
            let Some(end) = tail.find('>') else {
                rest = tail;
                break;
            };
            let name = tail[1..end].split([' ', '\n', '/']).find(|part| !part.is_empty()).unwrap_or_default();
            let closing = tail.starts_with("</");
            let mark = match name.to_ascii_lowercase().as_str() {
                "b" | "strong" | "summary" | "th" | "h1" | "h2" | "h3" => BOLD,
                "i" | "em" => ITALIC,
                "del" | "s" => STRIKE,
                "code" | "kbd" | "tt" => CODE,
                _ => 0,
            };
            if closing {
                self.style &= !mark
            } else {
                self.style |= mark
            }
            match name.to_ascii_lowercase().as_str() {
                "br" => self.text("\n", 0),
                "p" | "div" | "tr" | "details" | "table" | "li" | "h1" | "h2" | "h3" if !self.in_table => {
                    self.flush();
                }
                "summary" if closing => self.flush(),
                "td" | "th" if closing => self.text("  ", 0),
                _ => {}
            }
            rest = &tail[end + 1..];
        }
        self.words(rest);
    }

    fn words(&mut self, text: &str) {
        let blank = text.trim().is_empty();
        if blank && (self.runs.is_empty() || text.contains('\n')) {
            return;
        }
        let text = text
            .replace('\n', " ")
            .replace("&nbsp;", " ")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&");
        self.text(&text, self.style);
    }
}

fn trimmed(mut runs: Vec<Run>) -> Vec<Run> {
    if let Some(first) = runs.first_mut() {
        first.t = first.t.trim_start().to_owned();
    }
    if let Some(last) = runs.last_mut() {
        last.t.truncate(last.t.trim_end().len());
    }
    runs.retain(|run| !run.t.is_empty());
    runs
}

/// Splits runs so that your name is a run of its own.
fn mark(runs: &mut Vec<Run>, me: &str) {
    *runs = std::mem::take(runs)
        .into_iter()
        .flat_map(|run| {
            if run.s & CODE != 0 || !run.t.contains('@') {
                return vec![run];
            }
            let (mut out, mut from) = (Vec::new(), 0);
            for range in mention_ranges(&run.t, me) {
                out.push(Run { t: run.t[from..range.start].to_owned(), ..run.clone() });
                out.push(Run { t: run.t[range.clone()].to_owned(), s: run.s | MENTION, u: run.u.clone() });
                from = range.end;
            }
            out.push(Run { t: run.t[from..].to_owned(), ..run });
            out.retain(|run| !run.t.is_empty());
            out
        })
        .collect();
}

fn mark_all(blocks: &mut [Block], me: &str) {
    for block in blocks {
        match block {
            Block::Text { runs } | Block::Head { runs, .. } => mark(runs, me),
            Block::Quote { blocks } => mark_all(blocks, me),
            Block::List { items, .. } => items.iter_mut().for_each(|item| mark_all(&mut item.blocks, me)),
            Block::Table { rows } => rows.iter_mut().flatten().for_each(|cell| mark(cell, me)),
            _ => {}
        }
    }
}

pub fn read(source: &str, base: &str, repo: &str, me: &str) -> Vec<Block> {
    let text = prepare(source, base, repo);
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut reader = Reader::default();
    let mut code: Option<(String, String)> = None;
    let mut html = String::new();
    // Inside a picture or a link to one, whose text is only its name.
    let mut picture = 0;
    let mut row: Vec<Vec<Run>> = Vec::new();
    for event in Parser::new_ext(&text, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {}
                Tag::Heading { .. } => reader.flush(),
                Tag::BlockQuote(_) => {
                    reader.flush();
                    reader.open.push(Open::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    reader.flush();
                    let lang = match &kind {
                        CodeBlockKind::Fenced(info) => info.split([' ', ',']).next().unwrap_or_default(),
                        CodeBlockKind::Indented => "",
                    };
                    code = Some((lang.to_owned(), String::new()));
                }
                Tag::HtmlBlock => reader.flush(),
                Tag::List(start) => {
                    reader.flush();
                    // 0 stands for bullets, so a list that counts from 0 starts at 1.
                    reader.open.push(Open::List(start.map_or(0, |start| start.max(1)), Vec::new()));
                }
                Tag::Item => reader.open.push(Open::Item(None, Vec::new())),
                Tag::Table(_) => {
                    reader.flush();
                    reader.in_table = true;
                }
                Tag::TableHead | Tag::TableRow => row.clear(),
                Tag::TableCell => reader.runs.clear(),
                Tag::Emphasis => reader.style |= ITALIC,
                Tag::Strong => reader.style |= BOLD,
                Tag::Strikethrough => reader.style |= STRIKE,
                Tag::Link { dest_url, .. } => {
                    let media = [(IMAGE_LINK, false), (VIDEO_LINK, true)]
                        .iter()
                        .find_map(|(mark, video)| Some((dest_url.strip_prefix(mark)?.to_owned(), *video)));
                    if let Some((url, video)) = media {
                        reader.media(&url, video);
                        picture += 1;
                    }
                    reader.links.push(dest_url.into_string());
                }
                // Pictures with an address of their own that is no web address, or inside a link.
                Tag::Image { dest_url, .. } => {
                    if picture == 0 && dest_url.starts_with("http") {
                        reader.media(&dest_url, false);
                    }
                    picture += 1;
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => reader.flush(),
                TagEnd::Heading(level) => {
                    let runs = trimmed(std::mem::take(&mut reader.runs));
                    if !runs.is_empty() {
                        reader.push(Block::Head { level: level as u8, runs });
                    }
                }
                TagEnd::BlockQuote(_) => {
                    reader.flush();
                    if let Some(Open::Quote(blocks)) = reader.open.pop() {
                        reader.push(Block::Quote { blocks });
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = code.take() {
                        let lines = code_lines(&lang, &text);
                        reader.push(Block::Code { lang, lines });
                    }
                }
                TagEnd::HtmlBlock => {
                    reader.html(&std::mem::take(&mut html));
                    reader.flush();
                    reader.style = 0;
                }
                TagEnd::Item => {
                    reader.flush();
                    if let Some(Open::Item(done, blocks)) = reader.open.pop()
                        && let Some(Open::List(_, items)) = reader.open.last_mut()
                    {
                        items.push(Item { done, blocks });
                    }
                }
                TagEnd::List(_) => {
                    if let Some(Open::List(start, items)) = reader.open.pop() {
                        reader.push(Block::List { start, items });
                    }
                }
                TagEnd::TableCell => row.push(trimmed(std::mem::take(&mut reader.runs))),
                TagEnd::TableHead | TagEnd::TableRow => reader.rows.push(std::mem::take(&mut row)),
                TagEnd::Table => {
                    reader.in_table = false;
                    let rows = std::mem::take(&mut reader.rows);
                    reader.push(Block::Table { rows });
                }
                TagEnd::Emphasis => reader.style &= !ITALIC,
                TagEnd::Strong => reader.style &= !BOLD,
                TagEnd::Strikethrough => reader.style &= !STRIKE,
                TagEnd::Link => {
                    let url = reader.links.pop().unwrap_or_default();
                    if url.starts_with(IMAGE_LINK) || url.starts_with(VIDEO_LINK) {
                        picture -= 1;
                    }
                }
                TagEnd::Image => picture -= 1,
                _ => {}
            },
            Event::Text(text) => match &mut code {
                Some((_, code)) => code.push_str(&text),
                None if picture == 0 => reader.text(&text, reader.style),
                None => {}
            },
            Event::Code(text) if picture == 0 => reader.text(&text, reader.style | CODE),
            Event::Html(text) => html.push_str(&text),
            Event::InlineHtml(text) if picture == 0 => reader.tags(&text),
            // People press Enter in a comment and mean it. Forgejo shows it that way too.
            Event::SoftBreak | Event::HardBreak if picture == 0 => reader.text("\n", 0),
            Event::Rule => {
                reader.flush();
                reader.push(Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(Open::Item(done, _)) = reader.open.last_mut() {
                    *done = Some(checked);
                }
            }
            _ => {}
        }
    }
    reader.flush();
    let mut blocks = reader.done;
    if mentions(source, me) {
        mark_all(&mut blocks, me);
    }
    blocks
}

fn code_lines(lang: &str, text: &str) -> Vec<CodeLine> {
    let name = format!("x.{lang}");
    let language = if lang.is_empty() { "" } else { diff::language(&name) };
    let mut open = false;
    text.trim_end_matches('\n')
        .split('\n')
        .map(|line| {
            let line = line.trim_end_matches('\r').replace('\t', "    ");
            CodeLine { s: code::spans(&line, language, &mut open), t: line }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(source: &str) -> Vec<Block> {
        read(source, "https://g", "o/r", "me")
    }

    fn plain(blocks: &[Block]) -> String {
        let runs = |runs: &[Run]| runs.iter().map(|run| run.t.as_str()).collect::<String>();
        blocks
            .iter()
            .map(|block| match block {
                Block::Text { runs: r } | Block::Head { runs: r, .. } => runs(r),
                Block::Code { lines, .. } => lines.iter().map(|l| l.t.clone()).collect::<Vec<_>>().join("\n"),
                Block::Quote { blocks } => plain(blocks),
                Block::List { items, .. } => items.iter().map(|item| plain(&item.blocks)).collect(),
                Block::Table { rows } => rows.iter().flatten().map(|cell| runs(cell)).collect(),
                Block::Image { url } | Block::Video { url } => format!("[{url}]"),
                Block::Rule => String::new(),
            })
            .collect::<Vec<_>>()
            .join("|")
    }

    fn run(t: &str, s: u8, u: &str) -> Run {
        Run { t: t.into(), s, u: u.into() }
    }

    #[test]
    fn styles_links_and_your_name() {
        let blocks = of("Hi **@me** see #7 and `@me`\nnext");
        let Block::Text { runs } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(
            runs[..],
            [
                run("Hi ", 0, ""),
                run("@me", BOLD | MENTION, "https://g/me"),
                run(" see ", 0, ""),
                run("#7", 0, "https://g/o/r/issues/7"),
                run(" and ", 0, ""),
                run("@me", CODE, ""),
                run("\nnext", 0, ""),
            ]
        );
    }

    #[test]
    fn lists_quotes_tables_code() {
        let blocks = of(
            "- [x] a\n- [ ] b\n  - c\n\n1. d\n\n> q\n\n|a|b|\n|-|-|\n|1|**2**|\n\n```rs\nlet x;\n```\n\n---",
        );
        let Block::List { start: 0, items } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!((items[0].done, items[1].done, items[1].blocks.len()), (Some(true), Some(false), 2));
        assert!(matches!(&blocks[1], Block::List { start: 1, .. }));
        assert!(matches!(&blocks[2], Block::Quote { .. }));
        assert!(matches!(&blocks[3], Block::Table { rows } if rows.len() == 2 && rows[1][1][0].s == BOLD));
        assert!(matches!(&blocks[4], Block::Code { lines, .. } if lines[0].s == [0, 3, code::KEYWORD]));
        assert_eq!(blocks[5], Block::Rule);
    }

    #[test]
    fn pictures_and_videos_stand_alone() {
        assert_eq!(plain(&of("a ![x](/i.png) b")), "a|[https://g/i.png]|b");
        assert_eq!(plain(&of("<img src=\"/i.png\" width=\"3\">")), "[https://g/i.png]");
        assert_eq!(plain(&of("![clip](/v.mp4)")), "[https://g/v.mp4]");
        assert_eq!(plain(&of("<video src=\"/v.mp4\"></video>")), "[https://g/v.mp4]");
        assert_eq!(
            plain(&of(
                "<table>\n<tr><td><img src=\"/a.png\"></td><td><img src=\"/b.png\"></td></tr>\n</table>"
            )),
            "[https://g/a.png]|[https://g/b.png]"
        );
    }

    #[test]
    fn html_leaves_its_text() {
        assert_eq!(
            plain(&of("<details>\n<summary>More</summary>\n\nHidden &amp; **bold**\n\n</details>")),
            "More|Hidden & bold"
        );
        assert_eq!(plain(&of("a<br>b <!-- no --> c")), "a\nb  c");
    }

    /// Broken input of every kind: no panic, and words outside of HTML are never lost.
    #[test]
    fn damaged_texts() {
        let pieces = [
            "word",
            " ",
            "\n",
            "\n\n",
            "**",
            "`",
            "```",
            "- ",
            "> ",
            "|",
            "[",
            "](",
            ")",
            "<img src=",
            "/i.png",
            ">",
            "<",
            "</",
            "&amp;",
            "<video",
            "ä😀",
            "@me",
            "#1",
            "1. ",
            "<!--",
            "-->",
            "- [x] ",
            "|-|",
            "<td>",
            "\\",
        ];
        let mut seed = 7_u64;
        for _ in 0..30_000 {
            let mut text = String::new();
            for _ in 0..14 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            of(&text);
        }
        for text in ["plain word", "* a\n\n  b\n* c", "# h\ntext\n***\nend", "a\\*b"] {
            let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            assert_eq!(letters(&plain(&of(text))), letters(text));
        }
    }
}
