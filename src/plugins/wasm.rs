use std::{fs, io::Read, path::Path};

use serde_json::Value;
use wasmi::{Config, Engine, Module, Store, StoreLimits, StoreLimitsBuilder};

const MAX_MODULE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const FUEL: u64 = 10_000_000;

struct HostState {
    limits: StoreLimits,
}

pub(crate) fn run(entry: &Path, input: &Value) -> Result<Value, String> {
    let mut bytes = Vec::new();
    fs::File::open(entry)
        .map_err(|e| format!("Wasm file: {e}"))?
        .take(MAX_MODULE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Wasm file: {e}"))?;
    if bytes.len() as u64 > MAX_MODULE_BYTES {
        return Err("Wasm module exceeds 16 MiB".into());
    }
    if !bytes.starts_with(b"\0asm") {
        return Err("Wasm input must be a compiled binary module".into());
    }
    let input = serde_json::to_vec(input).map_err(|e| format!("Wasm input: {e}"))?;
    if input.len() > MAX_JSON_BYTES {
        return Err("Wasm input exceeds 16 MiB".into());
    }

    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, &mut &bytes[..]).map_err(|e| format!("Invalid Wasm module: {e}"))?;
    if module.imports().next().is_some() {
        return Err("Wasm modules must not import functions or other host resources".into());
    }

    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY_BYTES)
        .memories(1)
        .table_elements(10_000)
        .tables(1)
        .instances(1)
        .build();
    let mut store = Store::new(&engine, HostState { limits });
    store.limiter(|state| &mut state.limits);
    store.set_fuel(FUEL).map_err(|e| format!("Wasm fuel: {e}"))?;
    let instance = wasmi::Linker::<HostState>::new(&engine)
        .instantiate(&mut store, &module)
        .and_then(|pre| pre.start(&mut store))
        .map_err(|e| format!("Wasm startup: {e}"))?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or("Wasm module must export memory as `memory`")?;
    let alloc = instance
        .get_typed_func::<i32, i32>(&store, "alloc")
        .map_err(|e| format!("Wasm module must export alloc(i32) -> i32: {e}"))?;
    let run = instance
        .get_typed_func::<(i32, i32), i64>(&store, "run")
        .map_err(|e| format!("Wasm module must export run(i32, i32) -> i64: {e}"))?;

    let input_len = i32::try_from(input.len()).map_err(|_| "Wasm input is too large")?;
    let input_ptr = alloc
        .call(&mut store, input_len)
        .map_err(|e| format!("Wasm alloc: {e}"))?;
    memory
        .write(
            &mut store,
            usize::try_from(input_ptr).map_err(|_| "Wasm alloc returned a negative pointer")?,
            &input,
        )
        .map_err(|e| format!("Wasm input memory: {e}"))?;
    let result = run
        .call(&mut store, (input_ptr, input_len))
        .map_err(|e| format!("Wasm run: {e}"))? as u64;
    let output_ptr = (result >> 32) as u32 as usize;
    let output_len = result as u32 as usize;
    if output_len > MAX_JSON_BYTES {
        return Err("Wasm output exceeds 16 MiB".into());
    }
    let end = output_ptr.checked_add(output_len).ok_or("Wasm output range overflow")?;
    let output = memory
        .data(&store)
        .get(output_ptr..end)
        .ok_or("Wasm output is outside linear memory")?;
    serde_json::from_slice(output).map_err(|e| format!("Wasm output is not valid JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_modules_with_imports() {
        // (module (import "x" "y" (memory 1)))
        let module = b"\0asm\x01\0\0\0\x02\x08\x01\x01x\x01y\x02\0\x01";
        let path = std::env::temp_dir().join(crate::recovery::new_session_key());
        fs::write(&path, module).unwrap();
        let result = run(&path, &serde_json::json!({}));
        fs::remove_file(path).unwrap();
        assert!(result.unwrap_err().contains("must not import"));
    }
}
