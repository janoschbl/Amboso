//! Parse a unified git diff. How a piece of code is coloured (`S`) is up to the app.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Added,
    Removed,
    Same,
}

#[derive(Clone, Debug)]
pub struct Line<S> {
    pub change: Change,
    /// 0 when the line does not exist on that side.
    pub old: u32,
    pub new: u32,
    /// As it is in the file, until `shorten` makes it fit for the screen.
    pub text: String,
    pub styles: Vec<(Range<usize>, S)>,
}

#[derive(Clone, Debug)]
pub struct Hunk<S> {
    /// The function or section git prints after the second `@@`.
    pub context: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<Line<S>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileChange {
    Added,
    Removed,
    Moved,
    Changed,
}

#[derive(Clone, Debug)]
pub struct File<S> {
    pub path: String,
    pub old_path: String,
    pub change: FileChange,
    pub binary: bool,
    pub hunks: Vec<Hunk<S>>,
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

pub fn parse<S>(diff: &str) -> Vec<File<S>> {
    let mut files: Vec<File<S>> = Vec::new();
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

pub fn language(path: &str) -> &str {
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

/// Makes lines fit for the screen: no tabs, no line ends of Windows, and not the megabyte that a line
/// of minified code can have. Compare code before calling this, as it makes different lines equal.
pub fn shorten<S>(files: &mut [File<S>]) {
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
    use super::unquote;

    #[test]
    fn quoted_paths() {
        assert_eq!(unquote(r#""a/\303\244 \"x\".md""#), "a/ä \"x\".md");
        assert_eq!(unquote("plain"), "plain");
    }
}
