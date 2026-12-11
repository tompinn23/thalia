//! Checks `derive(Event)`: what templates send, and decoding what the client sends back.

use lv::{Event, EventValue, html};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Debug, PartialEq, Deserialize)]
struct NoteForm {
    text: String,
    tags: Vec<String>,
}

#[derive(Debug, PartialEq, Event)]
enum NoteEvent {
    #[event(form)]
    Add(NoteForm),
    Remove {
        id: u64,
    },
}

#[derive(Debug, PartialEq, Event)]
enum PageEvent {
    MoveUp {
        id: u64,
        label: String,
    },
    Reset,
    #[event(nested)]
    Notes(NoteEvent),
}

fn json(text: &str) -> Box<RawValue> {
    RawValue::from_string(text.to_owned()).expect("test JSON is valid")
}

#[test]
fn templates_send_typed_events() {
    let rendered = html! {
        <button phx-click={PageEvent::MoveUp { id: 3, label: "<a>".into() }}>"Up"</button>
        <section>{PageEvent::NOTES.scope(html! {
            <form phx-submit={NoteEvent::ADD}></form>
            <button phx-click={NoteEvent::Remove { id: 1 }}></button>
        })}</section>
    };
    assert_eq!(
        rendered.to_string(),
        concat!(
            r#"<button phx-click="[[&quot;push&quot;,{&quot;event&quot;:&quot;move_up&quot;,"#,
            r#"&quot;value&quot;:{&quot;id&quot;:3,&quot;label&quot;:&quot;&lt;a&gt;&quot;}}]]">Up</button>"#,
            r#"<section><form phx-submit="[[&quot;push&quot;,{&quot;event&quot;:&quot;notes.add&quot;}]]"></form>"#,
            r#"<button phx-click="[[&quot;push&quot;,{&quot;event&quot;:&quot;notes.remove&quot;,"#,
            r#"&quot;value&quot;:{&quot;id&quot;:1}}]]"></button></section>"#,
        )
    );
}

#[test]
fn client_events_decode() {
    let value = json(r#"{"id":3,"label":"x","extra":true}"#);
    assert_eq!(
        PageEvent::decode("move_up", EventValue::Json(&value)).expect("payload decodes"),
        PageEvent::MoveUp {
            id: 3,
            label: "x".to_owned()
        }
    );
    assert_eq!(
        PageEvent::decode("reset", EventValue::Json(&json("{}"))).expect("unit decodes"),
        PageEvent::Reset
    );
    let form = "text=hi+there&tags=a&tags=b&_unused_text=";
    assert_eq!(
        PageEvent::decode("notes.add", EventValue::Form(form)).expect("form decodes"),
        PageEvent::Notes(NoteEvent::Add(NoteForm {
            text: "hi there".to_owned(),
            tags: vec!["a".to_owned(), "b".to_owned()],
        }))
    );
}

#[test]
fn bad_events_are_errors() {
    let cases = [
        ("delete", EventValue::Json(&json("{}"))),
        ("notes.remove", EventValue::Form("id=1")),
        ("notes.add", EventValue::Json(&json("{}"))),
        ("move_up", EventValue::Json(&json(r#"{"id":"three"}"#))),
    ];
    let errors: Vec<String> = cases
        .into_iter()
        .map(|(name, value)| match PageEvent::decode(name, value) {
            Ok(event) => panic!("{name} decoded to {event:?}"),
            Err(error) => error.to_string(),
        })
        .collect();
    assert_eq!(
        errors,
        [
            r#"unknown event "delete""#,
            r#"event "remove" expects a JSON value, but the client sent form fields"#,
            r#"event "add" expects form fields, but the client sent a JSON value"#,
            r#"cannot decode event "move_up" from {"id":"three"}: invalid type: string "three", expected u64 at line 1 column 13"#,
        ]
    );
}
