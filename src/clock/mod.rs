//! Clock engine: reads the system clock, formats time and date, and works out
//! when the display next needs to change.
//!
//! The system clock is the only source of truth. Nothing here counts ticks, so
//! sleep/resume and manual clock adjustments are picked up on the next update.

mod data;
mod engine;
mod formatter;

pub use data::ClockData;
pub use engine::{ClockEngine, TICK_SLACK, local_now};
pub use formatter::{DateFormat, FormatOptions, write_date, write_time};
