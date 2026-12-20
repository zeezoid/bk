use crossterm::style::{Attribute, Attributes};
use roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read},
};

pub struct Chapter {
    pub title: String,
    // single string for search
    pub text: String,
    pub lines: Vec<(usize, usize)>,
    // crossterm gives us a bitset but doesn't let us diff it, so store the state transition
    pub attrs: Vec<(usize, Attribute, Attributes)>,
    pub links: Vec<(usize, usize, String)>,
    frag: Vec<(String, usize)>,
    state: Attributes,
}

pub struct Epub {
    container: zip::ZipArchive<File>,
    rootdir: String,
    pub chapters: Vec<Chapter>,
    pub links: HashMap<String, (usize, usize)>,
    pub meta: String,
}

impl Epub {
    pub fn new(path: &str, meta: bool) -> io::Result<Self> {
        let file = File::open(path)?;
        let mut epub = Epub {
            container: zip::ZipArchive::new(file)?,
            rootdir: String::new(),
            chapters: Vec::new(),
            links: HashMap::new(),
            meta: String::new(),
        };
        let chapters = epub.get_spine();
        if !meta {
            epub.get_chapters(chapters);
        }
        Ok(epub)
    }

    //00000000000000000000
    fn get_text(&mut self, name: &str) -> Option<String> {
        let normalized = normalize(name);
        let found = if self.container.by_name(name).is_ok() {
            name.to_string()
        } else if self.container.by_name(&normalized).is_ok() {
            normalized
        } else {
            // last resort: case-insensitive match
            self.container
                .file_names()
                .find(|n| n.eq_ignore_ascii_case(&normalized))
                .map(String::from)?
        };
        let mut bytes = Vec::new();
        self.container
            .by_name(&found)
            .ok()?
            .read_to_end(&mut bytes)
            .ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
    //00000000000000000000

    fn get_chapters(&mut self, spine: Vec<(String, String)>) {
        for (title, path) in spine {
            // https://github.com/RazrFalcon/roxmltree/issues/12
            // UnknownEntityReference for HTML entities
            //00000000000000000000
            let Some(xml) = self.get_text(&format!("{}{}", self.rootdir, path)) else {
                continue;
            };
            //00000000000000000000
            let opt = ParsingOptions { allow_dtd: true };
            let doc = Document::parse_with_options(&xml, opt).unwrap();
            let body = doc.root_element().last_element_child().unwrap();
            let state = Attributes::default();
            let mut c = Chapter {
                title,
                text: String::new(),
                lines: Vec::new(),
                attrs: vec![(0, Attribute::Reset, state)],
                state,
                links: Vec::new(),
                frag: Vec::new(),
            };
            render(body, &mut c);
            if c.text.trim().is_empty() {
                continue;
            }
            let relative = path.rsplit('/').next().unwrap();
            self.links
                .insert(relative.to_string(), (self.chapters.len(), 0));
            for (id, pos) in c.frag.drain(..) {
                let url = format!("{}#{}", relative, id);
                self.links.insert(url, (self.chapters.len(), pos));
            }
            for link in c.links.iter_mut() {
                if link.2.starts_with('#') {
                    link.2.insert_str(0, relative);
                }
            }
            self.chapters.push(c);
        }
    }
    fn get_spine(&mut self) -> Vec<(String, String)> {
        // let xml = self.get_text("META-INF/container.xml");
        //00000000000000000000
        let xml = self
            .get_text("META-INF/container.xml")
            .expect("missing META-INF/container.xml");
        //00000000000000000000
        let doc = Document::parse(&xml).unwrap();
        let path = doc
            .descendants()
            .find(|n| n.has_tag_name("rootfile"))
            .unwrap()
            .attribute("full-path")
            .unwrap();
        // let xml = self.get_text(path);
        //00000000000000000000
        let xml = self.get_text(path).expect("OPF file not found in archive");
        //00000000000000000000
        let doc = Document::parse(&xml).unwrap();

        // zip expects unix path even on windows
        self.rootdir = match path.rfind('/') {
            Some(n) => &path[..=n],
            None => "",
        }
        .to_string();
        let mut manifest = HashMap::new();
        let mut nav = HashMap::new();
        let mut children = doc.root_element().children().filter(Node::is_element);
        let meta_node = children.next().unwrap();
        let manifest_node = children.next().unwrap();
        let spine_node = children.next().unwrap();

        meta_node.children().filter(Node::is_element).for_each(|n| {
            let name = n.tag_name().name();
            let text = n.text();
            if text.is_some() && name != "meta" {
                self.meta
                    .push_str(&format!("{}: {}\n", name, text.unwrap()));
            }
        });
        manifest_node
            .children()
            .filter(Node::is_element)
            .for_each(|n| {
                manifest.insert(n.attribute("id").unwrap(), n.attribute("href").unwrap());
            });



        // 00000000000000000000
        // some "3.0" books only ship a legacy ncx.
        let nav_href = manifest_node
            .children()
            .filter(Node::is_element)
            .find(|n| {
                n.attribute("properties")
                    .is_some_and(|p| p.split_ascii_whitespace().any(|v| v == "nav"))
            })
            .and_then(|n| n.attribute("href"));
        let ncx_href = spine_node
            .attribute("toc")
            .and_then(|id| manifest.get(id).copied())
            .or_else(|| {
                manifest_node
                    .children()
                    .filter(Node::is_element)
                    .find(|n| n.attribute("media-type") == Some("application/x-dtbncx+xml"))
                    .and_then(|n| n.attribute("href"))
            })
            .or_else(|| manifest.get("ncx").copied());

        if let Some(path) = nav_href {
            if let Some(xml) = self.get_text(&format!("{}{}", self.rootdir, path)) {
                let doc = Document::parse(&xml).unwrap();
                epub3(doc, &mut nav);
            }
        } else if let Some(path) = ncx_href {
            if let Some(xml) = self.get_text(&format!("{}{}", self.rootdir, path)) {
                let doc = Document::parse(&xml).unwrap();
                epub2(doc, &mut nav);
            }
        }
        // no toc at all: chapters just get numbered labels (the existing `unwrap_or_else(|| i.to_string())` below already handles that)
        // 00000000000000000000


        spine_node
            .children()
            .filter(Node::is_element)
            .enumerate()
            .map(|(i, n)| {
                let id = n.attribute("idref").unwrap();
                let path = manifest.remove(id).unwrap();
                let label = nav.remove(path).unwrap_or_else(|| i.to_string());
                (label, path.to_string())
            })
            .collect()
    }
}

impl Chapter {
    fn render(&mut self, n: Node, open: Attribute, close: Attribute) {
        self.state.set(open);
        self.attrs.push((self.text.len(), open, self.state));
        self.render_text(n);
        self.state.unset(open);
        self.attrs.push((self.text.len(), close, self.state));
    }
    fn render_text(&mut self, n: Node) {
        for child in n.children() {
            render(child, self);
        }
    }
}

fn render(n: Node, c: &mut Chapter) {
    if n.is_text() {
        let text = n.text().unwrap();
        let content: Vec<_> = text.split_ascii_whitespace().collect();

        if text.starts_with(char::is_whitespace) {
            c.text.push(' ');
        }
        c.text.push_str(&content.join(" "));
        if text.ends_with(char::is_whitespace) {
            c.text.push(' ');
        }
        return;
    }

    if let Some(id) = n.attribute("id") {
        c.frag.push((id.to_string(), c.text.len()));
    }

    match n.tag_name().name() {
        "br" => c.text.push('\n'),
        "hr" => c.text.push_str("\n* * *\n"),
        "img" => c.text.push_str("\n[IMG]\n"),
        "a" => {
            match n.attribute("href") {
                // TODO open external urls in browser
                Some(url) if !url.starts_with("http") => {
                    let start = c.text.len();
                    c.render(n, Attribute::Underlined, Attribute::NoUnderline);
                    c.links.push((start, c.text.len(), url.to_string()));
                }
                _ => c.render_text(n),
            }
        }
        "em" => c.render(n, Attribute::Italic, Attribute::NoItalic),
        "strong" => c.render(n, Attribute::Bold, Attribute::NormalIntensity),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            c.text.push('\n');
            c.render(n, Attribute::Bold, Attribute::NormalIntensity);
            c.text.push('\n');
        }
        "blockquote" | "div" | "p" | "tr" => {
            // TODO compress newlines
            c.text.push('\n');
            c.render_text(n);
            c.text.push('\n');
        }
        "li" => {
            c.text.push_str("\n- ");
            c.render_text(n);
            c.text.push('\n');
        }
        "pre" => {
            c.text.push_str("\n  ");
            n
                .descendants()
                .filter(Node::is_text)
                .map(|n| n.text().unwrap().replace('\n', "\n  "))
                .for_each(|s| c.text.push_str(&s));
            c.text.push('\n');
        }
        _ => c.render_text(n),
    }
}

fn epub2(doc: Document, nav: &mut HashMap<String, String>) {
    doc.descendants()
        .find(|n| n.has_tag_name("navMap"))
        .unwrap()
        .descendants()
        .filter(|n| n.has_tag_name("navPoint"))
        .for_each(|n| {
            let path = n
                .descendants()
                .find(|n| n.has_tag_name("content"))
                .unwrap()
                .attribute("src")
                .unwrap()
                .split('#')
                .next()
                .unwrap()
                .to_string();
            let text = n
                .descendants()
                .find(|n| n.has_tag_name("text"))
                .unwrap()
                .text()
                .unwrap()
                .to_string();
            // TODO subsections
            nav.entry(path).or_insert(text);
        });
}
fn epub3(doc: Document, nav: &mut HashMap<String, String>) {
    doc.descendants()
        .find(|n| n.has_tag_name("nav"))
        .unwrap()
        .children()
        .find(|n| n.has_tag_name("ol"))
        .unwrap()
        .descendants()
        .filter(|n| n.has_tag_name("a"))
        .for_each(|n| {
            let path = n
                .attribute("href")
                .unwrap()
                .split('#')
                .next()
                .unwrap()
                .to_string();
            let text = n
                .descendants()
                .filter(Node::is_text)
                .map(|n| n.text().unwrap())
                .collect();
            nav.insert(path, text);
        });
}

// resolve "." / ".." segments and percent-escapes so zip lookups match
fn normalize(path: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(percent_decode(s)),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 {
            if let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
