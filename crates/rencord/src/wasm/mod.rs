//! WASM plugins: guest modules loaded from the `plugins/` folder and run by wasmi.

pub mod abi;
pub mod manifest;
pub mod plugin;

pub use plugin::WasmPlugin;
