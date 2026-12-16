use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    #[serde(default = "default_assets")]
    assets: String,
    #[serde(default)]
    bundle: Vec<Bundle>,
    #[serde(default)]
    exclude: Vec<String>,
}

#[derive(Deserialize)]
struct Bundle {
    name: String,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default = "yes")]
    preload: bool,
}

fn default_assets() -> String {
    "assets".into()
}

fn yes() -> bool {
    true
}

fn glob_match(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            glob_match(&pattern[1..], path) || (!path.is_empty() && glob_match(pattern, &path[1..]))
        }
        (Some(p), Some(s)) => {
            segment_match(p.as_bytes(), s.as_bytes()) && glob_match(&pattern[1..], &path[1..])
        }
        _ => false,
    }
}

fn segment_match(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => {
            segment_match(&p[1..], s) || (!s.is_empty() && segment_match(p, &s[1..]))
        }
        (Some(b'?'), Some(_)) => segment_match(&p[1..], &s[1..]),
        (Some(a), Some(b)) => a == b && segment_match(&p[1..], &s[1..]),
        _ => false,
    }
}

fn matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.trim_start_matches("./").split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    glob_match(&pattern, &path)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(root, &path, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

fn octal(field: &mut [u8], value: u64) {
    let text = format!("{:0width$o}", value, width = field.len() - 1);
    field[..text.len()].copy_from_slice(text.as_bytes());
}

fn header(path: &str, size: u64) -> Result<[u8; 512], String> {
    let (prefix, name) = if path.len() <= 100 {
        ("", path)
    } else {
        let split = path[..path.len().min(156)]
            .rfind('/')
            .filter(|&i| path.len() - i - 1 <= 100)
            .ok_or_else(|| format!("path too long for a tar entry: {path}"))?;
        (&path[..split], &path[split + 1..])
    };
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 0);
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[148..156].fill(b' ');
    let sum: u64 = h.iter().map(|&b| b as u64).sum();
    let text = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(text.as_bytes());
    Ok(h)
}

fn write_tar(game: &Path, files: &[String], out: &Path) -> Result<u64, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", out.display());
    let mut tar = BufWriter::with_capacity(1 << 20, File::create(out).map_err(fail)?);
    let mut size = 0;
    let mut put = |bytes: &[u8]| {
        size += bytes.len() as u64;
        tar.write_all(bytes).map_err(fail)
    };
    for file in files {
        let body = std::fs::read(game.join(file)).map_err(|e| format!("{file}: {e}"))?;
        put(&header(file, body.len() as u64)?)?;
        put(&body)?;
        put(&[0u8; 512][..body.len().next_multiple_of(512) - body.len()])?;
    }
    put(&[0u8; 1024])?;
    tar.flush().map_err(fail)?;
    Ok(size)
}

fn run(game: &Path, out: &Path) -> Result<(), String> {
    let manifest_path = game.join("manifest.toml");
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    if manifest.bundle.is_empty() {
        return Ok(());
    }
    let mut files = Vec::new();
    walk(game, &game.join(&manifest.assets), &mut files)
        .map_err(|e| format!("{}: {e}", manifest.assets))?;
    files.retain(|f| !manifest.exclude.iter().any(|p| matches(p, f)));
    files.sort();

    let mut groups: Vec<Vec<String>> = vec![Vec::new(); manifest.bundle.len()];
    for file in files {
        let index = manifest
            .bundle
            .iter()
            .position(|b| b.files.iter().any(|p| matches(p, &file)))
            .unwrap_or(0);
        groups[index].push(file);
    }

    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for (bundle, files) in manifest.bundle.iter().zip(&groups) {
        let path: PathBuf = out.join(format!("{}.tar", bundle.name));
        write_tar(game, files, &path)?;
        println!(
            "{} {} {}",
            bundle.name,
            if bundle.preload { "preload" } else { "lazy" },
            files.len()
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [game, out] = args.as_slice() else {
        eprintln!("usage: tungstengine-pack <game dir> <out dir>");
        return ExitCode::FAILURE;
    };
    match run(Path::new(game), Path::new(out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_by_segment() {
        assert!(matches("assets/shaders/**", "assets/shaders/post/crt.glsl"));
        assert!(matches("assets/**/*.png", "assets/dust.png"));
        assert!(matches("./assets/*.toml", "assets/look.toml"));
        assert!(!matches("assets/*.toml", "assets/post/ps1_crt.toml"));
        assert!(!matches("assets/shaders/**", "assets/look.toml"));
    }

    #[test]
    fn long_paths_split_into_prefix() {
        let path = format!("assets/{}/model.glb", "deep".repeat(30));
        let h = header(&path, 3).unwrap();
        assert_eq!(&h[0..9], b"model.glb");
        assert_eq!(&h[345..351], b"assets");
    }
}
