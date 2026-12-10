//! Column types matching how ecto_sqlite3 stores values, so the Rust server reads and writes the
//! same database the Elixir one did.
//!
//! * `:utc_datetime` is TEXT `2024-05-01T12:30:00Z` ([`Ts`]).
//! * `:utc_datetime_usec` is TEXT `2024-05-01T12:30:00.123456Z` ([`TsUsec`]).
//! * `:date` is TEXT `2024-05-01` (`chrono::NaiveDate` already encodes that way).
//! * `:boolean` is INTEGER 0/1 (`bool` already does).
//! * `:map` and `{:array, _}` are JSON TEXT: use `sqlx::types::Json<T>`.
//!
//! Timestamps are compared as strings in SQL (`WHERE inserted_at > ?`), so always bind a
//! [`Ts`]/[`TsUsec`], never a bare `DateTime<Utc>` (sqlx would write `+00:00`, which sorts
//! differently).

use std::fmt;

use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::sqlite::{Sqlite, SqliteTypeInfo, SqliteValueRef};
use sqlx::{Decode, Encode, Type};

fn parse(s: &str) -> Result<DateTime<Utc>, BoxDynError> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    // Ecto's naive form, and SQLite's own `datetime('now')`.
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(n) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(Utc.from_utc_datetime(&n));
        }
    }
    Err(format!("not a timestamp: {s:?}").into())
}

macro_rules! timestamp {
    ($name:ident, $doc:literal, $fmt:expr) => {
        #[doc = $doc]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub DateTime<Utc>);

        impl $name {
            pub fn now() -> Self {
                Self::from(Utc::now())
            }
            /// As stored and as the API writes it.
            pub fn to_iso8601(&self) -> String {
                self.0.to_rfc3339_opts($fmt, true)
            }
            pub fn timestamp(&self) -> i64 {
                self.0.timestamp()
            }
        }

        impl From<DateTime<Utc>> for $name {
            fn from(dt: DateTime<Utc>) -> Self {
                let secs = Utc.timestamp_opt(dt.timestamp(), 0).unwrap();
                match $fmt {
                    SecondsFormat::Secs => Self(secs),
                    _ => Self(
                        Utc.timestamp_opt(dt.timestamp(), dt.timestamp_subsec_micros() * 1000)
                            .unwrap(),
                    ),
                }
            }
        }

        impl From<$name> for DateTime<Utc> {
            fn from(t: $name) -> Self {
                t.0
            }
        }

        impl std::ops::Deref for $name {
            type Target = DateTime<Utc>;
            fn deref(&self) -> &DateTime<Utc> {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.to_iso8601())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.to_iso8601())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                parse(&s).map(Self::from).map_err(serde::de::Error::custom)
            }
        }

        impl Type<Sqlite> for $name {
            fn type_info() -> SqliteTypeInfo {
                <String as Type<Sqlite>>::type_info()
            }
            fn compatible(ty: &SqliteTypeInfo) -> bool {
                <String as Type<Sqlite>>::compatible(ty)
            }
        }

        impl<'q> Encode<'q, Sqlite> for $name {
            fn encode_by_ref(
                &self,
                buf: &mut <Sqlite as sqlx::Database>::ArgumentBuffer,
            ) -> Result<IsNull, BoxDynError> {
                <String as Encode<'q, Sqlite>>::encode(self.to_iso8601(), buf)
            }
        }

        impl<'r> Decode<'r, Sqlite> for $name {
            fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
                let s = <&str as Decode<'r, Sqlite>>::decode(value)?;
                parse(s).map(Self::from)
            }
        }
    };
}

timestamp!(
    Ts,
    "An Ecto `:utc_datetime`: whole seconds, `2024-05-01T12:30:00Z`.",
    SecondsFormat::Secs
);
timestamp!(
    TsUsec,
    "An Ecto `:utc_datetime_usec`: microseconds, `2024-05-01T12:30:00.123456Z`.",
    SecondsFormat::Micros
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_ecto() {
        let t = Ts::from(Utc.with_ymd_and_hms(2024, 5, 1, 12, 30, 0).unwrap());
        assert_eq!(t.to_iso8601(), "2024-05-01T12:30:00Z");
        let u = TsUsec::from(Utc.timestamp_opt(1714566600, 123_456_789).unwrap());
        assert_eq!(u.to_iso8601(), "2024-05-01T12:30:00.123456Z");
    }

    #[test]
    fn parses_what_ecto_and_sqlite_write() {
        for s in [
            "2024-05-01T12:30:00Z",
            "2024-05-01T12:30:00",
            "2024-05-01 12:30:00",
            "2024-05-01T12:30:00+00:00",
        ] {
            assert_eq!(parse(s).unwrap().timestamp(), 1714566600, "{s}");
        }
    }
}

/// A NUMERIC column (Ecto's `:float` in ecto_sqlite3): SQLite keeps a whole number such as 7.0
/// as the INTEGER 7, which a plain `f64` refuses to decode. Read and write those columns as
/// `Numeric` (or `CAST(col AS REAL)` in the SELECT).
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Numeric(pub f64);

impl Type<Sqlite> for Numeric {
    fn type_info() -> SqliteTypeInfo {
        <f64 as Type<Sqlite>>::type_info()
    }
    fn compatible(ty: &SqliteTypeInfo) -> bool {
        <f64 as Type<Sqlite>>::compatible(ty) || <i64 as Type<Sqlite>>::compatible(ty)
    }
}

impl<'q> Encode<'q, Sqlite> for Numeric {
    fn encode_by_ref(
        &self,
        buf: &mut <Sqlite as sqlx::Database>::ArgumentBuffer,
    ) -> Result<IsNull, BoxDynError> {
        <f64 as Encode<'q, Sqlite>>::encode(self.0, buf)
    }
}

impl<'r> Decode<'r, Sqlite> for Numeric {
    fn decode(value: SqliteValueRef<'r>) -> Result<Self, BoxDynError> {
        <f64 as Decode<'r, Sqlite>>::decode(value).map(Numeric)
    }
}

impl From<Numeric> for f64 {
    fn from(n: Numeric) -> f64 {
        n.0
    }
}
