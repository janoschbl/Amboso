//! The links of a text, for its menu.

use std::collections::HashMap;

use amboso_core::markdown::{IMAGE_LINK, VIDEO_LINK};
use markdown::mdast::Node;

/// What can be clicked in a text that `prepare` is done with, as label and address. Pictures and
/// videos are in it, because they open as well. Nothing is listed twice.
pub fn links(prepared: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    // The same way the texts are read for the screen.
    if let Ok(tree) = markdown::to_mdast(prepared, &markdown::ParseOptions::gfm()) {
        let mut named = HashMap::new();
        name(&tree, &mut named);
        collect(&tree, &named, &mut found);
    }
    found
}

/// The addresses that stand somewhere else in the text: `[1]: https://…`. The first one counts.
fn name(node: &Node, named: &mut HashMap<String, String>) {
    if let Node::Definition(link) = node {
        named.entry(link.identifier.clone()).or_insert_with(|| link.url.clone());
    }
    node.children().into_iter().flatten().for_each(|inside| name(inside, named));
}

fn collect(node: &Node, named: &HashMap<String, String>, found: &mut Vec<(String, String)>) {
    static COMMENT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new("(?s)<!--.*?(-->|$)").unwrap());
    static ANCHOR: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)<a\s[^>]*?href\s*=\s*["']?([^"'\s>]+)[^>]*>([^<]*)"#).unwrap()
    });
    let mut add = |label: &str, url: &str| {
        if !url.is_empty() && !found.iter().any(|(_, known)| known == url) {
            let media = [IMAGE_LINK, VIDEO_LINK].iter().any(|kind| url.starts_with(kind));
            let label = match label.trim() {
                "" if media => url.rsplit('/').next().unwrap_or(url),
                "" => url,
                label => label,
            };
            found.push((label.to_owned(), url.to_owned()));
        }
    };
    match node {
        Node::Link(link) => add(&words(node), &link.url),
        Node::LinkReference(link) => {
            if let Some(url) = named.get(&link.identifier) {
                add(&words(node), url)
            }
        }
        Node::Html(html) => {
            let shown = COMMENT.replace_all(&html.value, "");
            ANCHOR.captures_iter(&shown).for_each(|link| add(&plain(&link[2]), &plain(&link[1])));
        }
        _ => node.children().into_iter().flatten().for_each(|inside| collect(inside, named, found)),
    }
}

/// What HTML has to write in another way.
fn plain(html: &str) -> String {
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")]
        .iter()
        .fold(html.to_owned(), |text, (written, meant)| text.replace(written, meant))
}

/// What is to be read in a link, or the description of the picture in it.
fn words(node: &Node) -> String {
    match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        Node::Image(image) => image.alt.clone(),
        _ => node.children().into_iter().flatten().map(words).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::links;
    use amboso_core::markdown::prepare;

    #[test]
    fn everything_that_can_be_clicked_is_listed() {
        let all = |source: &str| links(&prepare(source, "https://g", "o/r"));
        let pair = |label: &str, url: &str| (label.to_owned(), url.to_owned());
        assert_eq!(
            all("see #12, [the docs](/wiki \"x\") and https://x.org/a. Again #12\n> @ada"),
            [
                pair("#12", "https://g/o/r/issues/12"),
                pair("the docs", "https://g/wiki"),
                pair("https://x.org/a", "https://x.org/a"),
                pair("@ada", "https://g/ada"),
            ]
        );
        assert_eq!(
            all("![a shot](/attachments/1) <img src=\"/attachments/two.png\"> <https://y.org>"),
            [
                pair("a shot", "amboso-image:https://g/attachments/1"),
                pair("two.png", "amboso-image:https://g/attachments/two.png"),
                pair("https://y.org", "https://y.org"),
            ]
        );
        assert_eq!(all("<p><a href=\"https://z.org/b\">z</a></p>"), [pair("z", "https://z.org/b")]);
        assert_eq!(
            all("[the docs][1], [Two] and [none][3]\n\n[1]: https://d.org/a\n[two]: https://d.org/b"),
            [pair("the docs", "https://d.org/a"), pair("Two", "https://d.org/b")]
        );
        assert_eq!(
            all("<p><a href=\"https://x.org/?a=1&amp;b=2\">x &amp; y</a></p>"),
            [pair("x & y", "https://x.org/?a=1&b=2")]
        );
        assert_eq!(
            all("<!-- <a href=\"https://hidden.org\">x</a>\n\n<a href=\"https://h.org\">y</a> -->"),
            []
        );
        for code in ["`#1`", "```\n#1\nhttps://x\n```", "    https://x", "\\[a](b)", ""] {
            assert_eq!(all(code), [], "{code}");
        }
        assert_eq!(all("```\n#1\n```\n#2").len(), 1);
        assert_eq!(all("1. a\n    - [deep](https://d.org)\n\n| a |\n|-|\n| https://t.org |").len(), 2);
    }
}
