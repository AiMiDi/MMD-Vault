use std::path::{Component, Path, PathBuf};

/// Validates that `candidate` resolves to an existing regular file strictly contained
/// within one of `allowed_roots`. Uses canonicalization so symlinks and `..` traversals
/// cannot escape the allowed directories.
pub fn validate_allowed_file_path(
    candidate: &str,
    allowed_roots: &[PathBuf],
) -> Result<PathBuf, String> {
    if candidate.trim().is_empty() {
        return Err("Empty path".to_string());
    }
    let raw_path = Path::new(candidate);
    let canon_target = std::fs::canonicalize(raw_path)
        .map_err(|_| format!("File not found or inaccessible: {candidate}"))?;

    if !canon_target.is_file() {
        return Err("Requested path is not a file".to_string());
    }

    let target_norm = normalize_for_compare(&canon_target);

    for root in allowed_roots {
        if root.as_os_str().is_empty() {
            continue;
        }
        let Ok(canon_root) = std::fs::canonicalize(root) else {
            continue;
        };
        let root_norm = normalize_for_compare(&canon_root);
        if is_path_within(&target_norm, &root_norm) {
            return Ok(canon_target);
        }
    }

    Err("Access denied: path is outside allowed workspace, vault, or cache directories".to_string())
}

fn normalize_for_compare(path: &Path) -> Vec<String> {
    let s = path.to_string_lossy();
    // Strip Windows extended-length prefix \\?\ (and convert \\?\UNC\ -> \\)
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    };

    let p = Path::new(&stripped);
    p.components()
        .filter_map(|c| match c {
            Component::Prefix(pref) => Some(pref.as_os_str().to_string_lossy().to_ascii_lowercase()),
            Component::RootDir => Some("/".to_string()),
            Component::Normal(os) => {
                let text = os.to_string_lossy();
                if cfg!(windows) {
                    Some(text.to_ascii_lowercase())
                } else {
                    Some(text.to_string())
                }
            }
            _ => None,
        })
        .collect()
}

fn is_path_within(target: &[String], root: &[String]) -> bool {
    if root.is_empty() || target.len() < root.len() {
        return false;
    }
    target[..root.len()] == *root
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn allows_file_inside_root_and_rejects_sibling_prefix() {
        let tmp = TempDir::new().unwrap();
        let allowed = tmp.path().join("blender");
        let sibling = tmp.path().join("blender_evil");
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();

        let good = allowed.join("preview.png");
        let bad = sibling.join("secret.png");
        std::fs::write(&good, b"ok").unwrap();
        std::fs::write(&bad, b"no").unwrap();

        assert!(validate_allowed_file_path(&good.to_string_lossy(), &[allowed.clone()]).is_ok());
        assert!(validate_allowed_file_path(&bad.to_string_lossy(), &[allowed.clone()]).is_err());

        // Traversal via .. into sibling must fail
        let traversal = allowed.join("..").join("blender_evil").join("secret.png");
        assert!(validate_allowed_file_path(&traversal.to_string_lossy(), &[allowed]).is_err());
    }
}
