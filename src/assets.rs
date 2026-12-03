use std::io;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::time::SystemTime;

#[cfg(not(target_arch = "wasm32"))]
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    std::fs::read(path)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_dir(dir: impl AsRef<Path>) -> io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .collect())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_dir_all(dir: impl AsRef<Path>) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.as_ref().to_path_buf()];
    let mut first = true;
    while let Some(d) = stack.pop() {
        let entries = match std::fs::read_dir(&d) {
            Ok(e) => e,
            Err(e) if first => return Err(e),
            Err(_) => continue,
        };
        first = false;
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_dir()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn modified(path: impl AsRef<Path>) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(any(target_arch = "wasm32", test))]
fn key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = s.trim_start_matches("./").trim_end_matches('/');
    s.to_string()
}

#[cfg(any(target_arch = "wasm32", test))]
fn parse_tar(bytes: &[u8]) -> std::collections::HashMap<String, Vec<u8>> {
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut plain = Vec::new();
        let mut gz = flate2::read::GzDecoder::new(bytes);
        if std::io::Read::read_to_end(&mut gz, &mut plain).is_ok() {
            return parse_tar(&plain);
        }
        return std::collections::HashMap::new();
    }
    let field = |b: &[u8]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    };
    let mut files = std::collections::HashMap::new();
    let mut at = 0;
    while at + 512 <= bytes.len() {
        let header = &bytes[at..at + 512];
        if header.iter().all(|&c| c == 0) {
            break;
        }
        let size = usize::from_str_radix(field(&header[124..136]).trim(), 8).unwrap_or(0);
        let prefix = field(&header[345..500]);
        let name = field(&header[0..100]);
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let body = at + 512;
        if matches!(header[156], b'0' | 0) && body + size <= bytes.len() {
            files.insert(key(Path::new(&path)), bytes[body..body + size].to_vec());
        }
        at = body + size.div_ceil(512) * 512;
    }
    files
}

#[cfg(not(target_arch = "wasm32"))]
pub fn request(_bundle: &str) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn request_all() {}

#[cfg(not(target_arch = "wasm32"))]
pub fn loaded(_bundle: &str) -> bool {
    true
}

#[cfg(not(target_arch = "wasm32"))]
pub fn failed(_bundle: &str) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub fn progress(_bundle: &str) -> f32 {
    1.0
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Idle,
        Loading,
        Loaded,
        Failed,
    }

    struct Bundle {
        url: String,
        size: u64,
        received: u64,
        state: State,
    }

    #[derive(Default)]
    struct Store {
        files: HashMap<String, Vec<u8>>,
        bundles: HashMap<String, Bundle>,
    }

    thread_local! {
        static STORE: RefCell<Store> = RefCell::new(Store::default());
    }

    fn not_found(path: &Path) -> io::Error {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("`{}` is not in a loaded asset bundle", path.display()),
        )
    }

    pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
        let path = path.as_ref();
        STORE
            .with_borrow(|s| s.files.get(&super::key(path)).cloned())
            .ok_or_else(|| not_found(path))
    }

    pub fn read_dir(dir: impl AsRef<Path>) -> io::Result<Vec<PathBuf>> {
        let dir = dir.as_ref();
        let prefix = format!("{}/", super::key(dir));
        let mut children: Vec<PathBuf> = STORE.with_borrow(|s| {
            s.files
                .keys()
                .filter_map(|k| k.strip_prefix(&prefix))
                .map(|rest| {
                    PathBuf::from(format!(
                        "{prefix}{}",
                        rest.split('/').next().unwrap_or(rest)
                    ))
                })
                .collect()
        });
        children.sort();
        children.dedup();
        if children.is_empty() {
            return Err(not_found(dir));
        }
        Ok(children)
    }

    pub fn read_dir_all(dir: impl AsRef<Path>) -> io::Result<Vec<PathBuf>> {
        let dir = dir.as_ref();
        let prefix = format!("{}/", super::key(dir));
        let mut files: Vec<PathBuf> = STORE.with_borrow(|s| {
            s.files
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .map(PathBuf::from)
                .collect()
        });
        files.sort();
        if files.is_empty() {
            return Err(not_found(dir));
        }
        Ok(files)
    }

    pub fn is_dir(path: impl AsRef<Path>) -> bool {
        let prefix = format!("{}/", super::key(path.as_ref()));
        STORE.with_borrow(|s| s.files.keys().any(|k| k.starts_with(&prefix)))
    }

    pub fn modified(_path: impl AsRef<Path>) -> Option<SystemTime> {
        None
    }

    fn canvas_attr(name: &str) -> Option<String> {
        web_sys::window()?
            .document()?
            .get_element_by_id("game")?
            .get_attribute(name)
    }

    fn declare_bundles() -> Vec<String> {
        if let Some(list) = canvas_attr("data-assets") {
            STORE.with_borrow_mut(|s| {
                for entry in list.split_whitespace() {
                    let Some((name, rest)) = entry.split_once('=') else {
                        continue;
                    };
                    let (url, size) = rest.rsplit_once('@').unwrap_or((rest, "0"));
                    s.bundles.insert(
                        name.to_string(),
                        Bundle {
                            url: url.to_string(),
                            size: size.parse().unwrap_or(0),
                            received: 0,
                            state: State::Idle,
                        },
                    );
                }
            });
        }
        canvas_attr("data-preload")
            .map(|list| list.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn js_err(e: wasm_bindgen::JsValue) -> String {
        format!("{e:?}")
    }

    async fn download(name: &str, url: &str) -> Result<Vec<u8>, String> {
        let window = web_sys::window().ok_or("no window")?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
            .await
            .map_err(js_err)?
            .dyn_into()
            .map_err(js_err)?;
        if !response.ok() {
            return Err(format!("HTTP {}", response.status()));
        }
        let Some(body) = response.body() else {
            let buffer = JsFuture::from(response.array_buffer().map_err(js_err)?)
                .await
                .map_err(js_err)?;
            return Ok(js_sys::Uint8Array::new(&buffer).to_vec());
        };
        let reader: web_sys::ReadableStreamDefaultReader =
            body.get_reader().dyn_into().map_err(|e| format!("{e:?}"))?;
        let mut bytes = Vec::new();
        loop {
            let chunk = JsFuture::from(reader.read()).await.map_err(js_err)?;
            let done = js_sys::Reflect::get(&chunk, &"done".into()).map_err(js_err)?;
            if done.is_truthy() {
                break;
            }
            let value = js_sys::Reflect::get(&chunk, &"value".into()).map_err(js_err)?;
            let part = js_sys::Uint8Array::new(&value);
            bytes.extend(part.to_vec());
            STORE.with_borrow_mut(|s| {
                if let Some(bundle) = s.bundles.get_mut(name) {
                    bundle.received = bytes.len() as u64;
                }
            });
        }
        Ok(bytes)
    }

    fn begin(name: &str) -> Option<String> {
        STORE.with_borrow_mut(|s| {
            let Some(bundle) = s.bundles.get_mut(name) else {
                log::error!("asset bundle `{name}` is not declared");
                return None;
            };
            if matches!(bundle.state, State::Loading | State::Loaded) {
                return None;
            }
            bundle.state = State::Loading;
            bundle.received = 0;
            Some(bundle.url.clone())
        })
    }

    fn finish(name: &str, result: Result<Vec<u8>, String>) -> Result<(), String> {
        STORE.with_borrow_mut(|s| {
            let (state, outcome) = match result {
                Ok(bytes) => {
                    s.files.extend(super::parse_tar(&bytes));
                    (State::Loaded, Ok(()))
                }
                Err(e) => (State::Failed, Err(format!("asset bundle `{name}`: {e}"))),
            };
            if let Some(bundle) = s.bundles.get_mut(name) {
                bundle.state = state;
                if state == State::Loaded {
                    bundle.received = bundle.size.max(bundle.received);
                }
            }
            outcome
        })
    }

    fn handed_over(name: &str) -> Option<Vec<u8>> {
        let window = web_sys::window()?;
        let preloaded = js_sys::Reflect::get(&window, &"tungstenPreload".into()).ok()?;
        if preloaded.is_undefined() {
            return None;
        }
        let value = js_sys::Reflect::get(&preloaded, &name.into()).ok()?;
        let _ = js_sys::Reflect::delete_property(&preloaded.into(), &name.into());
        if value.is_undefined() {
            return None;
        }
        Some(js_sys::Uint8Array::new(&value).to_vec())
    }

    pub async fn load_preload() -> Result<(), String> {
        for name in declare_bundles() {
            let Some(url) = begin(&name) else {
                continue;
            };
            let result = match handed_over(&name) {
                Some(bytes) => Ok(bytes),
                None => download(&name, &url).await,
            };
            finish(&name, result)?;
        }
        Ok(())
    }

    pub fn request(bundle: &str) {
        let Some(url) = begin(bundle) else {
            return;
        };
        let name = bundle.to_string();
        wasm_bindgen_futures::spawn_local(async move {
            let result = download(&name, &url).await;
            if let Err(e) = finish(&name, result) {
                log::error!("{e}");
            }
        });
    }

    pub fn request_all() {
        let names: Vec<String> = STORE.with_borrow(|s| s.bundles.keys().cloned().collect());
        for name in names {
            request(&name);
        }
    }

    fn state(bundle: &str) -> Option<State> {
        STORE.with_borrow(|s| s.bundles.get(bundle).map(|b| b.state))
    }

    pub fn loaded(bundle: &str) -> bool {
        state(bundle) == Some(State::Loaded)
    }

    pub fn failed(bundle: &str) -> bool {
        state(bundle) == Some(State::Failed)
    }

    pub fn progress(bundle: &str) -> f32 {
        STORE.with_borrow(|s| match s.bundles.get(bundle) {
            Some(b) if b.state == State::Loaded => 1.0,
            Some(b) if b.size > 0 => (b.received as f32 / b.size as f32).min(1.0),
            _ => 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_entry(path: &str, body: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        let size = format!("{:011o}\0", body.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        let mut out = header.to_vec();
        out.extend_from_slice(body);
        out.resize(512 + body.len().div_ceil(512) * 512, 0);
        out
    }

    #[test]
    fn parses_ustar_files_by_normalized_path() {
        let mut tar = tar_entry("./assets/look.toml", b"post = \"crt\"");
        tar.extend(tar_entry("assets/shaders/ps1.glsl", &[7u8; 600]));
        tar.extend([0u8; 1024]);
        let files = parse_tar(&tar);
        assert_eq!(files["assets/look.toml"], b"post = \"crt\"");
        assert_eq!(files["assets/shaders/ps1.glsl"].len(), 600);
        assert_eq!(key(Path::new("./assets/post/")), "assets/post");
    }

    #[test]
    fn parses_gzipped_bundles() {
        let mut tar = tar_entry("assets/look.toml", b"post = \"crt\"");
        tar.extend([0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        let files = parse_tar(&gz.finish().unwrap());
        assert_eq!(files["assets/look.toml"], b"post = \"crt\"");
    }

    #[test]
    fn read_dir_all_walks_subfolders() {
        let dir = std::env::temp_dir().join(format!("assets-walk-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("top.toml"), "").unwrap();
        std::fs::write(dir.join("a/b/deep.toml"), "").unwrap();
        let files = read_dir_all(&dir).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|p| p.ends_with("a/b/deep.toml")));
        assert!(read_dir_all(dir.join("missing")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
