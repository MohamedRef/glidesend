//! Render release notes as native UI. Remote HTML and images never enter the WebView.

use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};

fn safe_link(target: &str) -> bool {
    reqwest::Url::parse(target).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("github.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with("/MohamedRef/glidesend/")
    })
}

// This component's only prop is the Markdown. Progress ticks don't rebuild the table.
#[component]
pub(super) fn ReleaseNotes(markdown: String) -> Element {
    render(&markdown)
}

fn render(markdown: &str) -> Element {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut nodes: Vec<Element> = Vec::new();
    let mut parents = Vec::new();
    for event in Parser::new_ext(markdown, options) {
        let node = match event {
            Event::Start(tag) => {
                // Bound the nesting depth of the WebView tree, even for malformed release text.
                if parents.len() >= 48 {
                    return rsx! { div { class: "update-notes", dir: "auto", "{markdown}" } };
                }
                parents.push((tag, std::mem::take(&mut nodes)));
                continue;
            }
            Event::End(_) => {
                let Some((tag, siblings)) = parents.pop() else { continue };
                let header = matches!(parents.last(), Some((Tag::TableHead, _)));
                let children = std::mem::replace(&mut nodes, siblings).into_iter();
                match tag {
                    Tag::Paragraph => rsx! { p { {children} } },
                    Tag::Heading { .. } => rsx! { h3 { {children} } },
                    Tag::Emphasis => rsx! { em { {children} } },
                    Tag::Strong => rsx! { strong { {children} } },
                    Tag::Strikethrough => rsx! { del { {children} } },
                    Tag::CodeBlock(_) => rsx! { pre { code { {children} } } },
                    Tag::List(Some(_)) => rsx! { ol { {children} } },
                    Tag::List(None) => rsx! { ul { {children} } },
                    Tag::Item => rsx! { li { {children} } },
                    Tag::BlockQuote(_) => rsx! { blockquote { {children} } },
                    Tag::Table(_) => {
                        let mut rows = children;
                        let head = rows.next();
                        rsx! {
                            div { class: "notes-table", tabindex: "0",
                                table { {head} tbody { {rows} } }
                            }
                        }
                    }
                    Tag::TableHead => rsx! { thead { tr { {children} } } },
                    Tag::TableRow => rsx! { tr { {children} } },
                    Tag::TableCell if header => rsx! { th { scope: "col", {children} } },
                    Tag::TableCell => rsx! { td { {children} } },
                    Tag::Link { dest_url, .. } if safe_link(&dest_url) => {
                        let url = dest_url.into_string();
                        rsx! {
                            button { class: "notes-link", r#type: "button", title: "{url}",
                                onclick: move |_| { open_link(&url); }, {children}
                            }
                        }
                    }
                    _ => rsx! { {children} },
                }
            }
            Event::Text(text) => rsx! { "{text}" },
            Event::Code(text) => rsx! { code { "{text}" } },
            Event::SoftBreak | Event::HardBreak => rsx! { br {} },
            Event::Rule => rsx! { hr {} },
            _ => continue,
        };
        nodes.push(node);
    }
    rsx! { div { class: "update-notes", dir: "auto", {nodes.into_iter()} } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::dioxus_core::{DynamicNode, TemplateNode};

    fn collect_tags(node: &VNode, tags: &mut Vec<&'static str>) {
        fn visit(nodes: &[TemplateNode], tags: &mut Vec<&'static str>) {
            for template in nodes {
                if let TemplateNode::Element { tag, children, .. } = template {
                    tags.push(tag);
                    visit(children, tags);
                }
            }
        }
        visit(node.template.roots, tags);
        for item in node.dynamic_nodes.iter() {
            if let DynamicNode::Fragment(children) = item {
                for child in children {
                    collect_tags(child, tags);
                }
            }
        }
    }

    #[test]
    fn github_markdown_becomes_a_table_with_headers_and_clickable_asset_links() {
        let sample = "## Which file\n\n| CPU | Android |\n|---|---|\n| **ARM** | [APK](https://github.com/MohamedRef/glidesend/releases/download/v1/a.apk) |\n| x86 | `none` |\n\n![photo](https://example.org/x) [bad](javascript:alert)\n\n<script>bad()</script>";
        let dom = VirtualDom::new(|| rsx! {});
        let mut tags = Vec::new();
        dom.in_scope(ScopeId::ROOT, || collect_tags(&render(sample).unwrap(), &mut tags));
        for (tag, count) in [
            ("table", 1),
            ("thead", 1),
            ("tbody", 1),
            ("tr", 3),
            ("th", 2),
            ("td", 4),
            ("h3", 1),
            ("strong", 1),
            ("code", 1),
            ("button", 1),
            ("img", 0),
            ("script", 0),
        ] {
            assert_eq!(tags.iter().filter(|t| **t == tag).count(), count, "{tag} in {tags:?}");
        }
    }

    #[test]
    fn only_https_links_in_this_repository_open_from_release_notes() {
        assert!(super::safe_link("https://github.com/MohamedRef/glidesend/releases/download/v1.1.1/app.apk"));
        for url in [
            "javascript:alert(1)",
            "https://example.org/image",
            "file:///etc/hosts",
            "https://github.com/MohamedRef/glidesend/../../other",
            "https://github.com.evil.invalid/MohamedRef/glidesend/a",
        ] {
            assert!(!super::safe_link(url));
        }
    }
}
