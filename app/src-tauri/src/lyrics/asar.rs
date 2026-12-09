//! Minimal spec-compatible Electron ASAR reader/extractor/packer.
//! Format: Chromium Pickle outer (8B) + inner (8B + 4-byte-aligned JSON) + raw file data.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const INTEGRITY_BLOCK_SIZE: usize = 4 * 1024 * 1024;

fn read_u32_le(slice: &[u8]) -> Result<u32, String> {
    let arr: [u8; 4] = slice
        .try_into()
        .map_err(|_| "Unexpected EOF reading u32".to_string())?;
    Ok(u32::from_le_bytes(arr))
}

fn read_header(archive: &Path) -> Result<(Value, u64), String> {
    let mut file = fs::File::open(archive).map_err(|e| format!("open asar {}: {e}", archive.display()))?;
    let mut prefix = [0u8; 16];
    file.read_exact(&mut prefix)
        .map_err(|e| format!("read asar header prefix: {e}"))?;

    let _outer_size = read_u32_le(&prefix[0..4])?;
    let header_size = read_u32_le(&prefix[4..8])? as u64;
    let _inner_size = read_u32_le(&prefix[8..12])?;
    let json_len = read_u32_le(&prefix[12..16])? as usize;

    let mut json_bytes = vec![0u8; json_len];
    file.read_exact(&mut json_bytes)
        .map_err(|e| format!("read asar json header: {e}"))?;

    let header: Value =
        serde_json::from_slice(&json_bytes).map_err(|e| format!("parse asar json header: {e}"))?;
    let data_offset = 8 + header_size;
    Ok((header, data_offset))
}

fn lookup_entry<'a>(header: &'a Value, rel_path: &str) -> Option<&'a Value> {
    let mut current = header;
    for part in rel_path.replace('\\', "/").split('/').filter(|p| !p.is_empty()) {
        current = current.get("files")?.get(part)?;
    }
    Some(current)
}

pub fn extract_file(archive: &Path, rel_path: &str) -> Result<Vec<u8>, String> {
    let (header, data_offset) = read_header(archive)?;
    let entry = lookup_entry(&header, rel_path)
        .ok_or_else(|| format!("File not found in asar: {rel_path}"))?;

    if entry.get("unpacked").and_then(|v| v.as_bool()).unwrap_or(false) {
        let unpacked_path = archive
            .with_file_name(format!(
                "{}.unpacked",
                archive.file_name().unwrap_or_default().to_string_lossy()
            ))
            .join(rel_path);
        return fs::read(&unpacked_path)
            .map_err(|e| format!("read unpacked file {}: {e}", unpacked_path.display()));
    }

    let size = entry
        .get("size")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| format!("Missing size in asar entry: {rel_path}"))? as usize;
    let offset_str = entry
        .get("offset")
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Missing offset in asar entry: {rel_path}"))?;
    let offset: u64 = offset_str
        .parse()
        .map_err(|e| format!("Invalid offset {offset_str}: {e}"))?;

    let mut file = fs::File::open(archive).map_err(|e| format!("open asar: {e}"))?;
    file.seek(SeekFrom::Start(data_offset + offset))
        .map_err(|e| format!("seek asar: {e}"))?;
    let mut buf = vec![0u8; size];
    file.read_exact(&mut buf)
        .map_err(|e| format!("read asar entry {rel_path}: {e}"))?;
    Ok(buf)
}

fn extract_node(
    file: &mut fs::File,
    data_offset: u64,
    node: &Value,
    dest_dir: &Path,
) -> Result<(), String> {
    let Some(files) = node.get("files").and_then(|v| v.as_object()) else {
        return Ok(());
    };
    fs::create_dir_all(dest_dir).map_err(|e| format!("mkdir {}: {e}", dest_dir.display()))?;

    for (name, entry) in files {
        let target = dest_dir.join(name);
        if entry.get("files").is_some() {
            extract_node(file, data_offset, entry, &target)?;
        } else if entry.get("unpacked").and_then(|v| v.as_bool()).unwrap_or(false) {
            // Skip unpacked entries; desktopLyrics.asar has no unpacked native files.
            continue;
        } else if let (Some(size), Some(offset_str)) = (
            entry.get("size").and_then(|v| v.as_u64()),
            entry.get("offset").and_then(|v| v.as_str()),
        ) {
            let offset: u64 = offset_str
                .parse()
                .map_err(|e| format!("Invalid offset {offset_str}: {e}"))?;
            file.seek(SeekFrom::Start(data_offset + offset))
                .map_err(|e| format!("seek {}: {e}", name))?;
            let mut buf = vec![0u8; size as usize];
            file.read_exact(&mut buf)
                .map_err(|e| format!("read {}: {e}", name))?;
            fs::write(&target, &buf)
                .map_err(|e| format!("write {}: {e}", target.display()))?;
        }
    }
    Ok(())
}

pub fn extract_all(archive: &Path, dest_dir: &Path) -> Result<(), String> {
    let (header, data_offset) = read_header(archive)?;
    let mut file = fs::File::open(archive).map_err(|e| format!("open asar: {e}"))?;
    extract_node(&mut file, data_offset, &header, dest_dir)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn compute_integrity(data: &[u8]) -> Value {
    let full_hash = hex_lower(&Sha256::digest(data));
    let mut blocks = Vec::new();
    if data.is_empty() {
        blocks.push(hex_lower(&Sha256::digest([])));
    } else {
        for chunk in data.chunks(INTEGRITY_BLOCK_SIZE) {
            blocks.push(hex_lower(&Sha256::digest(chunk)));
        }
    }
    serde_json::json!({
        "algorithm": "SHA256",
        "hash": full_hash,
        "blockSize": INTEGRITY_BLOCK_SIZE,
        "blocks": blocks,
    })
}

fn collect_dir(
    dir: &Path,
    blobs: &mut Vec<Vec<u8>>,
    next_offset: &mut u64,
) -> Result<Value, String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("read_dir {}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("dir entry error: {e}"))?;
    entries.sort_by_key(|e| e.file_name());

    let mut files_map = Map::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let meta = entry
            .metadata()
            .map_err(|e| format!("metadata {}: {e}", path.display()))?;
        if meta.is_dir() {
            let child = collect_dir(&path, blobs, next_offset)?;
            files_map.insert(name, child);
        } else if meta.is_file() {
            let data = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            let size = data.len() as u64;
            let offset = *next_offset;
            *next_offset += size;
            let integrity = compute_integrity(&data);
            blobs.push(data);

            let mut file_obj = Map::new();
            file_obj.insert("size".into(), Value::from(size));
            file_obj.insert("offset".into(), Value::from(offset.to_string()));
            file_obj.insert("integrity".into(), integrity);
            files_map.insert(name, Value::Object(file_obj));
        }
    }

    let mut dir_obj = Map::new();
    dir_obj.insert("files".into(), Value::Object(files_map));
    Ok(Value::Object(dir_obj))
}

pub fn create_package(src_dir: &Path, dest_archive: &Path) -> Result<(), String> {
    let mut blobs = Vec::new();
    let mut next_offset = 0u64;
    let header = collect_dir(src_dir, &mut blobs, &mut next_offset)?;
    let json_bytes = serde_json::to_vec(&header).map_err(|e| format!("serialize asar header: {e}"))?;

    let json_len = json_bytes.len() as u32;
    let aligned_json_len = (json_len + 3) & !3;
    let pad_len = (aligned_json_len - json_len) as usize;
    let inner_payload_size = 4 + aligned_json_len;
    let header_size = 4 + inner_payload_size;

    let mut out =
        fs::File::create(dest_archive).map_err(|e| format!("create {}: {e}", dest_archive.display()))?;
    out.write_all(&4u32.to_le_bytes())
        .and_then(|_| out.write_all(&header_size.to_le_bytes()))
        .and_then(|_| out.write_all(&inner_payload_size.to_le_bytes()))
        .and_then(|_| out.write_all(&json_len.to_le_bytes()))
        .and_then(|_| out.write_all(&json_bytes))
        .and_then(|_| out.write_all(&vec![0u8; pad_len]))
        .map_err(|e| format!("write asar header: {e}"))?;

    for blob in blobs {
        out.write_all(&blob)
            .map_err(|e| format!("write asar payload: {e}"))?;
    }
    out.flush().map_err(|e| format!("flush asar: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asar_pack_and_extract_roundtrip() {
        let base = std::env::temp_dir().join(format!(
            "pixellyrics-asar-test-{}",
            std::process::id()
        ));
        let src = base.join("src");
        let extracted = base.join("out");
        let archive = base.join("test.asar");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("desktopLyrics.html"), "<html><body>ok</body></html>").unwrap();
        fs::write(src.join("sub").join("a.txt"), "hello world").unwrap();

        create_package(&src, &archive).unwrap();

        let html = String::from_utf8(extract_file(&archive, "desktopLyrics.html").unwrap()).unwrap();
        assert_eq!(html, "<html><body>ok</body></html>");

        extract_all(&archive, &extracted).unwrap();
        assert_eq!(
            fs::read_to_string(extracted.join("sub").join("a.txt")).unwrap(),
            "hello world"
        );
        let _ = fs::remove_dir_all(&base);
    }
}
