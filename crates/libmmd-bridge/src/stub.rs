#![cfg(not(feature = "native-libmmd"))]

use crate::types::{
    BridgeError, Capabilities, PmdAnalysis, PmxAnalysis, Result, VmdAnalysis, VpdAnalysis,
    SCHEMA_VERSION,
};

pub fn capabilities() -> Capabilities {
    Capabilities {
        available: false,
        backend: "unavailable".to_string(),
        parser_build_id: env!("LIBMMD_PARSER_BUILD_ID").to_string(),
        schema_version: SCHEMA_VERSION,
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        supports_pmx: false,
        supports_vmd: false,
        supports_pmd: false,
        supports_vpd: false,
        lib_hash: None,
    }
}

pub fn analyze_pmx_bytes(_data: &[u8]) -> Result<(PmxAnalysis, Vec<String>)> {
    Err(BridgeError::BackendUnavailable(
        "built without --features native-libmmd; use pure-Rust scanner-pmx or rebuild with native-libmmd".to_string(),
    ))
}

pub fn analyze_vmd_bytes(_data: &[u8]) -> Result<(VmdAnalysis, Vec<String>)> {
    Err(BridgeError::BackendUnavailable(
        "built without --features native-libmmd; use pure-Rust scanner-pmx or rebuild with native-libmmd".to_string(),
    ))
}

pub fn analyze_pmd_bytes(_data: &[u8]) -> Result<(PmdAnalysis, Vec<String>)> {
    Err(BridgeError::BackendUnavailable(
        "built without --features native-libmmd".to_string(),
    ))
}

pub fn analyze_vpd_bytes(_data: &[u8]) -> Result<(VpdAnalysis, Vec<String>)> {
    Err(BridgeError::BackendUnavailable(
        "built without --features native-libmmd".to_string(),
    ))
}
