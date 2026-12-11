//! Checks that the client's own renderer turns our diffs into the right HTML.
//!
//! Needs Node and `npm install` in `e2e/`.

use std::{
    cell::RefCell,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use lv::{
    Content, Dynamic, Rendered,
    diff::{diff, full},
    keyed,
    macro_support::template,
};
use proptest::{
    collection::vec,
    prelude::*,
    sample::{select, subsequence},
    test_runner::{Config, TestRunner},
};

/// The client's renderer, running in Node.
struct ClientRenderer {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl ClientRenderer {
    fn start() -> Self {
        let mut process = Command::new("node")
            .arg("renderer.ts")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/e2e"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("node starts");
        Self {
            input: process.stdin.take().expect("stdin is piped"),
            output: BufReader::new(process.stdout.take().expect("stdout is piped")),
            process,
        }
    }

    /// Returns the HTML after applying a JSON array of updates.
    fn apply(&mut self, updates: &str) -> String {
        writeln!(self.input, "{updates}").expect("renderer.ts accepts input");
        let mut line = String::new();
        self.output
            .read_line(&mut line)
            .expect("renderer.ts responds");
        serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("renderer.ts failed on {updates}: {error}"))
    }
}

impl Drop for ClientRenderer {
    fn drop(&mut self) {
        self.process.kill().expect("node can be stopped");
    }
}

fn text() -> BoxedStrategy<Dynamic> {
    select(vec!["", "a", "b", "<&\"'>", "é"])
        .prop_map(Content::into_dynamic)
        .boxed()
}

/// Few templates and keys, so that consecutive renders often share them.
fn rendered(value: impl Strategy<Value = Dynamic> + Clone + 'static) -> BoxedStrategy<Rendered> {
    prop_oneof![
        1 => Just(template(&["<hr>"], vec![], true)),
        4 => value.clone().prop_map(|a| template(&["<p>", "</p>"], vec![a], true)),
        2 => value.clone().prop_map(|a| template(&["", ""], vec![a], false)),
        2 => (value.clone(), value)
            .prop_map(|(a, b)| template(&["<b>", "</b><i>", "</i>"], vec![a, b], false)),
    ]
    .boxed()
}

fn value() -> BoxedStrategy<Dynamic> {
    text()
        .prop_recursive(3, 32, 5, |inner| {
            let row = rendered(inner);
            let keys = subsequence(vec!["1", "2", "3", "4", "5"], 0..=5).prop_shuffle();
            let list = (keys, vec(row.clone(), 5)).prop_map(|(keys, rows)| {
                keyed(keys.into_iter().zip(rows), |(key, _)| *key, |(_, row)| row).into_dynamic()
            });
            prop_oneof![1 => text(), 2 => row.prop_map(Content::into_dynamic), 4 => list]
        })
        .boxed()
}

/// Wraps every render in the same template, as a view with one `html!` call does.
fn page() -> impl Strategy<Value = Rendered> {
    value().prop_map(|value| template(&["<main>", "</main>"], vec![value], true))
}

#[test]
fn client_html_matches_server_html() {
    let client = RefCell::new(ClientRenderer::start());
    let seen = RefCell::new(String::new());
    // Four renders per case give 10,500 diffs.
    let mut runner = TestRunner::new(Config {
        cases: 3500,
        failure_persistence: None,
        ..Config::default()
    });
    let pages = prop_oneof![9 => vec(page(), 4), 1 => vec(rendered(value()), 4)];
    let result = runner.run(&pages, |renders| {
        let first = serde_json::to_string(&full(&renders[0])).expect("a render serializes");
        let diffs = renders
            .windows(2)
            .filter_map(|pair| diff(&pair[0], &pair[1]))
            .map(|diff| serde_json::to_string(&diff).expect("a diff serializes"));
        let updates = format!(
            "[{}]",
            std::iter::once(first)
                .chain(diffs)
                .collect::<Vec<_>>()
                .join(",")
        );
        seen.borrow_mut().push_str(&updates);
        let html = client.borrow_mut().apply(&updates);
        prop_assert_eq!(html, renders[3].to_string(), "updates: {}", updates);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }

    // Guards against a generator that stops producing the interesting cases.
    let seen = seen.into_inner();
    for (case, pattern) in [
        ("moved rows", "\"km\":true"),
        ("moved and changed rows", ":[4,{\"0\":"),
        ("emptied lists", "{\"k\":{\"kc\":0}}"),
        ("several row templates", "\"s\":2"),
    ] {
        let count = seen.matches(pattern).count();
        assert!(count >= 100, "only {count} {case} were generated");
    }
}

#[test]
fn unchanged_renders_have_no_diff() {
    let mut runner = TestRunner::new(Config {
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&page(), |page| {
            prop_assert!(diff(&page, &page.clone()).is_none());
            Ok(())
        })
        .unwrap_or_else(|error| panic!("{error}"));
}
