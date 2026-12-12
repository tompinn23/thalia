//! The syntax tree shared by both macros, and the code generated from it.

use proc_macro2::TokenStream;
use quote::quote;

/// Elements that have no content and no closing tag.
pub const VOID_ELEMENTS: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements whose content is not HTML.
pub const RAW_ELEMENTS: [&str; 2] = ["script", "style"];

/// Attributes that send an event, and so accept only typed events.
const EVENT_ATTRIBUTES: [&str; 14] = [
    "phx-blur",
    "phx-change",
    "phx-click",
    "phx-click-away",
    "phx-focus",
    "phx-keydown",
    "phx-keyup",
    "phx-submit",
    "phx-viewport-bottom",
    "phx-viewport-top",
    "phx-window-blur",
    "phx-window-focus",
    "phx-window-keydown",
    "phx-window-keyup",
];

/// Rejects an event attribute whose value is not an expression.
pub fn check_attribute(attribute: &Attribute) -> Result<(), String> {
    let name = &attribute.name;
    match attribute.value {
        AttributeValue::Expression(_) => Ok(()),
        AttributeValue::None | AttributeValue::Fixed(_)
            if EVENT_ATTRIBUTES.contains(&name.as_str()) =>
        {
            Err(format!(
                "`{name}` takes a typed event, such as {name}={{TodoEvent::Delete {{ id }}}}"
            ))
        }
        AttributeValue::None | AttributeValue::Fixed(_) => Ok(()),
    }
}

#[derive(Debug)]
pub enum Node {
    /// HTML that is output as it is.
    Markup(String),
    Expression(TokenStream),
    Element(Element),
}

#[derive(Debug)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Node>,
}

#[derive(Debug)]
pub struct Attribute {
    pub name: String,
    pub value: AttributeValue,
}

#[derive(Debug)]
pub enum AttributeValue {
    None,
    /// Text that is already escaped for double quotes.
    Fixed(String),
    Expression(TokenStream),
}

enum Piece {
    Static(String),
    Dynamic(TokenStream),
}

/// Generates an expression of type `lv::Rendered`.
pub fn expand(nodes: &[Node]) -> TokenStream {
    let root = matches!(nodes, [Node::Element(_)]);
    let mut statics = Vec::new();
    let mut dynamics = Vec::new();
    let mut current = String::new();
    for piece in nodes.iter().flat_map(node_pieces) {
        match piece {
            Piece::Static(markup) => current.push_str(&markup),
            Piece::Dynamic(expression) => {
                statics.push(std::mem::take(&mut current));
                dynamics.push(expression);
            }
        }
    }
    statics.push(current);
    quote! {
        ::lv::macro_support::template(
            &[#(#statics),*],
            ::std::vec![#(#dynamics),*],
            #root,
        )
    }
}

fn node_pieces(node: &Node) -> Vec<Piece> {
    match node {
        Node::Markup(markup) => vec![Piece::Static(markup.clone())],
        Node::Expression(expression) => vec![Piece::Dynamic(
            quote!(::lv::Content::into_dynamic(#expression)),
        )],
        Node::Element(element) => element_pieces(element),
    }
}

fn element_pieces(element: &Element) -> Vec<Piece> {
    let name = &element.name;
    let closing = if VOID_ELEMENTS.contains(&name.as_str()) {
        String::new()
    } else {
        format!("</{name}>")
    };
    [Piece::Static(format!("<{name}"))]
        .into_iter()
        .chain(element.attributes.iter().map(attribute_piece))
        .chain([Piece::Static(">".to_owned())])
        .chain(element.children.iter().flat_map(node_pieces))
        .chain([Piece::Static(closing)])
        .collect()
}

fn attribute_piece(attribute: &Attribute) -> Piece {
    let name = &attribute.name;
    match &attribute.value {
        AttributeValue::None => Piece::Static(format!(" {name}")),
        AttributeValue::Fixed(value) => Piece::Static(format!(" {name}=\"{value}\"")),
        AttributeValue::Expression(expression) if EVENT_ATTRIBUTES.contains(&name.as_str()) => {
            Piece::Dynamic(quote!(::lv::macro_support::event(#name, &(#expression))))
        }
        AttributeValue::Expression(expression) => {
            Piece::Dynamic(quote!(::lv::macro_support::attribute(#name, #expression)))
        }
    }
}
