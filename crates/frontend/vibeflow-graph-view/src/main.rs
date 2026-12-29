//! Drawing of a knowledge graph in a canvas (`RAG_HYBRIDE_GRAPHE_CONNAISSANCES.md` §9.3).
//!
//! The page owns the data, the filters and the panels. This module draws the nodes it receives
//! and tells which one is chosen.

#[cfg(target_arch = "wasm32")]
mod app;
#[cfg(target_arch = "wasm32")]
mod shape;

fn main() {}
