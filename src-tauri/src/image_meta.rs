use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct ImageMeta {
    pub width: u32,
    pub height: u32,
    pub format: &'static str,
}

/// Fast pure-Rust image header probe supporting PNG, JPEG, BMP, DDS, TGA, and WebP.
pub fn probe_image_bytes(bytes: &[u8], filename_hint: &str) -> Option<ImageMeta> {
    // PNG: 8-byte signature + IHDR chunk
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some(ImageMeta {
            width: w,
            height: h,
            format: "PNG",
        });
    }

    // BMP
    if bytes.len() >= 26 && &bytes[0..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        if w > 0 && h > 0 {
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "BMP",
            });
        }
    }

    // DDS
    if bytes.len() >= 20 && &bytes[0..4] == b"DDS " {
        let h = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let w = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        if w > 0 && h > 0 {
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "DDS",
            });
        }
    }

    // WebP (RIFF....WEBP)
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk = &bytes[12..16];
        if chunk == b"VP8X" && bytes.len() >= 30 {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "WEBP",
            });
        } else if chunk == b"VP8 " && bytes.len() >= 30 {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "WEBP",
            });
        } else if chunk == b"VP8L" && bytes.len() >= 25 {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "WEBP",
            });
        }
    }

    // JPEG
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 4 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker)
            {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xC0 | 0xC1
                    | 0xC2
                    | 0xC3
                    | 0xC5
                    | 0xC6
                    | 0xC7
                    | 0xC9
                    | 0xCA
                    | 0xCB
                    | 0xCD
                    | 0xCE
                    | 0xCF
            ) && seg_len >= 7
            {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                return Some(ImageMeta {
                    width: w,
                    height: h,
                    format: "JPEG",
                });
            }
            i += seg_len;
        }
    }

    // TGA (extension hint since TGA has no leading magic)
    let ext = Path::new(filename_hint)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "tga" && bytes.len() >= 18 {
        let w = u16::from_le_bytes([bytes[12], bytes[13]]) as u32;
        let h = u16::from_le_bytes([bytes[14], bytes[15]]) as u32;
        if w > 0 && h > 0 {
            return Some(ImageMeta {
                width: w,
                height: h,
                format: "TGA",
            });
        }
    }

    None
}

pub fn probe_image_file(path: &Path) -> Option<ImageMeta> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    probe_image_bytes(&buf, &path.to_string_lossy())
}

pub fn content_type_for_path(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" | "spa" | "sph" => "image/bmp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "tga" => "image/x-tga",
        "dds" => "image/vnd-ms.dds",
        "json" => "application/json",
        "txt" | "md" | "log" | "csv" => "text/plain; charset=utf-8",
        "mp4" => "video/mp4",
        "glb" => "model/gltf-binary",
        _ => "application/octet-stream",
    }
}

pub fn sniff_content_type(bytes: &[u8]) -> &'static str {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return "image/png";
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return "image/jpeg";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return "image/bmp";
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"DDS " {
        return "image/vnd-ms.dds";
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"glTF" {
        return "model/gltf-binary";
    }
    // TGA footer signature ("TRUEVISION-XFILE.\0") or valid uncompressed/RLE TGA header heuristic
    if bytes.len() >= 26 && &bytes[bytes.len() - 18..] == b"TRUEVISION-XFILE.\0" {
        return "image/x-tga";
    }
    if bytes.len() >= 18 {
        let color_map_type = bytes[1];
        let image_type = bytes[2];
        let width = u16::from_le_bytes([bytes[12], bytes[13]]);
        let height = u16::from_le_bytes([bytes[14], bytes[15]]);
        let pixel_depth = bytes[16];
        if color_map_type <= 1
            && matches!(image_type, 1 | 2 | 3 | 9 | 10 | 11)
            && width > 0
            && height > 0
            && width <= 16384
            && height <= 16384
            && matches!(pixel_depth, 8 | 15 | 16 | 24 | 32)
        {
            return "image/x-tga";
        }
    }
    "application/octet-stream"
}
