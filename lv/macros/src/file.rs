//! Parses the files used by `html_file!`.

use std::fmt;

use proc_macro2::TokenStream;
use quote::ToTokens;

use crate::template::{
    Attribute, AttributeValue, Element, Node, RAW_ELEMENTS, VOID_ELEMENTS, check_attribute,
};

/// A mistake in a template file. Displays as `line:column: message`.
#[derive(Debug)]
pub struct FileError {
    line: usize,
    column: usize,
    message: String,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

/// A mistake at a byte offset.
struct Mistake {
    offset: usize,
    message: String,
}

/// A parsed value and the offset just after it.
type Parsed<T> = Result<(T, usize), Mistake>;

struct OpenTag<'a> {
    name: &'a str,
    offset: usize,
}

/// Parses a whole file, ignoring whitespace and comments at its start and end.
pub fn parse(source: &str) -> Result<Vec<Node>, FileError> {
    let is_blank = |node: &Node| matches!(node, Node::Markup(text) if text.trim().is_empty());
    parse_nodes(source, 0, None)
        .map(|(nodes, _)| {
            let content_end = nodes
                .iter()
                .rposition(|node| !is_blank(node))
                .map_or(0, |last| last + 1);
            nodes
                .into_iter()
                .take(content_end)
                .skip_while(is_blank)
                .collect()
        })
        .map_err(|mistake| {
            let before = &source[..mistake.offset];
            let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
            FileError {
                line: before.matches('\n').count() + 1,
                column: before[line_start..].chars().count() + 1,
                message: mistake.message,
            }
        })
}

fn mistake<T>(offset: usize, message: impl Into<String>) -> Result<T, Mistake> {
    Err(Mistake {
        offset,
        message: message.into(),
    })
}

/// Parses until the end of the source or the closing tag of `parent`.
fn parse_nodes(source: &str, start: usize, parent: Option<&OpenTag<'_>>) -> Parsed<Vec<Node>> {
    let mut nodes = Vec::new();
    let mut offset = start;
    loop {
        let rest = &source[offset..];
        if rest.is_empty() {
            return match parent {
                Some(tag) => mistake(tag.offset, format!("<{}> is never closed", tag.name)),
                None => Ok((nodes, offset)),
            };
        } else if rest.starts_with("<!--") {
            offset = match rest.find("-->") {
                Some(end) => offset + end + "-->".len(),
                None => return mistake(offset, "this comment is never closed"),
            };
        } else if rest.starts_with("</") {
            return parse_closing_tag(source, offset, parent).map(|((), end)| (nodes, end));
        } else if rest.starts_with("<!") {
            let (doctype, end) = parse_doctype(source, offset)?;
            nodes.push(doctype);
            offset = end;
        } else if rest.starts_with('<') {
            let (element, end) = parse_element(source, offset)?;
            nodes.push(Node::Element(element));
            offset = end;
        } else if rest.starts_with('{') {
            let (expression, end) = parse_expression(source, offset)?;
            nodes.push(Node::Expression(expression));
            offset = end;
        } else if rest.starts_with('}') {
            return mistake(offset, "unexpected `}`; write {\"}\"} for a literal brace");
        } else {
            let length = rest.find(['<', '{', '}']).unwrap_or(rest.len());
            nodes.push(Node::Markup(rest[..length].to_owned()));
            offset += length;
        }
    }
}

fn parse_closing_tag(source: &str, offset: usize, parent: Option<&OpenTag<'_>>) -> Parsed<()> {
    let (name, name_end) = parse_tag_name(source, offset + "</".len())?;
    match parent {
        Some(tag) if tag.name == name => {}
        Some(tag) => {
            return mistake(offset, format!("expected </{}>, found </{name}>", tag.name));
        }
        None => return mistake(offset, format!("</{name}> has no opening tag")),
    }
    let end = skip_whitespace(source, name_end);
    if source[end..].starts_with('>') {
        Ok(((), end + 1))
    } else {
        mistake(end, format!("expected `>` to end </{name}>"))
    }
}

fn parse_doctype(source: &str, offset: usize) -> Parsed<Node> {
    const DOCTYPE: &str = "<!DOCTYPE html>";
    let end = offset + DOCTYPE.len();
    match source.get(offset..end) {
        Some(text) if text.eq_ignore_ascii_case(DOCTYPE) => {
            Ok((Node::Markup(DOCTYPE.to_owned()), end))
        }
        _ => mistake(
            offset,
            format!("the only supported declaration is {DOCTYPE}"),
        ),
    }
}

fn parse_element(source: &str, offset: usize) -> Parsed<Element> {
    let (name, name_end) = parse_tag_name(source, offset + 1)?;
    let tag = OpenTag { name, offset };
    let mut attributes = Vec::new();
    let mut position = name_end;
    let element = |attributes, children| Element {
        name: name.to_owned(),
        attributes,
        children,
    };
    loop {
        position = skip_whitespace(source, position);
        let rest = &source[position..];
        if rest.is_empty() {
            return mistake(offset, format!("the opening tag <{name}> has no `>`"));
        } else if rest.starts_with("/>") {
            return Ok((element(attributes, Vec::new()), position + "/>".len()));
        } else if rest.starts_with('>') {
            position += 1;
            break;
        }
        let (attribute, end) = parse_attribute(source, position)?;
        if let Err(message) = check_attribute(&attribute) {
            return mistake(position, message);
        }
        attributes.push(attribute);
        position = end;
    }
    let (children, end) = if VOID_ELEMENTS.contains(&name) {
        (Vec::new(), position)
    } else if RAW_ELEMENTS.contains(&name) {
        parse_raw_content(source, position, &tag)?
    } else {
        parse_nodes(source, position, Some(&tag))?
    };
    Ok((element(attributes, children), end))
}

fn parse_raw_content(source: &str, start: usize, tag: &OpenTag<'_>) -> Parsed<Vec<Node>> {
    let Some(length) = source[start..].find(&format!("</{}", tag.name)) else {
        return mistake(tag.offset, format!("<{}> is never closed", tag.name));
    };
    let content_end = start + length;
    let ((), end) = parse_closing_tag(source, content_end, Some(tag))?;
    let content = source[start..content_end].to_owned();
    Ok((vec![Node::Markup(content)], end))
}

fn parse_attribute(source: &str, offset: usize) -> Parsed<Attribute> {
    let rest = &source[offset..];
    let name_length = rest
        .find(|c: char| c.is_whitespace() || "\"'<>/={}".contains(c))
        .unwrap_or(rest.len());
    if name_length == 0 {
        return mistake(offset, "expected an attribute name");
    }
    let name = rest[..name_length].to_owned();
    let name_end = offset + name_length;
    let equals = skip_whitespace(source, name_end);
    if !source[equals..].starts_with('=') {
        let value = AttributeValue::None;
        return Ok((Attribute { name, value }, name_end));
    }
    let (value, end) = parse_attribute_value(source, skip_whitespace(source, equals + 1))?;
    Ok((Attribute { name, value }, end))
}

fn parse_attribute_value(source: &str, offset: usize) -> Parsed<AttributeValue> {
    let quote = match source[offset..].chars().next() {
        Some('{') => {
            let (expression, end) = parse_expression(source, offset)?;
            return Ok((AttributeValue::Expression(expression), end));
        }
        Some(quote @ ('"' | '\'')) => quote,
        _ => {
            return mistake(
                offset,
                "an attribute value must be quoted or an {expression}",
            );
        }
    };
    let start = offset + 1;
    match source[start..].find(quote) {
        Some(length) => {
            let value = source[start..start + length].replace('"', "&quot;");
            Ok((AttributeValue::Fixed(value), start + length + 1))
        }
        None => mistake(offset, "this attribute value has no closing quote"),
    }
}

/// Parses `{expression}`, trying each `}` until the text before it is valid Rust.
///
/// This skips braces inside nested blocks and strings, where the text is incomplete.
fn parse_expression(source: &str, offset: usize) -> Parsed<TokenStream> {
    let start = offset + 1;
    let body = &source[start..];
    let found = body.match_indices('}').find_map(|(length, _)| {
        let expression = syn::parse_str::<syn::Expr>(&body[..length]).ok()?;
        Some((expression.to_token_stream(), start + length + 1))
    });
    found.map_or_else(|| mistake(offset, "this is not a valid {expression}"), Ok)
}

fn parse_tag_name(source: &str, offset: usize) -> Parsed<&str> {
    let rest = &source[offset..];
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return mistake(offset, "expected a tag name; write `<` in text as &lt;");
    }
    let length = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .unwrap_or(rest.len());
    Ok((&rest[..length], offset + length))
}

fn skip_whitespace(source: &str, offset: usize) -> usize {
    source.len() - source[offset..].trim_start().len()
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn mistakes_have_a_position() {
        let cases = [
            (
                "\n<div>\n  <p>hi\n</div>",
                "4:1: expected </p>, found </div>",
            ),
            ("<main>\n  <b>hi</b>", "1:1: <main> is never closed"),
            ("hi</p>", "1:3: </p> has no opening tag"),
            (
                "é <p class=x></p>",
                "1:12: an attribute value must be quoted or an {expression}",
            ),
            (
                "a < b",
                "1:4: expected a tag name; write `<` in text as &lt;",
            ),
            ("<p>\n{a b}</p>", "2:1: this is not a valid {expression}"),
            (
                "a } b",
                "1:3: unexpected `}`; write {\"}\"} for a literal brace",
            ),
            ("<script>let a = {};", "1:1: <script> is never closed"),
            ("<!-- hi", "1:1: this comment is never closed"),
            (
                "<b
  phx-click=\"add\">",
                "2:3: `phx-click` takes a typed event, such as phx-click={TodoEvent::Delete { id }}",
            ),
        ];
        for (source, expected) in cases {
            let error = parse(source).expect_err(source);
            assert_eq!(error.to_string(), expected, "{source:?}");
        }
    }
}
