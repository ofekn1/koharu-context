//! The context-first workflow's own code, kept apart from upstream Koharu's so a release merges
//! without conflicts here. Much of it is ported from the workflow's Python prototype, which isn't
//! published: a comment that names one of the prototype's modules or fields maps the port back to
//! it, and the files the prototype's evaluation harness reads (`series.json`, the runs and the
//! labels) keep its format, so the harness still reads them.

pub mod add_block;
pub mod after_write;
pub mod agent;
pub mod ask;
pub mod backup;
pub mod cast_csv;
pub mod cast_edit;
pub mod contract;
pub mod export;
pub mod flags;
pub mod font;
pub mod history;
pub mod labels;
pub mod lines;
pub mod llm;
pub mod names;
pub mod order;
pub mod overflow;
pub mod paste;
pub mod runs;
pub mod script;
pub mod send;
pub mod series;
pub mod sfx;
pub mod stale;
pub mod suspect;
pub mod tags;
pub mod writeback;
