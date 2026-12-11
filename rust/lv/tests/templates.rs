//! Checks the HTML produced by both template macros.

use lv::{Rendered, html, html_file, keyed, raw};

#[test]
fn inline_templates() {
    let name = String::from("<Ann & \"Bo\">");
    let missing: Option<&str> = None;
    let rendered = html! {
        <!-- "dropped" -->
        <p id="a" class={&name} title={missing} hidden={true} inert={false} data-n={3}>
            "Tom & \"Jerry\": " {&name} {missing} {1.5} {'<'} {raw("<b>bold</b>")}
        </p>
        <br>
        <input type="text" disabled />
        <script>"if (a < b) { run() }"</script>
    };
    assert_eq!(
        rendered.to_string(),
        concat!(
            "<p id=\"a\" class=\"&lt;Ann &amp; &quot;Bo&quot;&gt;\" hidden data-n=\"3\">",
            "Tom &amp; &quot;Jerry&quot;: &lt;Ann &amp; &quot;Bo&quot;&gt;1.5&lt;<b>bold</b></p>",
            "<br><input type=\"text\" disabled>",
            "<script>if (a < b) { run() }</script>",
        )
    );
}

#[test]
fn nested_templates_and_lists() {
    let item = |n: &u32| -> Rendered {
        if n.is_multiple_of(2) {
            html! { <li>{n}</li> }
        } else {
            html! { <li class="odd">{n}</li> }
        }
    };
    let rendered = html! { <ul>{keyed(&[1, 2], |n| **n, item)}</ul> };
    assert_eq!(
        rendered.to_string(),
        "<ul><li class=\"odd\">1</li><li>2</li></ul>"
    );
}

#[test]
#[should_panic(expected = "duplicate key \"1\" in a keyed list")]
fn duplicate_keys_panic() {
    keyed([1, 1], |n| *n, |n| html! { <li>{n}</li> });
}

#[test]
fn file_templates() {
    let page =
        |class: Option<&str>, hidden: bool, name: &str| html_file!("tests/templates/page.html");
    assert_eq!(
        page(Some("x"), true, "<Ann>")
            .to_string()
            .replace("\r\n", "\n"),
        r#"<section id="a" class="x" data-json="{&quot;k&quot;: &quot;v&quot;}" hidden>
  Don't panic, &lt;Ann&gt;! &copy; }
  <br><input type="text" disabled>
  <svg><path d="M0 0"></path></svg>
  <script>if (a < b) { run("{name}"); }</script>
</section>"#
    );
    assert!(
        page(None, false, "")
            .to_string()
            .contains("<section id=\"a\" data-json=")
    );
}
