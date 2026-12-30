//! End to end: the real app in a headless window, on a real offline database.
//!
//! Each test is a flow someone would walk through by hand. `e2e/smoke.txt` feeds the same
//! kind of flow to the real binary (see agents.md).

mod account;
mod appearance;
mod data_tables;
mod data_transfer;
mod harness;
mod pages;
mod plugin_tables;
mod plugins;
mod reading_log;
mod runs;
mod secrets;
mod shell;
mod tables;
mod typed_pages;
mod visitor;
mod workflows;
