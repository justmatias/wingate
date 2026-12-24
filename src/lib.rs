//! Makes heavy commands from AI coding agents wait their turn on Windows.
//!
//! `runner`, `hook`, `guard` and `installer` may use `shared`, but not each other.

pub mod guard;
pub mod hook;
pub mod installer;
pub mod runner;
pub mod shared;
