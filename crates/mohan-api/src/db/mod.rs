//! Database access boundary. Electron/desktop clients never touch this layer; they talk to the API over HTTP.
//!
//! Two ways to get a PostgreSQL server:
//!  - `DATABASE_URL` → a real PostgreSQL server (production target).
//!  - otherwise → an embedded PostgreSQL started for this process (development and tests only). The
//!    binaries are downloaded once (hash-verified) by `postgresql_embedded` into ~/.theseus.
//!
//! Queries are written in SQL with `$n` placeholders. Parameters are sent in PostgreSQL *text* format
//! (like node-postgres), so the server infers each parameter's type from the statement. Rows come back
//! as JSON objects (`row_to_json`), so column aliases such as `AS "createdAt"` define the API shape.
use serde_json::Value;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::*;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::*;

/// A query parameter, always encoded as PostgreSQL text input.
#[derive(Debug, Clone)]
pub enum P {
    Null,
    Text(String),
}

impl P {
    /// A JSON value for a json/jsonb column.
    pub fn json(v: &impl serde::Serialize) -> P {
        P::Text(serde_json::to_string(v).unwrap_or_else(|_| "null".into()))
    }
    /// A text[] array literal.
    pub fn arr<S: AsRef<str>>(items: &[S]) -> P {
        let inner: Vec<String> = items
            .iter()
            .map(|s| format!("\"{}\"", s.as_ref().replace('\\', "\\\\").replace('"', "\\\"")))
            .collect();
        P::Text(format!("{{{}}}", inner.join(",")))
    }
    pub fn opt<T: Into<P>>(v: Option<T>) -> P {
        v.map(Into::into).unwrap_or(P::Null)
    }
}

impl From<&str> for P {
    fn from(s: &str) -> Self {
        P::Text(s.to_string())
    }
}
impl From<String> for P {
    fn from(s: String) -> Self {
        P::Text(s)
    }
}
impl From<&String> for P {
    fn from(s: &String) -> Self {
        P::Text(s.clone())
    }
}
impl From<i64> for P {
    fn from(x: i64) -> Self {
        P::Text(x.to_string())
    }
}
impl From<i32> for P {
    fn from(x: i32) -> Self {
        P::Text(x.to_string())
    }
}
impl From<usize> for P {
    fn from(x: usize) -> Self {
        P::Text(x.to_string())
    }
}
impl From<f64> for P {
    fn from(x: f64) -> Self {
        P::Text(x.to_string())
    }
}
impl From<bool> for P {
    fn from(b: bool) -> Self {
        P::Text(if b { "true" } else { "false" }.into())
    }
}
impl<T: Into<P>> From<Option<T>> for P {
    fn from(v: Option<T>) -> Self {
        P::opt(v)
    }
}
impl From<&Value> for P {
    /// Scalars map to their text form; arrays/objects to JSON text.
    fn from(v: &Value) -> Self {
        match v {
            Value::Null => P::Null,
            Value::String(s) => P::Text(s.clone()),
            Value::Bool(b) => (*b).into(),
            Value::Number(n) => P::Text(n.to_string()),
            other => P::json(other),
        }
    }
}

/// Build a parameter list: `p![a, b, c]`.
#[macro_export]
macro_rules! p {
    () => { Vec::<$crate::db::P>::new() };
    ($($x:expr),+ $(,)?) => { vec![$($crate::db::P::from($x)),+] };
}

/// Every query is wrapped so each row comes back as one JSON text value.
pub(crate) fn wrap(sql: &str) -> String {
    format!("WITH __r AS ({sql}) SELECT row_to_json(__r)::text FROM __r")
}

/// Read a field from a JSON row.
pub trait RowExt {
    fn s(&self, k: &str) -> String;
    fn os(&self, k: &str) -> Option<String>;
    fn i(&self, k: &str) -> i64;
    fn oi(&self, k: &str) -> Option<i64>;
    fn f(&self, k: &str) -> Option<f64>;
    fn b(&self, k: &str) -> bool;
}

impl RowExt for Value {
    fn s(&self, k: &str) -> String {
        self.os(k).unwrap_or_default()
    }
    fn os(&self, k: &str) -> Option<String> {
        match self.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        }
    }
    fn i(&self, k: &str) -> i64 {
        self.oi(k).unwrap_or(0)
    }
    fn oi(&self, k: &str) -> Option<i64> {
        match self.get(k)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn f(&self, k: &str) -> Option<f64> {
        match self.get(k)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn b(&self, k: &str) -> bool {
        matches!(self.get(k), Some(Value::Bool(true)))
    }
}
