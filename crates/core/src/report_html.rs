use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use std::collections::HashSet;

pub(crate) struct HtmlSection<'a> {
    pub(crate) id: String,
    pub(crate) title: &'a str,
    pub(crate) markdown: String,
}

pub(crate) fn render_html(
    title: &str,
    sections: &[HtmlSection<'_>],
    attachments: HashSet<&str>,
) -> String {
    let anchors: HashSet<_> = sections.iter().map(|row| format!("#{}", row.id)).collect();
    let mut output = String::from(HEAD);
    push_escaped(&mut output, title);
    output.push_str("</title></head>\n<body><main><h1>");
    push_escaped(&mut output, title);
    output.push_str("</h1>\n");
    if !sections.is_empty() {
        output.push_str("<nav aria-label=\"报告目录\"><h2>目录</h2><ol>\n");
        for section in sections {
            output.push_str("<li><a href=\"#");
            push_escaped(&mut output, &section.id);
            output.push_str("\">");
            push_escaped(&mut output, section.title);
            output.push_str("</a></li>\n");
        }
        output.push_str("</ol></nav>\n");
    }
    for section in sections {
        output.push_str("<section id=\"");
        push_escaped(&mut output, &section.id);
        output.push_str("\"><h2>");
        push_escaped(&mut output, section.title);
        output.push_str("</h2>\n");
        push_markdown(&mut output, section, &anchors, &attachments);
        output.push_str("</section>\n");
    }
    output.push_str("</main></body></html>\n");
    output
}

const HEAD: &str = r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self' file:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>
  :root { color-scheme: light; font-family: "Segoe UI", "Microsoft YaHei", sans-serif; color: #182833; background: #f4f7f8; }
  body { margin: 0; line-height: 1.7; }
  main { max-width: 56rem; padding: 2.5rem clamp(1rem, 4vw, 3rem); margin: auto; background: #fff; }
  h1, h2, h3, h4 { line-height: 1.3; overflow-wrap: anywhere; }
  h1 { margin: 0 0 1.25rem; }
  a { color: #125e65; overflow-wrap: anywhere; }
  main > section { border-top: 1px solid #cdd9de; margin-top: 2rem; scroll-margin-top: 1rem; }
  :target > h2 { color: #125e65; }
  nav { padding: .7rem 1.3rem; background: #eef5f5; border-radius: .4rem; }
  nav h2 { margin: .4rem 0; }
  nav ol { margin: .5rem 0 1rem; padding-inline-start: 1.5rem; max-height: 50vh; overflow: auto; }
  img { max-width: 100%; height: auto; }
  pre, table { max-width: 100%; overflow: auto; }
  pre { padding: .8rem; background: #eef2f4; }
  code { font-family: Consolas, monospace; }
  table { display: block; border-collapse: collapse; }
  th, td { padding: .35rem .75rem; border: 1px solid #cad8de; }
  blockquote { padding-inline-start: 1rem; margin-inline-start: 0; border-inline-start: .2rem solid #86a7aa; }
  @media print { main { padding: 0; } nav ol { max-height: none; overflow: visible; } }
</style><title>"#;

fn push_escaped(output: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(ch),
        }
    }
}

enum LinkOutput {
    Standard,
    Download,
    AttachmentPath(String),
    Text,
}

fn push_markdown(
    output: &mut String,
    section: &HtmlSection<'_>,
    anchors: &HashSet<String>,
    attachments: &HashSet<&str>,
) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES;
    let mut links = Vec::new();
    let mut images = Vec::new();
    let events = Parser::new_ext(&section.markdown, options).filter_map(|event| match event {
        Event::Html(value) | Event::InlineHtml(value) => Some(Event::Text(value)),
        Event::Start(Tag::Link { ref dest_url, .. }) => {
            if attachments.contains(dest_url.as_ref()) {
                let extension = attachment_extension(dest_url);
                if raster_image(extension) || matches!(extension, "pdf" | "txt") {
                    links.push(LinkOutput::Download);
                    let mut tag = String::from("<a download href=\"");
                    push_escaped(&mut tag, dest_url);
                    tag.push_str("\">");
                    Some(Event::InlineHtml(tag.into()))
                } else {
                    // Readers can navigate file: links even when a download attribute is present.
                    let name = dest_url.rsplit('/').next().unwrap_or(dest_url);
                    links.push(LinkOutput::AttachmentPath(name.to_owned()));
                    None
                }
            } else if anchors.contains(dest_url.as_ref()) || web_link(dest_url) {
                links.push(LinkOutput::Standard);
                Some(event)
            } else {
                links.push(LinkOutput::Text);
                None
            }
        }
        Event::End(TagEnd::Link) => match links.pop() {
            Some(LinkOutput::Standard) => Some(event),
            Some(LinkOutput::Download) => Some(Event::InlineHtml("</a>".into())),
            Some(LinkOutput::AttachmentPath(name)) => {
                let mut note = String::from("（随行文件 <code>");
                push_escaped(&mut note, &name);
                note.push_str("</code>）");
                Some(Event::InlineHtml(note.into()))
            }
            _ => None,
        },
        Event::Start(Tag::Image { ref dest_url, .. }) => {
            let show = attachments.contains(dest_url.as_ref())
                && raster_image(attachment_extension(dest_url));
            images.push(show);
            show.then_some(event)
        }
        Event::End(TagEnd::Image) => images.pop().unwrap_or(false).then_some(event),
        Event::FootnoteReference(name) => Some(Event::FootnoteReference(
            format!("{}-{name}", section.id).into(),
        )),
        Event::Start(Tag::FootnoteDefinition(name)) => Some(Event::Start(Tag::FootnoteDefinition(
            format!("{}-{name}", section.id).into(),
        ))),
        event => Some(event),
    });
    html::push_html(output, events);
}

fn attachment_extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, extension)| extension)
}

fn raster_image(extension: &str) -> bool {
    matches!(extension, "png" | "jpg" | "jpeg" | "gif" | "webp")
}

fn web_link(destination: &str) -> bool {
    destination.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !rest.is_empty()
            && !rest.starts_with(['/', '\\', '#', '?'])
            && !rest.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    })
}
