//! Parse a unified git diff and colour it with Tree-sitter.

use std::collections::HashMap;

use std::ops::Range;

use gpui_kit::HighlightStyle;
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_kit::component::input::Rope;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Added,
    Removed,
    Same,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub change: Change,
    /// 0 when the line does not exist on that side.
    pub old: u32,
    pub new: u32,
    /// As it is in the file, until `shorten` makes it fit for the screen.
    pub text: String,
    pub styles: Vec<(Range<usize>, HighlightStyle)>,
}

#[derive(Clone, Debug)]
pub struct Hunk {
    /// The function or section git prints after the second `@@`.
    pub context: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileChange {
    Added,
    Removed,
    Moved,
    Changed,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub old_path: String,
    pub change: FileChange,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub added: usize,
    pub removed: usize,
}

/// Git quotes paths with special characters like a C string, with octal bytes.
fn unquote(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|path| path.strip_suffix('"')) else {
        return path.to_owned();
    };
    let bytes = inner.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        if bytes[at] != b'\\' || at + 1 == bytes.len() {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let octal = inner
            .get(at + 1..at + 4)
            .filter(|digits| digits.bytes().all(|b| (b'0'..=b'7').contains(&b)))
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        if let Some(byte) = octal {
            out.push(byte);
            at += 4;
            continue;
        }
        out.push(match bytes[at + 1] {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            other => other,
        });
        at += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn side(path: &str) -> Option<String> {
    // Git ends a path that contains spaces with a tab.
    let path = unquote(path.trim_end_matches(['\t', '\r']));
    (path != "/dev/null")
        .then(|| path.strip_prefix("a/").or_else(|| path.strip_prefix("b/")).unwrap_or(&path).to_owned())
}

/// `-3,7` or `+3`: start and length.
fn span(text: &str) -> Option<(u32, u32)> {
    let text = text.get(1..)?;
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// Both paths of `diff --git a/x b/x`. Only needed when no other header names them, and then
/// (mode change, empty file) both are the same, and so each is one half, quoted or not.
fn header_paths(rest: &str) -> String {
    let half = rest.len().saturating_sub(1) / 2;
    rest.get(..half).and_then(side).unwrap_or_default()
}

pub fn parse(diff: &str) -> Vec<File> {
    let mut files: Vec<File> = Vec::new();
    // Lines left in the current hunk. Counting them is the only safe way to tell
    // a removed line "-- a/x" from a file header.
    let (mut old_left, mut new_left) = (0_u32, 0_u32);
    let (mut old, mut new) = (0_u32, 0_u32);
    for raw in diff.split('\n') {
        if old_left > 0 || new_left > 0 {
            let Some(hunk) = files.last_mut().and_then(|file| file.hunks.last_mut()) else { break };
            let (change, text) = match raw.as_bytes().first() {
                Some(b'+') => (Change::Added, &raw[1..]),
                Some(b'-') => (Change::Removed, &raw[1..]),
                Some(b' ') => (Change::Same, &raw[1..]),
                Some(b'\\') => continue,
                // Some tools strip the space of an empty context line.
                _ => (Change::Same, raw),
            };
            let line = Line {
                change,
                old: if change == Change::Added { 0 } else { old },
                new: if change == Change::Removed { 0 } else { new },
                text: text.to_owned(),
                styles: Vec::new(),
            };
            hunk.lines.push(line);
            if change != Change::Added {
                old += 1;
                old_left = old_left.saturating_sub(1);
            }
            if change != Change::Removed {
                new += 1;
                new_left = new_left.saturating_sub(1);
            }
            if let Some(file) = files.last_mut() {
                file.added += usize::from(change == Change::Added);
                file.removed += usize::from(change == Change::Removed);
            }
            continue;
        }
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            let path = header_paths(rest);
            files.push(File {
                old_path: path.clone(),
                path,
                change: FileChange::Changed,
                binary: false,
                hunks: Vec::new(),
                added: 0,
                removed: 0,
            });
            continue;
        }
        let Some(file) = files.last_mut() else { continue };
        if raw.starts_with("new file") {
            file.change = FileChange::Added;
        } else if raw.starts_with("deleted file") {
            file.change = FileChange::Removed;
        } else if let Some(path) = raw.strip_prefix("rename from ") {
            file.change = FileChange::Moved;
            file.old_path = unquote(path);
        } else if let Some(path) = raw.strip_prefix("rename to ") {
            file.path = unquote(path);
        } else if raw.starts_with("Binary files ") || raw.starts_with("GIT binary patch") {
            file.binary = true;
        } else if let Some(path) = raw.strip_prefix("--- ") {
            if let Some(path) = side(path) {
                file.old_path = path;
            }
        } else if let Some(path) = raw.strip_prefix("+++ ") {
            match side(path) {
                Some(path) => file.path = path,
                None => file.path = file.old_path.clone(),
            }
        } else if let Some(rest) = raw.strip_prefix("@@ ") {
            let Some((ranges, context)) = rest.split_once(" @@") else { continue };
            let mut ranges = ranges.split(' ');
            let (Some(from), Some(to)) = (ranges.next().and_then(span), ranges.next().and_then(span)) else {
                continue;
            };
            (old, old_left) = from;
            (new, new_left) = to;
            file.hunks.push(Hunk {
                context: context.trim().to_owned(),
                old_start: old,
                new_start: new,
                lines: Vec::new(),
            });
        }
    }
    files
}

fn language(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    if lower == "dockerfile" {
        return "bash";
    }
    if lower == "makefile" {
        return "make";
    }
    match name.rsplit_once('.').map_or("", |(_, extension)| extension) {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "py" => "python",
        "rb" => "ruby",
        "sh" | "bash" | "zsh" => "bash",
        "yml" | "yaml" => "yaml",
        "md" => "markdown",
        "kt" | "kts" => "kotlin",
        "cs" => "csharp",
        "h" | "c" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "htm" | "html" => "html",
        "scss" | "less" | "css" => "css",
        "ex" | "exs" => "elixir",
        "gql" => "graphql",
        other => other,
    }
}

const LONGEST_LINE: usize = 2000;

/// Colour both sides of every hunk. A diff only has fragments, so this is a good guess, not a proof.
pub fn highlight(files: &mut [File], theme: &HighlightTheme) {
    // Setting one up costs far more than colouring a hunk.
    let mut highlighters: HashMap<String, SyntaxHighlighter> = HashMap::new();
    for file in files {
        // Beyond this, colours cost more time than they give.
        if file.added + file.removed > 6000 {
            continue;
        }
        let language = language(&file.path).to_owned();
        for hunk in &mut file.hunks {
            let removed = hunk.lines.iter().any(|line| line.change == Change::Removed);
            // Without removed lines the new side already has everything.
            let sides: &[Change] =
                if removed { &[Change::Added, Change::Removed] } else { &[Change::Removed] };
            for &skip in sides {
                let mut text = String::new();
                let mut places = Vec::new();
                for (index, line) in hunk.lines.iter().enumerate() {
                    if line.change != skip {
                        places.push((index, text.len()));
                        text.push_str(&line.text);
                        text.push('\n');
                    }
                }
                let highlighter =
                    highlighters.entry(language.clone()).or_insert_with(|| SyntaxHighlighter::new(&language));
                highlighter.update(None, &Rope::from(text.as_str()), None);
                let styles = highlighter.styles(&(0..text.len()), theme);
                let mut from = 0;
                for (index, start) in places {
                    let line = &mut hunk.lines[index];
                    let end = start + line.text.len();
                    while styles.get(from).is_some_and(|(range, _)| range.end <= start) {
                        from += 1;
                    }
                    line.styles = styles[from..]
                        .iter()
                        .take_while(|(range, _)| range.start < end)
                        .map(|(range, style)| {
                            (range.start.max(start) - start..range.end.min(end) - start, *style)
                        })
                        .filter(|(range, _)| {
                            range.start < range.end
                                && line.text.is_char_boundary(range.start)
                                && line.text.is_char_boundary(range.end)
                        })
                        .collect();
                }
            }
        }
    }
}

/// Makes lines fit for the screen: no tabs, no line ends of Windows, and not the megabyte that a line
/// of minified code can have. Compare code before calling this, as it makes different lines equal.
pub fn shorten(files: &mut [File]) {
    for line in files.iter_mut().flat_map(|file| &mut file.hunks).flat_map(|hunk| &mut hunk.lines) {
        line.text = line.text.trim_end_matches('\r').replace('\t', "    ");
        if line.text.len() > LONGEST_LINE {
            let cut = (0..=LONGEST_LINE).rev().find(|at| line.text.is_char_boundary(*at)).unwrap_or(0);
            line.text = format!("{}…", &line.text[..cut]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, FileChange, highlight, parse, shorten, unquote};
    use gpui_kit::component::highlighter::HighlightTheme;

    const DIFF: &str = "diff --git a/old name.rs b/new.rs\nsimilarity index 90%\nrename from old name.rs\nrename to new.rs\n--- a/old name.rs\t\n+++ b/new.rs\n@@ -1,3 +1,3 @@ fn main() {\n let ä = 1;\n--- a/x\n+++ b/x\n }\n\\ No newline at end of file\ndiff --git a/b.png b/b.png\nnew file mode 100644\nBinary files /dev/null and b/b.png differ\ndiff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\ndiff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";

    #[test]
    fn headers_that_look_like_lines_and_back() {
        let mut files = parse(DIFF);
        assert_eq!(files.len(), 4);
        assert_eq!((files[0].path.as_str(), files[0].old_path.as_str()), ("new.rs", "old name.rs"));
        assert_eq!(files[0].change, FileChange::Moved);
        let lines = &files[0].hunks[0].lines;
        assert_eq!(lines[1].text, "-- a/x");
        assert_eq!((lines[1].change, lines[1].old, lines[1].new), (Change::Removed, 2, 0));
        assert_eq!((lines[2].change, lines[2].old, lines[2].new), (Change::Added, 0, 2));
        assert_eq!((lines[3].old, lines[3].new), (3, 3));
        assert!(files[1].binary && files[1].path == "b.png");
        assert_eq!((files[2].path.as_str(), files[2].change), ("gone.txt", FileChange::Removed));
        assert_eq!(files[3].path, "run.sh");
        highlight(&mut files, &HighlightTheme::default_dark());
        assert!(!files[0].hunks[0].lines[0].styles.is_empty());
    }

    #[test]
    fn quoted_paths() {
        assert_eq!(unquote(r#""a/\303\244 \"x\".md""#), "a/ä \"x\".md");
        assert_eq!(unquote("plain"), "plain");
    }

    /// Real history: the parsed lines must add up to what `git diff --numstat` counts.
    /// Set `AMBOSO_DIFF_REPO` to try another repository.
    #[test]
    fn agrees_with_git_numstat() {
        let repo = std::env::var("AMBOSO_DIFF_REPO").unwrap_or_else(|_| ".".into());
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let mut checked = 0;
        for commit in git(&["log", "--no-merges", "--format=%H", "-n", "300"]).lines() {
            let base = ["show", "--format=", "-M", "--no-ext-diff"];
            let mut files = parse(&git(&[&base[..], &[commit]].concat()));
            let stat = git(&[&base[..], &["--numstat", "-z", commit]].concat());
            let (mut added, mut removed, mut count) = (0, 0, 0);
            for entry in stat.split('\0').filter(|entry| entry.matches('\t').count() >= 2) {
                let mut parts = entry.split('\t');
                added += parts.next().and_then(|n| n.trim().parse::<usize>().ok()).unwrap_or(0);
                removed += parts.next().and_then(|n| n.trim().parse::<usize>().ok()).unwrap_or(0);
                count += 1;
            }
            let sum = |pick: fn(&super::File) -> usize| files.iter().map(pick).sum::<usize>();
            assert_eq!(
                (files.len(), sum(|f| f.added), sum(|f| f.removed)),
                (count, added, removed),
                "{commit}"
            );
            assert!(files.iter().all(|file| !file.path.is_empty()), "{commit}");
            // One highlighter for many files must give the same colours as a new one for each.
            if checked % 10 == 0 && files.iter().all(|file| file.added + file.removed < 400) {
                let theme = HighlightTheme::default_dark();
                shorten(&mut files);
                let mut alone = files.clone();
                highlight(&mut files, &theme);
                alone.iter_mut().for_each(|file| highlight(std::slice::from_mut(file), &theme));
                let styles = |files: &[super::File]| -> Vec<_> {
                    let hunks = files.iter().flat_map(|file| &file.hunks);
                    hunks.flat_map(|hunk| &hunk.lines).map(|line| line.styles.clone()).collect()
                };
                assert!(styles(&files) == styles(&alone), "colours differ in {commit}");
            }
            checked += 1;
        }
        eprintln!("{checked} commits agree");
    }

    #[test]
    fn quoted_paths_without_a_hunk() {
        // An empty file is only named in this line, and these end like the first of the two names.
        for (line, path) in [
            (r#""a/say \" b" "b/say \" b""#, "say \" b"),
            (r#""a/x\\" "b/x\\""#, "x\\"),
            (r#""a/a\tb" "b/a\tb""#, "a\tb"),
            ("a/a b/a b/a b/a", "a b/a"),
        ] {
            assert_eq!(parse(&format!("diff --git {line}\nnew file mode 100644\n"))[0].path, path);
        }
    }
}
