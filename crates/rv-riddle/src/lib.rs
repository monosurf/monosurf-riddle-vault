//! Rätsel-Engine von riddle-vault: Normalisierung deutscher Antworten, Thesaurus,
//! Stationen und Entsperren über den Rätsel-Slot von `rv-core`.

pub mod attempts;
pub mod decoy;
pub mod gate;
pub mod hidden;
pub mod normalize;
pub mod places;
pub mod riddle;
pub mod thesaurus;

pub use riddle::*;
pub use thesaurus::Thesaurus;
