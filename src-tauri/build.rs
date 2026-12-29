use std::path::Path;
use std::process::Command;

fn resolve_git_sha() -> String {
    if let Ok(sha) = std::env::var("GITHUB_SHA") {
        let trimmed = sha.trim();
        if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }
    if let Ok(out) = Command::new("git").args(["rev-parse", "HEAD"]).output() {
        if out.status.success() {
            let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
                return trimmed.to_ascii_lowercase();
            }
        }
    }
    "unknown".to_string()
}

fn resolve_build_time() -> String {
    if let Ok(raw) = std::env::var("MODEL_VAULT_BUILD_TIME") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "unknown".to_string()
}

fn main() {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=MODEL_VAULT_BUILD_TIME");

    let git_head = Path::new("../.git/HEAD");
    if git_head.is_file() {
        println!("cargo:rerun-if-changed=../.git/HEAD");
        if let Ok(head_contents) = std::fs::read_to_string(git_head) {
            if let Some(rel_ref) = head_contents.trim().strip_prefix("ref:") {
                let ref_path = Path::new("../.git").join(rel_ref.trim());
                if ref_path.is_file() {
                    println!("cargo:rerun-if-changed={}", ref_path.display());
                }
            }
        }
    }

    println!("cargo:rustc-env=MODEL_VAULT_GIT_SHA={}", resolve_git_sha());
    println!(
        "cargo:rustc-env=MODEL_VAULT_BUILD_TIME={}",
        resolve_build_time()
    );

    #[cfg(feature = "desktop")]
    tauri_build::build();
}
