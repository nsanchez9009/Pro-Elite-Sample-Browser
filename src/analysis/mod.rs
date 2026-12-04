//! Listening to samples: features, classification, tempo and key, caching,
//! and the background worker that ties them together.

// Pieces land before the worker that uses them; drop once it does.
#![cfg_attr(not(test), allow(dead_code))]

pub mod classify;
pub mod features;
pub mod tempo;
