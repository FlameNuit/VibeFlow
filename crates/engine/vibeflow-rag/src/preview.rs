//! Word documents and presentations as HTML, for the file explorer of the ChatBot. The text of the
//! file is always escaped and only the tags written here are produced: the result can be shown in
//! the page of the application.

use crate::office::{attribute, bad, open, part, reference};
use crate::{RagError, SourceFile};
use base64::Engine as _;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::Read;

pub use crate::render::Pages;

type Zip<'a> = crate::office::Zip<'a>;

/// Pictures put in one preview.
const MAX_PICTURES: usize = 24 * 1024 * 1024;
const MAX_DEPTH: usize = 100;

/// Element of an XML part; the prefixes of the names are left out.
#[derive(Default, Debug)]
struct Node {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
    text: String,
}

impl Node {
    fn parse(xml: &str) -> Result<Self, String> {
        let mut r = quick_xml::Reader::from_str(xml);
        let mut open = vec![Self::default()];
        let read = |e: &quick_xml::events::BytesStart| Self {
            name: e.local_name().as_ref().to_string(),
            attributes: e
                .attributes()
                .flatten()
                .map(|a| {
                    // `r:id` and `id` are not the same thing.
                    let key: &str = a.key.as_ref();
                    let value = a.value.to_string();
                    let value = quick_xml::escape::unescape(&value)
                        .map(|v| v.into_owned())
                        .unwrap_or(value);
                    (key.to_string(), value)
                })
                .collect(),
            ..Self::default()
        };
        loop {
            match r.read_event().map_err(|e| e.to_string())? {
                // Same content again, for the older programs.
                Event::Start(e) if e.local_name().as_ref() == "Fallback" => {
                    r.read_to_end(e.name()).map_err(|e| e.to_string())?;
                }
                Event::Start(e) => {
                    if open.len() > MAX_DEPTH {
                        return Err("too many levels".into());
                    }
                    open.push(read(&e));
                }
                Event::Empty(e) => {
                    let n = read(&e);
                    if let Some(p) = open.last_mut() {
                        p.children.push(n);
                    }
                }
                Event::Text(t) => {
                    if let Some(p) = open.last_mut() {
                        p.text.push_str(&t);
                    }
                }
                Event::GeneralRef(g) => {
                    if let Some(p) = open.last_mut() {
                        reference(&g, &mut p.text);
                    }
                }
                Event::End(_) => {
                    if open.len() > 1
                        && let Some(n) = open.pop()
                        && let Some(p) = open.last_mut()
                    {
                        p.children.push(n);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        Ok(open.swap_remove(0))
    }

    fn get(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    /// `a/b/c`
    fn at(&self, path: &str) -> Option<&Node> {
        path.split('/').try_fold(self, |n, p| n.get(p))
    }

    fn find(&self, name: &str) -> Option<&Node> {
        self.children
            .iter()
            .find_map(|c| if c.name == name { Some(c) } else { c.find(name) })
    }

    /// Value of an attribute, whatever its prefix unless one is given.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == name || (!name.contains(':') && k.rsplit(':').next() == Some(name)))
            .map(|(_, v)| v.as_str())
    }

    fn number(&self, name: &str) -> Option<f64> {
        self.attr(name)?.parse().ok()
    }
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn hex(s: &str) -> Option<&str> {
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

/// Linked parts: identifier → (kind, path or address).
fn links(zip: &mut Zip, path: &str) -> HashMap<String, (String, String)> {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let xml = part(zip, &format!("{dir}/_rels/{file}.rels")).unwrap_or_default();
    let mut r = quick_xml::Reader::from_str(&xml);
    let mut out = HashMap::new();
    while let Ok(event) = r.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                let get = |k: &str| attribute(&e, k).unwrap_or_default();
                let target = get("Target");
                let full = if get("TargetMode") == "External" {
                    target.replace("&amp;", "&")
                } else if let Some(t) = target.strip_prefix('/') {
                    t.to_string()
                } else {
                    let mut l: Vec<&str> = dir.split('/').collect();
                    for s in target.split('/') {
                        if s == ".." {
                            l.pop();
                        } else {
                            l.push(s);
                        }
                    }
                    l.join("/")
                };
                out.insert(get("Id"), (get("Type"), full));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

struct Pictures {
    left: usize,
}

impl Pictures {
    /// Address `data:` of a picture of the document.
    fn read(&mut self, zip: &mut Zip, path: &str) -> Option<String> {
        let kind = match path.rsplit('.').next()?.to_lowercase().as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpeg",
            "gif" => "gif",
            "webp" => "webp",
            "bmp" => "bmp",
            // The browsers do not draw the formats of Windows (EMF, WMF).
            _ => return None,
        };
        let mut data = vec![];
        let p = zip.by_name(path).ok()?;
        p.take(self.left as u64 + 1).read_to_end(&mut data).ok()?;
        self.left = self.left.checked_sub(data.len())?;
        let data = base64::engine::general_purpose::STANDARD.encode(data);
        Some(format!("data:image/{kind};base64,{data}"))
    }
}

// ------------------------------------------------------------------ Word

struct Word<'a, 'b> {
    zip: &'b mut Zip<'a>,
    links: HashMap<String, (String, String)>,
    /// Style → level of heading.
    headings: HashMap<String, usize>,
    /// (list, level) → numbered.
    numbered: HashMap<(String, String), bool>,
    pictures: Pictures,
}

fn on(p: Option<&Node>, name: &str) -> bool {
    p.and_then(|p| p.get(name))
        .is_some_and(|n| !matches!(n.attr("val"), Some("0" | "false" | "none")))
}

impl Word<'_, '_> {
    fn run(&mut self, r: &Node, out: &mut String) {
        let p = r.get("rPr");
        let mut style = String::new();
        if let Some(c) = p.and_then(|p| p.get("color")?.attr("val")).and_then(hex)
            && c != "000000"
        {
            style += &format!("color:#{c};");
        }
        if let Some(n) = p.and_then(|p| p.get("sz")?.number("val")) {
            style += &format!("font-size:{}pt;", n.clamp(8.0, 144.0) / 2.0);
        }
        if on(p, "highlight") {
            style += "background:#ff08;";
        }
        let tags: Vec<&str> = [("b", "b"), ("i", "i"), ("u", "u"), ("strike", "s")]
            .into_iter()
            .filter(|(name, _)| on(p, name))
            .map(|t| t.1)
            .collect();
        for t in &tags {
            *out += &format!("<{t}>");
        }
        if !style.is_empty() {
            *out += &format!("<span style=\"{style}\">");
        }
        for c in &r.children {
            match c.name.as_str() {
                "t" => escape(&c.text, out),
                "tab" => out.push_str("&emsp;"),
                "br" if c.attr("type") == Some("page") => out.push_str("<hr>"),
                "br" | "cr" => out.push_str("<br>"),
                "noBreakHyphen" => out.push('-'),
                "drawing" | "pict" | "AlternateContent" => self.picture(c, out),
                _ => {}
            }
        }
        if !style.is_empty() {
            *out += "</span>";
        }
        for t in tags.iter().rev() {
            *out += &format!("</{t}>");
        }
    }

    fn picture(&mut self, n: &Node, out: &mut String) {
        let id = n
            .find("blip")
            .and_then(|b| b.attr("embed"))
            .or_else(|| n.find("imagedata")?.attr("id"));
        let path = id.and_then(|id| self.links.get(id)).map(|l| l.1.clone());
        if let Some(src) = path.and_then(|p| self.pictures.read(self.zip, &p)) {
            // English Metric Units: 9525 by pixel.
            let width = n.find("extent").and_then(|e| e.number("cx"));
            let width = width.map_or(String::new(), |w| format!(" width=\"{:.0}\"", w / 9525.0));
            *out += &format!("<img src=\"{src}\" alt=\"\"{width}>");
        }
        // Text of a drawn shape.
        if let Some(t) = n.find("txbxContent") {
            self.blocks(t, out, 1);
        }
    }

    fn inline(&mut self, p: &Node, out: &mut String) {
        for c in &p.children {
            match c.name.as_str() {
                "r" => self.run(c, out),
                "hyperlink" => {
                    let url = c.attr("r:id").and_then(|i| self.links.get(i));
                    let url = url.map(|l| l.1.clone()).filter(|u| {
                        ["http://", "https://", "mailto:"].iter().any(|s| u.starts_with(s))
                    });
                    if let Some(u) = &url {
                        *out += "<a target=\"_blank\" rel=\"noopener noreferrer\" href=\"";
                        escape(u, out);
                        *out += "\">";
                    }
                    self.inline(c, out);
                    if url.is_some() {
                        *out += "</a>";
                    }
                }
                "ins" | "smartTag" | "fldSimple" | "sdt" | "sdtContent" => self.inline(c, out),
                _ => {}
            }
        }
    }

    fn blocks(&mut self, body: &Node, out: &mut String, depth: usize) {
        // Lists that are open: `ul` or `ol`.
        let mut lists: Vec<&str> = vec![];
        for c in &body.children {
            let props = c.get("pPr");
            let list = props.and_then(|p| p.get("numPr")).filter(|_| c.name == "p");
            let wanted = list.map(|l| {
                let v = |k: &str| l.get(k).and_then(|n| n.attr("val")).unwrap_or("0").to_string();
                let (id, level) = (v("numId"), v("ilvl"));
                let n = level.parse::<usize>().unwrap_or(0).min(8);
                (n + 1, self.numbered.get(&(id, level)) == Some(&true))
            });
            let level = wanted.map_or(0, |w| w.0);
            while lists.len() > level {
                *out += &format!("</{}>", lists.pop().unwrap_or("ul"));
            }
            while lists.len() < level {
                let tag = if wanted.is_some_and(|w| w.1) { "ol" } else { "ul" };
                *out += &format!("<{tag}>");
                lists.push(tag);
            }
            match c.name.as_str() {
                "p" => {
                    let style = props.and_then(|p| p.get("pStyle")?.attr("val")).unwrap_or("");
                    let title = self.headings.get(style).copied();
                    let tag = match title {
                        _ if level > 0 => "li".to_string(),
                        Some(n) => format!("h{}", n.clamp(1, 6)),
                        None => "p".into(),
                    };
                    let align = props.and_then(|p| p.get("jc")?.attr("val"));
                    let align = match align {
                        Some("center") => " style=\"text-align:center\"",
                        Some("right" | "end") => " style=\"text-align:right\"",
                        Some("both") => " style=\"text-align:justify\"",
                        _ => "",
                    };
                    *out += &format!("<{tag}{align}>");
                    self.inline(c, out);
                    *out += &format!("</{tag}>");
                }
                "tbl" if depth < 8 => {
                    *out += "<table>";
                    for row in c.children.iter().filter(|r| r.name == "tr") {
                        *out += "<tr>";
                        for cell in row.children.iter().filter(|r| r.name == "tc") {
                            let p = cell.get("tcPr");
                            // The rest of a cell merged with the one above.
                            let below = p.and_then(|p| p.get("vMerge"));
                            let hidden = below.is_some_and(|m| m.attr("val") != Some("restart"));
                            let span = p.and_then(|p| p.get("gridSpan")?.number("val"));
                            let fill = p.and_then(|p| p.get("shd")?.attr("fill")).and_then(hex);
                            *out += "<td";
                            if let Some(n) = span {
                                *out += &format!(" colspan=\"{n:.0}\"");
                            }
                            if let Some(f) = fill {
                                *out += &format!(" style=\"background:#{f}\"");
                            }
                            *out += ">";
                            if !hidden {
                                self.blocks(cell, out, depth + 1);
                            }
                            *out += "</td>";
                        }
                        *out += "</tr>";
                    }
                    *out += "</table>";
                }
                "sdt" => {
                    if let Some(inside) = c.get("sdtContent") {
                        self.blocks(inside, out, depth);
                    }
                }
                _ => {}
            }
        }
        while let Some(l) = lists.pop() {
            *out += &format!("</{l}>");
        }
    }
}

/// A Word document as HTML.
pub fn docx_html(f: &SourceFile) -> Result<String, RagError> {
    const MAIN: &str = "word/document.xml";
    let mut zip = open(f, "DOCX")?;
    let xml = part(&mut zip, MAIN).ok_or_else(|| bad(f, "this is not a DOCX document"))?;
    let tree = Node::parse(&xml).map_err(|e| bad(f, e))?;
    let read = |zip: &mut Zip, name: &str| {
        let xml = part(zip, name).unwrap_or_default();
        Node::parse(&xml).unwrap_or_default()
    };
    let mut headings = HashMap::new();
    let styles = read(&mut zip, "word/styles.xml");
    for s in styles.get("styles").map_or(&[][..], |s| &s.children) {
        let level = s.at("pPr/outlineLvl").and_then(|n| n.number("val"));
        let name = s.get("name").and_then(|n| n.attr("val")).unwrap_or("");
        let level = match name.to_lowercase().as_str() {
            "title" => Some(1),
            "subtitle" => Some(2),
            _ => level.map(|l| l as usize + 1).filter(|l| *l <= 6),
        };
        if let (Some(id), Some(l)) = (s.attr("styleId"), level) {
            headings.insert(id.to_string(), l);
        }
    }
    let mut numbered = HashMap::new();
    let lists = read(&mut zip, "word/numbering.xml");
    let lists = lists.get("numbering").map_or(&[][..], |n| &n.children);
    for n in lists.iter().filter(|n| n.name == "num") {
        let kind = n.get("abstractNumId").and_then(|a| a.attr("val"));
        let model = lists
            .iter()
            .find(|a| a.name == "abstractNum" && a.attr("abstractNumId") == kind);
        for l in model.map_or(&[][..], |m| &m.children) {
            let format = l.get("numFmt").and_then(|x| x.attr("val"));
            if let (Some(id), Some(level), Some(format)) = (n.attr("numId"), l.attr("ilvl"), format) {
                numbered.insert((id.into(), level.into()), format != "bullet");
            }
        }
    }
    let links = links(&mut zip, MAIN);
    let mut w = Word {
        zip: &mut zip,
        links,
        headings,
        numbered,
        pictures: Pictures { left: MAX_PICTURES },
    };
    let mut out = String::new();
    match tree.at("document/body") {
        Some(body) => w.blocks(body, &mut out, 0),
        None => return Err(bad(f, "this is not a DOCX document")),
    }
    Ok(out)
}

// ------------------------------------------------------------------ PowerPoint

#[derive(Clone, Copy, Debug)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn area(xfrm: &Node) -> Option<Area> {
    let (o, e) = (xfrm.get("off")?, xfrm.get("ext")?);
    Some(Area {
        x: o.number("x")?,
        y: o.number("y")?,
        w: e.number("cx")?,
        h: e.number("cy")?,
    })
}

/// Places a group of shapes: its own measures → those of the slide.
#[derive(Clone, Copy)]
struct Frame {
    x: f64,
    y: f64,
    sx: f64,
    sy: f64,
}

impl Frame {
    fn apply(&self, a: Area) -> Area {
        Area {
            x: self.x + a.x * self.sx,
            y: self.y + a.y * self.sy,
            w: a.w * self.sx,
            h: a.h * self.sy,
        }
    }
}

#[derive(Default)]
struct Theme {
    colours: HashMap<String, String>,
}

impl Theme {
    fn read(xml: &str) -> Self {
        let tree = Node::parse(xml).unwrap_or_default();
        let mut colours = HashMap::new();
        for c in tree.find("clrScheme").map_or(&[][..], |s| &s.children) {
            let v = c.get("srgbClr").and_then(|v| v.attr("val"));
            let v = v.or_else(|| c.get("sysClr")?.attr("lastClr"));
            if let Some(v) = v.and_then(hex) {
                colours.insert(c.name.clone(), v.to_string());
            }
        }
        Self { colours }
    }

    /// Colour of a `solidFill`.
    fn colour(&self, fill: &Node) -> Option<String> {
        let (c, base) = if let Some(c) = fill.get("srgbClr") {
            (c, hex(c.attr("val")?)?.to_string())
        } else {
            let c = fill.get("schemeClr")?;
            let name = match c.attr("val")? {
                "tx1" => "dk1",
                "bg1" => "lt1",
                "tx2" => "dk2",
                "bg2" => "lt2",
                n => n,
            };
            (c, self.colours.get(name)?.clone())
        };
        let part = |i: usize| u8::from_str_radix(&base[i..i + 2], 16).map_or(0.0, f64::from);
        let ratio = |k: &str| c.get(k).and_then(|n| n.number("val")).map(|v| v / 100_000.0);
        // Near enough to the lightness of Office for a preview.
        let (by, more) = (ratio("lumMod").unwrap_or(1.0), ratio("lumOff").unwrap_or(0.0));
        let light = |v: f64| (v * by + 255.0 * more).clamp(0.0, 255.0) as u8;
        let (r, g, b) = (light(part(0)), light(part(2)), light(part(4)));
        let alpha = ratio("alpha").unwrap_or(1.0);
        Some(format!("rgba({r},{g},{b},{alpha:.2})"))
    }
}

struct Deck<'a, 'b> {
    zip: &'b mut Zip<'a>,
    width: f64,
    theme: Theme,
    pictures: Pictures,
}

/// Place reserved in a layout: (kind, number).
fn placeholder(shape: &Node) -> Option<(String, String)> {
    let ph = shape.find("nvPr")?.get("ph")?;
    let kind = match ph.attr("type").unwrap_or("body") {
        "ctrTitle" => "title",
        k => k,
    };
    Some((kind.into(), ph.attr("idx").unwrap_or("").into()))
}

/// Shape of the layout or of the master that gives its place and its sizes to another one.
fn model<'n>(tree: &'n Node, (kind, idx): &(String, String)) -> Option<&'n Node> {
    let shapes = tree.find("spTree")?;
    let all = shapes.children.iter().filter(|s| s.name == "sp");
    let mut all: Vec<_> = all.filter_map(|s| Some((s, placeholder(s)?))).collect();
    let same = all.iter().position(|(_, p)| !idx.is_empty() && p.1 == *idx);
    let found = same.or_else(|| all.iter().position(|(_, p)| p.0 == *kind))?;
    Some(all.swap_remove(found).0)
}

impl Deck<'_, '_> {
    /// In percent of the slide: its size on the screen is free. Fonts use `cqw`.
    fn place(&self, a: Area) -> String {
        let p = |v: f64| format!("{:.3}cqw", v / self.width * 100.0);
        format!("left:{};top:{};width:{};height:{};", p(a.x), p(a.y), p(a.w), p(a.h))
    }

    fn size(&self, hundredths: f64) -> String {
        // A point is 12700 units.
        format!("font-size:{:.3}cqw;", hundredths / 100.0 * 12700.0 / self.width * 100.0)
    }

    fn text(&self, body: &Node, default: f64, out: &mut String) {
        for p in body.children.iter().filter(|c| c.name == "p") {
            let props = p.get("pPr");
            let level = props.and_then(|x| x.number("lvl")).unwrap_or(0.0);
            let align = match props.and_then(|x| x.attr("algn")) {
                Some("ctr") => "text-align:center;",
                Some("r") => "text-align:right;",
                _ => "",
            };
            let bullet = props.is_some_and(|x| x.get("buChar").is_some() || x.get("buAutoNum").is_some());
            let margin = if level > 0.0 || bullet { format!("margin-left:{:.1}em;", level + 1.0) } else { String::new() };
            *out += &format!("<p style=\"{align}{margin}{}\">", self.size(default));
            if bullet {
                *out += "<span class=\"bullet\">•</span>";
            }
            for r in &p.children {
                match r.name.as_str() {
                    "br" => *out += "<br>",
                    "r" | "fld" => {
                        let mut style = String::new();
                        if let Some(x) = r.get("rPr") {
                            if let Some(s) = x.number("sz") {
                                style += &self.size(s);
                            }
                            for (k, css) in [("b", "font-weight:700;"), ("i", "font-style:italic;")] {
                                if matches!(x.attr(k), Some("1" | "true")) {
                                    style += css;
                                }
                            }
                            if x.attr("u").is_some_and(|u| u != "none") {
                                style += "text-decoration:underline;";
                            }
                            if let Some(c) = x.get("solidFill").and_then(|c| self.theme.colour(c)) {
                                style += &format!("color:{c};");
                            }
                        }
                        *out += &format!("<span style=\"{style}\">");
                        escape(r.get("t").map_or("", |t| t.text.as_str()), out);
                        *out += "</span>";
                    }
                    _ => {}
                }
            }
            if !p.children.iter().any(|r| r.name == "r" || r.name == "fld") {
                *out += "&nbsp;";
            }
            *out += "</p>";
        }
    }

    fn shapes(
        &mut self,
        tree: &Node,
        frame: Frame,
        models: &[&Node],
        links: &HashMap<String, (String, String)>,
        own: bool,
        out: &mut String,
    ) {
        for s in &tree.children {
            match s.name.as_str() {
                "grpSp" => {
                    let x = s.at("grpSpPr/xfrm");
                    let inner = x.and_then(|x| {
                        let a = area(x)?;
                        let (o, e) = (x.get("chOff")?, x.get("chExt")?);
                        let (cx, cy) = (e.number("cx")?.max(1.0), e.number("cy")?.max(1.0));
                        let (sx, sy) = (a.w / cx, a.h / cy);
                        let origin = frame.apply(Area { x: a.x - o.number("x")? * sx, y: a.y - o.number("y")? * sy, w: 0.0, h: 0.0 });
                        Some(Frame { x: origin.x, y: origin.y, sx: frame.sx * sx, sy: frame.sy * sy })
                    });
                    self.shapes(s, inner.unwrap_or(frame), models, links, own, out);
                }
                "AlternateContent" | "Choice" => self.shapes(s, frame, models, links, own, out),
                "sp" | "cxnSp" => {
                    let ph = placeholder(s);
                    // The places of a layout are only drawn by the slide which fills them.
                    if ph.is_some() && !own {
                        continue;
                    }
                    let model: Vec<&Node> = match &ph {
                        Some(p) => models.iter().filter_map(|m| model(m, p)).collect(),
                        None => vec![],
                    };
                    let place = std::iter::once(s)
                        .chain(model.iter().copied())
                        .find_map(|n| area(n.at("spPr/xfrm")?));
                    let Some(a) = place else { continue };
                    let title = ph.as_ref().is_some_and(|p| p.0 == "title");
                    let size = std::iter::once(s).chain(model.iter().copied()).find_map(|n| {
                        n.at("txBody/lstStyle/lvl1pPr/defRPr")?.number("sz")
                    });
                    let size = size.unwrap_or(if title { 4400.0 } else if ph.is_some() { 2400.0 } else { 1800.0 });
                    let mut style = self.place(frame.apply(a));
                    if let Some(c) = s.at("spPr/solidFill").and_then(|c| self.theme.colour(c)) {
                        style += &format!("background:{c};");
                    }
                    if let Some(c) = s.at("spPr/ln/solidFill").and_then(|c| self.theme.colour(c)) {
                        style += &format!("border:1px solid {c};");
                    }
                    match s.at("spPr/prstGeom").and_then(|g| g.attr("prst")) {
                        Some("ellipse") => style += "border-radius:50%;",
                        Some("roundRect") => style += "border-radius:1cqw;",
                        _ => {}
                    }
                    let body = s.get("txBody");
                    let anchor = std::iter::once(s)
                        .chain(model.iter().copied())
                        .find_map(|n| n.at("txBody/bodyPr")?.attr("anchor"));
                    style += match anchor {
                        Some("ctr") => "justify-content:center;",
                        Some("b") => "justify-content:flex-end;",
                        _ => "",
                    };
                    // Text on a shape of the theme.
                    if let Some(c) = s.at("style/fontRef").and_then(|c| self.theme.colour(c)) {
                        style += &format!("color:{c};");
                    }
                    *out += &format!("<div class=\"shape\" style=\"{style}\">");
                    if let Some(b) = body {
                        self.text(b, size, out);
                    }
                    *out += "</div>";
                }
                "pic" => {
                    let path = s.find("blip").and_then(|b| b.attr("embed")).and_then(|i| links.get(i));
                    let place = s.at("spPr/xfrm").and_then(area);
                    if let (Some(p), Some(a)) = (path, place)
                        && let Some(src) = self.pictures.read(self.zip, &p.1)
                    {
                        let style = self.place(frame.apply(a));
                        *out += &format!("<img class=\"shape\" alt=\"\" style=\"{style}\" src=\"{src}\">");
                    }
                }
                "graphicFrame" => {
                    let (Some(a), Some(t)) = (s.get("xfrm").and_then(area), s.find("tbl")) else {
                        continue;
                    };
                    let style = self.place(frame.apply(a));
                    *out += &format!("<table class=\"shape\" style=\"{style}\">");
                    for row in t.children.iter().filter(|r| r.name == "tr") {
                        *out += "<tr>";
                        for c in row.children.iter().filter(|c| c.name == "tc") {
                            if c.attr("hMerge").is_some() || c.attr("vMerge").is_some() {
                                continue;
                            }
                            *out += "<td";
                            for (from, to) in [("gridSpan", "colspan"), ("rowSpan", "rowspan")] {
                                if let Some(n) = c.number(from) {
                                    *out += &format!(" {to}=\"{n:.0}\"");
                                }
                            }
                            if let Some(f) = c.at("tcPr/solidFill").and_then(|f| self.theme.colour(f)) {
                                *out += &format!(" style=\"background:{f}\"");
                            }
                            *out += ">";
                            if let Some(b) = c.get("txBody") {
                                self.text(b, 1800.0, out);
                            }
                            *out += "</td>";
                        }
                        *out += "</tr>";
                    }
                    *out += "</table>";
                }
                _ => {}
            }
        }
    }
}

/// The slides of a presentation as HTML, with the ratio of their sides.
pub fn pptx_html(f: &SourceFile) -> Result<(Vec<String>, f64), RagError> {
    const MAIN: &str = "ppt/presentation.xml";
    let mut zip = open(f, "PPTX")?;
    let xml = part(&mut zip, MAIN).ok_or_else(|| bad(f, "this is not a PPTX document"))?;
    let main = Node::parse(&xml).map_err(|e| bad(f, e))?;
    let main = main.get("presentation").ok_or_else(|| bad(f, "this is not a PPTX document"))?;
    let size = main.get("sldSz");
    let side = |k: &str, d: f64| size.and_then(|s| s.number(k)).filter(|v| *v > 0.0).unwrap_or(d);
    let (width, height) = (side("cx", 12_192_000.0), side("cy", 6_858_000.0));
    let parts = links(&mut zip, MAIN);
    let mut deck = Deck {
        zip: &mut zip,
        width,
        theme: Theme::default(),
        pictures: Pictures { left: MAX_PICTURES },
    };
    let mut out = vec![];
    for id in main.get("sldIdLst").map_or(&[][..], |l| &l.children) {
        let Some((_, path)) = id.attr("r:id").and_then(|i| parts.get(i)) else {
            continue;
        };
        // The slide, its layout and its master.
        let (mut trees, mut next) = (vec![], Some(path.clone()));
        while let Some(path) = next.take() {
            let xml = part(deck.zip, &path).unwrap_or_default();
            let tree = Node::parse(&xml).map_err(|e| bad(f, e))?;
            let linked = links(deck.zip, &path);
            let to = |kind: &str| linked.values().find(|l| l.0.ends_with(kind)).map(|l| l.1.clone());
            next = match trees.len() {
                0 => to("/slideLayout"),
                1 => to("/slideMaster"),
                _ => None,
            };
            if let Some(t) = to("/theme").filter(|_| trees.len() == 2) {
                deck.theme = Theme::read(&part(deck.zip, &t).unwrap_or_default());
            }
            trees.push((tree, linked));
        }
        let fill = trees.iter().find_map(|(t, _)| {
            let bg = t.find("cSld")?.get("bg")?;
            bg.at("bgPr/solidFill")
                .or_else(|| bg.get("bgRef"))
                .and_then(|c| deck.theme.colour(c))
        });
        let fill = fill.unwrap_or_else(|| "#fff".into());
        let mut html = format!("<div class=\"slide\" style=\"background:{fill}\">");
        let models: Vec<&Node> = trees.iter().skip(1).map(|t| &t.0).collect();
        let whole = Frame { x: 0.0, y: 0.0, sx: 1.0, sy: 1.0 };
        for (i, (tree, linked)) in trees.iter().enumerate().rev() {
            if let Some(shapes) = tree.find("spTree") {
                deck.shapes(shapes, whole, &models, linked, i == 0, &mut html);
            }
        }
        html += "</div>";
        out.push(html);
    }
    Ok((out, width / height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn file(parts: &[(&str, &str)]) -> SourceFile {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, text) in parts {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        SourceFile {
            name: "a".into(),
            data: z.finish().unwrap().into_inner(),
        }
    }

    #[test]
    fn a_word_document_is_shown_without_its_scripts() {
        let doc = r#"<w:document xmlns:w="w" xmlns:r="r" xmlns:a="a"><w:body>
<w:p><w:pPr><w:pStyle w:val="T"/></w:pPr><w:r><w:t>Plan &amp; &lt;script&gt;</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr><w:t>Red</w:t></w:r><w:hyperlink r:id="k"><w:r><w:t>bad</w:t></w:r></w:hyperlink><w:hyperlink r:id="u"><w:r><w:t>good</w:t></w:r></w:hyperlink></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
<w:p><w:r><w:drawing><a:blip r:embed="i"/></w:drawing></w:r></w:p></w:body></w:document>"#;
        let html = docx_html(&file(&[
            ("word/document.xml", doc),
            ("word/styles.xml", r#"<w:styles xmlns:w="w"><w:style w:styleId="T"><w:name w:val="titre 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#),
            ("word/numbering.xml", r#"<w:numbering xmlns:w="w"><w:abstractNum w:abstractNumId="9"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="3"><w:abstractNumId w:val="9"/></w:num></w:numbering>"#),
            ("word/_rels/document.xml.rels", r#"<Relationships><Relationship Id="k" Type="h" Target="javascript:alert(1)" TargetMode="External"/><Relationship Id="u" Type="h" Target="https://a.b/?x=1&amp;y=2" TargetMode="External"/><Relationship Id="i" Type="i" Target="media/a.png"/></Relationships>"#),
            ("word/media/a.png", "png"),
        ]))
        .unwrap();
        for part in [
            "<h1>Plan &amp; &lt;script&gt;</h1>",
            "<b><span style=\"color:#FF0000;\">Red</span></b>bad",
            "href=\"https://a.b/?x=1&amp;y=2\">good</a>",
            "<ol><li>One</li></ol>",
            "<td colspan=\"2\"><p>Cell</p></td>",
            "src=\"data:image/png;base64,cG5n\"",
        ] {
            assert!(html.contains(part), "{part}\n{html}");
        }
        assert!(!html.contains("javascript"));
        assert!(docx_html(&file(&[("x", "y")])).is_err());
    }

    #[test]
    fn slides_keep_the_place_of_their_texts() {
        let rel = |kind: &str, target: &str| {
            format!(r#"<Relationships><Relationship Id="r1" Type="x/{kind}" Target="{target}"/></Relationships>"#)
        };
        let shape = |ph: &str, place: &str, text: &str| {
            format!(r#"<p:cSld xmlns:p="p" xmlns:a="a"><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="{ph}"/></p:nvPr></p:nvSpPr><p:spPr>{place}</p:spPr><p:txBody><a:p><a:r><a:rPr sz="2000"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:rPr><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>"#)
        };
        let place = r#"<a:xfrm><a:off x="100" y="50"/><a:ext cx="500" cy="100"/></a:xfrm>"#;
        let (slides, ratio) = pptx_html(&file(&[
            ("ppt/presentation.xml", r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="256" r:id="r1"/></p:sldIdLst><p:sldSz cx="1000" cy="500"/></p:presentation>"#),
            ("ppt/_rels/presentation.xml.rels", &rel("slide", "slides/slide1.xml")),
            ("ppt/slides/slide1.xml", &shape("ctrTitle", "", "Hello <b>")
                .replace("<b>", "&lt;b&gt;")),
            ("ppt/slides/_rels/slide1.xml.rels", &rel("slideLayout", "../slideLayouts/l.xml")),
            ("ppt/slideLayouts/l.xml", &shape("title", place, "Click to edit")),
            ("ppt/slideLayouts/_rels/l.xml.rels", &rel("slideMaster", "../slideMasters/m.xml")),
            ("ppt/slideMasters/m.xml", "<p:sldMaster xmlns:p=\"p\"/>"),
            ("ppt/slideMasters/_rels/m.xml.rels", &rel("theme", "../theme/t.xml")),
            ("ppt/theme/t.xml", r#"<a:theme xmlns:a="a"><a:clrScheme><a:accent1><a:srgbClr val="102030"/></a:accent1></a:clrScheme></a:theme>"#),
        ]))
        .unwrap();
        assert_eq!((slides.len(), ratio), (1, 2.0));
        let s = &slides[0];
        assert!(s.contains("left:10.000cqw;top:5.000cqw;width:50.000cqw"), "{s}");
        assert!(s.contains("rgba(16,32,48,1.00)") && s.contains("Hello &lt;b&gt;"), "{s}");
        assert!(!s.contains("Click to edit"), "{s}");
    }
}
