//! Find changes that repeat an earlier one, so that a review reads each of them only once.
//!
//! Hiding code from a reviewer is only fine when nothing new is in it. So a hunk counts as repeated
//! only if every single change in it was already shown in full, either word for word or as the
//! same rename. Anything that is merely alike stays visible.

use std::collections::{HashMap, HashSet};

use sha2::{Digest as _, Sha256};

use crate::diff::{Change, File, Hunk, Line};

/// File and hunk.
pub type Spot = (usize, usize);

/// Both by file, then by hunk.
#[derive(Default)]
pub struct Similar {
    /// Names a hunk by its path and content, not by its line numbers. It survives a push that
    /// changes other places, and is a new one as soon as the code in it differs.
    pub keys: Vec<Vec<String>>,
    /// For the same text, for the same rename, and for either of them. What stays on screen
    /// depends on it, and only that can stand for others.
    shown: [Vec<Vec<Vec<Spot>>>; 3],
}

impl Similar {
    /// Where all changes of a hunk were shown before. Empty when something in it is new.
    pub fn shown(&self, texts: bool, renames: bool, (file, hunk): Spot) -> &[Spot] {
        match (texts, renames) {
            (true, true) => &self.shown[2][file][hunk],
            (false, true) => &self.shown[1][file][hunk],
            (true, false) => &self.shown[0][file][hunk],
            (false, false) => &[],
        }
    }
}

/// What makes two changes the same one.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Print {
    Text(String),
    Rename(String, String),
}

/// Call it before long lines are cut, because two of them may only differ after the cut.
/// Files that are `skipped` are neither compared nor compared with, as nobody reads them.
pub fn find(files: &[File], skipped: impl Fn(&File) -> bool) -> Similar {
    let names = Names::of(files);
    let mut seen: [HashMap<Print, Spot>; 3] = Default::default();
    let mut similar = Similar::default();
    for (f, file) in files.iter().enumerate() {
        let mut times: HashMap<String, usize> = HashMap::new();
        let keys = file.hunks.iter().map(|hunk| {
            let content = digest(&file.path, hunk);
            let time = times.entry(content.clone()).or_default();
            *time += 1;
            format!("{content}-{time}")
        });
        similar.keys.push(keys.collect());
        if skipped(file) {
            similar.shown.iter_mut().for_each(|shown| shown.push(vec![Vec::new(); file.hunks.len()]));
            continue;
        }
        similar.shown.iter_mut().for_each(|shown| shown.push(Vec::new()));
        for (h, hunk) in file.hunks.iter().enumerate() {
            let changes: Vec<(Option<Print>, Vec<Print>)> = hunk
                .lines
                .split(|line| line.change == Change::Same)
                .filter(|lines| !lines.is_empty())
                .map(|lines| (text(lines), names.renames(lines)))
                .collect();
            for (way, (seen, shown)) in seen.iter_mut().zip(&mut similar.shown).enumerate() {
                let spots = before(&changes, seen, way != 1, way != 0);
                // Only what stays on screen can stand for others.
                if spots.is_empty() {
                    for print in changes.iter().flat_map(|(text, renames)| text.iter().chain(renames)) {
                        seen.entry(print.clone()).or_insert((f, h));
                    }
                }
                shown[f].push(spots);
            }
        }
    }
    similar
}

/// Where each of the changes was seen, or nothing if one of them was not.
fn before(
    changes: &[(Option<Print>, Vec<Print>)],
    seen: &HashMap<Print, Spot>,
    by_text: bool,
    by_rename: bool,
) -> Vec<Spot> {
    let mut found = Vec::new();
    for (text, renames) in changes {
        if let Some(spot) = text.as_ref().filter(|_| by_text).and_then(|text| seen.get(text)) {
            found.push(*spot);
            continue;
        }
        let spots: Option<Vec<Spot>> = renames.iter().map(|one| seen.get(one).copied()).collect();
        match spots {
            Some(spots) if by_rename && !spots.is_empty() => found.extend(spots),
            _ => return Vec::new(),
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

fn sign(line: &Line) -> char {
    match line.change {
        Change::Added => '+',
        Change::Removed => '-',
        Change::Same => ' ',
    }
}

fn digest(path: &str, hunk: &Hunk) -> String {
    let mut hash = Sha256::new();
    hash.update(path);
    for line in &hunk.lines {
        hash.update(format!("\n{}{}", sign(line), line.text));
    }
    hash.finalize().iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

/// The change without the indentation all of its lines share. `None` for a lone bracket and the
/// like, which says nothing without the place it is in.
fn text(lines: &[Line]) -> Option<Print> {
    let letters = lines.iter().flat_map(|line| line.text.chars()).filter(|c| c.is_alphanumeric());
    if letters.take(6).count() < 6 {
        return None;
    }
    let filled = lines.iter().map(|line| line.text.as_str()).filter(|text| !text.trim().is_empty());
    let shared = filled
        .map(|text| &text[..text.len() - text.trim_start_matches([' ', '\t']).len()])
        .reduce(|a, b| &a[..a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count()])
        .unwrap_or("");
    let mut out = String::new();
    // How deep does not matter, but a Makefile needs tabs and no spaces.
    if shared.contains('\t') {
        out.push('\t');
    }
    for line in lines {
        out.push(sign(line));
        // A blank line may be shorter than that.
        out.push_str(line.text.get(shared.len()..).unwrap_or(""));
        out.push('\n');
    }
    Some(Print::Text(out))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whole words, and everything between them one by one.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let end =
            if is_word(first) { rest.find(|c| !is_word(c)).unwrap_or(rest.len()) } else { first.len_utf8() };
        let (token, after) = rest.split_at(end);
        rest = after;
        Some(token)
    })
}

/// `user_id` or `userId`. A plain word may just as well be a value, and `private` that becomes
/// `public` is not a rename.
fn is_name(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|c| !c.is_numeric())
        && (word.trim_matches('_').contains('_')
            || word.chars().zip(chars).any(|(a, b)| a.is_lowercase() && b.is_uppercase()))
}

/// All names in the diff, before and after.
struct Names<'a> {
    old: HashSet<&'a str>,
    new: HashSet<&'a str>,
}

impl<'a> Names<'a> {
    fn of(files: &'a [File]) -> Self {
        let (mut old, mut new) = (HashSet::new(), HashSet::new());
        for line in files.iter().flat_map(|file| &file.hunks).flat_map(|hunk| &hunk.lines) {
            for name in tokens(&line.text).filter(|token| is_name(token)) {
                if line.change != Change::Added {
                    old.insert(name);
                }
                if line.change != Change::Removed {
                    new.insert(name);
                }
            }
        }
        Self { old, new }
    }

    /// The names that were replaced, if that is all that happened. The old name has to be gone and
    /// the new one must not have been there, otherwise something else is used now than before.
    fn renames(&self, lines: &[Line]) -> Vec<Print> {
        let side = |change| lines.iter().filter(move |line| line.change == change);
        if side(Change::Removed).count() != side(Change::Added).count() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (old, new) in side(Change::Removed).zip(side(Change::Added)) {
            let (mut old, mut new) = (tokens(&old.text), tokens(&new.text));
            loop {
                match (old.next(), new.next()) {
                    (None, None) => break,
                    (Some(a), Some(b)) if a == b => {}
                    (Some(a), Some(b))
                        if is_name(a) && is_name(b) && !self.new.contains(a) && !self.old.contains(b) =>
                    {
                        let rename = Print::Rename(a.to_owned(), b.to_owned());
                        if !found.contains(&rename) {
                            found.push(rename);
                        }
                    }
                    _ => return Vec::new(),
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::*;
    use crate::diff::parse;

    /// One file per list of changed lines.
    fn diff(files: &[&[&str]]) -> Vec<File> {
        let text: String = files
            .iter()
            .enumerate()
            .map(|(index, lines)| {
                let count = |sign| lines.iter().filter(|line| !line.starts_with(sign)).count();
                format!(
                    "diff --git a/{index} b/{index}\n--- a/{index}\n+++ b/{index}\n@@ -1,{} +1,{} @@\n{}\n",
                    count('+'),
                    count('-'),
                    lines.join("\n")
                )
            })
            .collect();
        parse(&text)
    }

    /// For every file whether its only hunk repeats something.
    fn repeated(files: &[&[&str]]) -> Vec<bool> {
        find(&diff(files), |_| false).shown[2].iter().map(|hunks| !hunks[0].is_empty()).collect()
    }

    #[test]
    fn only_what_was_shown_in_full_is_repeated() {
        let one: &[&str] = &[" a", "-let x = load();", "+let x = load()?;", " b"];
        let deeper: &[&str] = &[" c", "-    let x = load();", "+    let x = load()?;"];
        assert_eq!(repeated(&[one, deeper, one]), [false, true, true]);
        // Together with something new it is shown, and the new part counts from then on.
        let more: &[&str] = &["-let x = load();", "+let x = load()?;", " b", "+let secret = 1;"];
        assert_eq!(repeated(&[one, more, &["+let secret = 1;"]]), [false, false, true]);
        // The other way round, another indentation inside, or only a bracket.
        assert_eq!(repeated(&[one, &["-let x = load()?;", "+let x = load();"]]), [false, false]);
        assert_eq!(repeated(&[&["+if ready:", "+    go()"], &["+if ready:", "+go()"]]), [false, false]);
        assert_eq!(repeated(&[&["+}"], &["+}"]]), [false, false]);
    }

    #[test]
    fn a_rename_is_the_same_everywhere() {
        let one: &[&str] = &["-get_user(a);", "+load_user(a);"];
        let two: &[&str] = &["-if get_user(b).ok {", "+if load_user(b).ok {"];
        assert_eq!(repeated(&[one, two]), [false, true]);
        // Something else changed along with it.
        assert_eq!(repeated(&[one, &["-get_user(b, 1);", "+load_user(b, 2);"]]), [false, false]);
        // The old name is still in use, or the new one was there before.
        assert_eq!(repeated(&[one, two, &[" get_user(c);", "+x"]]), [false, false, false]);
        assert_eq!(repeated(&[one, two, &[" load_user(c);", "+x"]]), [false, false, false]);
        // Values are not names.
        assert_eq!(repeated(&[&["-a: private", "+a: public"], &["-b: private", "+b: public"]]), [false; 2]);
    }

    #[test]
    fn each_way_can_be_used_alone() {
        let rename: &[&str] = &["-get_user(a);", "+load_user(a);"];
        let other: &[&str] = &["-if get_user(b).ok {", "+if load_user(b).ok {"];
        let text: &[&str] = &["+let x = load();"];
        let similar = find(&diff(&[rename, other, other, text, text]), |_| false);
        let ways = |texts, renames| {
            (0..5)
                .map(|f| similar.shown(texts, renames, (f, 0)).first().map(|spot| spot.0))
                .collect::<Vec<_>>()
        };
        assert_eq!(ways(true, true), [None, Some(0), Some(0), None, Some(3)]);
        // The second one stays now, so it can stand for the third.
        assert_eq!(ways(true, false), [None, None, Some(1), None, Some(3)]);
        assert_eq!(ways(false, true), [None, Some(0), Some(0), None, None]);
        assert_eq!(ways(false, false), [None; 5]);
    }

    #[test]
    fn a_key_belongs_to_the_content() {
        let one: &[&str] = &[" a", "+let x = 1;"];
        let keys = |files: &[&[&str]]| find(&diff(files), |_| false).keys;
        assert_eq!(keys(&[one])[0], keys(&[one, one])[0]);
        assert_ne!(keys(&[one])[0], keys(&[&[" a", "+let x = 2;"]])[0]);
        assert_ne!(keys(&[one])[0], keys(&[&[" b", "+let x = 1;"]])[0]);
        let mut twice = diff(&[one]);
        let again = twice[0].hunks[0].clone();
        twice[0].hunks.push(again);
        let twice = &find(&twice, |_| false).keys[0];
        assert_ne!(twice[0], twice[1]);
    }

    #[test]
    fn skipped_files_stand_for_nothing() {
        let files = diff(&[&["+let x = load();"], &["+let x = load();"], &["+let x = load();"]]);
        let shown = find(&files, |file| file.path == "0").shown[2].clone();
        assert_eq!(shown, [vec![vec![]], vec![vec![]], vec![vec![(1, 0)]]]);
    }

    /// Real history, checked with other means than the ones above: whatever is hidden can be read
    /// in the places it points to, and one more character in it brings it back.
    /// Set `AMBOSO_DIFF_REPO` to try another repository.
    #[test]
    fn nothing_new_is_ever_hidden() {
        let repo = std::env::var("AMBOSO_DIFF_REPO").unwrap_or_else(|_| ".".into());
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let side = |lines: &[Line], change| {
            let lines = lines.iter().filter(|line| line.change == change);
            lines.map(|line| line.text.trim_start()).collect::<Vec<_>>().join("\n")
        };
        let word = Regex::new(r"\w+").unwrap();
        let (mut commits, mut hunks, mut hidden, mut renamed) = (0, 0, 0, 0);
        for commit in git(&["log", "--no-merges", "--format=%H", "-n", "200"]).lines() {
            let mut files = parse(&git(&["show", "--format=", "-M", "--no-ext-diff", commit]));
            let similar = find(&files, |_| false);
            commits += 1;
            hunks += files.iter().map(|file| file.hunks.len()).sum::<usize>();
            let mut tried = 0;
            let all = similar.shown[2].iter().enumerate();
            for (f, h) in all.flat_map(|(f, hunks)| (0..hunks.len()).map(move |h| (f, h))) {
                let spots = &similar.shown[2][f][h];
                if spots.is_empty() {
                    continue;
                }
                hidden += 1;
                assert!(spots.iter().all(|&(f, h)| similar.shown[2][f][h].is_empty()), "{commit}");
                let places: Vec<Vec<(String, String)>> = spots
                    .iter()
                    .map(|&(f, h)| {
                        let changes = files[f].hunks[h].lines.split(|line| line.change == Change::Same);
                        changes.map(|one| (side(one, Change::Removed), side(one, Change::Added))).collect()
                    })
                    .collect();
                for change in files[f].hunks[h].lines.split(|line| line.change == Change::Same) {
                    let (old, new) = (side(change, Change::Removed), side(change, Change::Added));
                    if change.is_empty() || places.iter().flatten().any(|(a, b)| (a, b) == (&old, &new)) {
                        continue;
                    }
                    renamed += 1;
                    // Both words of every difference stand at the same position in one of the places.
                    for (a, b) in word.find_iter(&old).zip(word.find_iter(&new)) {
                        let there = places.iter().flatten().any(|(old, new)| {
                            word.find_iter(old)
                                .zip(word.find_iter(new))
                                .any(|(c, d)| (c.as_str(), d.as_str()) == (a.as_str(), b.as_str()))
                        });
                        assert!(a.as_str() == b.as_str() || there, "{commit} {} {h}", files[f].path);
                    }
                    assert_eq!(word.replace_all(&old, "w"), word.replace_all(&new, "w"), "{commit}");
                }
                if tried < 3 {
                    tried += 1;
                    let at = files[f].hunks[h].lines.iter().position(|line| line.change != Change::Same);
                    files[f].hunks[h].lines[at.unwrap()].text.push('§');
                    assert!(find(&files, |_| false).shown[2][f][h].is_empty(), "{commit}");
                    files[f].hunks[h].lines[at.unwrap()].text.pop();
                }
            }
        }
        eprintln!("{commits} commits, {hunks} hunks, {hidden} hidden, {renamed} renames in them");
    }

    /// A tab that becomes spaces breaks a Makefile, and looks the same on screen.
    #[test]
    fn other_whitespace_is_something_new() {
        let similar = |hunks: &[&[&str]]| {
            let hunk = |lines: &&[&str]| {
                let count = |sign| lines.iter().filter(|line| line.starts_with(sign)).count();
                format!("@@ -1,{} +1,{} @@\n{}\n", count('-'), count('+'), lines.join("\n"))
            };
            let hunks: String = hunks.iter().map(hunk).collect();
            find(&parse(&format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n{hunks}")), |_| false)
        };
        let hidden = |first, second| !similar(&[first, second]).shown(true, true, (0, 1)).is_empty();
        let rename: &[&str] = &["-\tget_user a", "+\tload_user a"];
        assert!(hidden(rename, &["-\tget_user b", "+\tload_user b"]));
        assert!(!hidden(rename, &["-\tget_user b", "+    load_user b"]), "a rename and a lost tab");
        assert!(!hidden(rename, &["-\tget_user b", "+\tload_user b\r"]), "a rename and a line end");
        assert!(!hidden(&["+NAME = \"a\tb\""], &["+NAME = \"a    b\""]), "a tab inside of a text");
        assert!(!hidden(&["+\trun_it now"], &["+    run_it now"]), "a tab in front");
        // Deeper by a tab is still the same, as it is with spaces.
        assert!(hidden(&["+\trun_it now"], &["+\t\trun_it now"]));
        let key = |line| similar(&[&[line]]).keys[0][0].clone();
        assert_ne!(key("+\trun"), key("+    run"), "hidden by hand is the code as it was");
    }
}
