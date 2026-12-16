pub mod clash;
pub mod config;
pub mod display;
pub mod icon;
pub mod paths;
pub mod policy;
pub mod protection;
pub mod protocol;
#[cfg(test)]
mod replay;
pub mod startup;
pub mod store;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
