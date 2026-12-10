use hayate::{
    css::{
        Cascade, Component, Rule, Token as CssToken, Tokenizer as CssTokenizer, parse_declarations,
        parse_stylesheet,
    },
    html::{Document, FragmentContext, Namespace, NodeId, NodeKind, parse, parse_fragment},
};

fn element_names(document: &Document, id: NodeId) -> Vec<&str> {
    document
        .node(id)
        .children
        .iter()
        .filter_map(|&child| document.node(child).name())
        .collect()
}

#[test]
fn html_character_references_and_text_modes() {
    let document = parse(
        "<!doctype html><title>&NotEqualTilde;&#x80; &amp; <b>日本</title>\n\
        <p id=x title='&notit; &not;'>&notit;\0<textarea>\r\n&lt;b&gt;</textarea>\
        <script><!--<script></script>--></script></p>",
    );
    assert!(!document.quirks_mode);
    let find = |name| {
        document
            .walk(Document::ROOT)
            .find(|(_, node)| node.name() == Some(name))
            .unwrap()
            .0
    };
    assert_eq!(
        document.text_content(find("title")),
        "\u{2242}\u{338}€ & <b>日本"
    );
    let p = document.element_by_id("x").unwrap();
    assert_eq!(document.node(p).attribute("title"), Some("&notit; ¬"));
    assert_eq!(document.text_content(find("textarea")), "<b>");
    assert_eq!(
        document.text_content(find("script")),
        "<!--<script></script>-->"
    );
    assert!(document.text_content(p).starts_with("¬it;"));
}

#[test]
fn html_foster_parenting_and_formatting_adoption() {
    let document =
        parse("<!doctype html><body id=b><table id=t>outside<tr><td>cell</table><a>1<p>2</a>3</p>");
    let body = document.element_by_id("b").unwrap();
    let table = document.element_by_id("t").unwrap();
    assert_eq!(element_names(&document, table), ["tbody"]);
    assert_eq!(document.text_content(table), "cell");
    assert!(
        matches!(&document.node(document.node(body).children[0]).kind, NodeKind::Text(value) if value == "outside")
    );
    assert_eq!(element_names(&document, body), ["table", "a", "p"]);
    let p = document.node(body).children[3];
    assert_eq!(element_names(&document, p), ["a"]);
    assert_eq!(document.text_content(p), "23");
}

#[test]
fn html_fragments_use_the_contextual_namespace_and_insertion_mode() {
    let table = parse_fragment(
        "<td id=x>cell",
        FragmentContext {
            namespace: Namespace::Html,
            name: "table",
        },
    );
    assert_eq!(element_names(&table, Document::ROOT), ["tbody"]);
    assert_eq!(
        table.text_content(table.element_by_id("x").unwrap()),
        "cell"
    );
    let svg = parse_fragment(
        "<linearGradient id=x/>",
        FragmentContext {
            namespace: Namespace::Svg,
            name: "svg",
        },
    );
    let id = svg.node(Document::ROOT).children[0];
    assert_eq!(svg.node(id).namespace(), Some(Namespace::Svg));
    assert_eq!(svg.node(id).name(), Some("linearGradient"));
}

#[test]
fn css_tokenizer_handles_escapes_dimensions_and_url_recovery() {
    let tokens =
        CssTokenizer::new(r#"\63 lass +2e2px #[id] #\31 23 url( x.png ) url(a b) url(  "x.png")"#)
            .filter(|token| *token != CssToken::Whitespace)
            .collect::<Vec<_>>();
    assert_eq!(tokens[0], CssToken::Ident("class".into()));
    assert!(
        matches!(&tokens[1], CssToken::Dimension(number, unit) if number.value == 200.0 && !number.integer && unit == "px")
    );
    assert_eq!(
        tokens[6],
        CssToken::Hash {
            value: "123".into(),
            id: true
        }
    );
    assert_eq!(tokens[7], CssToken::Url("x.png".into()));
    assert_eq!(tokens[8], CssToken::BadUrl);
    assert_eq!(tokens[9], CssToken::Function("url".into()));
    assert_eq!(tokens[10], CssToken::String("x.png".into()));
}

#[test]
fn css_declarations_keep_nested_values_and_cascade_against_html() {
    let document = parse(
        r#"<!doctype html><style>
        #test { color: red }
        main > p[data-label="DEMO" i]:not(.hidden) + p { color: green !important }
        p, :unsupported { display: none !important }
        p { width: calc(2em + var(--unit)); width: 14px }
        :where(#test) { color: orange }
        </style><template><style>#test {color: black !important}</style></template>
        <main><p data-label="demo"></p><p id=test style="color: blue; --unit: 2px">Hayate</p></main>"#,
    );
    let id = document.element_by_id("test").unwrap();
    let style = Cascade::from_document(&document).declarations(&document, id);
    assert_eq!(
        style["color"].value,
        [Component::Token(CssToken::Ident("green".into()))]
    );
    assert!(style["color"].important);
    assert!(!style.contains_key("display"));
    assert!(
        matches!(&style["width"].value[0], Component::Token(CssToken::Dimension(number, unit))
        if number.value == 14.0 && unit == "px")
    );
    assert!(style.contains_key("--unit"));

    let sheet = parse_stylesheet(
        r#"@media screen { p { color: red } } p { width: calc(1px + var(--x)); broken; }"#,
    );
    assert!(matches!(&sheet.rules[0], Rule::At { name, block: Some(_), .. } if name == "media"));
    let Rule::Qualified { block, .. } = &sheet.rules[1] else {
        panic!("expected a qualified rule")
    };
    let declarations = parse_declarations(block);
    assert_eq!(declarations.len(), 1);
    assert!(
        matches!(&declarations[0].value[0], Component::Function { name, .. } if name == "calc")
    );
}
