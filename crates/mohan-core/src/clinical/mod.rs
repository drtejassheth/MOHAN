//! Clinical rules for the Medical ring. Pure functions; every result carries its protocol code and version.
pub mod acls;
pub mod arrival;
pub mod burns;
pub mod checklists;
pub mod registry;
pub mod scores;
pub mod triage;

pub use acls::*;
pub use arrival::*;
pub use burns::*;
pub use checklists::*;
pub use registry::*;
pub use scores::*;
pub use triage::*;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProtocolRef {
    pub code: &'static str,
    pub version: &'static str,
}

/// JavaScript `Math.round` (halves round towards +∞), so results match the published worked examples.
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
