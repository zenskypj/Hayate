//! HTML parsing, the "initial" insertion mode. Public identifiers are
//! case-insensitive. Most are prefixes (the suffix is often a language).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Standards,
    LimitedQuirks,
    Quirks,
}

pub(super) fn mode(
    name: &str,
    public: Option<&str>,
    system: Option<&str>,
    force_quirks: bool,
) -> Mode {
    if force_quirks
        || name != "html"
        || system.is_some_and(|id| {
            id.eq_ignore_ascii_case("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd")
        })
    {
        return Mode::Quirks;
    }
    let Some(public) = public else {
        return Mode::Standards;
    };
    let public = public.to_ascii_lowercase();
    if matches!(
        public.as_str(),
        "html" | "-//w3o//dtd w3 html strict 3.0//en//" | "-/w3c/dtd html 4.0 transitional/en"
    ) || QUIRKS_PREFIXES
        .iter()
        .any(|prefix| public.starts_with(prefix))
    {
        return Mode::Quirks;
    }
    if public.starts_with("-//w3c//dtd html 4.01 frameset//")
        || public.starts_with("-//w3c//dtd html 4.01 transitional//")
    {
        return if system.unwrap_or_default().is_empty() {
            Mode::Quirks
        } else {
            Mode::LimitedQuirks
        };
    }
    if public.starts_with("-//w3c//dtd xhtml 1.0 frameset//")
        || public.starts_with("-//w3c//dtd xhtml 1.0 transitional//")
    {
        return Mode::LimitedQuirks;
    }
    Mode::Standards
}

const QUIRKS_PREFIXES: &[&str] = &[
    "+//silmaril//dtd html pro v0r11 19970101//",
    "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    "-//as//dtd html 3.0 aswedit + extensions//",
    "-//ietf//dtd html 2.0 level 1//",
    "-//ietf//dtd html 2.0 level 2//",
    "-//ietf//dtd html 2.0 strict level 1//",
    "-//ietf//dtd html 2.0 strict level 2//",
    "-//ietf//dtd html 2.0 strict//",
    "-//ietf//dtd html 2.0//",
    "-//ietf//dtd html 2.1e//",
    "-//ietf//dtd html 3.0//",
    "-//ietf//dtd html 3.2 final//",
    "-//ietf//dtd html 3.2//",
    "-//ietf//dtd html 3//",
    "-//ietf//dtd html level 0//",
    "-//ietf//dtd html level 1//",
    "-//ietf//dtd html level 2//",
    "-//ietf//dtd html level 3//",
    "-//ietf//dtd html strict level 0//",
    "-//ietf//dtd html strict level 1//",
    "-//ietf//dtd html strict level 2//",
    "-//ietf//dtd html strict level 3//",
    "-//ietf//dtd html strict//",
    "-//ietf//dtd html//",
    "-//metrius//dtd metrius presentational//",
    "-//microsoft//dtd internet explorer 2.0 html strict//",
    "-//microsoft//dtd internet explorer 2.0 html//",
    "-//microsoft//dtd internet explorer 2.0 tables//",
    "-//microsoft//dtd internet explorer 3.0 html strict//",
    "-//microsoft//dtd internet explorer 3.0 html//",
    "-//microsoft//dtd internet explorer 3.0 tables//",
    "-//netscape comm. corp.//dtd html//",
    "-//netscape comm. corp.//dtd strict html//",
    "-//o'reilly and associates//dtd html 2.0//",
    "-//o'reilly and associates//dtd html extended 1.0//",
    "-//o'reilly and associates//dtd html extended relaxed 1.0//",
    "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    "-//spyglass//dtd html 2.0 extended//",
    "-//sq//dtd html 2.0 hotmetal + extensions//",
    "-//sun microsystems corp.//dtd hotjava html//",
    "-//sun microsystems corp.//dtd hotjava strict html//",
    "-//w3c//dtd html 3 1995-03-24//",
    "-//w3c//dtd html 3.2 draft//",
    "-//w3c//dtd html 3.2 final//",
    "-//w3c//dtd html 3.2//",
    "-//w3c//dtd html 3.2s draft//",
    "-//w3c//dtd html 4.0 frameset//",
    "-//w3c//dtd html 4.0 transitional//",
    "-//w3c//dtd html experimental 19960712//",
    "-//w3c//dtd html experimental 970421//",
    "-//w3c//dtd w3 html//",
    "-//w3o//dtd w3 html 3.0//",
    "-//webtechs//dtd mozilla html 2.0//",
    "-//webtechs//dtd mozilla html//",
];

#[cfg(test)]
mod tests {
    use super::super::{parse, parse_srcdoc};

    #[test]
    fn public_and_system_identifiers_select_the_document_mode() {
        let html4 = "-//W3C//DTD HTML 4.01 Transitional//EN";
        for (public, system, quirks, limited) in [
            (html4, "", true, false),
            (html4, "\"\"", true, false),
            (html4, "\"loose.dtd\"", false, true),
            ("-//w3c//DTD XHTML 1.0 Frameset//en", "", false, true),
            (
                "-//W3C//DTD HTML 4.0 Transitional//EN",
                "\"loose.dtd\"",
                true,
                false,
            ),
            ("-//IETF//DTD HTML 3.2 Final//EN", "", true, false),
            ("-//IETF//DTD HTML 5.0//EN", "", false, false),
            ("-//W3C//DTD HTML 4.01//EN", "\"strict.dtd\"", false, false),
        ] {
            let input = format!("<!DOCTYPE HTML PUBLIC \"{public}\" {system}><p>text");
            let doc = parse(&input);
            assert_eq!(
                (doc.quirks_mode, doc.limited_quirks_mode),
                (quirks, limited),
                "{input}"
            );
            let frame = parse_srcdoc(&input);
            assert!(!frame.quirks_mode && !frame.limited_quirks_mode);
        }
        assert!(!parse_srcdoc("").quirks_mode);
        assert!(!parse_srcdoc("<p>no doctype").quirks_mode);
        assert!(parse("").quirks_mode);
    }
}
