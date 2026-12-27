use std::{cell::Cell, fs, io::Read, path::Path};

use mlua::{ChunkMode, HookTriggers, Lua, LuaSerdeExt, StdLib, Table, Value};
use serde_json::Value as JsonValue;

const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
const INSTRUCTION_BUDGET: u32 = 10_000_000;

#[cfg(test)]
pub(crate) fn run(entry: &Path, input: &JsonValue) -> Result<JsonValue, String> {
    evaluate(entry, &read(entry)?, input, None)
}

pub(super) fn read(entry: &Path) -> Result<Vec<u8>, String> {
    let mut source = Vec::new();
    fs::File::open(entry)
        .map_err(|e| format!("Lua file: {e}"))?
        .take(MAX_SCRIPT_BYTES + 1)
        .read_to_end(&mut source)
        .map_err(|e| format!("Lua file: {e}"))?;
    if source.len() as u64 > MAX_SCRIPT_BYTES {
        return Err("Lua script exceeds 1 MiB".into());
    }
    Ok(source)
}

pub(super) fn evaluate(entry: &Path, source: &[u8], input: &impl serde::Serialize, lease: Option<super::runtime::Lease>) -> Result<JsonValue, String> {
    super::limited_input(input, std::io::sink(), "Lua")?;

    let lua = Lua::new_with(
        StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8,
        mlua::LuaOptions::default(),
    )
    .map_err(|e| format!("Lua initialization: {e}"))?;
    lua.set_memory_limit(MAX_MEMORY_BYTES)
        .map_err(|e| format!("Lua memory limit: {e}"))?;
    for name in [
        "dofile",
        "load",
        "loadfile",
        "collectgarbage",
        "pcall",
        "xpcall",
        "print",
        "warn",
        "setmetatable",
    ] {
        lua.globals()
            .set(name, Value::Nil)
            .map_err(|e| format!("Lua sandbox: {e}"))?;
    }
    let remaining = Cell::new(INSTRUCTION_BUDGET / 1_000);
    lua.set_hook(HookTriggers::new().every_nth_instruction(1_000), move |_, _| {
        remaining.set(remaining.get().saturating_sub(1));
        if lease.as_ref().is_some_and(|lease| lease.cancelled()) {
            Err(mlua::Error::RuntimeError("Plugin disabled".into()))
        } else if remaining.get() == 0 {
            Err(mlua::Error::RuntimeError("instruction limit exceeded".into()))
        } else {
            Ok(mlua::VmState::Continue)
        }
    })
    .map_err(|e| format!("Lua hook: {e}"))?;

    let input_table = lua.to_value(input).map_err(|e| format!("Lua input: {e}"))?;
    let result: Table = lua
        .load(source)
        .set_mode(ChunkMode::Text)
        .set_name(entry.display().to_string())
        .call(input_table)
        .map_err(|e| format!("Lua execution: {e}"))?;
    // A tiny Lua table can expand exponentially in JSON via shared children.
    let value = Value::Table(result);
    bound_output(&value, 0, &mut (1024 * 1024)).map_err(|e| format!("Lua output: {e}"))?;
    let mut output: JsonValue = lua.from_value(value).map_err(|e| format!("Lua output: {e}"))?;
    if output
        .get("steps")
        .and_then(JsonValue::as_object)
        .is_some_and(|map| map.is_empty())
    {
        output["steps"] = JsonValue::Array(Vec::new());
    }
    Ok(output)
}

fn bound_output(value: &Value, depth: usize, left: &mut usize) -> mlua::Result<()> {
    let cost = if let Value::String(s) = value {
        s.as_bytes().len()
    } else {
        16
    };
    if depth > 32 || cost > *left {
        return Err(mlua::Error::runtime("output limit exceeded"));
    }
    *left -= cost;
    if let Value::Table(table) = value {
        table.for_each::<Value, Value>(|key, item| {
            bound_output(&key, depth + 1, left)?;
            bound_output(&item, depth + 1, left)
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_source(source: &str) -> Result<JsonValue, String> {
        let path = std::env::temp_dir().join(format!("svvm-lua-{}", crate::recovery::new_session_key()));
        fs::write(&path, source).unwrap();
        let result = run(&path, &serde_json::json!({"value": 7}));
        fs::remove_file(path).unwrap();
        result
    }

    #[test]
    fn runs_script_and_keeps_empty_steps_as_array() {
        assert_eq!(
            run_source("local input = ...; return { steps = {}, message = tostring(input.value) }").unwrap(),
            serde_json::json!({"steps": [], "message": "7"})
        );
    }

    #[test]
    fn blocks_file_access() {
        let error = run_source("return { steps = {}, message = dofile('secret') }").unwrap_err();
        assert!(error.contains("attempt to call a nil value"));
    }

    #[test]
    fn rejects_cycles_and_host_output() {
        assert!(
            run_source("local t = {}; t.t = t; return t")
                .unwrap_err()
                .contains("output limit")
        );
        assert!(run_source("print('not MCP output')").unwrap_err().contains("nil value"));
    }

    #[test]
    fn stops_infinite_loop() {
        let error = run_source("while true do end").unwrap_err();
        assert!(error.contains("instruction limit exceeded"));
    }
}
