pub mod audio;
pub mod compat;
pub mod error;
pub mod launcher;
pub mod media_pairing;
pub mod packager;
pub mod pmx;
pub mod pmx_codec;
pub mod pmx_parts;
pub mod pmx_preview;
pub mod savepoints;
pub mod scanner;
pub mod vmd;

pub use error::{Result, ScannerPmxError};
pub use pmx_codec::{
    assemble_pmx_parts, assemble_pmx_parts_exact_restore, assemble_pmx_parts_with_options,
    assemble_pmx_parts_with_options_and_manifests, extract_pmx_part,
    extract_pmx_part_from_bytes, extract_pmx_part_from_bytes_with_manifest,
    extract_pmx_part_with_manifest, parse_full_pmx_bytes, parse_full_pmx_file, verify_full_pmx,
    write_full_pmx_bytes, AssemblyVerificationReport, FullPmxDocument, PmxAssemblyInput,
    PmxAssemblyMode, PmxAssemblyOptions, PmxAssemblyResult, PmxDisplayFramePolicy,
    PmxExactRestoreManifest, PmxExactRestorePartInput, PmxExactRestoreSourceContext,
    PmxModelInfoOverride, PmxMorphHeaderEntry, PmxPartExactMapping, PmxPartExtractResult,
    PmxSidecarFileRef, PmxTexturePolicy,
};
pub use pmx_parts::{
    analyze_pmx_parts, analyze_pmx_parts_bytes, analyze_pmx_parts_bytes_with_rules,
    analyze_pmx_parts_file, analyze_pmx_parts_file_with_rules, analyze_pmx_parts_with_rules,
    classify_material_slot_with_rules, default_pmx_slot_rules, PartSlot, PmxPartCandidate,
    SlotClassificationRule,
};
