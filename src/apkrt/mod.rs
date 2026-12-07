//! APK runtime: DEX interpreter plus the Android framework subset that lets an
//! app paint a screen and handle clicks in the browser.

pub mod arsc;
pub mod binxml;
pub mod dexfile;
pub mod framework;
pub mod heap;
pub mod hierarchy;
pub mod json;
pub mod jutil;
pub mod native;
pub mod player;
pub mod views;
pub mod vm;
pub mod widgets;

pub use player::Session;
