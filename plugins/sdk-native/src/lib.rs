//! ABI bridge for trusted SVVM plugins. The native worker is not a sandbox.

pub use serde_json::{Value, json};

/// Export one `fn(Value) -> Result<Value, String>` handler from a `cdylib`.
/// Use an unwinding panic strategy so a handler panic can become a host error.
#[macro_export]
macro_rules! export {
    ($handler:path) => {
        $crate::export!(@entry svvm_plugin_v1, dispatch, $handler);
    };
    (@entry $entry:ident, $dispatch:ident, $handler:path) => {
        /// # Safety
        /// `input` must be readable for `len` bytes during this call. `emit` must
        /// accept `ctx` and copy the borrowed response before returning.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $entry(
            input: *const u8,
            len: usize,
            emit: extern "C" fn(*mut ::std::ffi::c_void, *const u8, usize),
            ctx: *mut ::std::ffi::c_void,
        ) -> i32 {
            let bytes = if input.is_null() || len > isize::MAX as usize {
                &[][..]
            } else {
                // SAFETY: the host lends the request for this call only.
                unsafe { ::std::slice::from_raw_parts(input, len) }
            };
            let (status, output) = $crate::$dispatch(bytes, $handler);
            if !output.is_empty() {
                emit(ctx, output.as_ptr(), output.len());
            }
            status
        }
    };
}

/// Export a `fn(Value) -> Result<Option<Vec<u8>>, String>` preview handler.
/// Return tightly packed opaque BGRA at the requested size, or `None` to
/// decline. Use unwinding panics so the worker can report handler failures.
#[macro_export]
macro_rules! export_preview {
    ($handler:path) => {
        $crate::export!(@entry svvm_preview_v1, dispatch_preview, $handler);
    };
}

#[doc(hidden)]
pub fn dispatch(input: &[u8], handler: fn(Value) -> Result<Value, String>) -> (i32, Vec<u8>) {
    run(input, |request| serde_json::to_vec(&handler(request)?).map_err(|e| e.to_string()))
}

#[doc(hidden)]
pub fn dispatch_preview(input: &[u8], handler: fn(Value) -> Result<Option<Vec<u8>>, String>) -> (i32, Vec<u8>) {
    run(input, |request| Ok(handler(request)?.unwrap_or_default()))
}

fn run(input: &[u8], handler: impl FnOnce(Value) -> Result<Vec<u8>, String> + std::panic::UnwindSafe) -> (i32, Vec<u8>) {
    match std::panic::catch_unwind(|| {
        let request = serde_json::from_slice(input).map_err(|e| e.to_string())?;
        handler(request)
    }) {
        Ok(Ok(bytes)) => (0, bytes),
        Ok(Err(error)) => (1, error.into_bytes()),
        Err(payload) => {
            // Even dropping a custom panic payload can panic across the ABI.
            std::mem::forget(payload);
            (1, b"native plugin panicked".to_vec())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    export!(handle);

    fn handle(input: Value) -> Result<Value, String> {
        match input.as_str() {
            Some("panic") => panic!("handler failed"),
            Some("error") => Err("入力エラー".into()),
            _ => Ok(input),
        }
    }

    export_preview!(preview);

    fn preview(input: Value) -> Result<Option<Vec<u8>>, String> {
        Ok(handle(input)?.as_bool().filter(|&render| render).map(|_| vec![0, 128, 1, 255]))
    }

    type Entry = unsafe extern "C" fn(*const u8, usize, extern "C" fn(*mut c_void, *const u8, usize), *mut c_void) -> i32;

    fn call(entry: Entry, input: &[u8]) -> (i32, Vec<u8>) {
        extern "C" fn emit(ctx: *mut c_void, bytes: *const u8, len: usize) {
            // SAFETY: ctx points to our output and the SDK lends bytes until return.
            unsafe {
                (*ctx.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(bytes, len));
            }
        }
        let mut out = Vec::new();
        let ctx = std::ptr::from_mut(&mut out).cast();
        let status = unsafe { entry(input.as_ptr(), input.len(), emit, ctx) };
        (status, out)
    }

    #[test]
    fn separates_json_from_utf8_errors_and_contains_panics() {
        assert_eq!(call(svvm_plugin_v1, b"[1, 2]"), (0, b"[1,2]".to_vec()));
        for entry in [svvm_plugin_v1 as Entry, svvm_preview_v1] {
            assert_eq!(call(entry, br#""error""#), (1, "入力エラー".as_bytes().to_vec()));
            assert_ne!(call(entry, b"{").0, 0);
            assert_eq!(call(entry, br#""panic""#), (1, b"native plugin panicked".to_vec()));
        }
    }

    #[test]
    fn preview_emits_raw_pixels_or_declines() {
        assert_eq!(call(svvm_preview_v1, b"true"), (0, vec![0, 128, 1, 255]));
        assert_eq!(call(svvm_preview_v1, b"false"), (0, Vec::new()));
    }
}
