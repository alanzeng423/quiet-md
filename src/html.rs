//! Document → one self-contained HTML page (images inlined as data URIs,
//! equations as MathML). WebKit lays it out for 下载为 → PDF and 打印.

use crate::model::*;
use crate::theme;
use crate::themes::{self, Kind, LineStyle, Style};
use gpui::Hsla;
use std::fmt::Write;

pub struct Options<'a> {
    /// Titles of the document's child pages (what 子页面列表 shows).
    pub sub_pages: &'a [String],
    pub style: &'a crate::themes::Style,
}

/// The page's look, drawn from the craft base. `$key:value$` is a value a theme
/// sets (`themes::PROPS` keys; `key|fallback` names what stands in when the theme
/// leaves it unset): it stays as written while the theme and 文档字体 / 正文字号
/// give what craft gives, so a craft document exports as it always has.
const CSS: &str = r#"
* { box-sizing: border-box; }
html { -webkit-print-color-adjust: exact; print-color-adjust: exact; }
body { margin: 0; color: $page.color:#1f2225$; font: $page.size:15px$/$page.line:22px$ $page.font:-apple-system, "SF Pro Text", "PingFang SC", sans-serif$; word-wrap: break-word; }
.cover { height: 200px; margin-bottom: 24px; background-size: cover; background-position: center; border-radius: 12px; }
.icon { font-size: 48px; line-height: 56px; margin-bottom: 8px; }
h1.title { font-size: $title.size:21px$; line-height: $title.line:27px$; font-weight: $title.weight:700$; margin: 0 0 16px; padding-bottom: 16px; border-bottom: 1px solid rgba(0,0,0,0.045); }
.b { margin: $p.gap:13px$ 0; min-height: $page.line:22px$; }
.h { font-weight: 600; }
.h1 { font-size: $h1.size:21px$; line-height: $h1.line:27px$; font-weight: $h1.weight:700$; margin-top: $h1.mt:48px$; margin-bottom: $h1.mb:16px$; }
.h2 { font-size: $h2.size:19px$; line-height: $h2.line:25px$; font-weight: $h2.weight:700$; margin-top: $h2.mt:36px$; margin-bottom: $h2.mb:16px$; }
.h3 { font-size: $h3.size:18px$; line-height: $h3.line:24px$; margin-top: $h3.mt:28px$; margin-bottom: $h3.mb:12px$; }
.h4 { font-size: $h4.size:16px$; line-height: $h4.line:25px$; margin-top: $h4.mt:16px$; margin-bottom: $h4.mb:16px$; }
.h5, .h6, .h7, .h8, .h9 { font-size: $h5.size:15px$; margin-top: $h5.mt:13px$; }
.hn { margin-right: 6px; color: #737477; }
.li { display: flex; margin: $p.gap:13px$ 0; }
.mk { flex: none; min-width: 18px; margin-right: 6px; color: $number.color|inherit:#1f2225$; white-space: nowrap; }
.dot { flex: none; width: 24px; display: flex; padding-left: 5px; align-items: center; height: $page.line:22px$; }
.dot i { display: block; width: 5px; height: 5px; border-radius: 50%; background: $bullet.color|page.color:#1f2225$; }
.dot i.d1 { background: none; border: 1px solid $bullet.color|page.color:#1f2225$; }
.dot i.d2 { border-radius: 1px; width: 4.5px; height: 4.5px; }
.box { flex: none; width: $task.size:17px$; height: $task.size:17px$; margin: 2.5px 8px 0 0; border: 1px solid $task.border|page.color:rgba(0,0,0,0.22)$; border-radius: $task.radius:5px$; }
.box.on { background: $task.checked|transparent:#3a85f7$; border-color: $task.checked|task.border:#3a85f7$; position: relative; }
.box.on::after { content: ""; position: absolute; left: 5px; top: 2px; width: 4px; height: 8px; border: solid $task.check|currentColor:#fff$; border-width: 0 2px 2px 0; transform: rotate(45deg); }
.done { color: $done.color|inherit:rgba(31,34,37,0.5)$; text-decoration: $done.strike:line-through$; }
.lb { flex: 1; min-width: 0; }
.lb > .li:first-child, .lb > .b:first-child { margin-top: 0; }
.kids { padding-left: $list.indent:25px$; }
.quote { border-left: $quote.bar:4px$ solid $quote.bar-color|page.color:rgba(31,34,37,0.82)$; padding-left: $quote.indent:12px$; margin: $p.gap:13px$ 0; }
.callout { display: flex; border: $callout.border:1px$ solid; border-radius: $callout.radius:4px$; padding: $callout.pad-y:12px$ $callout.pad-x:14px$; margin: 16px 0; }
.callout .em { flex: none; width: 22px; margin-right: 10px; font-size: 18px; }
.callout .cb { flex: 1; min-width: 0; }
.callout .cb > :first-child { margin-top: 0; } .callout .cb > :last-child { margin-bottom: 0; }
pre { margin: 16px 0; padding: 12px 16px; background: $pre.bg|transparent:#fbfbfb$; border: 1px solid $pre.border|transparent:#eaebeb$; border-radius: $pre.radius:6px$; font: $pre.size:13px$/$pre.line:20px$ $pre.font:ui-monospace, "SF Mono", Menlo, monospace$; color: $pre.color|inherit:#4c4d50$; white-space: pre-wrap; word-break: break-all; }
.cap { margin-top: -8px; margin-bottom: $p.gap:13px$; font-size: 13px; line-height: 20px; font-weight: 300; color: #7e8287; text-align: center; }
.lang { font-size: 12px; color: #737477; margin-bottom: 6px; font-family: -apple-system, "PingFang SC", sans-serif; }
hr { border: none; height: 2px; margin: 11px 0; background: radial-gradient(circle, rgba(31,34,37,0.5) 0.75px, transparent 1px) 0 0 / 5px 2px repeat-x; }
.img { margin: $p.gap:13px$ 0; }
.board { margin: $p.gap:13px$ 0; text-align: center; } .board svg { max-width: 100%; height: auto; vertical-align: top; }
.img img { max-width: 100%; vertical-align: top; border-radius: 5px; }
.img .cap { margin-top: 6px; }
.crop { display: inline-block; overflow: hidden; max-width: 100%; vertical-align: top; border-radius: 5px; }
.crop img { max-width: none; border-radius: 0; }
table { border-collapse: separate; border-spacing: 0; margin: 16px 0; table-layout: fixed; max-width: 100%; }
td, th { border-right: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; border-bottom: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; padding: 9px 10px; font-size: $table.size:14px$; line-height: $table.line-height:20px$; vertical-align: top; text-align: left; font-weight: normal; }
tr:first-child > * { border-top: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; }
tr > :first-child { border-left: 1px solid $table.line|page.color:rgba(0,0,0,0.09)$; }
tr:first-child > :first-child { border-top-left-radius: 5px; } tr:first-child > :last-child { border-top-right-radius: 5px; }
tr:last-child > :first-child { border-bottom-left-radius: 5px; } tr:last-child > :last-child { border-bottom-right-radius: 5px; }
td > .b, th > .b, td > .li, th > .li { margin: 0; min-height: $table.line-height:20px$; }
th { background: $th.bg|transparent:#f8f8f8$; }
.grid { display: flex; gap: 16px; margin: $p.gap:13px$ 0; }
.col { min-width: 0; }
.subpages { border: 1px solid rgba(0,0,0,0.08); border-radius: 5px; padding: 4px; margin: $p.gap:13px$ 0; }
.subpages div { padding: 4px 8px; font-size: 14px; line-height: 22px; }
.countdown { display: flex; justify-content: center; align-items: flex-start; padding: 20px 0 16px; margin: $p.gap:13px$ 0; border: 1px solid rgba(0,0,0,0.08); border-radius: 5px; color: var(--cd); }
.countdown span { display: flex; flex-direction: column; align-items: center; }
.countdown span b { min-width: 40px; padding: 0 6px; height: 52px; line-height: 52px; border-radius: 8px; background: var(--cd); color: #fff; font-size: 26px; text-align: center; }
.countdown span i { margin-top: 4px; font-style: normal; font-size: 13px; line-height: 20px; }
.countdown .sep { width: 16px; height: 54px; line-height: 46px; font-size: 28px; text-align: center; }
.raw { margin: $p.gap:13px$ 0; padding: 8px 12px; background: #f7f7f7; border-radius: 5px; color: #737477; font-size: 13px; }
code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 0.875em; background: $code.bg|transparent:#f8f8f8$; border: 1px solid $code.border|transparent:#e2e3e3$; border-radius: $code.radius:3px$; padding: 0 $code.pad:3.5px$; }
a { color: $a.color|inherit:#0f5492$; text-decoration: $a.underline:underline$; text-underline-offset: 2px; }
.mathb { margin: $p.gap:13px$ 0; text-align: center; }
.bgb { border-radius: 3px; margin: 0 -7px; padding: 9px 7px; }
"#;

/// The document as a standalone page, always in the light colours (it is printed or opened elsewhere).
pub fn to_html(doc: &Document, opts: &Options) -> String { crate::theme::light(|| page(doc, opts)) }

fn page(doc: &Document, opts: &Options) -> String {
    let title = crate::settings::display_title(&doc.title.text);
    let sheet = sheet(opts.style);
    let mut out = String::new();
    let _ = write!(out, "<!DOCTYPE html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; base-uri 'none'\"><title>{}</title><style>{sheet}</style></head><body>", esc(&title));
    if let Some(c) = &doc.cover
        && let Some(uri) = data_uri(&c.src)
    {
        let _ = write!(out, "<div class=\"cover\" style=\"background-image:url('{uri}')\"></div>");
    }
    if let Some(i) = &doc.icon {
        let _ = write!(out, "<div class=\"icon\">{}</div>", esc(i));
    }
    let _ = write!(out, "<h1 class=\"title\">{}</h1>", esc(&title));
    let w = Writer { opts, headings: crate::editor::core::heading_orders(&doc.blocks) };
    w.blocks(&doc.blocks, 0, &mut out);
    out.push_str("</body></html>\n");
    out
}


/// The stylesheet for theme `st` at the reader's 文档字体 and 正文字号: `CSS` with each
/// value the theme changes from craft's filled in, then what `CSS` doesn't set.
fn sheet(st: &Style) -> String {
    let base = Style::plain(false);
    let v = Values { st, base: &base };
    let mut out = String::with_capacity(CSS.len() + 512);
    let mut rest = CSS;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let (slot, after) = rest[i + 1..].split_once('$').unwrap_or((&rest[i + 1..], ""));
        let (key, literal) = slot.split_once(':').unwrap_or((slot, ""));
        out.push_str(&v.slot(key, literal).unwrap_or_else(|| literal.to_string()));
        rest = after;
    }
    out.push_str(rest);
    v.extra(&mut out);
    out
}

struct Values<'a> { st: &'a Style, base: &'a Style }

impl Values<'_> {
    /// What slot `key` (`key|fallback`) holds for this theme, `None` while it gives what craft gives.
    fn slot(&self, key: &str, literal: &str) -> Option<String> {
        let (key, fallback) = key.split_once('|').unwrap_or((key, "inherit"));
        let (st, base) = (self.st, self.base);
        let kind = themes::PROPS.iter().find(|p| p.key == key).map(|p| p.kind)?;
        match kind {
            Kind::Color => {
                let c = st.color(key);
                if rgba8(c) == rgba8(base.color(key)) { return None }
                Some(match c { Some(c) => css(c), None => match fallback.contains('.') { true => st.color(fallback).map_or_else(|| "inherit".into(), css), false => fallback.into() } })
            }
            Kind::Font => {
                let f = if key == "pre.font" { st.font(key) } else { themes::doc_font_in(st, key) };
                (f != base.font(key)).then(|| font_stack(f, key == "pre.font"))
            }
            Kind::Len | Kind::Weight => {
                // the title and headings are one scale: a theme that sizes any of them gives all of their metrics (feishu's
                // title is craft's 34, its h1 its own 26, and the page's 21px title came out smaller than the h1)
                let scale = key.starts_with("title.") || key.starts_with('h') && key[1..].starts_with(|c: char| c.is_ascii_digit());
                let own = st.num(key) != base.num(key) || scale && ["title.size", "h1.size", "h2.size", "h3.size", "h4.size", "h5.size"].iter().any(|k| st.num(k) != base.num(k));
                let lit = literal.strip_suffix("px").and_then(|n| n.parse::<f32>().ok());
                // a type metric keeps the page's own size until the theme changes it, and follows 正文字号 like the note
                let n = match lit {
                    Some(lit) if scaled(key) => themes::doc_len_in(st, if own { st.num(key) } else { lit }),
                    _ if own => st.num(key),
                    _ => return None,
                };
                if !own && Some(n) == lit { return None }
                Some(if literal.ends_with("px") { format!("{}px", css_num(n)) } else { css_num(n) })
            }
            Kind::Strike => (st.flag(key) != base.flag(key)).then(|| if st.flag(key) { "line-through" } else { "none" }.into()),
            Kind::Underline => (st.flag(key) != base.flag(key)).then(|| if st.flag(key) { "underline" } else { "none" }.into()),
            _ => None,
        }
    }

    /// Values `CSS` leaves to the browser (or sets once for every level), written out where the theme or the reader's settings differ from craft's.
    fn extra(&self, out: &mut String) {
        let (st, base) = (self.st, self.base);
        let len = |k: &str| themes::doc_len_in(st, st.num(k));
        let body = themes::doc_font_in(st, "page.font");
        if rgba8(st.color("page.bg")) != rgba8(base.color("page.bg")) && let Some(c) = st.color("page.bg") {
            let _ = write!(out, "body{{background:{}}}", css(c));
        }
        let mut rule = |sel: &str, decls: Vec<(&str, Option<String>)>| {
            let decls: Vec<_> = decls.into_iter().filter_map(|(p, v)| v.map(|v| format!("{p}:{v}"))).collect();
            if !decls.is_empty() { let _ = write!(out, "{sel}{{{}}}", decls.join(";")); }
        };
        let font = |k: &str| { let f = themes::doc_font_in(st, k); (f != body).then(|| font_stack(f, false)) };
        let color = |k: &str| st.color(k).filter(|c| rgba8(Some(*c)) != rgba8(base.color(k))).map(css);
        rule("h1.title", vec![("font-family", font("title.font")), ("color", color("title.color"))]);
        for l in 1..=9 {
            let h = |p: &str| format!("h{l}.{p}");
            // `.h5` sets h5 … h9 together, and h3 … h9 take `.h`'s weight: a level that differs is written on its own
            let differs = |p: &str, n: f32| (l > 5 && st.num(&h(p)) != st.num(&format!("h5.{p}"))).then(|| format!("{}px", css_num(n)));
            let weight = (l > 2 && st.num(&h("weight")) != base.num(&h("weight"))).then(|| css_num(st.num(&h("weight"))));
            let line = (l >= 5 && len(&h("line")) != len("page.line")).then(|| format!("{}px", css_num(len(&h("line")))));
            rule(&format!(".h{l}"), vec![
                ("font-family", font(&h("font"))), ("color", color(&h("color"))), ("font-weight", weight), ("line-height", line),
                ("font-size", differs("size", len(&h("size")))), ("margin-top", differs("mt", st.num(&h("mt")))),
                ("margin-bottom", (l >= 5 && st.num(&h("mb")) != st.num("p.gap")).then(|| format!("{}px", css_num(st.num(&h("mb")))))),
            ]);
        }
        rule("strong", vec![("font-weight", (st.num("strong.weight") != 700.).then(|| css_num(st.num("strong.weight")))), ("color", color("strong.color"))]);
        rule("em", vec![("color", color("em.color"))]);
        rule("code", vec![("color", color("code.color"))]);
        rule("a", vec![("text-decoration-color", color("a.underline-color"))]);
        rule(".quote", vec![("color", color("quote.color")), ("font-style", st.flag("quote.italic").then(|| "italic".into()))]);
        let hr = |s: &Style| (s.line("hr.style"), s.num("hr.width"), rgba8(s.color("hr.color")));
        if hr(st) != hr(base) {
            let style = match st.line("hr.style") { LineStyle::Dotted => "dotted", LineStyle::Solid => "solid", LineStyle::Dashed => "dashed" };
            let c = st.color("hr.color").or(st.color("page.color")).map(css).unwrap_or_default();
            let _ = write!(out, "hr{{height:0;background:none;border-top:{}px {style} {c}}}", css_num(st.num("hr.width")));
        }
    }
}

/// A colour as a theme file writes it (8 bits a channel), to compare.
fn rgba8(c: Option<Hsla>) -> Option<[u8; 4]> { c.map(|c| { let c = c.to_rgb(); [c.r, c.g, c.b, c.a].map(|v| (v * 255.).round() as u8) }) }

/// Type metrics, which 正文字号 scales.
fn scaled(key: &str) -> bool { key.ends_with(".size") && key != "task.size" || key.ends_with(".line") || key == "table.line-height" }

/// Family `f` with fallbacks for what it lacks (CJK, or a monospace face).
fn font_stack(f: &str, mono: bool) -> String {
    let fallback = if mono { "ui-monospace, Menlo, monospace" } else { "-apple-system, \"PingFang SC\", sans-serif" };
    match f {
        themes::SYSTEM => fallback.into(),
        ".AppleSystemUIFontMonospaced" => "ui-monospace, \"SF Mono\", Menlo, monospace".into(),
        _ => format!("{}, {fallback}", css_font(f)),
    }
}

struct Writer<'a> {
    opts: &'a Options<'a>,
    headings: rustc_hash::FxHashMap<BlockId, String>,
}

impl Writer<'_> {
    fn blocks(&self, list: &[Block], depth: usize, out: &mut String) {
        for (i, b) in list.iter().enumerate() {
            self.block(b, list, i, depth, out);
        }
    }

    fn block(&self, b: &Block, siblings: &[Block], idx: usize, depth: usize, out: &mut String) {
        // A block background wraps the block and its children.
        match b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| self.opts.style.named("background", &c.0)) {
            Some(fill) => {
                let _ = write!(out, "<div class=\"bgb\" style=\"background:{}\">", css(fill));
                self.block_body(b, siblings, idx, depth, out);
                out.push_str("</div>");
            }
            None => self.block_body(b, siblings, idx, depth, out),
        }
    }

    fn block_body(&self, b: &Block, siblings: &[Block], idx: usize, depth: usize, out: &mut String) {
        let align = match b.align {
            Align::Left => "",
            Align::Center => " style=\"text-align:center\"",
            Align::Right => " style=\"text-align:right\"",
            Align::Justify => " style=\"text-align:justify\"",
        };
        match &b.kind {
            BlockKind::Text => {
                // A paragraph holding just a display equation.
                if let Some(src) = lone_equation(&b.text)
                    && crate::editor::math::is_block(&src)
                {
                    let _ = write!(out, "<div class=\"mathb\">{}</div>", math(&src));
                } else {
                    let _ = write!(out, "<div class=\"b\"{align}>{}</div>", inline(&b.text, self.opts.style));
                }
                self.kids(b, depth, out);
            }
            BlockKind::Heading { level, .. } => {
                let n = self.headings.get(&b.id).map(|n| format!("<span class=\"hn\">{}</span>", esc(n))).unwrap_or_default();
                let _ = write!(out, "<div class=\"b h h{}\"{align}>{n}{}</div>", level.clamp(&1, &9), inline(&b.text, self.opts.style));
                self.kids(b, depth, out);
            }
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                let (marker, body_class) = match b.kind {
                    BlockKind::Bullet => (format!("<span class=\"dot\"><i class=\"d{}\"></i></span>", depth % 3), ""),
                    BlockKind::Ordered { .. } => (
                        format!(
                            "<span class=\"mk\">{}</span>",
                            crate::editor::core::ordered_marker(crate::editor::core::ordered_number(siblings, idx), depth)
                        ),
                        "",
                    ),
                    BlockKind::Todo { done } => (format!("<span class=\"box{}\"></span>", if done { " on" } else { "" }), if done { " done" } else { "" }),
                    _ => unreachable!(),
                };
                let _ = write!(out, "<div class=\"li\">{marker}<div class=\"lb\"><div class=\"{}\"{align}>{}</div>", body_class.trim(), inline(&b.text, self.opts.style));
                if !b.children.is_empty() {
                    out.push_str("<div>");
                    self.blocks(&b.children, depth + 1, out);
                    out.push_str("</div>");
                }
                out.push_str("</div></div>");
            }
            BlockKind::Code { lang, caption, .. } => {
                out.push_str("<pre>");
                if lang != "Plain Text" {
                    let _ = write!(out, "<div class=\"lang\">{}</div>", esc(lang));
                }
                out.push_str(&code(lang, &b.text.text));
                out.push_str("</pre>");
                if let Some(c) = caption.as_ref().filter(|c| !c.is_empty()) {
                    let _ = write!(out, "<div class=\"cap\">{}</div>", esc(c));
                }
            }
            BlockKind::Quote => {
                out.push_str("<div class=\"quote\">");
                self.blocks(&b.children, depth, out);
                out.push_str("</div>");
            }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                // no colour of its own: what the editor draws, the feishu base's light orange or craft's
                let st = self.opts.style;
                let (fill, line) = if st.feishu { (st.named("callout", "light-orange"), st.callout_border("orange")) } else { (None, None) };
                let fill = bg.as_ref().and_then(|c| st.named("callout", &c.0)).or(fill).unwrap_or(theme::c(theme::craft::O50));
                let line = border.as_ref().and_then(|c| st.callout_border(&c.0)).or(line).unwrap_or(theme::c(theme::craft::O200));
                let color = text_color.as_ref().and_then(|c| self.opts.style.named("color", &c.0)).map(|c| format!("color:{};", css(c))).unwrap_or_default();
                let _ = write!(
                    out,
                    "<div class=\"callout\" style=\"background:{};border-color:{};{color}\"><span class=\"em\">{}</span><div class=\"cb\">",
                    css(fill),
                    css(line),
                    esc(emoji)
                );
                self.blocks(&b.children, depth, out);
                out.push_str("</div></div>");
            }
            BlockKind::Divider => out.push_str("<hr>"),
            BlockKind::Image { src, width, height, caption, crop, .. } => {
                let _ = write!(out, "<div class=\"img\"{align}>");
                match data_uri(src) {
                    Some(uri) => out.push_str(&image(&uri, *width, *height, *crop)),
                    None => {
                        let _ = write!(out, "<div class=\"raw\">{}</div>", esc(crate::settings::tr("图片不可用", "Image unavailable")));
                    }
                }
                if let Some(c) = caption.as_ref().filter(|c| !c.is_empty()) {
                    let _ = write!(out, "<div class=\"cap\">{}</div>", esc(c));
                }
                out.push_str("</div>");
            }
            BlockKind::Table(t) => self.table(t, out),
            BlockKind::Grid => {
                out.push_str("<div class=\"grid\">");
                let total: f32 = b.children.iter().map(|c| if let BlockKind::Column { ratio } = c.kind { ratio } else { 1. }).sum::<f32>().max(0.01);
                for col in &b.children {
                    let ratio = if let BlockKind::Column { ratio } = col.kind { ratio } else { 1. };
                    let _ = write!(out, "<div class=\"col\" style=\"flex:{:.4} 1 0\">", ratio / total);
                    self.blocks(&col.children, depth, out);
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            BlockKind::Column { .. } => self.blocks(&b.children, depth, out),
            BlockKind::File(f) => {
                let _ = write!(out, "<div class=\"b\"{align}>{}", esc(&f.name));
                out.push_str("</div>");
            }
            // A 数据库 as a plain table of the view it shows.
            BlockKind::DataTable(t) => {
                let grid = fdl_core::table::block_grid(&crate::store::Store::active_dir(), t);
                if !grid.is_empty() {
                    out.push_str("<table>");
                    for (i, row) in grid.iter().enumerate() {
                        out.push_str("<tr>");
                        for cell in row { let _ = write!(out, "<{0}>{1}</{0}>", if i == 0 { "th" } else { "td" }, esc(cell)); }
                        out.push_str("</tr>");
                    }
                    out.push_str("</table>");
                }
            }
            // A 画板 as an inline SVG of its scene (images inlined).
            BlockKind::Board(bd) => {
                if !bd.elements.is_empty() {
                    let _ = write!(out, "<div class=\"board\">{}</div>", bd.svg_in(&crate::store::Store::active_dir()));
                }
            }
            BlockKind::Countdown(c) => {
                // The add-on's face as of the export.
                let left = c.remaining(crate::time::now_ms());
                let parts = [(left / 86_400, crate::settings::text("天")), (left / 3600 % 24, crate::settings::text("时")), (left / 60 % 60, crate::settings::text("分")), (left % 60, crate::settings::text("秒"))];
                let _ = write!(out, "<div class=\"countdown\" style=\"--cd:{}\">", esc(&c.color));
                for (i, (v, unit)) in parts.iter().enumerate() {
                    if i > 0 {
                        out.push_str("<b class=\"sep\">:</b>");
                    }
                    let _ = write!(out, "<span><b>{v:02}</b><i>{unit}</i></span>");
                }
                out.push_str("</div>");
            }
            BlockKind::SubPageList => {
                out.push_str("<div class=\"subpages\">");
                for t in self.opts.sub_pages {
                    let _ = write!(out, "<div>📄 {}</div>", esc(&crate::settings::display_title(t)));
                }
                out.push_str("</div>");
            }
            BlockKind::Raw { xml, .. } => match crate::docxml::raw_summary(xml) {
                (text, Some(link)) if crate::paste::link_ok(&link) => {
                    let label = if text.is_empty() { &link } else { &text };
                    let _ = write!(out, "<div class=\"raw\"><a href=\"{}\">{}</a></div>", esc(&link), esc(label));
                }
                (text, _) if !text.is_empty() => {
                    let _ = write!(out, "<div class=\"raw\">{}</div>", esc(&text).replace('\n', "<br>"));
                }
                _ => {}
            },
        }
    }

    fn kids(&self, b: &Block, depth: usize, out: &mut String) {
        if b.children.is_empty() {
            return;
        }
        out.push_str("<div class=\"kids\">");
        self.blocks(&b.children, depth + 1, out);
        out.push_str("</div>");
    }

    fn table(&self, t: &Table, out: &mut String) {
        let total: f32 = t.col_widths.iter().sum();
        // a table nobody sized fills the page (`Table::fits`), its columns shared equally
        if t.fits() {
            let _ = write!(out, "<table style=\"width:100%\"><colgroup>");
            for _ in &t.col_widths {
                let _ = write!(out, "<col style=\"width:{:.4}%\">", 100. / t.ncols() as f32);
            }
        } else {
            let _ = write!(out, "<table style=\"width:{total:.0}px\"><colgroup>");
            for w in &t.col_widths {
                let _ = write!(out, "<col style=\"width:{w:.0}px\">");
            }
        }
        out.push_str("</colgroup>");
        for (r, row) in t.rows.iter().enumerate() {
            out.push_str("<tr>");
            for (c, cell) in row.iter().enumerate() {
                if cell.is_covered() {
                    continue;
                }
                let head = r < t.header_rows || (t.header_col && c == 0);
                let tag = if head { "th" } else { "td" };
                let mut style = String::new();
                if let Some(bg) = cell.bg.as_ref().and_then(|b| self.opts.style.named("background", &b.0)) {
                    let _ = write!(style, "background:{};", css(bg));
                }
                if let Some(v) = cell.valign.as_ref().filter(|v| matches!(v.as_str(), "top" | "center" | "middle" | "bottom")) {
                    let _ = write!(style, "vertical-align:{};", if v == "center" { "middle" } else { v.as_str() });
                }
                let _ = write!(out, "<{tag}");
                if cell.rowspan > 1 {
                    let _ = write!(out, " rowspan=\"{}\"", cell.rowspan);
                }
                if cell.colspan > 1 {
                    let _ = write!(out, " colspan=\"{}\"", cell.colspan);
                }
                if !style.is_empty() {
                    let _ = write!(out, " style=\"{style}\"");
                }
                out.push('>');
                self.blocks(&cell.blocks, 0, out);
                let _ = write!(out, "</{tag}>");
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
    }
}

fn image(uri: &str, width: Option<f32>, height: Option<f32>, crop: Option<[f32; 4]>) -> String {
    match (crop, width, height) {
        (Some([l, t, r, b]), Some(w), Some(h)) if r > l && b > t => {
            let (fw, fh) = (w / (r - l), h / (b - t));
            format!(
                "<span class=\"crop\" style=\"width:{w:.0}px;height:{h:.0}px\"><img src=\"{uri}\" style=\"width:{fw:.1}px;height:{fh:.1}px;margin-left:{:.1}px;margin-top:{:.1}px\"></span>",
                -l * fw,
                -t * fh
            )
        }
        _ => {
            let size = width.map(|w| format!(" style=\"width:{w:.0}px\"")).unwrap_or_default();
            format!("<img src=\"{uri}\"{size}>")
        }
    }
}

/// An image source as a data URI: local files, and remote images already
/// downloaded for display. Other remote images stay links.
fn data_uri(src: &str) -> Option<String> {
    use base64::Engine;
    if src.starts_with("data:") {
        let encoded = ["data:image/png;base64,", "data:image/jpeg;base64,", "data:image/jpg;base64,", "data:image/gif;base64,", "data:image/webp;base64,", "data:image/bmp;base64,"]
            .iter().find_map(|prefix| src.strip_prefix(prefix))?;
        return (encoded.len() <= 28 * 1024 * 1024 && base64::engine::general_purpose::STANDARD.decode(encoded).is_ok())
            .then(|| src.to_string());
    }
    let remote = src.starts_with("http://") || src.starts_with("https://");
    let path = if remote { crate::editor::image::cached_remote(src) } else { crate::store::export_path(src) };
    let Some(bytes) = path.and_then(|p| crate::store::read_bounded(&p, 20 * 1024 * 1024).ok()) else {
        return remote.then(|| src.replace('"', "%22"));
    };
    let mime = match image::guess_format(&bytes) {
        Ok(f) => f.to_mime_type(),
        Err(_) if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") => "image/svg+xml",
        Err(_) => "image/png",
    };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

fn code(lang: &str, text: &str) -> String {
    if lang == "Plain Text" {
        return esc(text);
    }
    let mut out = String::new();
    let mut at = 0;
    for (r, color, italic) in crate::highlight::spans(lang, text) {
        if r.start < at || r.end > text.len() {
            continue;
        }
        out.push_str(&esc(&text[at..r.start]));
        let _ = write!(out, "<span style=\"color:{}{}\">{}</span>", css(color), if italic { ";font-style:italic" } else { "" }, esc(&text[r.clone()]));
        at = r.end;
    }
    out.push_str(&esc(&text[at..]));
    out
}

fn lone_equation(t: &RichText) -> Option<String> {
    match t.runs.as_slice() {
        [run] if t.text == "\u{fffc}" => run.marks.inline.as_ref().and_then(Inline::equation).map(str::to_string),
        _ => None,
    }
}

fn math(src: &str) -> String {
    crate::editor::math::mathml(src).unwrap_or_else(|| format!("<code>{}</code>", esc(src)))
}

fn inline(t: &RichText, theme_style: &crate::themes::Style) -> String {
    let t = &*t.visible();
    let mut out = String::new();
    for (r, m) in t.spans() {
        let s = &t.text[r];
        let mut x = match &m.inline {
            Some(Inline { kind: InlineKind::File(f), .. }) => s.chars().map(|_| esc(&f.name)).collect(),
            Some(Inline { kind: InlineKind::Footnote(id), .. }) => s.chars().map(|_| format!("<sup>{}</sup>", esc(id))).collect(),
            Some(obj) => match obj.equation() {
                Some(src) => s.chars().map(|_| math(src)).collect(),
                None => {
                    let (text, link) = crate::docxml::raw_summary(&obj.xml);
                    let x = match link.filter(|l| matches!(obj.kind, InlineKind::Button(_)) && crate::paste::link_ok(l)) {
                        Some(l) => format!("<a href=\"{}\">{}</a>", esc(&l), esc(&text)),
                        None => esc(&text),
                    };
                    s.chars().map(|_| x.clone()).collect()
                }
            },
            None => esc(s).replace('\n', "<br>"),
        };
        if x.is_empty() {
            continue;
        }
        if m.code {
            x = format!("<code>{x}</code>");
        }
        let mut style = String::new();
        if let Some(c) = m.text_color.as_ref().and_then(|c| theme_style.named("color", &c.0)) {
            let _ = write!(style, "color:{};", css(c));
        }
        if let Some(c) = m.bg_color.as_ref().and_then(|c| theme_style.named("highlight", &c.0)) {
            let _ = write!(style, "background:{};", css(c));
        }
        if !style.is_empty() {
            x = format!("<span style=\"{style}\">{x}</span>");
        }
        if m.underline {
            x = format!("<u>{x}</u>");
        }
        if m.strike {
            x = format!("<s>{x}</s>");
        }
        if m.italic {
            x = format!("<i>{x}</i>");
        }
        if m.bold {
            x = format!("<b>{x}</b>");
        }
        if let Some(url) = m.link.as_ref().filter(|url| crate::paste::link_ok(url)) {
            x = format!("<a href=\"{}\">{x}</a>", esc(url));
        }
        out.push_str(&x);
    }
    if out.is_empty() { "<br>".into() } else { out }
}

fn css(c: Hsla) -> String {
    let c = c.to_rgb();
    let (r, g, b) = ((c.r * 255.).round() as u8, (c.g * 255.).round() as u8, (c.b * 255.).round() as u8);
    if c.a >= 0.999 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("rgba({r},{g},{b},{:.3})", c.a) }
}

fn css_num(n: f32) -> String { format!("{}", (n * 100.).round() / 100.) }

fn css_font(f: &str) -> String {
    match f {
        ".SystemUIFont" => "system-ui, -apple-system, sans-serif".into(),
        ".AppleSystemUIFontMonospaced" => "ui-monospace, SFMono-Regular, Menlo, monospace".into(),
        _ => {
            let mut out = String::from("\"");
            for c in f.chars() {
                match c {
                    '\\' | '"' => { out.push('\\'); out.push(c); }
                    '<' => out.push_str("\\3c "),
                    c if c.is_control() => { let _ = write!(out, "\\{:x} ", c as u32); }
                    _ => out.push(c),
                }
            }
            out.push('"');
            out
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;").replace('`', "&#96;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_reject_active_data_and_unsafe_links() {
        assert!(data_uri("data:text/html;base64,PHNjcmlwdD4=").is_none());
        assert!(data_uri("data:image/svg+xml;base64,PHN2Zz4=").is_none());
        assert!(data_uri("data:image/png;base64,\" onerror=\"alert(1)").is_none());
        assert!(data_uri("data:image/png;base64,aGVsbG8=").is_some());
        let mut text = RichText::default();
        text.push("click", Marks { link: Some("javascript:alert(1)".into()), ..Default::default() });
        assert_eq!(inline(&text, crate::themes::active()), "click");
        assert_eq!(esc("'`\"<>"), "&#39;&#96;&quot;&lt;&gt;");
    }

    /// No script runs in an export (the page says so), and a cell's 垂直对齐 is one of
    /// the four it can be, never text spliced into the style.
    #[test]
    fn exports_forbid_scripts_and_odd_vertical_align() {
        let cell = |v: &str| TableCell { blocks: vec![Block::new(BlockKind::Text, RichText::plain("x"))], bg: None, valign: Some(v.into()), colspan: 1, rowspan: 1 };
        let table = Table { col_widths: vec![100., 100.], header_rows: 0, header_col: false, caption: None, rows: vec![vec![cell("center"), cell("top\"><img src=x onerror=alert(1)><x \"")]] };
        let doc = Document { title: RichText::plain("T"), blocks: vec![Block::new(BlockKind::Table(table), RichText::default())], ..Default::default() };
        let h = to_html(&doc, &Options { sub_pages: &[], style: crate::themes::active() });
        assert!(h.contains("<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; base-uri 'none'\">"));
        assert!(h.contains("vertical-align:middle;"));
        assert!(!h.contains("onerror") && !h.contains("vertical-align:top"), "{h}");
    }

    #[test]
    fn renders_blocks_and_marks() {
        let mut t = RichText::plain("a ");
        t.push("b", Marks { bold: true, text_color: Some(ColorName("red".into())), ..Default::default() });
        let doc = Document {
            title: RichText::plain("T"),
            blocks: vec![
                Block::new(BlockKind::Text, t),
                Block::new(BlockKind::Ordered { seq: None }, RichText::plain("x")),
                Block::new(BlockKind::Ordered { seq: None }, RichText::plain("y")),
                Block::new(BlockKind::SubPageList, RichText::default()),
                Block::new(BlockKind::Raw { tag: "iframe".into(), xml: "<iframe url=\"https://e.x\"/>".into() }, RichText::default()),
            ],
            ..Default::default()
        };
        let h = to_html(&doc, &Options { sub_pages: &["子页".into()], style: crate::themes::active() });
        assert!(h.contains("a <b><span style=\"color:#cb0424;\">b</span></b>"));
        assert!(h.contains(">2.</span>"));
        assert!(h.contains("📄 子页"));
        assert!(h.contains("href=\"https://e.x\""));
    }

    /// Craft exports as the page always has; another theme fills in its own values, the feishu base drawing its checkbox unfilled.
    #[test]
    fn export_css_follows_the_theme() {
        let literal = |s: &str| { let mut out = String::new(); for (i, part) in s.split('$').enumerate() { out.push_str(if i % 2 == 1 { part.split_once(':').map_or(part, |p| p.1) } else { part }) } out };
        assert_eq!(crate::theme::light(|| sheet(&Style::plain(false))), literal(CSS));
        let (craft, _, _) = themes::parse(include_str!("../assets/themes/craft.css"), &[]).unwrap();
        assert_eq!(crate::theme::light(|| sheet(&craft)), literal(CSS));
        assert!(literal(CSS).contains("font: 15px/22px -apple-system, \"SF Pro Text\", \"PingFang SC\", sans-serif;"));
        let (notion, _, _) = themes::parse(include_str!("../assets/themes/notion.css"), &[]).unwrap();
        let css = crate::theme::light(|| sheet(&notion));
        assert!(css.contains("body { margin: 0; color: #37352f; font: 16px/24px"), "{css}");
        assert!(css.contains("h1.title { font-size: 40px; line-height: 48px;"));
        assert!(css.contains(".h1 { font-size: 30px; line-height: 39px; font-weight: 600; margin-top: 32px; margin-bottom: 4px; }"));
        assert!(css.contains(".b { margin: 8px 0; min-height: 24px; }"));
        assert!(!css.contains("max-width: 708px") && !css.contains('$'));
        let mut text = RichText::default();
        text.push("red", Marks { text_color: Some(ColorName("red".into())), ..Default::default() });
        assert!(inline(&text, &notion).contains("color:#d44c47;"));
        let feishu = Style::plain(true);
        let css = crate::theme::light(|| sheet(&feishu));
        assert!(css.contains(".box.on { background: transparent;"), "{css}");
        // its title is craft's size but its headings aren't: the title stays above the h1, as in the editor
        assert!(css.contains("h1.title { font-size: 34px;") && css.contains(".h1 { font-size: 26px;"), "{css}");
        assert!(css.contains("hr{height:0;background:none;border-top:1px solid"));
    }

    /// 两端对齐随正文段落导出。
    #[test]
    fn exports_justified_paragraphs() {
        let mut p = Block::new(BlockKind::Text, RichText::plain("x"));
        p.align = Align::Justify;
        let doc = Document { title: RichText::plain("T"), blocks: vec![p], ..Default::default() };
        let h = to_html(&doc, &Options { sub_pages: &[], style: crate::themes::active() });
        assert!(h.contains("<div class=\"b\" style=\"text-align:justify\">x</div>"), "{h}");
    }
}

