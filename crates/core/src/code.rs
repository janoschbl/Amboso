//! Quick colours for code on a phone. No grammar, only what every language has: words that are
//! reserved, texts, numbers and remarks.

/// Kinds of a span, as the app knows them.
pub const KEYWORD: u32 = 1;
pub const STRING: u32 = 2;
pub const NUMBER: u32 = 3;
pub const COMMENT: u32 = 4;
pub const CALL: u32 = 5;
pub const TYPE: u32 = 6;

const WORDS: &str = " abstract and as async await begin break case catch class const constexpr continue \
crate def default defer del delete do done elif else end ensure enum esac except export extends extern \
false fi final finally fn for foreach from func function go if impl implements import in include \
inline instanceof interface internal is lambda let local loop match mod module move mut namespace new \
nil none not null object of or override package pass priv private protected pub public raise readonly \
ref require rescue return sealed select self Self static struct super suspend switch template then \
this throw trait true True False None try type typeof undefined union unless unsafe use using val var \
virtual void when where while with yield ";

const SQL: &str = " ADD ALTER AND AS BEGIN BY CASE COMMIT CREATE DEFAULT DELETE DISTINCT DROP ELSE END \
EXISTS FOREIGN FROM GROUP HAVING IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT NULL ON OR \
ORDER OUTER PRIMARY REFERENCES RETURNING SELECT SET TABLE THEN UNION UNIQUE UPDATE VALUES WHEN WHERE ";

/// Remarks that start with these, by the name `diff::language` gives.
fn remarks(language: &str) -> &'static [&'static str] {
    match language {
        "python" | "ruby" | "bash" | "yaml" | "toml" | "make" | "elixir" | "r" | "nix" | "conf" | "perl" => {
            &["#"]
        }
        "sql" | "lua" | "haskell" => &["--"],
        "html" | "markdown" | "xml" | "svg" | "json" | "txt" | "css" => &[],
        "php" => &["//", "#"],
        _ => &["//"],
    }
}

/// Start, length and kind of every coloured part, three numbers each. Counted in UTF-16, the way
/// text is counted on Android. `open` says whether a `/* */` remark runs over from the line before.
pub fn spans(line: &str, language: &str, open: &mut bool) -> Vec<u32> {
    let mut out = Vec::new();
    if matches!(language, "markdown" | "txt" | "" | "lock") {
        return out;
    }
    let blocks =
        !matches!(language, "python" | "ruby" | "bash" | "yaml" | "toml" | "make" | "elixir" | "json");
    let (mut at, mut units) = (0, 0_u32);
    let mut previous = ' ';
    while at < line.len() {
        let rest = &line[at..];
        let first = rest.chars().next().unwrap_or(' ');
        let (length, kind) = if blocks && (*open || rest.starts_with("/*")) {
            let from = if *open { 0 } else { 2 };
            match rest[from..].find("*/") {
                Some(end) => {
                    *open = false;
                    (from + end + 2, COMMENT)
                }
                None => {
                    *open = true;
                    (rest.len(), COMMENT)
                }
            }
        } else if remarks(language).iter().any(|mark| rest.starts_with(mark))
            && (first != '#' || previous.is_whitespace())
        {
            (rest.len(), COMMENT)
        } else if matches!(first, '"' | '\'' | '`') {
            match closing(rest, first) {
                Some(length) => (length, STRING),
                // An apostrophe, a lifetime, or a text that goes on in the next line.
                None => (1, 0),
            }
        } else if first.is_ascii_digit() {
            let more = |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
            (rest.find(more).unwrap_or(rest.len()), NUMBER)
        } else if first.is_alphabetic() || matches!(first, '_' | '@' | '$') {
            let end = rest[first.len_utf8()..]
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map_or(rest.len(), |end| first.len_utf8() + end);
            let word = &rest[..end];
            let key = [" ", word, " "].concat();
            let kind = if previous != '.' && WORDS.contains(&key) || language == "sql" && SQL.contains(&key) {
                KEYWORD
            } else if rest[end..].starts_with('(') {
                CALL
            } else if first.is_uppercase() {
                TYPE
            } else {
                0
            };
            (end, kind)
        } else {
            (first.len_utf8(), 0)
        };
        let part = &rest[..length];
        let size = part.encode_utf16().count() as u32;
        if kind != 0 {
            out.extend([units, size, kind]);
        }
        units += size;
        at += length;
        previous = part.chars().next_back().unwrap_or(' ');
    }
    out
}

/// Length of a quoted text including both quotes.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (index, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            return Some(index + 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(line: &str, language: &str) -> Vec<(String, u32)> {
        let units: Vec<u16> = line.encode_utf16().collect();
        spans(line, language, &mut false)
            .chunks(3)
            .map(|s| (String::from_utf16(&units[s[0] as usize..(s[0] + s[1]) as usize]).unwrap(), s[2]))
            .collect()
    }

    #[test]
    fn words_texts_and_remarks() {
        let of = |text: &str, kind| (text.to_owned(), kind);
        assert_eq!(
            parts("let ä = f(\"😀 x\", 12); // no", "rust"),
            [
                of("let", KEYWORD),
                of("f", CALL),
                of("\"😀 x\"", STRING),
                of("12", NUMBER),
                of("// no", COMMENT)
            ]
        );
        assert_eq!(parts("a: '#fff' # yes", "yaml"), [of("'#fff'", STRING), of("# yes", COMMENT)]);
        assert!(parts("x.type", "rust").is_empty());
    }

    #[test]
    fn a_remark_over_lines() {
        let mut open = false;
        assert_eq!(spans("a /* b", "rust", &mut open), [2, 4, COMMENT]);
        assert!(open);
        assert_eq!(spans("c */ 1", "rust", &mut open), [0, 4, COMMENT, 5, 1, NUMBER]);
        assert!(!open);
    }

    /// Every file of this repository, cut anywhere: spans are in order and inside the line.
    #[test]
    fn spans_fit_real_code() {
        let mut lines = 0;
        for name in ["api.rs", "markdown.rs", "code.rs", "blocks.rs"] {
            let text = std::fs::read_to_string(format!("{}/src/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            for language in ["rust", "python", "sql", "css", "bash"] {
                let mut open = false;
                for line in text.lines() {
                    for cut in [0, 1, line.len() / 2].into_iter().filter(|cut| line.is_char_boundary(*cut)) {
                        let line = &line[cut..];
                        let (size, mut from) = (line.encode_utf16().count() as u32, 0);
                        for span in spans(line, language, &mut open).chunks(3) {
                            assert!(span[0] >= from && span[1] > 0 && span[0] + span[1] <= size, "{line}");
                            from = span[0] + span[1];
                        }
                        lines += 1;
                    }
                }
            }
        }
        assert!(lines > 10_000);
    }
}
