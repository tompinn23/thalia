//! Finds what changed between two renders, in the client's wire format.
//!
//! The client requires all rows of a list to share one template, but rows here can use
//! different ones. Each row is therefore wrapped: the list's own template is always
//! `["", ""]`, and the row is nested inside it at index 0.

use std::{collections::HashMap, ptr};

use serde::{Serialize, Serializer, ser::SerializeMap};

use crate::rendered::{Dynamic, DynamicKind, EventAttribute, Rendered, Statics};

const ROW_WRAPPER: Statics = &["", ""];

/// An update for the client. Serializes to the wire format.
#[derive(Debug)]
pub struct Diff<'a> {
    tree: Tree<'a>,
    /// Templates used in list rows, sent once and referred to by index.
    row_templates: Vec<Statics>,
}

#[derive(Debug)]
struct Tree<'a> {
    /// Present only if the client does not have this template yet.
    template: Option<Template>,
    dynamics: Vec<(usize, Value<'a>)>,
}

#[derive(Clone, Copy, Debug)]
struct Template {
    statics: Statics,
    root: bool,
}

#[derive(Debug)]
enum Value<'a> {
    Text(&'a str),
    Event(&'a EventAttribute),
    Tree(Tree<'a>),
    List(List<'a>),
}

#[derive(Debug)]
struct List<'a> {
    /// Whether the client has no list here yet.
    is_new: bool,
    /// Rows by their new index.
    rows: Vec<(usize, Row<'a>)>,
    count: usize,
}

#[derive(Debug)]
enum Row<'a> {
    /// A new row, or a change to the row already at this index.
    InPlace(Tree<'a>),
    Moved {
        from: usize,
    },
    MovedAndChanged {
        from: usize,
        tree: Tree<'a>,
    },
}

/// Returns a complete render, for a client that has nothing yet.
pub fn full(new: &Rendered) -> Diff<'_> {
    with_row_templates(full_tree(new))
}

/// Returns what changed from `old` to `new`, or `None` if nothing did.
pub fn diff<'a>(old: &Rendered, new: &'a Rendered) -> Option<Diff<'a>> {
    diff_tree(old, new).map(with_row_templates)
}

fn full_tree(new: &Rendered) -> Tree<'_> {
    Tree {
        template: Some(Template {
            statics: new.statics,
            root: new.root,
        }),
        dynamics: new.dynamics.iter().map(full_value).enumerate().collect(),
    }
}

fn full_value(new: &Dynamic) -> Value<'_> {
    match &new.0 {
        DynamicKind::Text(html) => Value::Text(html),
        DynamicKind::Event(event) => Value::Event(event),
        DynamicKind::Nested(rendered) => Value::Tree(full_tree(rendered)),
        DynamicKind::Keyed(rows) if rows.is_empty() => Value::Text(""),
        DynamicKind::Keyed(rows) => Value::List(List {
            is_new: true,
            rows: rows
                .iter()
                .map(|(_, row)| Row::InPlace(full_tree(row)))
                .enumerate()
                .collect(),
            count: rows.len(),
        }),
    }
}

fn diff_tree<'a>(old: &Rendered, new: &'a Rendered) -> Option<Tree<'a>> {
    if !same_statics(old.statics, new.statics) {
        return Some(full_tree(new));
    }
    let dynamics: Vec<_> = old
        .dynamics
        .iter()
        .zip(&new.dynamics)
        .enumerate()
        .filter_map(|(index, (old, new))| Some((index, diff_value(old, new)?)))
        .collect();
    (!dynamics.is_empty()).then_some(Tree {
        template: None,
        dynamics,
    })
}

fn diff_value<'a>(old: &Dynamic, new: &'a Dynamic) -> Option<Value<'a>> {
    match (&old.0, &new.0) {
        (DynamicKind::Text(old), DynamicKind::Text(new)) => {
            (old != new).then_some(Value::Text(new))
        }
        (DynamicKind::Event(old), DynamicKind::Event(new)) => {
            (old != new).then_some(Value::Event(new))
        }
        (DynamicKind::Nested(old), DynamicKind::Nested(new)) => {
            diff_tree(old, new).map(Value::Tree)
        }
        (DynamicKind::Keyed(old), DynamicKind::Keyed(new)) if old.is_empty() && new.is_empty() => {
            None
        }
        (DynamicKind::Keyed(old), DynamicKind::Keyed(new)) if !old.is_empty() => {
            diff_list(old, new).map(Value::List)
        }
        _ => Some(full_value(new)),
    }
}

fn diff_list<'a>(old: &[(String, Rendered)], new: &'a [(String, Rendered)]) -> Option<List<'a>> {
    let old_rows: HashMap<&str, (usize, &Rendered)> = old
        .iter()
        .enumerate()
        .map(|(index, (key, row))| (key.as_str(), (index, row)))
        .collect();
    let rows: Vec<_> = new
        .iter()
        .enumerate()
        .filter_map(|(index, (key, row))| {
            let change = match old_rows.get(key.as_str()) {
                None => Some(Row::InPlace(full_tree(row))),
                Some(&(from, old_row)) => match (from == index, diff_tree(old_row, row)) {
                    (true, tree) => tree.map(Row::InPlace),
                    (false, None) => Some(Row::Moved { from }),
                    (false, Some(tree)) => Some(Row::MovedAndChanged { from, tree }),
                },
            };
            Some((index, change?))
        })
        .collect();
    (!rows.is_empty() || old.len() != new.len()).then_some(List {
        is_new: false,
        rows,
        count: new.len(),
    })
}

/// Comparing addresses first avoids reading the text in the common case.
fn same_statics(a: Statics, b: Statics) -> bool {
    ptr::eq(a, b) || a == b
}

fn with_row_templates(tree: Tree<'_>) -> Diff<'_> {
    let mut row_templates: Vec<Statics> = Vec::new();
    for statics in statics_in_rows(&tree, false) {
        if !row_templates
            .iter()
            .any(|known| same_statics(known, statics))
        {
            row_templates.push(statics);
        }
    }
    Diff {
        tree,
        row_templates,
    }
}

fn statics_in_rows(tree: &Tree<'_>, in_row: bool) -> Vec<Statics> {
    let own = tree
        .template
        .filter(|_| in_row)
        .map(|template| template.statics);
    let nested = tree.dynamics.iter().flat_map(|(_, value)| match value {
        Value::Text(_) | Value::Event(_) => Vec::new(),
        Value::Tree(tree) => statics_in_rows(tree, in_row),
        Value::List(list) => list
            .rows
            .iter()
            .flat_map(|(_, row)| match row {
                Row::Moved { .. } => Vec::new(),
                Row::InPlace(tree) | Row::MovedAndChanged { tree, .. } => {
                    statics_in_rows(tree, true)
                }
            })
            .collect(),
    });
    own.into_iter().chain(nested).collect()
}

/// Where a value is being written, which decides how its template is sent.
#[derive(Clone, Copy)]
struct Context<'a> {
    row_templates: &'a [Statics],
    in_row: bool,
}

/// A part of the diff together with its context.
struct Wire<'a, T> {
    part: &'a T,
    context: Context<'a>,
}

impl Serialize for Diff<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let context = Context {
            row_templates: &self.row_templates,
            in_row: false,
        };
        let mut map = serializer.serialize_map(None)?;
        if !self.row_templates.is_empty() {
            map.serialize_entry("p", &self.row_templates)?;
        }
        // The top level has no `r`, because the client reads it as a hook reply there.
        if let Some(template) = &self.tree.template {
            map.serialize_entry("s", template.statics)?;
        }
        for (index, part) in &self.tree.dynamics {
            map.serialize_entry(index, &Wire { part, context })?;
        }
        map.end()
    }
}

impl Serialize for Wire<'_, Value<'_>> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let context = self.context;
        match self.part {
            Value::Text(html) => serializer.serialize_str(html),
            Value::Event(event) => serializer.collect_str(event),
            Value::Tree(part) => Wire { part, context }.serialize(serializer),
            Value::List(part) => {
                let mut map = serializer.serialize_map(None)?;
                if part.is_new {
                    map.serialize_entry("s", ROW_WRAPPER)?;
                }
                map.serialize_entry("k", &Wire { part, context })?;
                map.end()
            }
        }
    }
}

impl Serialize for Wire<'_, Tree<'_>> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let context = self.context;
        let mut map = serializer.serialize_map(None)?;
        if let Some(template) = &self.part.template {
            if context.in_row {
                let index = context
                    .row_templates
                    .iter()
                    .position(|known| same_statics(known, template.statics))
                    .expect("row_templates holds every template used in a row");
                map.serialize_entry("s", &index)?;
            } else {
                map.serialize_entry("s", template.statics)?;
            }
            if template.root {
                map.serialize_entry("r", &1)?;
            }
        }
        for (index, part) in &self.part.dynamics {
            map.serialize_entry(index, &Wire { part, context })?;
        }
        map.end()
    }
}

impl Serialize for Wire<'_, List<'_>> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let context = Context {
            in_row: true,
            ..self.context
        };
        let wrapped = |part| WrappedRow {
            row: Wire { part, context },
        };
        let mut map = serializer.serialize_map(None)?;
        for (index, row) in &self.part.rows {
            match row {
                Row::InPlace(tree) => map.serialize_entry(index, &wrapped(tree))?,
                Row::Moved { from } => map.serialize_entry(index, from)?,
                Row::MovedAndChanged { from, tree } => {
                    map.serialize_entry(index, &(from, wrapped(tree)))?;
                }
            }
        }
        let any_moved = self
            .part
            .rows
            .iter()
            .any(|(_, row)| !matches!(row, Row::InPlace(_)));
        if any_moved {
            map.serialize_entry("km", &true)?;
        }
        map.serialize_entry("kc", &self.part.count)?;
        map.end()
    }
}

/// A row nested inside [`ROW_WRAPPER`].
#[derive(Serialize)]
struct WrappedRow<'a> {
    #[serde(rename = "0")]
    row: Wire<'a, Tree<'a>>,
}
