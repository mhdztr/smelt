//! Embedded Lua IDM filter execution (lazily initialized on `--filter`).

use std::path::Path;

use mlua::{Function, Lua, LuaSerdeExt, Value};
use smelt_core::Document;

use crate::SmeltError;

/// Load `script_path`, pass the IDM `Document` to its `filter(doc)` function,
/// and validate the returned `Document`.
pub fn apply(script_path: &Path, doc: Document) -> Result<Document, SmeltError> {
    let source = std::fs::read_to_string(script_path).map_err(|e| {
        SmeltError::new(
            1,
            format!("cannot read filter {}: {e}", script_path.display()),
        )
    })?;

    let lua = Lua::new();
    lua.load(&source)
        .set_name(script_path.to_string_lossy())
        .exec()
        .map_err(|e| {
            SmeltError::new(
                1,
                format!("lua filter load error ({}): {e}", script_path.display()),
            )
        })?;

    let filter_fn: Function = lua.globals().get("filter").map_err(|_| {
        SmeltError::new(
            1,
            format!(
                "lua filter {} must define a global function filter(doc)",
                script_path.display()
            ),
        )
    })?;

    let input_val: Value = lua
        .to_value(&doc)
        .map_err(|e| SmeltError::new(1, format!("lua filter serialize error: {e}")))?;

    let output_val: Value = filter_fn
        .call(input_val)
        .map_err(|e| SmeltError::new(1, format!("lua filter runtime error: {e}")))?;

    let out_doc: Document = lua
        .from_value(output_val)
        .map_err(|e| SmeltError::new(1, format!("lua filter returned invalid document: {e}")))?;

    out_doc
        .validate()
        .map_err(|msg| SmeltError::new(1, format!("lua filter produced invalid IDM: {msg}")))?;

    Ok(out_doc)
}
