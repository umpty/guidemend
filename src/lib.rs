#![forbid(unsafe_code)]
//! Merges TV guides in XMLTV format and repairs their times and channel names.

pub mod cli;
pub mod collect;
pub mod failure;
pub mod guide;
pub mod input;
pub mod merge;
pub mod names;
pub mod output;
pub mod playlist;
pub mod progress;
pub mod report;
pub mod rules;
pub mod text;
pub mod time;
pub mod xml;
