//! MOHAN shared domain — used by both the API server and the desktop client.
//! The server is the only enforcement point; the client uses these definitions for display and
//! early validation only.

pub mod catalog;
pub mod clinical;
pub mod events;
pub mod hr;
pub mod permissions;
pub mod records;
pub mod registers;
pub mod rx;
pub mod schemas;
pub mod security;

pub use catalog::*;
pub use permissions::*;
