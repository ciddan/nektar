//! A page's readable text: its article, without the navigation, scripts and forms around it,
//! with its links' addresses kept, as `[words](address)`.

use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

/// Elements skipped whole, with what's inside them.
const SKIPPED: [&str; 13] = [
    "script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "form", "button",
    "select", "aside", "header",
];

/// Roles of navigation, not content.
const SKIPPED_ROLES: [&str; 5] = ["navigation", "banner", "contentinfo", "menu", "search"];

/// Words in a class or id that mark navigation, menus, language lists or banners.
const NAVIGATION_WORDS: [&str; 22] = [
    "nav",
    "navbar",
    "navbox",
    "menu",
    "sidebar",
    "footer",
    "cookie",
    "cookies",
    "banner",
    "portlet",
    "interlanguage",
    "toc",
    "share",
    "breadcrumb",
    "breadcrumbs",
    "related",
    "advert",
    "ads",
    "lang",
    "languages",
    "catlinks",
    "printfooter",
];

const VOID: [&str; 14] = [
    "br", "img", "input", "meta", "link", "hr", "area", "base", "col", "embed", "source", "track",
    "wbr", "param",
];

/// Elements that start a new line.
const BLOCKS: [&str; 15] = [
    "p",
    "div",
    "br",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "tr",
    "section",
    "article",
    "pre",
    "blockquote",
];

/// Elements whose end tag a page may leave out, which don't nest in themselves: not counted in
/// how deep a page nests.
const IMPLIED_END: [&str; 16] = [
    "p", "li", "dt", "dd", "tr", "td", "th", "option", "optgroup", "thead", "tbody", "tfoot",
    "colgroup", "rb", "rt", "rp",
];

/// Elements whose text isn't markup, so a `<` in it starts no element.
const RAW_TEXT: [&str; 7] = [
    "script", "style", "textarea", "title", "xmp", "noembed", "iframe",
];

/// The extensions of a web page's address, which a link to a file doesn't have.
const PAGE_EXTENSIONS: [&str; 7] = ["html", "htm", "php", "asp", "aspx", "jsp", "cgi"];

/// The most of a link's words kept with it, in characters: a link round a whole card of a page
/// has its teaser for words.
const LINK_WORDS: usize = 80;

/// A link in a page's text.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// its words, on one line, cut to [`LINK_WORDS`]
    pub text: String,
    /// where it leads, resolved against the page's address
    pub url: String,
    /// it leads to a file rather than a page ([`is_file_link`])
    pub file: bool,
}

pub(super) struct PageText {
    /// the whole page's text
    pub(super) all: String,
    /// the text inside `<article>` and `<main>`
    pub(super) main: String,
    pub(super) title: String,
    /// the links in `all`, in the page's order
    pub(super) links: Vec<Link>,
    /// what relative links are resolved against
    base: Url,
    /// the page's own address, without a place on it, which a link to it isn't kept for
    page: Url,
}

/// An element the walk is inside of, and what it has to finish when it closes.
struct Open {
    /// it is inside `<article>` or `<main>`
    in_main: bool,
    /// it starts a new line, and ends one
    block: bool,
    /// it is a link: where it leads, and where its words start in `all` and `main`
    link: Option<(Url, usize, usize)>,
}

/// A link's words and address as Markdown, `[words](address)`, with brackets in its words and
/// parentheses in its address written so that neither ends it early.
pub fn markdown_link(words: &str, url: &str) -> String {
    let words = words.replace('[', "(").replace(']', ")");
    let url = url.replace('(', "%28").replace(')', "%29");
    format!("[{words}]({url})")
}

impl PageText {
    /// The text of the page `html`, which was found at `address`.
    pub(super) fn of(html: &str, address: &Url) -> Self {
        let document = Html::parse_document(html);
        // a page may name another address its links are relative to
        let base = Selector::parse("base[href]")
            .ok()
            .and_then(|base| document.select(&base).next())
            .and_then(|base| address.join(base.value().attr("href")?).ok())
            .filter(|base| matches!(base.scheme(), "http" | "https"))
            .unwrap_or_else(|| address.clone());
        let mut page = address.clone();
        page.set_fragment(None);
        let mut text = Self {
            all: String::new(),
            main: String::new(),
            title: String::new(),
            links: Vec::new(),
            base,
            page,
        };
        if let Ok(title) = Selector::parse("title")
            && let Some(element) = document.select(&title).next()
        {
            text.title = element.text().collect();
        }
        text.walk(document.root_element());
        text
    }

    /// Where a link's `href` leads: an http or https address, not a place on the same page.
    fn target(&self, href: &str) -> Option<Url> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        let mut url = self.base.join(href).ok()?;
        url.set_fragment(None);
        (matches!(url.scheme(), "http" | "https") && url != self.page).then_some(url)
    }

    /// The link `element` leads to, its words written as they were pushed from `from_all` in
    /// `all` (and `from_main` in `main`) on: the words become `[words](address)`, on one line.
    fn close_link(&mut self, element: ElementRef, url: Url, from_all: usize, from_main: usize) {
        let words = self.all[from_all..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if words.is_empty() {
            return;
        }
        let file = is_file_link(&url, element.value().attr("download").is_some());
        // the space around its words stays around the link
        let written = &self.all[from_all..];
        let before = if written.starts_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let after = if written.ends_with(char::is_whitespace) {
            " "
        } else {
            ""
        };
        let marked = format!("{before}{}{after}", markdown_link(&words, url.as_str()));
        self.all.truncate(from_all);
        self.all.push_str(&marked);
        // a link inside the article, or round it
        if self.main.len() > from_main {
            self.main.truncate(from_main);
            self.main.push_str(&marked);
        }
        let mut text: String = words.chars().take(LINK_WORDS).collect();
        if text.len() < words.len() {
            text.push('…');
        }
        self.links.push(Link {
            text,
            url: url.to_string(),
            file,
        });
    }

    fn push(&mut self, piece: &str, in_main: bool) {
        self.all += piece;
        if in_main {
            self.main += piece;
        }
    }

    /// Reads the page from `root` down, in its order. It goes down without recursion, so a page
    /// nested many thousands deep is read as any other.
    fn walk(&mut self, root: ElementRef) {
        let mut open: Vec<Open> = Vec::new();
        let mut node = *root;
        loop {
            let in_main = open.last().is_some_and(|o| o.in_main);
            if let Node::Text(text) = node.value() {
                self.push(text, in_main);
            }
            if let Some(element) = ElementRef::wrap(node)
                && let Some(entered) = self.enter(element, in_main)
            {
                open.push(entered);
                if let Some(child) = node.first_child() {
                    node = child;
                    continue;
                }
                self.leave(element, &mut open);
            }
            // on to the next one, finishing the elements it ends
            loop {
                if node.id() == root.id() {
                    return;
                }
                if let Some(next) = node.next_sibling() {
                    node = next;
                    break;
                }
                let Some(parent) = node.parent() else { return };
                node = parent;
                if let Some(element) = ElementRef::wrap(node) {
                    self.leave(element, &mut open);
                }
            }
        }
    }

    /// Finishes the element `node`, the last one entered: its line, and its link.
    fn leave(&mut self, element: ElementRef, open: &mut Vec<Open>) {
        let Some(done) = open.pop() else {
            return;
        };
        if done.block {
            self.push("\n", done.in_main);
        }
        if let Some((url, from_all, from_main)) = done.link {
            self.close_link(element, url, from_all, from_main);
        }
    }

    /// Goes into `element`: what it has to finish when it closes, or None when what's inside it
    /// is left out (navigation, scripts, the title, an element that has nothing inside).
    fn enter(&mut self, element: ElementRef, in_main: bool) -> Option<Open> {
        let tag = element.value().name();
        if tag == "title" || VOID.contains(&tag) {
            if tag == "br" {
                self.push("\n", in_main);
            }
            // a picture's words, which a link of a picture alone has for its own
            if tag == "img"
                && let Some(alt) = element.value().attr("alt")
            {
                self.push(alt, in_main);
            }
            return None;
        }
        if is_skipped(element) && !(tag == "header" && in_main) {
            return None; // a header inside the article is its title
        }
        let in_main = in_main || tag == "article" || tag == "main";
        let link = (tag == "a")
            .then(|| element.value().attr("href"))
            .flatten()
            .and_then(|href| self.target(href))
            .map(|url| (url, self.all.len(), self.main.len()));
        let block = BLOCKS.contains(&tag);
        if block {
            self.push("\n", in_main);
        }
        Some(Open {
            in_main,
            block,
            link,
        })
    }
}

/// About how deep the elements of the page `html` nest, by a quick pass over its tags, as the
/// parser would nest them: void elements, self-closed ones and those whose end tag may be left
/// out aren't counted. The parser takes time that grows with the square of the depth, so a page
/// too deep isn't parsed.
pub(super) fn nesting(html: &str) -> usize {
    let html = html.to_ascii_lowercase();
    let (mut at, mut depth, mut deepest) = (0, 0usize, 0);
    while let Some(found) = html[at..].find('<') {
        at += found + 1;
        let rest = &html[at..];
        if let Some(comment) = rest.strip_prefix("!--") {
            at += 3 + comment.find("-->").map_or(comment.len(), |end| end + 3);
            continue;
        }
        let closing = rest.starts_with('/');
        let name_from = usize::from(closing);
        let name_len = rest[name_from..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest.len() - name_from);
        let name = &rest[name_from..name_from + name_len];
        if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let self_closed = rest[..end].ends_with('/');
        at += end + 1;
        if VOID.contains(&name) || IMPLIED_END.contains(&name) {
            continue;
        }
        if closing {
            depth = depth.saturating_sub(1);
        } else if !self_closed {
            depth += 1;
            deepest = deepest.max(depth);
            // on to its end tag, which closes it
            if RAW_TEXT.contains(&name) {
                at += html[at..]
                    .find(&format!("</{name}"))
                    .unwrap_or(html.len() - at);
            }
        }
    }
    deepest
}

/// Whether a link leads to a file rather than a page: it's marked a download, or the last part
/// of its path has an extension a page's address doesn't.
pub(super) fn is_file_link(url: &Url, download: bool) -> bool {
    if download {
        return true;
    }
    let last = url
        .path_segments()
        .and_then(|mut parts| parts.next_back())
        .unwrap_or_default();
    // a file's extension is short, of letters and digits, not all digits: `St._Louis` and
    // `3.12` are pages
    match last.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && (1..=8).contains(&extension.len())
                && extension.chars().all(|c| c.is_ascii_alphanumeric())
                && extension.chars().any(|c| c.is_ascii_alphabetic()) =>
        {
            !PAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        }
        _ => false,
    }
}

/// Navigation, menus, banners or hidden parts, by tag, role, class or id. The page's outer
/// elements are judged by tag and role only: their classes describe the page, not a menu.
fn is_skipped(element: ElementRef) -> bool {
    let el = element.value();
    let tag = el.name();
    if SKIPPED.contains(&tag) || el.attr("role").is_some_and(|r| SKIPPED_ROLES.contains(&r)) {
        return true;
    }
    if matches!(tag, "html" | "body" | "main" | "article") {
        return false;
    }
    let marks = format!(
        "{} {}",
        el.attr("class").unwrap_or(""),
        el.attr("id").unwrap_or("")
    );
    let navigation = marks
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
        .any(|word| NAVIGATION_WORDS.contains(&word.to_ascii_lowercase().as_str()));
    navigation || el.attr("aria-hidden") == Some("true") || el.attr("hidden").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::fetch::tidy;

    #[test]
    fn page_text_keeps_the_article_and_drops_navigation() {
        let html = r#"<html><head><title> A page </title><script>var x</script></head><body class="nav">
            <nav>Home | About</nav><div class="sidebar-menu">Menu</div>
            <article><header><h1>Heading</h1></header><p>First   paragraph.</p>
              <div aria-hidden="true">hidden</div><p>Second<br>line</p></article>
            <footer>Footer</footer></body></html>"#;
        let page = PageText::of(html, &Url::parse("https://example.com/").unwrap());
        assert_eq!(page.title.trim(), "A page");
        assert_eq!(tidy(&page.main), "Heading\nFirst paragraph.\nSecond\nline");
        assert!(
            !page.all.contains("Home")
                && !page.all.contains("Menu")
                && !page.all.contains("Footer")
        );
        assert!(!page.all.contains("var x"));
    }

    #[test]
    fn links_keep_their_addresses_resolved_against_the_page() {
        let html = r##"<html><body><nav><a href="/home">Home</a></nav><article>
            <p>The <a href="data/kalmar.csv">population table</a> and
            <a href="https://other.example/map.geojson">a map</a>.</p>
            <p><a href="#top">Up</a> <a href="javascript:void(0)">Do</a>
            <a href="mailto:a@example.com">Mail</a> <a href="/export" download>Export
            all</a> <a href="page.html">A page</a> <a href="/pic"><img alt="A picture"></a>
            <a href="/empty"></a></p></article></body></html>"##;
        let page = PageText::of(html, &Url::parse("https://example.com/stats/").unwrap());
        assert_eq!(
            tidy(&page.main),
            "The [population table](https://example.com/stats/data/kalmar.csv) and\n[a \
             map](https://other.example/map.geojson).\nUp Do\nMail [Export \
             all](https://example.com/export) [A page](https://example.com/stats/page.html) [A \
             picture](https://example.com/pic)"
        );
        let found: Vec<(&str, bool)> = page
            .links
            .iter()
            .map(|l| (l.url.as_str(), l.file))
            .collect();
        assert_eq!(
            found,
            [
                ("https://example.com/stats/data/kalmar.csv", true),
                ("https://other.example/map.geojson", true),
                ("https://example.com/export", true),
                ("https://example.com/stats/page.html", false),
                ("https://example.com/pic", false),
            ]
        );
    }

    #[test]
    fn a_base_element_sets_what_links_are_relative_to() {
        let html = r#"<head><base href="https://cdn.example.org/files/"></head>
            <body><a href="a.zip">Archive</a></body>"#;
        let page = PageText::of(html, &Url::parse("https://example.com/x").unwrap());
        assert_eq!(page.links[0].url, "https://cdn.example.org/files/a.zip");
    }

    #[test]
    fn a_file_link_is_one_marked_a_download_or_without_a_page_s_extension() {
        let file = |u: &str, download: bool| is_file_link(&Url::parse(u).unwrap(), download);
        assert!(file("https://example.com/a/data.CSV", false));
        assert!(file("https://example.com/archive.tar.gz?x=1", false));
        assert!(file("https://example.com/export", true));
        assert!(!file("https://example.com/export", false));
        assert!(!file("https://example.com/index.html", false));
        assert!(!file("https://example.com/list.PHP", false));
        assert!(!file("https://example.com/v1.2/", false));
        assert!(!file("https://example.com/.hidden", false));
        assert!(!file("https://en.wikipedia.org/wiki/St._Louis", false));
        assert!(!file("https://docs.python.org/3.12", false));
        assert!(!file("https://example.com/a.longextension", false));
    }

    #[test]
    fn a_page_nested_many_thousands_deep_is_read() {
        // spans, which the parser nests quickly: a walk that recursed ended the server at 4,000
        let depth = 20_000;
        let html = format!(
            "<html><body>{}<a href=\"deep.csv\">deep</a>{}</body></html>",
            "<span>".repeat(depth),
            "</span>".repeat(depth)
        );
        let address = Url::parse("https://example.com/").unwrap();
        // on a thread with the stack a worker of the runtime has
        let page = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || PageText::of(&html, &address))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(page.links[0].url, "https://example.com/deep.csv");
    }

    #[test]
    fn a_link_s_words_and_address_are_kept_within_bounds() {
        let html = format!(
            r#"<html><body><a href="/story">{}</a> <a href="/">Home</a>
            <a href="https://example.com/x#part">Part</a> <a href="/Kalmar_(city)">(Kalmar]</a>
            </body></html>"#,
            "word ".repeat(100)
        );
        let page = PageText::of(&html, &Url::parse("https://example.com/#top").unwrap());
        assert_eq!(page.links[0].text.chars().count(), LINK_WORDS + 1);
        // the page itself is no link; a place on a page is the page
        assert_eq!(page.links[1].url, "https://example.com/x");
        assert!(
            page.all
                .contains("[(Kalmar)](https://example.com/Kalmar_%28city%29)"),
            "{}",
            page.all
        );
        assert_eq!(page.links.len(), 3);
    }

    #[test]
    fn a_base_of_another_kind_leaves_links_to_the_page_s_address() {
        let html = r#"<head><base href="ftp://files.example.org/"></head>
            <body><a href="a.zip">Archive</a></body>"#;
        let page = PageText::of(html, &Url::parse("https://example.com/x/").unwrap());
        assert_eq!(page.links[0].url, "https://example.com/x/a.zip");
    }

    #[test]
    fn how_deep_a_page_nests_is_told_by_its_tags() {
        let deep = |n: usize| format!("{}x{}", "<div>".repeat(n), "</div>".repeat(n));
        assert_eq!(nesting(&deep(600)), 600);
        assert_eq!(
            nesting(&format!("<html><body>{}</body></html>", deep(3))),
            5
        );
        // what isn't counted: void elements, self-closed ones, ends a page may leave out, and
        // what's in comments and scripts
        let flat = format!(
            "<ul>{}</ul><svg>{}</svg><!-- {} --><script>{}</script><DIV class=\"a>b\">x</DIV>",
            "<li><p>item<br>".repeat(1000),
            "<path d=\"M0\"/>".repeat(1000),
            "<div>".repeat(1000),
            "s += '<div>';".repeat(1000)
        );
        assert!(nesting(&flat) <= 3, "{}", nesting(&flat));
    }
}
