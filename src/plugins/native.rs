//! In-process execution is not a sandbox. Callers must authorize the digest, not just the path.
//! Trust includes initializers, dependencies, destructors and the v1 ABI. Providers must support
//! concurrent calls, never unwind across FFI, and leave no running code or callbacks after return.
use libloading::Library;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_WIDTH: usize = 1280;
const MAX_HEIGHT: usize = 720;
pub(super) const MAX_FRAME: usize = MAX_WIDTH * MAX_HEIGHT * 4;

#[derive(Clone, Copy)]
enum Provider {
    Command,
    Preview,
}

type Emit = extern "C" fn(*mut c_void, *const u8, usize);
type Entry = unsafe extern "C" fn(*const u8, usize, Emit, *mut c_void) -> i32;

struct Module {
    digest: Arc<str>,
    entry: Entry,
    // Fields drop in order: close the library before removing its private image on Windows.
    _image: Image,
}

pub(crate) struct Image {
    library: Library,
    _dir: tempfile::TempDir,
}

pub(super) fn snapshot(path: &Path, expected: &str) -> Result<(tempfile::TempDir, PathBuf), String> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("svvm-native-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir().map_err(|e| e.to_string())?;
    let image = dir
        .path()
        .join("provider")
        .with_extension(std::env::consts::DLL_EXTENSION);
    let mut source = File::open(path).map_err(|e| e.to_string())?;
    let mut copy = File::create_new(&image).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut total = 0;
    loop {
        let n = source.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n;
        if total > 128 * 1024 * 1024 {
            return Err("ネイティブプラグインが大きすぎます。".into());
        }
        hash.update(&buf[..n]);
        copy.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected) {
        return Err("ネイティブプラグインの SHA-256 が一致しません。".into());
    }
    Ok((dir, image))
}

fn open_image(path: &Path, digest: &str) -> Result<Image, String> {
    let (dir, image) = snapshot(path, digest)?;
    // SAFETY: only the authorized bytes are loaded, from a private, fresh path. On Windows
    // don't resolve dependencies from the current directory (which may be a project).
    #[cfg(windows)]
    let library: Library = {
        use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_SYSTEM32};
        unsafe { Library::load_with_flags(&image, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|e| e.to_string())?
            .into()
    };
    #[cfg(not(windows))]
    let library = unsafe { Library::new(&image) }.map_err(|e| e.to_string())?;
    Ok(Image { library, _dir: dir })
}

// Standard kernels are scoped to a single operation. Their buffers never cross an allocator boundary.
pub(crate) fn kernel(id: &str) -> Result<Image, String> {
    const KERNELS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/kernels.rs"));
    let (_, digest) = KERNELS.iter().find(|(name, _)| *name == id).ok_or("Unknown native kernel")?;
    open_image(&super::assets()?.join(format!("{digest}.kernel")), digest)
        .map_err(|e| format!("{id}: {e}"))
}

impl Image {
    /// Safety: T must match the exact C signature of the selected package's kernel.
    pub(crate) unsafe fn symbol<T>(&self) -> Result<libloading::Symbol<'_, T>, String> {
        unsafe { self.library.get(b"svvm_kernel_v1\0") }.map_err(|e| e.to_string())
    }
}

fn load(path: &Path, digest: Arc<str>, provider: Provider) -> Result<Arc<Module>, String> {
    let image = open_image(path, &digest)?;
    let symbol: &[u8] = match provider {
        Provider::Command => b"svvm_plugin_v1\0",
        Provider::Preview => b"svvm_preview_v1\0",
    };
    // SAFETY: the trusted provider exports this exact signature; Module owns its lifetime.
    let entry = *unsafe { image.library.get::<Entry>(symbol) }.map_err(|e| e.to_string())?;
    Ok(Arc::new(Module {
        digest,
        entry,
        _image: image,
    }))
}

#[derive(Default)]
struct Slot {
    active: Option<Arc<Module>>,
    loading: Option<Arc<str>>,
}

// Keep the entry point in the cache key, even when a path is reused after a manifest change.
type Entries = [BTreeMap<PathBuf, Slot>; 2];
static MODULES: Mutex<BTreeMap<String, Entries>> = Mutex::new(BTreeMap::new());

fn resolve(id: &str, path: &Path, digest: &str, provider: Provider) -> Result<Arc<Module>, String> {
    let ticket = {
        let mut modules = MODULES.lock().unwrap();
        let entries = match modules.get_mut(id) {
            Some(entries) => entries,
            None => modules.entry(id.into()).or_default(),
        };
        let entries = &mut entries[provider as usize];
        let slot = match entries.get_mut(path) {
            Some(slot) => slot,
            None => entries.entry(path.into()).or_default(),
        };
        if let Some(module) = &slot.active {
            if module.digest.eq_ignore_ascii_case(digest) {
                return Ok(module.clone());
            }
        }
        if let Some(ticket) = &slot.loading {
            if ticket.eq_ignore_ascii_case(digest) {
                ticket.clone()
            } else {
                return Err("別のバージョンを読み込み中です。".into());
            }
        } else {
            slot.loading.insert(Arc::from(digest)).clone()
        }
    };

    // Constructors and destructors may call back into the host. Never run them under the lock.
    let candidate = load(path, ticket.clone(), provider);
    let mut modules = MODULES.lock().unwrap();
    let cancelled = || "読み込み中にプラグインが解除されました。".to_string();
    let entries = modules.get_mut(id).ok_or_else(cancelled)?;
    let slot = entries[provider as usize].get_mut(path).ok_or_else(cancelled)?;
    // Concurrent first calls share a generation. Only the first successful image is published.
    if let Some(module) = &slot.active {
        if Arc::ptr_eq(&module.digest, &ticket) {
            return Ok(module.clone());
        }
    }
    if !slot
        .loading
        .as_ref()
        .is_some_and(|t| Arc::ptr_eq(t, &ticket))
    {
        return Err(cancelled());
    }
    slot.loading = None;
    match candidate {
        Ok(module) => {
            let old = slot.active.replace(module.clone());
            drop(modules);
            drop(old);
            Ok(module)
        }
        Err(error) => {
            if slot.active.is_none() {
                entries[provider as usize].remove(path);
                if entries.iter().all(BTreeMap::is_empty) {
                    modules.remove(id);
                }
            }
            Err(error)
        }
    }
}

#[cfg(test)]
fn loaded() -> Vec<String> {
    MODULES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, entries)| entries.iter().flat_map(BTreeMap::values).any(|slot| slot.active.is_some()))
        .map(|(id, _)| id.clone())
        .collect()
}

#[cfg(test)]
fn unload(id: &str) {
    let removed = MODULES.lock().unwrap().remove(id);
    drop(removed);
}

pub(crate) fn unload_all() {
    let removed = std::mem::take(&mut *MODULES.lock().unwrap());
    drop(removed);
}

enum Output<'a> {
    Command(&'a mut Vec<u8>),
    Preview(&'a mut [u8], usize),
    Error(&'static str),
}

extern "C" fn emit(ctx: *mut c_void, data: *const u8, len: usize) {
    if len == 0 {
        return;
    }
    // SAFETY: v1 requires the original context and serialized, synchronous emits. The data
    // must be readable for len bytes during this callback and must not alias host output.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    match output {
        Output::Error(_) => return,
        Output::Command(bytes) if len > MAX_OUTPUT - bytes.len() => {
            *output = Output::Error("プラグイン出力が 1 MiB を超えました。");
        }
        Output::Preview(buf, written) if len > buf.len().min(MAX_FRAME) - *written => {
            *output = Output::Error("プレビュー出力が上限を超えました。");
        }
        _ if data.is_null() => *output = Output::Error("プラグイン出力が無効です。"),
        Output::Command(bytes) => {
            bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
        }
        Output::Preview(buf, written) => {
            buf[*written..*written + len].copy_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
            *written += len;
        }
    }
}

pub(super) fn call(id: &str, path: &Path, sha256: &str, input: &serde_json::value::RawValue) -> Result<Value, String> {
    let module = resolve(id, path, sha256, Provider::Command)?;
    let mut output = Vec::new();
    let bytes = invoke(&module, input.get().as_bytes(), Output::Command(&mut output))?;
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

pub(super) fn preview(
    id: &str,
    path: &Path,
    sha256: &str,
    input: &mut [u8],
    prefix_len: usize,
    output: &mut [u8],
) -> Result<usize, String> {
    // Parse only the frame metadata, restoring the separator before calling the v1 ABI.
    #[derive(serde::Deserialize)]
    struct Size { width: usize, height: usize }
    let suffix = input.get_mut(prefix_len..).filter(|s| s.first() == Some(&b',')).ok_or("Invalid preview metadata")?;
    suffix[0] = b'{';
    let size = serde_json::from_slice(suffix);
    suffix[0] = b',';
    let Size { width, height } = size.map_err(|e| e.to_string())?;
    if !(1..=MAX_WIDTH).contains(&width) || !(1..=MAX_HEIGHT).contains(&height) {
        return Err("プレビューの寸法が無効です。".into());
    }
    let expected = width * height * 4;
    let module = resolve(id, path, sha256, Provider::Preview)?;
    let bytes = invoke(&module, input, Output::Preview(output, 0))?;
    if !bytes.is_empty() && bytes.len() != expected {
        return Err(format!("プレビュー出力が {expected} バイトではありません。"));
    }
    Ok(bytes.len())
}

fn invoke<'a>(module: &Module, input: &[u8], mut output: Output<'a>) -> Result<&'a [u8], String> {
    // SAFETY: module pins the symbol across concurrent replacement/unload; both buffers live
    // until return. The provider may neither retain the pointers nor invoke emit afterwards.
    let status = unsafe {
        (module.entry)(input.as_ptr(), input.len(), emit, (&raw mut output).cast())
    };
    let bytes = match output {
        Output::Command(bytes) => bytes.as_slice(),
        Output::Preview(buf, written) => &buf[..written],
        Output::Error(error) => return Err(error.into()),
    };
    if status != 0 {
        return Err(if bytes.is_empty() {
            format!("ネイティブプラグインエラー: {status}")
        } else {
            std::str::from_utf8(bytes).map_err(|e| e.to_string())?.to_owned()
        });
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use serde_json::value::to_raw_value;
    use std::process::Command;

    fn compile(target: &Path, version: &str) -> String {
        let source = target.with_extension("rs");
        fs::write(
            &source,
            r#"
use std::ffi::c_void;
#[no_mangle]
pub unsafe extern "C" fn svvm_plugin_v1(
    input: *const u8, len: usize,
    emit: extern "C" fn(*mut c_void, *const u8, usize), ctx: *mut c_void,
) -> i32 {
    let send = |data: &[u8]| emit(ctx, data.as_ptr(), data.len());
    match std::slice::from_raw_parts(input, len) {
        b"false" => { send(b"rejected"); return 1; }
        b"null" => { send(&[b' '; 1024 * 1024]); send(b"1"); }
        data => {
            send(if cfg!(first) { b"[1," } else { b"[2," });
            send(data);
            send(b"]");
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn svvm_preview_v1(
    input: *const u8, len: usize,
    emit: extern "C" fn(*mut c_void, *const u8, usize), ctx: *mut c_void,
) -> i32 {
    let send = |data: &[u8]| emit(ctx, data.as_ptr(), data.len());
    let data = std::slice::from_raw_parts(input, len);
    if data.contains(&b'D') { return 0; }
    if data.contains(&b'x') { send(b"rej"); send(b"ected"); return 1; }
    if data.contains(&b'E') { send(&[255]); return 1; }
    if data.contains(&b'N') { emit(ctx, std::ptr::null(), 1); send(b"more"); return 0; }
    if data.contains(&b'S') {
        emit(ctx, std::ptr::null(), 0);
        send(&[1; 1440]);
        send(&[2; 1440]);
        return 0;
    }
    static ROW: [u8; 1280 * 4] = [255; 1280 * 4];
    for _ in 0..720 { send(&ROW); }
    if data.contains(&b'+') { send(b"!"); }
    0
}
"#,
        )
        .unwrap();
        let status = Command::new("rustc")
            .args(["--crate-type=cdylib", "--cfg", version])
            .arg(source)
            .arg("-o")
            .arg(target)
            .status()
            .unwrap();
        assert!(status.success());
        digest(target)
    }

    fn digest(path: &Path) -> String {
        format!("{:x}", Sha256::digest(fs::read(path).unwrap()))
    }

    #[test]
    fn preview_bounds_raw_frames_separately_from_commands() {
        let dir = tempfile::tempdir().unwrap();
        let id = "test.native.preview";
        let path = dir.path().join("provider").with_extension(std::env::consts::DLL_EXTENSION);
        let digest = compile(&path, "first");
        let render = |frame: &mut [u8], width: u64, mode: &str| {
            let prefix = r#"{"api_version":3,"project":{"width":1920}"#;
            let mut input = format!(r#"{prefix},"width":{width},"height":720,"mode":"{mode}"}}"#).into_bytes();
            preview(id, &path, &digest, &mut input, prefix.len(), frame)
        };
        let mut frame = vec![0; MAX_FRAME];
        assert_eq!(render(&mut frame, 1280, "").unwrap(), MAX_FRAME);
        assert!(frame.iter().all(|&b| b == 255));
        assert!(render(&mut frame, 1279, "").is_err());
        assert!(render(&mut frame, 1280, "+").unwrap_err().contains("上限"));
        assert!(render(&mut frame, u64::MAX, "D").is_err());
        assert!(render(&mut frame, 1, "N").unwrap_err().contains("無効"));
        assert!(render(&mut frame, 1, "E").unwrap_err().contains("utf-8"));
        assert_eq!(render(&mut frame, 1, "x").unwrap_err(), "rejected");
        assert_eq!(render(&mut frame, 1280, "D").unwrap(), 0);
        assert!(render(&mut frame[..2879], 1, "S").unwrap_err().contains("上限"));
        assert!(render(&mut frame, 1280, "S").is_err());
        let written = render(&mut frame, 1, "S").unwrap();
        assert_eq!(written, 2880);
        assert_eq!(&frame[..1440], &[1; 1440]);
        assert_eq!(&frame[1440..written], &[2; 1440]);
        let payload = json!({"text":"字幕\nセリフ","values":[0, false, null]});
        assert_eq!(call(id, &path, &digest, &to_raw_value(&payload).unwrap()).unwrap(), json!([1, payload]));
        unload(id);
    }

    #[test]
    fn reload_pins_calls_and_keeps_other_entries() {
        let dir = tempfile::tempdir().unwrap();
        let id = "test.native.reload";
        let path = dir.path().join("test_provider").with_extension(std::env::consts::DLL_EXTENSION);
        let other = dir.path().join("other");
        let first = compile(&path, "first");
        fs::copy(&path, &other).unwrap();
        let input = to_raw_value("a").unwrap();
        let run = |digest: &str| call(id, &path, digest, &input);
        assert_eq!(run(&first).unwrap(), json!([1, "a"]));
        assert_eq!(call(id, &path, &first, &to_raw_value(&false).unwrap()).unwrap_err(), "rejected");
        assert!(call(id, &path, &first, &to_raw_value(&()).unwrap()).unwrap_err().contains("1 MiB"));
        let pinned = resolve(id, &path, &first, Provider::Command).unwrap();
        let image = pinned._image._dir.path().to_owned();
        fs::write(&path, b"not a library").unwrap();
        assert!(run(&digest(&path)).is_err());
        assert!(Arc::ptr_eq(&pinned, &resolve(id, &path, &first, Provider::Command).unwrap()));

        let second = compile(&path, "second");
        assert!(call(id, &other, &second, &to_raw_value(&()).unwrap()).unwrap_err().contains("SHA-256"));
        assert_eq!(run(&second).unwrap(), json!([2, "a"]));
        assert_eq!(call(id, &other, &first, &to_raw_value(&0).unwrap()).unwrap(), json!([1, 0]));
        assert_eq!(loaded().iter().filter(|s| *s == id).count(), 1);
        let current = resolve(id, &path, &second, Provider::Command).unwrap()._image._dir.path().to_owned();
        unload(id);
        assert!(!loaded().iter().any(|s| s == id));
        assert!(!current.exists());
        // A call that resolved before reload/unload still has its original code and image.
        assert_eq!(invoke(&pinned, b"0", Output::Command(&mut Vec::new())).unwrap(), b"[1,0]");
        assert!(image.exists());
        drop(pinned);
        assert!(!image.exists());
    }
}
