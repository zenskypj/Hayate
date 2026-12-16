//! Inspect local extension packages and load classic background scripts for development.

pub(crate) mod content_scripts;
pub(crate) mod crx;
pub(crate) mod network_rules;
pub mod permissions;
pub mod registry;
pub(crate) mod storage;
mod ublock;
pub(crate) mod xpi;

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_BACKGROUND_BYTES: u64 = 4 * 1024 * 1024;

/// Stable host used for `hayate-extension://` URLs of an extension id.
pub(crate) fn extension_host(id: &str) -> String {
    if id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return id.to_owned();
    }
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    digest[..32].to_owned()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

enum Package {
    Directory(PathBuf),
    Archive(ZipArchive<File>),
}

impl Package {
    fn open(path: &Path) -> io::Result<Self> {
        if path.metadata()?.is_dir() {
            return Ok(Self::Directory(path.canonicalize()?));
        }
        Self::open_archive(File::open(path)?)
    }

    fn open_archive(mut file: File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_PACKAGE_BYTES {
            return Err(invalid(
                "extension archive must be a file of at most 64 MiB",
            ));
        }
        let mut prefix = [0; 4];
        file.read_exact(&mut prefix)?;
        let offset = if &prefix == b"Cr24" {
            12 + crx::header_length(&mut file)? as u64
        } else {
            0
        };
        if offset >= metadata.len() {
            return Err(invalid("CRX package is missing its archive"));
        }
        file.seek(SeekFrom::Start(0))?;
        let archive = ZipArchive::new(file).map_err(io::Error::other)?;
        if archive.offset() != offset {
            return Err(invalid(
                "extension archive does not start at the expected offset",
            ));
        }
        Ok(Self::Archive(archive))
    }

    fn read_bytes(&mut self, name: &str, limit: u64) -> io::Result<Vec<u8>> {
        if name.is_empty()
            || name.contains(['\\', ':', '\0'])
            || !Path::new(name)
                .components()
                .all(|item| matches!(item, Component::Normal(_)))
        {
            return Err(invalid("invalid extension resource path"));
        }
        let read = |reader: &mut dyn Read| {
            let mut bytes = Vec::new();
            reader.take(limit + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > limit {
                return Err(invalid("extension resource exceeds the size limit"));
            }
            Ok(bytes)
        };
        match self {
            Self::Directory(root) => {
                let path = root.join(name).canonicalize()?;
                if !path.starts_with(root.as_path()) || !path.metadata()?.is_file() {
                    return Err(invalid(
                        "extension resource must be a regular file in the package",
                    ));
                }
                read(&mut File::open(path)?)
            }
            Self::Archive(archive) => {
                let mut entry = archive.by_name(name).map_err(io::Error::other)?;
                if !entry.is_file() || entry.is_symlink() || entry.size() > limit {
                    return Err(invalid("invalid or oversized extension archive entry"));
                }
                read(&mut entry)
            }
        }
    }

    pub(crate) fn resource(&mut self, name: &str, limit: u64) -> io::Result<Vec<u8>> {
        self.read_bytes(name, limit)
    }

    pub(crate) fn js_files(&self) -> Vec<String> {
        match self {
            Self::Archive(archive) => archive
                .file_names()
                .filter_map(Result::ok)
                .filter(|name| name.ends_with(".js"))
                .take(512)
                .map(|name| name.into_owned())
                .collect(),
            Self::Directory(_) => Vec::new(),
        }
    }

    fn read(&mut self, name: &str, limit: u64) -> io::Result<String> {
        if name.is_empty()
            || name.contains(['\\', ':', '\0'])
            || !Path::new(name)
                .components()
                .all(|item| matches!(item, Component::Normal(_)))
        {
            return Err(invalid("invalid extension resource path"));
        }
        let read = |reader: &mut dyn Read| {
            let mut text = String::new();
            reader.take(limit + 1).read_to_string(&mut text)?;
            if text.len() as u64 > limit {
                return Err(invalid("extension resource exceeds the size limit"));
            }
            Ok(text)
        };
        match self {
            Self::Directory(root) => {
                let path = root.join(name).canonicalize()?;
                if !path.starts_with(root.as_path()) || !path.metadata()?.is_file() {
                    return Err(invalid(
                        "extension resource must be a regular file in the package",
                    ));
                }
                read(&mut File::open(path)?)
            }
            Self::Archive(archive) => {
                let mut entry = archive.by_name(name).map_err(io::Error::other)?;
                if !entry.is_file() || entry.is_symlink() || entry.size() > limit {
                    return Err(invalid("invalid or oversized extension archive entry"));
                }
                read(&mut entry)
            }
        }
    }

    fn manifest(&mut self) -> io::Result<Value> {
        let text = self.read("manifest.json", MAX_MANIFEST_BYTES)?;
        let manifest: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
        if !matches!(manifest["manifest_version"].as_u64(), Some(2 | 3)) {
            return Err(invalid("manifest_version must be 2 or 3"));
        }
        for field in ["name", "version"] {
            if manifest[field]
                .as_str()
                .is_none_or(|value| value.trim().is_empty())
            {
                return Err(invalid("manifest requires a nonempty name and version"));
            }
        }
        Ok(manifest)
    }
}

fn read_u32(mut reader: impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn manifest(path: &Path) -> io::Result<Value> {
    Package::open(path)?.manifest()
}

pub fn background_packet(path: &Path) -> io::Result<String> {
    let mut package = Package::open(path)?;
    let manifest = package.manifest()?;
    let background = &manifest["background"];
    if background["type"].as_str() == Some("module") {
        return Err(invalid("module background scripts are unavailable"));
    }
    let script_names = if let Some(scripts) = background["scripts"].as_array() {
        scripts
            .iter()
            .map(|script| {
                script
                    .as_str()
                    .ok_or_else(|| invalid("invalid background script path"))
            })
            .collect::<io::Result<Vec<_>>>()?
    } else if let Some(worker) = background["service_worker"].as_str() {
        vec![worker]
    } else {
        return Err(invalid("extension has no classic background scripts"));
    };
    if script_names.is_empty() || script_names.len() > 64 {
        return Err(invalid("expected 1 to 64 classic background scripts"));
    }
    let mut scripts = Vec::new();
    let mut remaining = MAX_BACKGROUND_BYTES;
    for name in script_names {
        let source = package.read(name, remaining)?;
        remaining -= source.len() as u64;
        scripts.push(source);
    }
    let identifier = format!(
        "{:x}",
        Sha256::digest(path.canonicalize()?.as_os_str().as_encoded_bytes())
    );
    let packet =
        serde_json::json!({"id": &identifier[..32], "manifest": manifest, "scripts": scripts});
    let packet = packet.to_string();
    if packet.len() > crate::js::Limits::default().source_bytes {
        return Err(invalid(
            "extension background input exceeds the worker limit",
        ));
    }
    Ok(packet)
}
