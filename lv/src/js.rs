//! Client-side commands, like Phoenix's `JS`, for event attributes such as `phx-click`.

use serde_json::{Value, json};

use crate::event::{Binding, EventBinding};

/// Commands the client runs, optionally after pushing a server event.
///
/// ```
/// use lv::Js;
/// let menu = Js::new().toggle("#menu");
/// ```
#[derive(Clone, Debug)]
pub struct Js(Binding);

impl Default for Js {
    fn default() -> Self {
        Self::new()
    }
}

impl Js {
    /// No commands yet.
    pub fn new() -> Self {
        Js(Binding {
            name: None,
            value: None,
            commands: Vec::new(),
        })
    }

    /// Pushes `event` to the server, then runs the commands.
    pub fn push(event: impl EventBinding) -> Self {
        Js(event.binding())
    }

    fn then(self, command: Value) -> Self {
        let mut binding = self.0;
        binding.commands.push(command);
        Js(binding)
    }

    /// Shows the element if hidden, else hides it.
    pub fn toggle(self, to: &str) -> Self {
        self.then(json!(["toggle", {"to": to}]))
    }

    /// Hides the element.
    pub fn hide(self, to: &str) -> Self {
        self.then(json!(["hide", {"to": to}]))
    }

    /// Switches `attribute` of the element between two values.
    pub fn toggle_attribute(self, to: &str, attribute: &str, one: &str, other: &str) -> Self {
        self.then(json!(["toggle_attr", {"to": to, "attr": [attribute, one, other]}]))
    }

    /// The `Scope` prefix does not apply to commands, only to a pushed event.
    #[cfg(test)]
    fn rendered(&self) -> String {
        self.0.command()
    }
}

impl EventBinding for Js {
    fn binding(&self) -> Binding {
        self.0.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_follow_the_push() {
        assert_eq!(Js::new().hide("#a").rendered(), r##"[["hide",{"to":"#a"}]]"##);
    }
}
