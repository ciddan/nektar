//! A page's readable text: its article, without the navigation, scripts and forms around it.

use scraper::{ElementRef, Html, Node, Selector};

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

#[derive(Default)]
pub(super) struct PageText {
    /// the whole page's text
    pub(super) all: String,
    /// the text inside `<article>` and `<main>`
    pub(super) main: String,
    pub(super) title: String,
}

impl PageText {
    pub(super) fn of(html: &str) -> Self {
        let document = Html::parse_document(html);
        let mut text = Self::default();
        if let Ok(title) = Selector::parse("title")
            && let Some(element) = document.select(&title).next()
        {
            text.title = element.text().collect();
        }
        text.walk(document.root_element(), false);
        text
    }

    fn push(&mut self, piece: &str, in_main: bool) {
        self.all += piece;
        if in_main {
            self.main += piece;
        }
    }

    fn walk(&mut self, element: ElementRef, in_main: bool) {
        let tag = element.value().name();
        if tag == "title" || VOID.contains(&tag) {
            if tag == "br" {
                self.push("\n", in_main);
            }
            return;
        }
        if is_skipped(element) && !(tag == "header" && in_main) {
            return; // a header inside the article is its title
        }
        let in_main = in_main || tag == "article" || tag == "main";
        let block = BLOCKS.contains(&tag);
        if block {
            self.push("\n", in_main);
        }
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.push(text, in_main),
                Node::Element(_) => {
                    self.walk(ElementRef::wrap(child).expect("an element"), in_main)
                }
                _ => {}
            }
        }
        if block {
            self.push("\n", in_main);
        }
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
    use super::super::tidy;
    use super::*;

    #[test]
    fn page_text_keeps_the_article_and_drops_navigation() {
        let html = r#"<html><head><title> A page </title><script>var x</script></head><body class="nav">
            <nav>Home | About</nav><div class="sidebar-menu">Menu</div>
            <article><header><h1>Heading</h1></header><p>First   paragraph.</p>
              <div aria-hidden="true">hidden</div><p>Second<br>line</p></article>
            <footer>Footer</footer></body></html>"#;
        let page = PageText::of(html);
        assert_eq!(page.title.trim(), "A page");
        assert_eq!(tidy(&page.main), "Heading\nFirst paragraph.\nSecond\nline");
        assert!(
            !page.all.contains("Home")
                && !page.all.contains("Menu")
                && !page.all.contains("Footer")
        );
        assert!(!page.all.contains("var x"));
    }
}
