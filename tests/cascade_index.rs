use hayate::{
    css::{Cascade, Component, Token},
    html::parse,
};

fn property(source: &str, id: &str, name: &str) -> Vec<Component> {
    let document = parse(source);
    let node = document.element_by_id(id).unwrap();
    Cascade::from_document(&document).declarations(&document, node)[name]
        .value
        .clone()
}

fn ident(value: &str) -> Vec<Component> {
    vec![Component::Token(Token::Ident(value.to_owned()))]
}

#[test]
fn grouped_selectors_use_the_highest_matching_specificity() {
    let source = r#"<!doctype html><style>
        div, .row, #target { color: red; background-color: yellow }
        .row { color: blue }
        #absent, div { background-color: red }
        .row { background-color: green }
        </style><div id=target class="row row"></div>"#;
    // The ID selector in the first rule matches, so later class rules lose.
    assert_eq!(property(source, "target", "color"), ident("red"));
    assert_eq!(
        property(source, "target", "background-color"),
        ident("yellow")
    );

    let source = source.replace("#target", "#missing");
    // Unmatched high-specificity selectors must not contribute specificity.
    assert_eq!(property(&source, "target", "color"), ident("blue"));
    assert_eq!(
        property(&source, "target", "background-color"),
        ident("green")
    );
}

#[test]
fn grouped_rules_preserve_source_order_and_important_layers() {
    let source = r#"<!doctype html><style>
        @layer first, second;
        @layer first { .row, #target { color: red !important } }
        @layer second { #target, .row { color: blue !important } }
        .row, div { background-color: red; background-color: yellow }
        div, .row { background-color: green }
        </style><div id=target class=row></div>"#;
    assert_eq!(property(source, "target", "color"), ident("red"));
    assert_eq!(
        property(source, "target", "background-color"),
        ident("green")
    );
}

#[test]
fn unindexed_selectors_and_compound_conditions_are_still_matched() {
    let source = r#"<!doctype html><style>
        #target.required, .absent, :is([data-match]) { color: green }
        #target.required { color: red }
        .absent, :where(div) { background-color: yellow }
        div:has(> span), #missing { display: block }
        </style><div id=target data-match><span></span></div>"#;
    assert_eq!(property(source, "target", "color"), ident("green"));
    assert_eq!(
        property(source, "target", "background-color"),
        ident("yellow")
    );
    assert_eq!(property(source, "target", "display"), ident("block"));
}

#[test]
fn selector_index_preserves_html_and_quirks_case_rules() {
    let markup = r#"<style>
        #TARGET, .ROW { color: red }
        DIV, .unused { background-color: yellow }
        </style><div id=target class=row></div>"#;
    let standard = format!("<!doctype html>{markup}");
    let document = parse(&standard);
    let target = document.element_by_id("target").unwrap();
    let declarations = Cascade::from_document(&document).declarations(&document, target);
    assert!(!declarations.contains_key("color"));
    assert_eq!(declarations["background-color"].value, ident("yellow"));

    assert_eq!(property(markup, "target", "color"), ident("red"));
}
