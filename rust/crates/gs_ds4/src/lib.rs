//! GameShelf 3: DS4Windows control, the DualShock 4 itself (battery, light bar, rumble), Xbox-pad input,
//! game process watching, keyboard/controller shortcuts and the background helper (tray icon).
//!
//! Ported from version 2's Ds4.cs, Controller.cs, Background.cs and Program.cs's --watch, --startup,
//! --set-setting, --set-mode, --ds4-test and --ds4-health modes.

pub mod background;
pub mod cli;
pub mod controller;
pub mod ds4;
pub mod runner;
pub mod win32;
pub mod xinput;

pub use background::{agent, shortcuts, startup};
pub use controller::Controller;
pub use ds4::{Ds4Health, Ds4Status};

#[cfg(test)]
mod tests;
