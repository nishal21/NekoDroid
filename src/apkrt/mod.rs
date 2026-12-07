//! APK runtime: DEX interpreter plus the Android framework subset that lets an
//! app paint a screen and handle clicks in the browser.

pub mod arsc;
pub mod binxml;
pub mod catalog;
pub mod compose;
pub mod dexfile;
pub mod framework;
pub mod heap;
pub mod hierarchy;
pub mod hosthttp;
pub mod json;
pub mod jutil;
pub mod native;
pub mod player;
pub mod series;
pub mod views;
pub mod vm;
pub mod widgets;

pub use player::Session;
