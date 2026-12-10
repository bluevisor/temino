//! Separate types for separate measures, so mixing them doesn't compile:
//! `Cells` for how many terminal columns text takes (not how many
//! characters it has), and `Point<Space>` with `Scale<From, To>` for
//! positions in window points, zoomed layout points and physical pixels.

mod cells;
mod space;
#[cfg(test)]
mod tests;

pub use cells::*;
pub use space::*;
