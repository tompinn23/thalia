//! Wire-format helpers shared by the API's JSON (ThaliaWeb.API.JSONHelpers): timestamps are
//! ISO 8601 in UTC (`Ts` serializes that way), ids are strings, enums lower case unless the spec
//! says upper.

/// Ids go out as strings, as in calliope's spec.
pub fn id(id: i64) -> String {
    id.to_string()
}

pub fn opt_id(id: Option<i64>) -> Option<String> {
    id.map(|i| i.to_string())
}
