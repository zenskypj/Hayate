//! Bounded, CORS-checked @font-face loading. Only families matched by document
//! styles and unicode ranges present in its text are downloaded.
use super::{Kind, Load};
use crate::hash::{HashMap, HashSet};
use crate::{
    css::{
        Cascade, Component, ComputedStyle, PseudoElement, Rule, Stylesheet, Token, Viewport,
        parse_declarations, parse_stylesheet, serialize_components,
    },
    fonts::{DOCUMENT_FONT_LIMIT, FONT_LIMIT, FontFace, FontFile, WebFonts},
    html::{Document, NodeKind},
    resources::Resources,
};
use std::{
    io::Read,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
};
use url::Url;

#[derive(Clone)]
struct Face {
    face: FontFace,
    urls: Vec<String>,
    swap: bool,
}
impl Face {
    fn key(&self) -> String {
        format!(
            "{}:{:?}:{}:{:?}:{:?}:{}",
            self.face.family.to_ascii_lowercase(),
            self.face.weight,
            self.face.italic,
            self.face.ranges,
            self.urls,
            self.swap,
        )
    }
}

type FontResult = (String, Option<Arc<FontFile>>);

pub(super) struct PendingFonts {
    tasks: Sender<(String, Face)>,
    results: Receiver<FontResult>,
    cancel: Arc<AtomicBool>,
    queued: usize,
}

impl PendingFonts {
    fn start(loading: &Load<'_>, page: Url) -> Option<Self> {
        let network = loading.network.clone();
        let referrer = loading.image_referrer;
        let (tasks, request) = mpsc::channel::<(String, Face)>();
        let (result, results) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("hayate-web-font".into())
            .spawn(move || {
                let mut budget = DOCUMENT_FONT_LIMIT;
                for (key, face) in request {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut loading = Load::new(&network, &stop, Some(page.clone()), false);
                    loading.image_referrer = referrer;
                    let start = std::time::Instant::now();
                    let file = loading.load_face(face, &page, budget);
                    crate::console_log::event(
                        "font",
                        format_args!("ok={} {}ms", file.is_some(), start.elapsed().as_millis()),
                    );
                    if let Some(file) = &file {
                        budget -= file.bytes;
                    }
                    if result.send((key, file)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            tasks,
            results,
            cancel,
            queued: 0,
        })
    }

    fn queue(&mut self, key: String, face: Face) -> bool {
        if self.tasks.send((key, face)).is_err() {
            return false;
        }
        self.queued += 1;
        true
    }

    pub(super) fn poll(&mut self, assets: &mut Resources) -> (bool, bool) {
        let mut changed = false;
        let mut bytes = font_bytes(assets);
        loop {
            let (key, file) = match self.results.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.queued = 0;
                    break;
                }
            };
            self.queued -= 1;
            if let Some(file) = file
                && assets.attempted_fonts.contains(&key)
                && !assets.font_files.contains_key(&key)
                && assets.font_files.len() < 32
                && file.bytes <= DOCUMENT_FONT_LIMIT - bytes
            {
                bytes += file.bytes;
                assets.font_files.insert(key, file);
                changed = true;
            }
        }
        if changed {
            update_web_fonts(assets);
        }
        (changed, self.queued == 0)
    }
}

impl Drop for PendingFonts {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn font_bytes(assets: &Resources) -> usize {
    assets.font_files.values().map(|file| file.bytes).sum()
}

fn update_web_fonts(assets: &mut Resources) {
    assets.web_fonts = WebFonts::new(assets.font_files.values().cloned().collect());
}

impl Load<'_> {
    fn fetch_font(&mut self, url: Url, secure: bool) -> Option<Vec<u8>> {
        let mut opened = self.open(url, Kind::Font, secure, None, false, None).ok()?;
        let headers = opened.body.headers().clone();
        let mut data = Vec::new();
        let mut buffer = [0u8; 16 * 1024];
        let mut reader = opened.body.body_mut().as_reader();
        loop {
            if self.cancel.load(Ordering::Relaxed) || self.deadline <= std::time::Instant::now() {
                return None;
            }
            let read = reader.read(&mut buffer).ok()?;
            if read == 0 {
                break;
            }
            if read > FONT_LIMIT.saturating_sub(data.len()) {
                return None;
            }
            data.try_reserve(read).ok()?;
            data.extend_from_slice(&buffer[..read]);
        }
        if let Some(request) = &opened.cache_request {
            self.network
                .cache
                .store(request, opened.status, &headers, &data);
        }
        Some(data)
    }
    pub(super) fn font_assets(
        &mut self,
        document: &Document,
        page_url: &Url,
        assets: &mut Resources,
        mut progressive: Option<&mut Option<PendingFonts>>,
    ) {
        let mut faces = Vec::new();
        for sheet in assets.styles.values() {
            collect(&sheet.sheet, &mut faces, 0, self.network.viewport);
        }
        for sheet in &assets.extension_styles {
            collect(sheet, &mut faces, 0, self.network.viewport);
        }
        let present = faces.iter().map(Face::key).collect::<HashSet<_>>();
        let before = assets.font_files.len();
        assets.font_files.retain(|key, _| present.contains(key));
        assets.attempted_fonts.retain(|key| present.contains(key));
        let mut changed = before != assets.font_files.len();
        if faces.is_empty() {
            assets.web_fonts = None;
            return;
        }
        // Scripts can request the same styles repeatedly as parsing proceeds.
        // Once every current face is loaded or queued, there is no need to
        // recalculate styles for the entire document to discover more fonts.
        if present.is_subset(&assets.attempted_fonts) {
            if changed {
                update_web_fonts(assets);
            }
            return;
        }
        let mut cascade =
            Cascade::for_viewport_with_styles(document, self.network.viewport, assets);
        cascade.index_ancestors(document);
        let mut styles = HashMap::from_iter([(Document::ROOT, Rc::new(ComputedStyle::default()))]);
        let mut used: HashMap<String, HashSet<u32>> = HashMap::default();
        let mut hidden = HashSet::default();
        let forms = crate::html::forms::FormState::default();
        let mut add_text = |style: &ComputedStyle, text: &str| {
            if !style.visible || text.is_empty() {
                return;
            }
            for family in style.font.family.split(',') {
                used.entry(family.trim().trim_matches(['\'', '"']).to_ascii_lowercase())
                    .or_default()
                    .extend(text.chars().map(|ch| ch as u32));
            }
        };
        for (node, value) in document.walk(Document::ROOT).take(100_000) {
            if value.parent.is_some_and(|parent| hidden.contains(&parent)) {
                hidden.insert(node);
                continue;
            }
            let parent = value
                .parent
                .and_then(|parent| styles.get(&parent))
                .cloned()
                .unwrap_or_else(|| Rc::clone(&styles[&Document::ROOT]));
            if let NodeKind::Text(text) = &value.kind {
                add_text(&parent, text);
            }
            if value.name().is_none() {
                continue;
            }
            let style =
                cascade.computed_shared(document, node, &parent, 16.0, self.network.viewport, None);
            if style.display == crate::css::Display::None {
                hidden.insert(node);
            } else if value.name() == Some("input") {
                add_text(
                    &style,
                    value
                        .attribute("value")
                        .or_else(|| value.attribute("placeholder"))
                        .unwrap_or(""),
                );
            }
            // Icon fonts often have no text nodes. Their private-use glyphs
            // only occur in generated content, sometimes on empty elements.
            if cascade.has_generated_rules
                && style.display != crate::css::Display::None
                && !matches!(
                    value.name(),
                    Some(
                        "img"
                            | "input"
                            | "textarea"
                            | "select"
                            | "br"
                            | "wbr"
                            | "hr"
                            | "iframe"
                            | "object"
                    )
                )
            {
                for pseudo in [PseudoElement::Before, PseudoElement::After] {
                    if let Some(generated) = cascade.computed_pseudo(
                        document,
                        node,
                        &style,
                        16.0,
                        self.network.viewport,
                        &forms,
                        pseudo,
                    ) && let Some(text) = generated.content.as_deref()
                    {
                        add_text(&generated, text);
                    }
                }
            }
            styles.insert(node, style);
        }
        let mut bytes = font_bytes(assets);
        for face in faces {
            if assets.font_files.len() >= 32
                || assets.attempted_fonts.len() >= 128
                || self.cancel.load(Ordering::Relaxed)
                || self.deadline <= std::time::Instant::now()
            {
                break;
            }
            let key = face.key();
            let Some(characters) = used.get(&face.face.family.to_ascii_lowercase()) else {
                continue;
            };
            if assets.attempted_fonts.contains(&key)
                || !face.face.ranges.is_empty()
                    && !characters.iter().any(|ch| {
                        face.face
                            .ranges
                            .iter()
                            .any(|(first, last)| (*first..=*last).contains(ch))
                    })
            {
                continue;
            }
            if face.swap
                && let Some(pending) = progressive.as_deref_mut()
            {
                if pending.is_none() {
                    *pending = PendingFonts::start(self, page_url.clone());
                }
                if let Some(batch) = pending {
                    if batch.queue(key.clone(), face) {
                        assets.attempted_fonts.insert(key);
                    }
                    continue;
                }
            }
            assets.attempted_fonts.insert(key.clone());
            if let Some(file) = self.load_face(face, page_url, DOCUMENT_FONT_LIMIT - bytes) {
                bytes += file.bytes;
                assets.font_files.insert(key, file);
                changed = true;
            }
        }
        if changed {
            update_web_fonts(assets);
        }
    }

    fn load_face(&mut self, face: Face, page_url: &Url, remaining: usize) -> Option<Arc<FontFile>> {
        if remaining == 0 {
            return None;
        }
        for source in &face.urls {
            let data = if source.starts_with("data:") {
                if source.len() > 24 * 1024 * 1024 {
                    continue;
                }
                let Some(data) = data_url::DataUrl::process(source)
                    .ok()
                    .and_then(|data| data.decode_to_vec().ok())
                    .map(|(data, _)| data)
                else {
                    continue;
                };
                data
            } else {
                let Some(url) = super::resource_address(page_url, source) else {
                    continue;
                };
                let Some(data) = self.fetch_font(url, page_url.scheme() == "https") else {
                    continue;
                };
                data
            };
            if data.len() <= remaining
                && let Some(file) = FontFile::new(face.face.clone(), &data)
                && file.bytes <= remaining
            {
                return Some(file);
            }
        }
        None
    }
}

fn collect(sheet: &Stylesheet, faces: &mut Vec<Face>, depth: usize, viewport: Viewport) {
    if depth > 12 || faces.len() >= 128 {
        return;
    }
    for rule in &sheet.rules {
        if faces.len() >= 128 {
            break;
        }
        match rule {
            Rule::At {
                name,
                block: Some(block),
                ..
            } if name.eq_ignore_ascii_case("font-face") => {
                if let Some(face) = parse_face(block) {
                    faces.push(face);
                }
            }
            Rule::Imported { sheet, media, .. } => {
                if media.is_empty()
                    || crate::css::MediaQueries::parse(&serialize_components(media))
                        .matches(viewport)
                {
                    collect(sheet, faces, depth + 1, viewport);
                }
            }
            Rule::At {
                name,
                prelude,
                block: Some(block),
            } => {
                let enabled = name.eq_ignore_ascii_case("layer")
                    || name.eq_ignore_ascii_case("media")
                        && crate::css::MediaQueries::parse(&serialize_components(prelude))
                            .matches(viewport)
                    || name.eq_ignore_ascii_case("supports")
                        && crate::css::supports_text(&serialize_components(prelude));
                if enabled {
                    collect(
                        &parse_stylesheet(&serialize_components(block)),
                        faces,
                        depth + 1,
                        viewport,
                    );
                }
            }
            _ => {}
        }
    }
}

fn parts(input: &[Component]) -> Vec<&Component> {
    input
        .iter()
        .filter(|value| !matches!(value, Component::Token(Token::Whitespace)))
        .collect()
}

fn parse_face(block: &[Component]) -> Option<Face> {
    let mut family = None;
    let mut sources = None;
    let mut weight = (400.0, 400.0);
    let mut italic = false;
    let mut swap = false;
    let mut ranges = Vec::new();
    for declaration in parse_declarations(block) {
        if declaration.important {
            continue;
        }
        let values = parts(&declaration.value);
        match declaration.name.as_str() {
            "font-family" => {
                let names = values
                    .iter()
                    .map(|value| match value {
                        Component::Token(Token::String(name) | Token::Ident(name)) => {
                            Some(name.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                if names.is_empty() {
                    return None;
                }
                family = Some(names.join(" "));
            }
            "src" => sources = Some(declaration.value.clone()),
            "font-weight" => {
                let absolute_weight = |part: &Component| match part {
                    Component::Token(Token::Number(number))
                        if (1.0..=1000.0).contains(&number.value) =>
                    {
                        Some(number.value)
                    }
                    Component::Token(Token::Ident(name)) if name.eq_ignore_ascii_case("normal") => {
                        Some(400.0)
                    }
                    Component::Token(Token::Ident(name)) if name.eq_ignore_ascii_case("bold") => {
                        Some(700.0)
                    }
                    _ => None,
                };
                weight = match values.as_slice() {
                    [part] => {
                        let value = absolute_weight(part)?;
                        (value, value)
                    }
                    [first, last] => {
                        let first = absolute_weight(first)?;
                        let last = absolute_weight(last)?;
                        (first.min(last), first.max(last))
                    }
                    _ => return None,
                };
            }
            "font-style" => {
                italic = match values.as_slice() {
                    [Component::Token(Token::Ident(name))]
                        if name.eq_ignore_ascii_case("normal") =>
                    {
                        false
                    }
                    [Component::Token(Token::Ident(name))]
                        if name.eq_ignore_ascii_case("italic")
                            || name.eq_ignore_ascii_case("oblique") =>
                    {
                        true
                    }
                    _ => return None,
                }
            }
            "font-display" => {
                swap = matches!(values.as_slice(), [Component::Token(Token::Ident(name))]
                    if name.eq_ignore_ascii_case("swap"));
            }
            "unicode-range" => ranges = unicode_ranges(&serialize_components(&declaration.value))?,
            _ => {}
        }
    }
    let family = family?;
    if family.len() > 256 || family.contains('\0') {
        return None;
    }
    let sources = sources?;
    let mut urls = Vec::new();
    for source in sources.split(|value| matches!(value, Component::Token(Token::Comma))) {
        let values = parts(source);
        let Some(first) = values.first() else {
            continue;
        };
        let url = match first {
            Component::Token(Token::Url(url)) => url.clone(),
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("url") => {
                match parts(arguments).as_slice() {
                    [Component::Token(Token::String(url))] => url.clone(),
                    _ => continue,
                }
            }
            _ => continue,
        };
        let supported = values[1..].iter().all(|component| match component {
            Component::Function { name, arguments } if name.eq_ignore_ascii_case("format") => {
                match parts(arguments).as_slice() {
                    [Component::Token(Token::String(format) | Token::Ident(format))] => matches!(
                        format.to_ascii_lowercase().as_str(),
                        "truetype" | "opentype" | "woff" | "woff2"
                    ),
                    _ => false,
                }
            }
            _ => false,
        });
        if supported {
            urls.push(url);
        }
    }
    (!urls.is_empty()).then_some(Face {
        face: FontFace {
            family,
            weight,
            italic,
            ranges,
        },
        urls,
        swap,
    })
}

fn unicode_ranges(input: &str) -> Option<Vec<(u32, u32)>> {
    let input = input.replace(char::is_whitespace, "").to_ascii_uppercase();
    input
        .split(',')
        .map(|part| {
            let range = part.strip_prefix("U+")?;
            let (first, last) = if range.contains('?') {
                if range.len() > 6
                    || range.contains('-')
                    || range.trim_end_matches('?').contains('?')
                {
                    return None;
                }
                (
                    u32::from_str_radix(&range.replace('?', "0"), 16).ok()?,
                    u32::from_str_radix(&range.replace('?', "F"), 16).ok()?,
                )
            } else if let Some((first, last)) = range.split_once('-') {
                (
                    u32::from_str_radix(first, 16).ok()?,
                    u32::from_str_radix(last, 16).ok()?,
                )
            } else {
                let value = u32::from_str_radix(range, 16).ok()?;
                (value, value)
            };
            (first <= last && last <= 0x10ffff).then_some((first, last))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fonts_require_cors_and_only_download_visible_used_ranges() {
        use std::{
            io::Write,
            net::TcpListener,
            sync::{Arc, atomic::AtomicBool},
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let target = format!("http://{}", listener.local_addr().unwrap());
        // A different port creates a different origin without external DNS.
        let source = Url::parse("http://127.0.0.1:1/document").unwrap();
        let data = std::fs::read("packaging/fonts/NotoSansJP-Regular.otf").unwrap();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut paths = Vec::new();
            while paths.len() < 2 && Instant::now() < deadline {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") && request.len() < 16_384 {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.extend(byte);
                }
                let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
                assert!(
                    request.contains("\r\norigin: http://127.0.0.1:1\r\n"),
                    "{request}"
                );
                assert!(request.contains("\r\nsec-fetch-dest: font\r\n"));
                assert!(request.contains("\r\nsec-fetch-mode: cors\r\n"));
                let path = request.split_whitespace().nth(1).unwrap().to_string();
                let cors = if path == "/allowed" {
                    "Access-Control-Allow-Origin: *\r\n"
                } else {
                    ""
                };
                let body = if path == "/allowed" {
                    data.as_slice()
                } else {
                    b"no CORS".as_slice()
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: font/otf\r\nContent-Length: {}\r\n{cors}Connection: close\r\n\r\n", body.len()).unwrap();
                let _ = stream.write_all(body);
                paths.push(path);
            }
            paths.sort();
            paths
        });
        let css = format!(
            r#"
            @font-face{{font-family:Allowed;src:url('{target}/allowed');unicode-range:U+EA95;font-display:swap}}
            @font-face{{font-family:Denied;src:url('{target}/denied')}}
            @font-face{{font-family:Unused;src:url('{target}/unused')}}
            @font-face{{font-family:Hidden;src:url('{target}/hidden')}}
            @font-face{{font-family:Range;src:url('{target}/range');unicode-range:U+400-4FF}}
            h1::before{{content:"\ea95";font-family:Allowed}} h2{{font-family:Denied}} aside{{display:none;font-family:Hidden}}
            p{{font-family:Range}} .absent{{font-family:Unused}}
        "#
        );
        let document = crate::html::parse(
            "<style id=fonts></style><h1></h1><h2>Denied text</h2><aside><span>Hidden text</span></aside><p>ASCII range</p>",
        );
        let network = super::super::Network {
            progressive_images: true,
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut loading = Load::new(&network, &cancel, Some(source.clone()), false);
        let mut resources = Resources::default();
        resources.styles.insert(
            document.element_by_id("fonts").unwrap(),
            crate::resources::StylesheetResource {
                sheet: Arc::new(parse_stylesheet(&css)),
                inline_source: Some(Arc::from("")),
            },
        );
        let mut pending = None;
        loading.font_assets(&document, &source, &mut resources, Some(&mut pending));
        assert!(
            resources.web_fonts.is_none(),
            "fallback stays available before polling"
        );
        assert_eq!(server.join().unwrap(), ["/allowed", "/denied"]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut batch = pending.unwrap();
        loop {
            if batch.poll(&mut resources).1 {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(resources.font_files.len(), 1);
        assert_eq!(resources.attempted_fonts.len(), 2);
        assert!(
            resources
                .web_fonts
                .as_ref()
                .unwrap()
                .family("Allowed")
                .is_some()
        );
        assert!(
            resources
                .web_fonts
                .as_ref()
                .unwrap()
                .family("Denied")
                .is_none()
        );
        // A resource refresh neither requests the failed source again nor
        // replaces the immutable context while the same face set is present.
        let context = resources.web_fonts.as_ref().unwrap().id;
        loading.font_assets(&document, &source, &mut resources, None);
        assert_eq!(resources.web_fonts.as_ref().unwrap().id, context);
    }

    #[test]
    fn descriptors_and_unicode_ranges_are_preserved() {
        let mut faces = Vec::new();
        collect(
            &parse_stylesheet(
                "@font-face{font-family:'Example Face';font-weight:700;font-style:italic;src:local('Example'),url('font.woff2') format('woff2'),url('bad') format('collection');unicode-range:U+20-7E,U+4??}",
            ),
            &mut faces,
            0,
            Viewport::default(),
        );
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].face.family, "Example Face");
        assert_eq!(faces[0].face.weight, (700.0, 700.0));
        assert!(faces[0].face.italic);
        assert_eq!(faces[0].urls, ["font.woff2"]);
        assert_eq!(faces[0].face.ranges, [(0x20, 0x7e), (0x400, 0x4ff)]);
        assert!(unicode_ranges("U+110000").is_none());
        assert!(unicode_ranges("U+20-10").is_none());
    }
}
