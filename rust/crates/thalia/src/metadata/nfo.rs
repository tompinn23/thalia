//! Port of lib/thalia/metadata/nfo.ex: Kodi .nfo text as plain element maps. Parsed with
//! quick-xml, which keeps tag names as strings and never loads entities or DTDs (no XXE): a
//! DOCTYPE is refused.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use fancy_regex::Regex;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// An XML element. `name` is lowercased; `text` is its own character data, trimmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub text: String,
    pub children: Vec<Element>,
}

static XML_DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*<\?xml[^>]*\?>").unwrap());
/// An & that doesn't start an XML entity or character reference: real NFOs have them unescaped
/// in URLs (?tab=series&id=78804), which strict XML rejects.
static BARE_AMPERSAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(?!(?:amp|lt|gt|quot|apos|#[0-9]+|#x[0-9a-fA-F]+);)").unwrap());

/// The top-level elements of an NFO's text (several for multi-episode NFOs). Wrapped in `<nfo>`
/// so several roots still parse.
pub fn parse(text: &str) -> Result<Vec<Element>, String> {
    let body = text.replace('\u{feff}', "");
    let body = XML_DECLARATION.replace(&body, "");
    let body = BARE_AMPERSAND.replace_all(&body, "&amp;");
    let wrapped = format!("<nfo>{body}</nfo>");

    let mut reader = Reader::from_str(&wrapped);
    // The stack of open elements, innermost last, under a sentinel that ends up holding the
    // <nfo> wrapper.
    let mut stack = vec![Element::default()];
    let mut texts: Vec<String> = vec![String::new()];

    loop {
        let event = reader.read_event().map_err(|e| format!("not XML: {e}"))?;
        match event {
            Event::Start(start) => {
                stack.push(open(&start)?);
                texts.push(String::new());
            }
            Event::Empty(start) => {
                let element = open(&start)?;
                stack.last_mut().unwrap().children.push(element);
            }
            Event::End(_) => {
                if stack.len() < 2 {
                    return Err("not XML: unbalanced end tag".into());
                }
                let mut done = stack.pop().unwrap();
                done.text = texts.pop().unwrap().trim().to_string();
                stack.last_mut().unwrap().children.push(done);
            }
            Event::Text(t) => texts.last_mut().unwrap().push_str(&t),
            Event::CData(t) => texts.last_mut().unwrap().push_str(&t),
            Event::GeneralRef(r) => {
                let resolved = if r.is_char_ref() {
                    r.resolve_char_ref()
                        .map_err(|e| format!("not XML: {e}"))?
                        .ok_or_else(|| "not XML: bad character reference".to_string())?
                        .to_string()
                } else {
                    match &*r {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        other => return Err(format!("not XML: undefined entity {other}")),
                    }
                };
                texts.last_mut().unwrap().push_str(&resolved);
            }
            Event::DocType(_) => return Err("not XML: entities are not allowed".into()),
            Event::Eof => break,
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }

    if stack.len() != 1 {
        return Err("not XML: unclosed element".into());
    }
    let root = stack.pop().unwrap();
    match root.children.into_iter().next() {
        Some(wrapper) => Ok(wrapper.children),
        None => Err("not XML: empty".into()),
    }
}

fn open(start: &BytesStart) -> Result<Element, String> {
    let qname = start.name().as_ref().to_string();
    let local = qname.rsplit(':').next().unwrap_or(&qname).to_lowercase();
    let mut attrs = BTreeMap::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| format!("not XML: {e}"))?;
        let key = attr.key.as_ref().to_string();
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| format!("not XML: {e}"))?
            .into_owned();
        attrs.insert(key, value);
    }
    Ok(Element {
        name: local,
        attrs,
        text: String::new(),
        children: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elements_attributes_and_text() {
        let roots = parse(
            "\u{feff}<?xml version=\"1.0\"?>\n<TVShow><Title>Fire &amp; Ice</Title>\
             <uniqueid type=\"tvdb\">78874</uniqueid><thumb>https://x/?a=1&b=2</thumb></TVShow>",
        )
        .unwrap();
        assert_eq!(roots.len(), 1);
        let show = &roots[0];
        assert_eq!(show.name, "tvshow");
        assert_eq!(show.children[0].text, "Fire & Ice");
        assert_eq!(show.children[1].attrs["type"], "tvdb");
        assert_eq!(show.children[2].text, "https://x/?a=1&b=2");
    }

    #[test]
    fn several_roots_and_failures() {
        let roots =
            parse("<episodedetails/><episodedetails><title>b</title></episodedetails>").unwrap();
        assert_eq!(roots.len(), 2);
        assert!(parse("<tvshow><title>Firefly</tvshow>").is_err());
        assert!(parse("<!DOCTYPE x [<!ENTITY a \"b\">]><x>&a;</x>").is_err());
    }
}
