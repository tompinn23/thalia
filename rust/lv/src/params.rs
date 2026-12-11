//! [`Location`]: the path and query parameters of a URL, decoded into a view's `Params`.

use serde::de::DeserializeOwned;

/// Where a view is: the values of the route's `{name}` segments and the query string.
#[derive(Clone, Debug)]
pub(crate) struct Location {
    pub path_params: Vec<(String, String)>,
    pub query: String,
}

/// Why a URL's parameters do not fit a view's `Params`. A page load answers with 400.
#[derive(Debug, thiserror::Error)]
pub enum ParamsError {
    /// The query string is not URL-encoded form data.
    #[error("the query string {query:?} is not valid form data: {source}")]
    Query {
        /// The query string, without the `?`.
        query: String,
        /// Why it does not parse.
        source: serde_html_form::de::Error,
    },
    /// The merged parameters are missing a field or have a value of the wrong type.
    #[error("cannot decode the parameters {encoded:?}: {source}")]
    Decode {
        /// The path and query parameters, merged and URL-encoded.
        encoded: String,
        /// Why they do not fit.
        source: serde_html_form::de::Error,
    },
    /// The parameters could not be merged.
    #[error("cannot encode the path parameters: {0}")]
    Encode(#[from] serde_html_form::ser::Error),
}

impl Location {
    /// Decodes path and query parameters together. A path parameter wins over a query
    /// parameter of the same name.
    pub fn decode<P: DeserializeOwned>(&self) -> Result<P, ParamsError> {
        let query: Vec<(String, String)> =
            serde_html_form::from_str(&self.query).map_err(|source| ParamsError::Query {
                query: self.query.clone(),
                source,
            })?;
        let merged: Vec<&(String, String)> = self
            .path_params
            .iter()
            .chain(query.iter().filter(|(name, _)| {
                !self
                    .path_params
                    .iter()
                    .any(|(path_name, _)| path_name == name)
            }))
            .collect();
        let encoded = serde_html_form::to_string(merged)?;
        serde_html_form::from_str(&encoded)
            .map_err(|source| ParamsError::Decode { encoded, source })
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Deserialize)]
    struct Params {
        id: u64,
        page: Option<u32>,
        tag: Vec<String>,
    }

    #[test]
    fn path_wins_over_query_and_types_are_checked() {
        let location = Location {
            path_params: vec![("id".to_owned(), "7".to_owned())],
            query: "id=9&page=2&tag=a%20b&tag=c".to_owned(),
        };
        assert_eq!(
            location.decode::<Params>().expect("decodes"),
            Params {
                id: 7,
                page: Some(2),
                tag: vec!["a b".to_owned(), "c".to_owned()],
            }
        );
        let bad = Location {
            path_params: vec![("id".to_owned(), "seven".to_owned())],
            query: String::new(),
        };
        assert!(bad.decode::<Params>().is_err());
    }
}
