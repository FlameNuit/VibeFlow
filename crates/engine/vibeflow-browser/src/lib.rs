//! Browser integrated in VibeFlow.
//!
//! One Chrome, Chromium or Edge of the computer runs without a window. Each conversation has its own
//! page in it, with its own cookies: the person sees it in the side panel of the ChatBot, and the
//! agents drive the same one with their tools. Everything goes through the DevTools protocol.

mod chrome;
mod find;
mod keys;
mod page;
mod policy;

pub use chrome::Hub;
pub use find::installed;
pub use page::{ConsoleLine, Dialog, Frame, Image, Page, Request, State, Vitals};
pub use policy::Policy;

pub type Result<T> = std::result::Result<T, String>;

#[cfg(test)]
mod tests;
