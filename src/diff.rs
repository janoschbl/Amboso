//! Colour a diff with Tree-sitter.

use std::collections::HashMap;

pub use amboso_core::diff::{Change, FileChange, language, parse, shorten};
use gpui_kit::HighlightStyle;
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_kit::component::input::Rope;

pub type Line = amboso_core::diff::Line<HighlightStyle>;
pub type Hunk = amboso_core::diff::Hunk<HighlightStyle>;
pub type File = amboso_core::diff::File<HighlightStyle>;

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

#[cfg(test)]
mod tests {
    use super::{Change, FileChange, highlight, parse, shorten};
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
            assert_eq!(parse::<()>(&format!("diff --git {line}\nnew file mode 100644\n"))[0].path, path);
        }
    }
}
