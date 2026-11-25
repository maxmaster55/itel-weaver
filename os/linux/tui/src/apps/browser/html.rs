//! Structured HTML parser for the WeaverOS Browser.
//!
//! Turns raw HTML into a clean semantic document (`Document`) with:
//! - `<title>` and `<base href>`
//! - Headings (`h1..h6`), paragraphs, blockquotes, `<pre>`/`<code>`, lists, `<hr>`
//! - Inline & block `<a href>` links
//! - Full HTML `<form>` controls (text/search/password/hidden/checkbox/radio/select/textarea/submit)
//! - Inline `<img src alt>` references
//! - Full UTF-8 & Arabic RTL preservation + HTML5 named/numeric entity decoding
//! - Optional Reader Mode (`parse(html, base_url, true)`) focusing on `<main>` / `<article>`.
//!
//! Also provides `html_to_text` for backwards compatibility with `apps/reader.rs`.

use crate::net::resolve_url;

#[derive(Clone, Debug, PartialEq)]
pub struct FormDef {
    pub action: String,
    pub post: bool,
    pub hidden: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControlKind {
    Text { password: bool, placeholder: String },
    Textarea { placeholder: String },
    Checkbox { checked: bool },
    Radio { checked: bool, value: String },
    Select { options: Vec<(String, String)>, selected: usize },
    Submit { label: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormControl {
    pub form_idx: usize,
    pub name: String,
    pub value: String,
    pub kind: ControlKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading { level: u8, text: String, link: Option<String> },
    Paragraph { text: String },
    Link { text: String, href: String },
    Quote { text: String },
    Code { text: String },
    ListItem { bullet: String, text: String, link: Option<String> },
    Control(usize), // index into Document::controls
    Image { src: String, alt: String, link: Option<String> },
    Rule,
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub title: String,
    pub base_url: String,
    pub blocks: Vec<Block>,
    pub forms: Vec<FormDef>,
    pub controls: Vec<FormControl>,
    pub links: Vec<(String, String)>, // (label, resolved href)
    pub images: Vec<(String, String)>, // (resolved src, alt)
}

/// Most blocks one page may produce (bounds layout time and RAM).
pub const MAX_BLOCKS: usize = 2000;

/// The only way blocks are added, so no tag type can bypass the cap.
/// Returns false when the block was dropped.
fn push_block(doc: &mut Document, b: Block) -> bool {
    if doc.blocks.len() >= MAX_BLOCKS {
        return false;
    }
    doc.blocks.push(b);
    true
}

/// Decode a single HTML entity (without `&` and `;`), preserving full Unicode (including Arabic!).
pub fn decode_entity(e: &str) -> Option<char> {
    Some(match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" | "#39" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" | "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        "times" => '×',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "laquo" | "lsaquo" => '‹',
        "raquo" | "rsaquo" => '›',
        "check" => '✓',
        _ => {
            let n = e.strip_prefix('#')?;
            let c = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            match c {
                0x00a0 => ' ',
                0x200e | 0x200f | 0x200b | 0xfeff => return None,
                _ => char::from_u32(c)?,
            }
        }
    })
}

/// Decode all HTML entities in an attribute or text string.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '&' {
            if let Some(end) = (i + 1..(i + 12).min(chars.len())).find(|&j| chars[j] == ';') {
                let ent: String = chars[i + 1..end].iter().collect();
                if let Some(c) = decode_entity(&ent) {
                    out.push(c);
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Extract an HTML attribute's value (case-insensitive name) from a raw tag body.
fn attr(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    // skip tag name
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let ks = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let key = &tag[ks..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let vs = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = &tag[vs..i];
                if i < bytes.len() {
                    i += 1;
                }
                Some(v)
            } else {
                let vs = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                Some(&tag[vs..i])
            }
        } else {
            Some("")
        };
        if key.eq_ignore_ascii_case(name) {
            return val.map(unescape);
        }
    }
    None
}

fn has_attr(tag: &str, name: &str) -> bool {
    attr(tag, name).is_some()
}

/// Decode raw response bytes to UTF-8 (honoring UTF-8 first, falling back to Latin-1/Windows-1252).
pub fn decode_bytes(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.strip_prefix('\u{feff}').unwrap_or(s).to_string();
    }
    // Check if mostly valid UTF-8 with a few bad bytes vs Latin-1
    let lossy = String::from_utf8_lossy(raw);
    let repl = lossy.matches('\u{fffd}').count();
    if repl * 20 <= raw.len().max(1) {
        return lossy.into_owned();
    }
    // Latin-1 / Windows-1252 fallback
    raw.iter()
        .map(|&b| match b {
            0x80 => '€',
            0x85 => '…',
            0x91 | 0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            _ => b as char,
        })
        .collect()
}

/// Extract `<article>` or `<main>` slice for Reader Mode if it has substantial content.
fn reader_slice(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    for tag in ["<article", "<main"] {
        let close = if tag == "<article" { "</article>" } else { "</main>" };
        let mut best: Option<&str> = None;
        let mut from = 0;
        while let Some(pos) = lower[from..].find(tag) {
            let start = from + pos;
            let after = start + tag.len();
            from = after;
            let next_ch = lower.as_bytes().get(after).copied().unwrap_or(b' ');
            if !matches!(next_ch, b' ' | b'>' | b'\t' | b'\n' | b'\r') {
                continue;
            }
            if let Some(end_rel) = lower[after..].find(close) {
                let slice = &html[start..after + end_rel + close.len()];
                if slice.len() > 250 && best.is_none_or(|b| slice.len() > b.len()) {
                    best = Some(slice);
                }
            }
        }
        if let Some(b) = best {
            return b;
        }
    }
    html
}

/// Parse HTML into a structured `Document`.
pub fn parse(html: &str, page_url: &str, reader_mode: bool) -> Document {
    let mut doc = Document { base_url: page_url.to_string(), ..Default::default() };

    // Always extract <title> and <base href> from the full document first
    let lower_full = html.to_ascii_lowercase();
    if let Some(ts) = lower_full.find("<title") {
        if let Some(gt) = lower_full[ts..].find('>') {
            let s = ts + gt + 1;
            if let Some(te) = lower_full[s..].find("</title") {
                doc.title = collapse_ws(&unescape(&html[s..s + te]));
            }
        }
    }
    if let Some(bs) = lower_full.find("<base") {
        if let Some(gt) = lower_full[bs..].find('>') {
            if let Some(h) = attr(&html[bs + 1..bs + gt], "href") {
                if !h.is_empty() {
                    doc.base_url = resolve_url(page_url, &h);
                }
            }
        }
    }

    let src = if reader_mode { reader_slice(html) } else { html };
    let bytes = src.as_bytes();
    let mut i = 0;

    let mut skip_tag: Option<&'static str> = None;
    let mut in_pre = false;
    let mut in_quote = false;
    let mut heading: Option<u8> = None;
    let mut list_stack: Vec<Option<usize>> = Vec::new(); // None = ul, Some(n) = ol counter
    let mut in_li = false;
    let mut cur_link: Option<String> = None;
    let mut cur_link_text = String::new();
    let mut cur_form: Option<usize> = None;
    let mut in_button: Option<(String, String)> = None; // (name, value)
    let mut in_textarea: Option<usize> = None; // control index
    let mut in_select: Option<usize> = None; // control index
    let mut cur_option: Option<(String, bool, String)> = None; // (val, selected, label)
    let mut buf = String::new();
    let mut pending_bullet: Option<String> = None;
    let mut block_link: Option<String> = None;

    let flush_buf = |doc: &mut Document, buf: &mut String, heading: Option<u8>, in_pre: bool, in_quote: bool, in_li: bool, pending_bullet: &mut Option<String>, block_link: &mut Option<String>| {
        if doc.blocks.len() >= MAX_BLOCKS {
            buf.clear();
            return;
        }
        let text = if in_pre {
            buf.trim_matches('\n').to_string()
        } else {
            collapse_ws(buf)
        };
        buf.clear();
        if text.is_empty() {
            return;
        }
        let lnk = block_link.take();
        if let Some(lvl) = heading {
            push_block(doc, Block::Heading { level: lvl, text, link: lnk });
        } else if in_pre {
            push_block(doc, Block::Code { text });
        } else if in_quote {
            push_block(doc, Block::Quote { text });
        } else if in_li || pending_bullet.is_some() {
            let bullet = pending_bullet.take().unwrap_or_else(|| "•".into());
            push_block(doc, Block::ListItem { bullet, text, link: lnk });
        } else {
            push_block(doc, Block::Paragraph { text });
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // HTML comment
            if bytes[i..].starts_with(b"<!--") {
                if let Some(end) = src[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            let Some(gt_rel) = src[i + 1..].find('>') else { break };
            let raw_tag = &src[i + 1..i + 1 + gt_rel];
            i = i + 1 + gt_rel + 1;

            let trimmed = raw_tag.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
                continue;
            }
            let closing = trimmed.starts_with('/');
            let name: String = trimmed
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .map(|c| c.to_ascii_lowercase())
                .collect();

            if let Some(st) = skip_tag {
                if closing && name == st {
                    skip_tag = None;
                }
                continue;
            }

            if reader_mode && !closing && matches!(name.as_str(), "nav" | "footer" | "aside") {
                skip_tag = Some(match name.as_str() {
                    "nav" => "nav",
                    "footer" => "footer",
                    _ => "aside",
                });
                continue;
            }

            match name.as_str() {
                "script" | "style" | "head" | "svg" | "template" | "iframe" if !closing => {
                    skip_tag = Some(match name.as_str() {
                        "script" => "script",
                        "style" => "style",
                        "head" => "head",
                        "svg" => "svg",
                        "template" => "template",
                        _ => "iframe",
                    });
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    heading = if closing { None } else { name[1..].parse().ok() };
                }
                "pre" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    in_pre = !closing;
                }
                "blockquote" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    in_quote = !closing;
                }
                "ul" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    if closing {
                        list_stack.pop();
                    } else {
                        list_stack.push(None);
                    }
                }
                "ol" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    if closing {
                        list_stack.pop();
                    } else {
                        list_stack.push(Some(0));
                    }
                }
                "li" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    if closing {
                        in_li = false;
                        pending_bullet = None;
                    } else {
                        in_li = true;
                        pending_bullet = Some(match list_stack.last_mut() {
                            Some(Some(n)) => {
                                *n += 1;
                                format!("{n}.")
                            }
                            _ => "•".into(),
                        });
                    }
                }
                "hr" if !closing => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    push_block(&mut doc, Block::Rule);
                }
                "br" => {
                    if in_pre {
                        buf.push('\n');
                    } else if cur_link.is_none() {
                        flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    } else {
                        cur_link_text.push(' ');
                    }
                }
                "td" | "th" if !closing => {
                    if !buf.is_empty() && !buf.ends_with(" · ") && !buf.ends_with(' ') {
                        buf.push_str("  ");
                    }
                }
                "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "tr" | "table" | "dt" | "dd" | "figure" | "figcaption" => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                }
                "a" if !closing => {
                    if let Some(href) = attr(raw_tag, "href") {
                        let href = href.trim();
                        if !href.is_empty() && !href.starts_with('#') && !href.to_ascii_lowercase().starts_with("javascript:") && !href.to_ascii_lowercase().starts_with("mailto:") {
                            let resolved = resolve_url(&doc.base_url, href);
                            // If we're inside a heading or list item with no text yet, attach link to the block
                            if (heading.is_some() || in_li) && buf.trim().is_empty() {
                                block_link = Some(resolved.clone());
                            } else {
                                flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            }
                            cur_link = Some(resolved);
                            cur_link_text.clear();
                        }
                    }
                }
                "a" if closing => {
                    if let Some(href) = cur_link.take() {
                        let label = collapse_ws(&cur_link_text);
                        cur_link_text.clear();
                        if !label.is_empty() {
                            if doc.links.len() < 400 {
                                doc.links.push((label.clone(), href.clone()));
                            }
                            if block_link.as_deref() == Some(href.as_str()) {
                                buf.push_str(&label);
                            } else {
                                push_block(&mut doc, Block::Link { text: label, href });
                            }
                        }
                    }
                }
                "img" if !closing => {
                    let src_attr = attr(raw_tag, "src").or_else(|| attr(raw_tag, "data-src")).unwrap_or_default();
                    let alt = collapse_ws(&attr(raw_tag, "alt").unwrap_or_default());
                    let src_trimmed = src_attr.trim();
                    if !src_trimmed.is_empty() && !src_trimmed.starts_with("data:") {
                        let resolved = resolve_url(&doc.base_url, src_trimmed);
                        let low = resolved.to_ascii_lowercase();
                        // Skip obvious 1x1 tracking pixels / SVGs
                        let tiny = attr(raw_tag, "width").and_then(|w| w.parse::<u32>().ok()).is_some_and(|w| w <= 2)
                            || attr(raw_tag, "height").and_then(|h| h.parse::<u32>().ok()).is_some_and(|h| h <= 2);
                        if !tiny && !low.ends_with(".svg") && !low.contains(".svg?") {
                            flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            if doc.images.len() < 40 {
                                doc.images.push((resolved.clone(), alt.clone()));
                            }
                            push_block(&mut doc, Block::Image { src: resolved, alt: alt.clone(), link: cur_link.clone() });
                        } else if !alt.is_empty() && cur_link.is_some() {
                            cur_link_text.push_str(&alt);
                        }
                    } else if !alt.is_empty() && cur_link.is_some() {
                        cur_link_text.push_str(&alt);
                    }
                }
                "form" if !closing => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    let action = attr(raw_tag, "action").map(|a| resolve_url(&doc.base_url, &a)).unwrap_or_else(|| doc.base_url.clone());
                    let post = attr(raw_tag, "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
                    let idx = doc.forms.len();
                    doc.forms.push(FormDef { action, post, hidden: Vec::new() });
                    cur_form = Some(idx);
                }
                "form" if closing => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    cur_form = None;
                }
                "input" if !closing => {
                    let fidx = ensure_form(&mut doc, &mut cur_form);
                    let ty = attr(raw_tag, "type").unwrap_or_else(|| "text".into()).to_ascii_lowercase();
                    let cname = attr(raw_tag, "name").unwrap_or_default();
                    let val = attr(raw_tag, "value").unwrap_or_default();
                    let ph = attr(raw_tag, "placeholder").or_else(|| attr(raw_tag, "aria-label")).unwrap_or_default();
                    match ty.as_str() {
                        "hidden" => {
                            if !cname.is_empty() {
                                doc.forms[fidx].hidden.push((cname, val));
                            }
                        }
                        "submit" | "button" | "image" => {
                            flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            let label = if !val.is_empty() { val.clone() } else if !ph.is_empty() { ph } else { "Submit".into() };
                            let ci = doc.controls.len();
                            doc.controls.push(FormControl { form_idx: fidx, name: cname, value: val, kind: ControlKind::Submit { label } });
                            push_block(&mut doc, Block::Control(ci));
                        }
                        "checkbox" => {
                            flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            let ci = doc.controls.len();
                            let v = if val.is_empty() { "on".into() } else { val };
                            doc.controls.push(FormControl { form_idx: fidx, name: cname, value: v, kind: ControlKind::Checkbox { checked: has_attr(raw_tag, "checked") } });
                            push_block(&mut doc, Block::Control(ci));
                        }
                        "radio" => {
                            flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            let ci = doc.controls.len();
                            let v = if val.is_empty() { "on".into() } else { val };
                            doc.controls.push(FormControl { form_idx: fidx, name: cname, value: v.clone(), kind: ControlKind::Radio { checked: has_attr(raw_tag, "checked"), value: v } });
                            push_block(&mut doc, Block::Control(ci));
                        }
                        "reset" | "file" => {}
                        _ => {
                            flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                            let ci = doc.controls.len();
                            let placeholder = if !ph.is_empty() { ph } else if !cname.is_empty() { cname.clone() } else { "Enter text".into() };
                            doc.controls.push(FormControl { form_idx: fidx, name: cname, value: val, kind: ControlKind::Text { password: ty == "password", placeholder } });
                            push_block(&mut doc, Block::Control(ci));
                        }
                    }
                }
                "textarea" if !closing => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    let fidx = ensure_form(&mut doc, &mut cur_form);
                    let cname = attr(raw_tag, "name").unwrap_or_default();
                    let ph = attr(raw_tag, "placeholder").unwrap_or_else(|| if cname.is_empty() { "Text".into() } else { cname.clone() });
                    let ci = doc.controls.len();
                    doc.controls.push(FormControl { form_idx: fidx, name: cname, value: String::new(), kind: ControlKind::Textarea { placeholder: ph } });
                    push_block(&mut doc, Block::Control(ci));
                    in_textarea = Some(ci);
                }
                "textarea" if closing => {
                    in_textarea = None;
                }
                "select" if !closing => {
                    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                    let fidx = ensure_form(&mut doc, &mut cur_form);
                    let cname = attr(raw_tag, "name").unwrap_or_default();
                    let ci = doc.controls.len();
                    doc.controls.push(FormControl { form_idx: fidx, name: cname, value: String::new(), kind: ControlKind::Select { options: Vec::new(), selected: 0 } });
                    push_block(&mut doc, Block::Control(ci));
                    in_select = Some(ci);
                }
                "select" if closing => {
                    if let Some((val, sel, lbl)) = cur_option.take() {
                        push_option(&mut doc, in_select, val, sel, lbl);
                    }
                    in_select = None;
                }
                "option" if !closing && in_select.is_some() => {
                    if let Some((val, sel, lbl)) = cur_option.take() {
                        push_option(&mut doc, in_select, val, sel, lbl);
                    }
                    let val = attr(raw_tag, "value").unwrap_or_default();
                    let sel = has_attr(raw_tag, "selected");
                    cur_option = Some((val, sel, String::new()));
                }
                "option" if closing => {
                    if let Some((val, sel, lbl)) = cur_option.take() {
                        push_option(&mut doc, in_select, val, sel, lbl);
                    }
                }
                "button" if !closing => {
                    let ty = attr(raw_tag, "type").unwrap_or_else(|| "submit".into()).to_ascii_lowercase();
                    if ty != "reset" && (cur_form.is_some() || ty == "submit") {
                        flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
                        in_button = Some((attr(raw_tag, "name").unwrap_or_default(), attr(raw_tag, "value").unwrap_or_default()));
                        buf.clear();
                    }
                }
                "button" if closing => {
                    if let Some((cname, val)) = in_button.take() {
                        let fidx = ensure_form(&mut doc, &mut cur_form);
                        let label = collapse_ws(&buf);
                        buf.clear();
                        let label = if label.is_empty() { "Submit".into() } else { label };
                        let ci = doc.controls.len();
                        doc.controls.push(FormControl { form_idx: fidx, name: cname, value: val, kind: ControlKind::Submit { label } });
                        push_block(&mut doc, Block::Control(ci));
                    }
                }
                _ => {}
            }
            continue;
        }

        // Text run up to next '<'
        let next_lt = src[i..].find('<').map_or(bytes.len(), |p| i + p);
        let chunk = &src[i..next_lt];
        i = next_lt;
        if skip_tag.is_some() {
            continue;
        }
        let decoded = unescape(chunk);
        if let Some(ci) = in_textarea {
            doc.controls[ci].value.push_str(&decoded);
        } else if let Some((_, _, ref mut lbl)) = cur_option {
            lbl.push_str(&decoded);
        } else if cur_link.is_some() && in_button.is_none() {
            cur_link_text.push_str(&decoded);
        } else {
            buf.push_str(&decoded);
        }
    }

    flush_buf(&mut doc, &mut buf, heading, in_pre, in_quote, in_li, &mut pending_bullet, &mut block_link);
    doc
}

fn ensure_form(doc: &mut Document, cur_form: &mut Option<usize>) -> usize {
    if let Some(i) = *cur_form {
        return i;
    }
    let i = doc.forms.len();
    doc.forms.push(FormDef { action: doc.base_url.clone(), post: false, hidden: Vec::new() });
    *cur_form = Some(i);
    i
}

fn push_option(doc: &mut Document, in_select: Option<usize>, val: String, sel: bool, lbl: String) {
    let Some(ci) = in_select else { return };
    let label = collapse_ws(&lbl);
    let value = if val.is_empty() { label.clone() } else { val };
    let label = if label.is_empty() { value.clone() } else { label };
    if let ControlKind::Select { options, selected } = &mut doc.controls[ci].kind {
        let idx = options.len();
        options.push((value.clone(), label));
        if sel || idx == 0 {
            *selected = idx;
            doc.controls[ci].value = value;
        }
    }
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                space = true;
            }
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

/// Build the `(url, post_body_opt)` for submitting `form_idx` (optionally including the clicked submit button).
pub fn build_form_submit(doc: &Document, form_idx: usize, submit_ctrl: Option<usize>) -> Option<(String, Option<Vec<u8>>)> {
    let form = doc.forms.get(form_idx)?;
    let mut fields: Vec<(String, String)> = form.hidden.clone();
    for (ci, c) in doc.controls.iter().enumerate() {
        if c.form_idx != form_idx || c.name.is_empty() {
            continue;
        }
        match &c.kind {
            ControlKind::Text { .. } | ControlKind::Textarea { .. } => fields.push((c.name.clone(), c.value.clone())),
            ControlKind::Checkbox { checked } if *checked => fields.push((c.name.clone(), c.value.clone())),
            ControlKind::Radio { checked, value } if *checked => fields.push((c.name.clone(), value.clone())),
            ControlKind::Select { options, selected } => {
                if let Some((v, _)) = options.get(*selected) {
                    fields.push((c.name.clone(), v.clone()));
                }
            }
            ControlKind::Submit { .. } if submit_ctrl == Some(ci) => fields.push((c.name.clone(), c.value.clone())),
            _ => {}
        }
    }
    let encoded = super::http::encode_form(&fields);
    if form.post {
        Some((form.action.clone(), Some(encoded.into_bytes())))
    } else {
        let base = form.action.split('#').next().unwrap_or(&form.action);
        let sep = if base.contains('?') { '&' } else { '?' };
        let url = if encoded.is_empty() { base.to_string() } else { format!("{base}{sep}{encoded}") };
        Some((url, None))
    }
}

/// Plain-text extraction of HTML (kept for `apps/reader.rs` EPUB chapters and tests),
/// now preserving full UTF-8 / Arabic text!
pub fn html_to_text(html: &str, links: &mut Vec<String>) -> String {
    let doc = parse(html, "http://local/", false);
    let mut out = String::with_capacity(html.len() / 3);
    for b in &doc.blocks {
        match b {
            Block::Heading { text, .. } => {
                if !out.is_empty() && !out.ends_with("\n\n") {
                    out.push('\n');
                }
                out.push_str(text);
                out.push_str("\n\n");
            }
            Block::Paragraph { text } | Block::Quote { text } | Block::Code { text } => {
                out.push_str(text);
                out.push_str("\n\n");
            }
            Block::Link { text, href } => {
                if links.len() < 200 {
                    links.push(href.clone());
                    out.push_str(&format!("{text}[{}]\n", links.len()));
                } else {
                    out.push_str(text);
                    out.push('\n');
                }
            }
            Block::ListItem { bullet, text, .. } => {
                out.push_str(&format!("{bullet} {text}\n"));
            }
            Block::Rule => out.push_str("---\n"),
            _ => {}
        }
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_links_forms_images_and_arabic() {
        let html = r#"
        <html><head><title>مرحبا &amp; Hello</title></head>
        <body>
          <h1>Main &mdash; Title</h1>
          <p>Read <a href="/news/1">Breaking News</a> today.</p>
          <form action="/search" method="GET">
            <input type="hidden" name="kl" value="wt-wt">
            <input type="search" name="q" value="weaver" placeholder="Search">
            <input type="submit" value="Go">
          </form>
          <img src="/pic.jpg" alt="Photo">
          <p>السلام عليكم</p>
        </body></html>"#;
        let doc = parse(html, "https://site.test/dir/page.html", false);
        assert_eq!(doc.title, "مرحبا & Hello");
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::Heading { level: 1, text, .. } if text == "Main — Title")));
        assert_eq!(doc.links.len(), 1);
        assert_eq!(doc.links[0], ("Breaking News".into(), "https://site.test/news/1".into()));
        assert_eq!(doc.images.len(), 1);
        assert_eq!(doc.images[0], ("https://site.test/pic.jpg".into(), "Photo".into()));
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::Paragraph { text } if text == "السلام عليكم")));
        // Form submit builds GET query string including hidden field
        let (u, body) = build_form_submit(&doc, 0, None).unwrap();
        assert_eq!(u, "https://site.test/search?kl=wt-wt&q=weaver");
        assert!(body.is_none());
    }

    #[test]
    fn handles_trailing_angle_bracket_without_panic() {
        let mut links = Vec::new();
        let _ = html_to_text("hello <", &mut links);
        let _ = parse("hello <", "https://example.com/", false);
    }

    #[test]
    fn reader_mode_focuses_on_article() {
        let body = "This is the real article text with plenty of words so that reader mode recognizes it as the main content of the page and keeps it cleanly separated from navigation links and sidebars. ".repeat(3);
        let html = format!("<html><body><nav><a href='/a'>Menu</a></nav><article><h1>Story</h1><p>{body}</p></article><footer>Copyright</footer></body></html>");
        let doc = parse(&html, "https://example.com/", true);
        assert!(!doc.links.iter().any(|(l, _)| l == "Menu"));
        assert!(doc.blocks.iter().any(|b| matches!(b, Block::Heading { text, .. } if text == "Story")));
    }

    #[test]
    fn block_cap_holds_for_every_block_kind() {
        let page = format!("<body>{}{}{}</body>", "<hr>".repeat(5000), "<img src=\"/a.png\">".repeat(5000), "<form><input type=\"submit\"></form>".repeat(3000));
        let doc = parse(&page, "https://site.test/", false);
        assert!(doc.blocks.len() <= MAX_BLOCKS, "{}", doc.blocks.len());
    }
}
