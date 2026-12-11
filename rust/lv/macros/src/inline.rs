//! Parses the input of `html!`.

use proc_macro2::TokenStream;
use quote::ToTokens;
use rstml::{
    Parser, ParserConfig,
    node::{
        Infallible, KVAttributeValue, KeyedAttribute, KeyedAttributeValue, Node as InputNode,
        NodeAttribute, NodeBlock, NodeElement, NodeName,
    },
};
use syn::{Block, Expr, ExprLit, Lit, Stmt};

use crate::template::{
    Attribute, AttributeValue, Element, Node, RAW_ELEMENTS, VOID_ELEMENTS, check_attribute,
};

pub fn parse(input: TokenStream) -> syn::Result<Vec<Node>> {
    let config = ParserConfig::new().always_self_closed_elements(VOID_ELEMENTS.into());
    let nodes = Parser::new(config).parse_simple(input)?;
    convert_all(&nodes)
}

fn convert_all(nodes: &[InputNode]) -> syn::Result<Vec<Node>> {
    nodes
        .iter()
        .filter_map(|node| convert(node).transpose())
        .collect()
}

/// Returns `None` for nodes that produce no output.
fn convert(node: &InputNode) -> syn::Result<Option<Node>> {
    match node {
        InputNode::Comment(_) => Ok(None),
        InputNode::Element(element) => Ok(Some(Node::Element(convert_element(element)?))),
        InputNode::Text(text) => Ok(Some(Node::Markup(escape(&text.value_string())))),
        InputNode::Block(block) => Ok(Some(Node::Expression(match block {
            NodeBlock::ValidBlock(block) => expression(block),
            // Passed on so that rustc reports the syntax error.
            NodeBlock::Invalid(block) => block.to_token_stream(),
        }))),
        InputNode::RawText(text) => Err(syn::Error::new_spanned(
            text,
            "text in `html!` must be quoted, such as \"Hello\"",
        )),
        InputNode::Doctype(doctype) => Err(syn::Error::new_spanned(
            doctype,
            "`html!` does not support doctypes; put the page in a file and use `html_file!`",
        )),
        InputNode::Fragment(fragment) => Err(syn::Error::new_spanned(
            fragment,
            "fragments are not needed; `html!` accepts several nodes side by side",
        )),
        InputNode::Custom(custom) => Err(syn::Error::new_spanned(custom, "unsupported syntax")),
    }
}

fn convert_element(element: &NodeElement<Infallible>) -> syn::Result<Element> {
    let name = fixed_name(element.name(), "tag")?;
    let attributes = element
        .attributes()
        .iter()
        .map(convert_attribute)
        .collect::<syn::Result<_>>()?;
    let children = if RAW_ELEMENTS.contains(&name.as_str()) {
        raw_children(&name, &element.children)?
    } else {
        convert_all(&element.children)?
    };
    Ok(Element {
        name,
        attributes,
        children,
    })
}

fn raw_children(name: &str, children: &[InputNode]) -> syn::Result<Vec<Node>> {
    children
        .iter()
        .map(|child| match child {
            InputNode::Text(text) if !text.value_string().contains("</") => {
                Ok(Node::Markup(text.value_string()))
            }
            InputNode::Text(text) => Err(syn::Error::new_spanned(
                text,
                format!("`</` is not allowed inside <{name}>, because it can close the element"),
            )),
            other => Err(syn::Error::new_spanned(
                other,
                format!(
                    "<{name}> can only contain quoted text, because values cannot be escaped there"
                ),
            )),
        })
        .collect()
}

fn convert_attribute(attribute: &NodeAttribute) -> syn::Result<Attribute> {
    match attribute {
        NodeAttribute::Block(block) => Err(syn::Error::new_spanned(
            block,
            "attribute names must be fixed; use `name={value}`",
        )),
        NodeAttribute::Attribute(keyed) => {
            let attribute = Attribute {
                name: fixed_name(&keyed.key, "attribute")?,
                value: convert_value(keyed)?,
            };
            check_attribute(&attribute)
                .map_err(|message| syn::Error::new_spanned(keyed, message))?;
            Ok(attribute)
        }
    }
}

fn convert_value(attribute: &KeyedAttribute) -> syn::Result<AttributeValue> {
    match &attribute.possible_value {
        KeyedAttributeValue::None => Ok(AttributeValue::None),
        KeyedAttributeValue::Binding(_) => Err(unsupported_value(attribute)),
        KeyedAttributeValue::Value(value) => match &value.value {
            KVAttributeValue::Expr(Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            })) => Ok(AttributeValue::Fixed(escape(&text.value()))),
            KVAttributeValue::Expr(Expr::Block(block)) => {
                Ok(AttributeValue::Expression(expression(&block.block)))
            }
            // Passed on so that rustc reports the syntax error.
            KVAttributeValue::InvalidBraced(block) => {
                Ok(AttributeValue::Expression(block.to_token_stream()))
            }
            KVAttributeValue::Expr(other) => Err(unsupported_value(other)),
        },
    }
}

/// Drops the braces around a single expression, which rustc would warn about.
fn expression(block: &Block) -> TokenStream {
    match block.stmts.as_slice() {
        [Stmt::Expr(expression, None)] => expression.to_token_stream(),
        _ => block.to_token_stream(),
    }
}

fn unsupported_value(tokens: &impl ToTokens) -> syn::Error {
    syn::Error::new_spanned(
        tokens,
        "an attribute value must be a \"string\" or an {expression}",
    )
}

fn fixed_name(name: &NodeName, kind: &str) -> syn::Result<String> {
    let text = name.to_string();
    if name.is_block() || text.contains("::") {
        return Err(syn::Error::new_spanned(
            name,
            format!("{kind} names must be plain HTML names"),
        ));
    }
    Ok(text)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn mistakes_are_explained() {
        let cases = [
            ("<p>Hello</p>", "must be quoted"),
            ("<script>{code}</script>", "can only contain quoted text"),
            ("<style>\"</style>\"</style>", "can close the element"),
            ("<p {name}></p>", "names must be fixed"),
            ("<{tag}></{tag}>", "plain HTML names"),
            ("<p class=name></p>", "must be a \"string\""),
            ("<p><b></p>", "close tag"),
            ("<b phx-click=\"add\"></b>", "takes a typed event"),
            ("<b phx-click></b>", "takes a typed event"),
        ];
        for (source, expected) in cases {
            let tokens = source.parse().expect("test input is valid Rust tokens");
            let error = parse(tokens).expect_err(source).to_string();
            assert!(error.contains(expected), "{source:?} gave {error:?}");
        }
    }
}
