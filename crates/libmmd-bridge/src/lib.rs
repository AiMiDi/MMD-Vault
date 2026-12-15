pub mod compat;
pub mod encoding;
pub mod types;

#[cfg(feature = "native-libmmd")]
mod native;
#[cfg(not(feature = "native-libmmd"))]
mod stub;

#[cfg(feature = "native-libmmd")]
use native as backend;
#[cfg(not(feature = "native-libmmd"))]
use stub as backend;

use std::fs;
use std::path::Path;

use chrono::Utc;

pub use compat::check_motion_compatibility;
pub use types::{
    AliasCandidateEntry, AnalysisOutput, AnalysisSummary, BridgeError, Capabilities,
    CompatibilityReport, DuplicateNameAmbiguity, ExactMatchEntry, MissingTrackEntry, MmdFormat,
    PmdAnalysis, PmxAnalysis, PmxBoneEntry, PmxMaterialSummary, PmxMorphEntry, Result,
    SjisTruncationWarning, VmdAnalysis, VmdTrackNameEntry, VpdAnalysis, COMPATIBILITY_DISCLAIMER,
    SCHEMA_VERSION,
};

/// Return runtime capabilities and build provenance of this `libmmd-bridge` build.
pub fn capabilities() -> Capabilities {
    backend::capabilities()
}

/// Detect MMD asset format from raw magic bytes first, falling back to file extension.
pub fn detect_format(data: &[u8], path: Option<&Path>) -> Result<MmdFormat> {
    if data.starts_with(b"PMX ") {
        return Ok(MmdFormat::Pmx);
    }
    if data.starts_with(b"Vocaloid Motion Data") {
        return Ok(MmdFormat::Vmd);
    }
    if data.starts_with(b"Pmd") {
        return Ok(MmdFormat::Pmd);
    }
    if data.starts_with(b"Vocaloid Pose Data file") {
        return Ok(MmdFormat::Vpd);
    }
    if let Some(p) = path {
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if let Some(fmt) = MmdFormat::from_name(ext) {
                return Ok(fmt);
            }
        }
    }
    Err(BridgeError::UnsupportedFormat(
        "could not infer PMX/VMD/PMD/VPD from magic bytes or extension".to_string(),
    ))
}

/// Compute lowercase hex BLAKE3 digest of a byte slice.
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Verify an optional expected BLAKE3 hex hash against `actual`.
pub fn verify_blake3(actual: &str, expected: Option<&str>) -> Result<()> {
    if let Some(exp) = expected {
        let exp_norm = exp.trim().to_ascii_lowercase();
        if !exp_norm.is_empty() && exp_norm != actual {
            return Err(BridgeError::HashMismatch {
                expected: exp_norm,
                actual: actual.to_string(),
            });
        }
    }
    Ok(())
}

/// Parse raw PMX bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_pmx_bytes(data: &[u8]) -> Result<(PmxAnalysis, Vec<String>)> {
    backend::analyze_pmx_bytes(data)
}

/// Parse raw VMD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_vmd_bytes(data: &[u8]) -> Result<(VmdAnalysis, Vec<String>)> {
    backend::analyze_vmd_bytes(data)
}

/// Parse raw PMD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_pmd_bytes(data: &[u8]) -> Result<(PmdAnalysis, Vec<String>)> {
    backend::analyze_pmd_bytes(data)
}

/// Parse raw VPD bytes using libMMD (requires `--features native-libmmd`).
pub fn analyze_vpd_bytes(data: &[u8]) -> Result<(VpdAnalysis, Vec<String>)> {
    backend::analyze_vpd_bytes(data)
}

/// Analyze raw bytes into a full versioned `AnalysisOutput` envelope.
pub fn analyze_bytes(
    data: &[u8],
    format_hint: Option<MmdFormat>,
    path_hint: Option<&Path>,
    expected_blake3: Option<&str>,
) -> Result<AnalysisOutput> {
    let file_hash = blake3_hex(data);
    verify_blake3(&file_hash, expected_blake3)?;

    let format = match format_hint {
        Some(f) => f,
        None => detect_format(data, path_hint)?,
    };

    let caps = capabilities();
    let (summary, warnings) = match format {
        MmdFormat::Pmx => {
            let (pmx, w) = analyze_pmx_bytes(data)?;
            (AnalysisSummary::Pmx(pmx), w)
        }
        MmdFormat::Vmd => {
            let (vmd, w) = analyze_vmd_bytes(data)?;
            (AnalysisSummary::Vmd(vmd), w)
        }
        MmdFormat::Pmd => {
            let (pmd, w) = analyze_pmd_bytes(data)?;
            (AnalysisSummary::Pmd(pmd), w)
        }
        MmdFormat::Vpd => {
            let (vpd, w) = analyze_vpd_bytes(data)?;
            (AnalysisSummary::Vpd(vpd), w)
        }
    };

    Ok(AnalysisOutput {
        status: "ok".to_string(),
        format,
        file_hash,
        file_size: data.len(),
        parser_build_id: caps.parser_build_id,
        backend: caps.backend,
        schema_version: caps.schema_version,
        generated_at: Utc::now().to_rfc3339(),
        warnings,
        summary,
    })
}

/// Read a file from disk (read-only), verify optional BLAKE3 hash, and analyze it.
pub fn analyze_file(
    path: &Path,
    format_hint: Option<MmdFormat>,
    expected_blake3: Option<&str>,
) -> Result<AnalysisOutput> {
    let data = fs::read(path)?;
    analyze_bytes(&data, format_hint, Some(path), expected_blake3)
}
