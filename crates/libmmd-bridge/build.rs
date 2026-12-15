#[cfg(feature = "native-libmmd")]
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=LIBMMD_DIR");
    println!("cargo:rerun-if-env-changed=LIBMMD_ROOT");
    println!("cargo:rerun-if-env-changed=LIBMMD_LIB_DIR");
    println!("cargo:rerun-if-env-changed=LIBMMD_BULLET_INCLUDE");
    println!("cargo:rerun-if-changed=cpp/mmd_bridge.cpp");
    println!("cargo:rerun-if-changed=cpp/mmd_bridge.h");

    #[cfg(feature = "native-libmmd")]
    build_native_libmmd();

    #[cfg(not(feature = "native-libmmd"))]
    {
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "unknown".into());
        println!("cargo:rustc-env=LIBMMD_LIB_HASH=");
        println!("cargo:rustc-env=LIBMMD_PARSER_BUILD_ID=unavailable-stub-{arch}");
    }
}

#[cfg(feature = "native-libmmd")]
fn build_native_libmmd() {
    use std::fs;

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "unknown".into());
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    let src_root = locate_libmmd_source().unwrap_or_else(|| {
        panic!(
            "native-libmmd feature enabled, but libMMD source directory was not found. \
             Set LIBMMD_DIR to the libMMD source root containing src/libMMD/Model/MMD/PMXFile.h"
        )
    });

    let lib_dir = locate_libmmd_lib_dir(&src_root).unwrap_or_else(|| {
        panic!(
            "native-libmmd feature enabled, but static libMMD library directory was not found. \
             Set LIBMMD_LIB_DIR to the directory containing libMMD.lib (or liblibMMD.a)."
        )
    });

    let lib_file = locate_lib_file(&lib_dir, &target_os).unwrap_or_else(|| {
        panic!(
            "native-libmmd feature enabled, but no libMMD static library file was found inside {}",
            lib_dir.display()
        )
    });

    println!("cargo:rerun-if-changed={}", lib_file.display());

    // Hash the static library binary so capabilities & analysis cache keys bind to exact build bytes.
    let lib_bytes = fs::read(&lib_file).unwrap_or_else(|err| {
        panic!(
            "Failed to read libMMD static library at {}: {err}",
            lib_file.display()
        )
    });
    let lib_hash = blake3::hash(&lib_bytes).to_hex().to_string();
    let short_hash = &lib_hash[..12];
    println!("cargo:rustc-env=LIBMMD_LIB_HASH={lib_hash}");
    println!("cargo:rustc-env=LIBMMD_PARSER_BUILD_ID=libmmd-cpp-{short_hash}-{target_arch}");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file("cpp/mmd_bridge.cpp")
        .include("cpp")
        .include(src_root.join("src"))
        .include(src_root.join("external").join("eigen"))
        .include(src_root.join("external").join("spdlog").join("include"));

    if let Some(bullet_inc) = locate_bullet_include(&src_root) {
        build.include(bullet_inc);
    }

    if target_env == "msvc" {
        // Match Release /MD static libMMD.lib ABI in both cargo test (debug) and --release builds.
        build
            .flag("/std:c++17")
            .flag("/EHsc")
            .flag("/MD")
            .flag("/O2")
            .flag("/utf-8")
            .define("NDEBUG", None)
            .define("_ITERATOR_DEBUG_LEVEL", Some("0"))
            .define("UNICODE", None)
            .define("_UNICODE", None)
            .define("NOMINMAX", None)
            .opt_level(2)
            .debug(false);
    } else {
        build
            .flag("-std=c++17")
            .flag("-O2")
            .define("NDEBUG", None)
            .opt_level(2)
            .debug(false);
    }

    build.compile("mmd_bridge");

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=libMMD");
}

#[cfg(feature = "native-libmmd")]
fn locate_libmmd_source() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(v) = std::env::var("LIBMMD_DIR") {
        candidates.push(PathBuf::from(v));
    }
    if let Ok(v) = std::env::var("LIBMMD_ROOT") {
        candidates.push(PathBuf::from(v));
    }
    // Local Windows developer default (read-only)
    candidates.push(PathBuf::from(
        r"F:\code\C4DSDK\C4D_MMD_Tool\dependency\libMMD",
    ));

    candidates
        .into_iter()
        .find(|p| p.join("src/libMMD/Model/MMD/PMXFile.h").is_file())
}

#[cfg(feature = "native-libmmd")]
fn locate_libmmd_lib_dir(src_root: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(v) = std::env::var("LIBMMD_LIB_DIR") {
        candidates.push(PathBuf::from(v));
    }
    if let Ok(v) = std::env::var("LIBMMD_DIR") {
        let p = PathBuf::from(v);
        candidates.push(p.join("lib/Release"));
        candidates.push(p.join("build/lib/Release"));
    }
    // Sibling build folder relative to C4D_MMD_Tool/dependency/libMMD
    if let Some(dep_dir) = src_root.parent() {
        if let Some(repo_root) = dep_dir.parent() {
            candidates.push(repo_root.join("_build_libmmd_python/lib/Release"));
        }
    }
    candidates.push(PathBuf::from(
        r"F:\code\C4DSDK\C4D_MMD_Tool\_build_libmmd_python\lib\Release",
    ));

    candidates
        .into_iter()
        .find(|dir| dir.join("libMMD.lib").is_file() || dir.join("liblibMMD.a").is_file())
}

#[cfg(feature = "native-libmmd")]
fn locate_lib_file(lib_dir: &Path, target_os: &str) -> Option<PathBuf> {
    let primary = if target_os == "windows" {
        lib_dir.join("libMMD.lib")
    } else {
        lib_dir.join("liblibMMD.a")
    };
    if primary.is_file() {
        return Some(primary);
    }
    let alt = if target_os == "windows" {
        lib_dir.join("liblibMMD.a")
    } else {
        lib_dir.join("libMMD.lib")
    };
    if alt.is_file() {
        return Some(alt);
    }
    None
}

#[cfg(feature = "native-libmmd")]
fn locate_bullet_include(src_root: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(v) = std::env::var("LIBMMD_BULLET_INCLUDE") {
        candidates.push(PathBuf::from(v));
    }
    if let Some(dep_dir) = src_root.parent() {
        candidates.push(dep_dir.join("bullet3/src"));
    }
    candidates.push(PathBuf::from(
        r"F:\code\C4DSDK\C4D_MMD_Tool\dependency\bullet3\src",
    ));

    candidates.into_iter().find(|p| p.is_dir())
}
