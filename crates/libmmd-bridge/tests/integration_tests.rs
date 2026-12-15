use std::process::Command;

use libmmd_bridge::encoding::{encode_hex, encode_sjis};
use libmmd_bridge::{
    capabilities, check_motion_compatibility, compute_assembly_baseline_diff,
    validate_pmx_assembly_invariants, PmxAnalysis, PmxBoneEntry, PmxMaterialSummary,
    PmxMorphEntry, VmdAnalysis, VmdTrackNameEntry, SCHEMA_VERSION,
};
#[cfg(not(feature = "native-libmmd"))]
use libmmd_bridge::{analyze_pmx_bytes, analyze_vmd_bytes, verify_pmx_assembly, BridgeError};

fn make_pmx_stub(bones: &[(&str, &str)], morphs: &[(&str, &str)]) -> PmxAnalysis {
    let bone_entries: Vec<PmxBoneEntry> = bones
        .iter()
        .enumerate()
        .map(|(i, (jp, en))| PmxBoneEntry {
            index: i,
            name_jp: (*jp).to_string(),
            name_en: (*en).to_string(),
            raw_bytes_hex: encode_hex(jp.as_bytes()),
            parent_index: -1,
            deform_depth: 0,
            flags: 0,
            is_ik: false,
            ik_link_count: 0,
            decode_warnings: Vec::new(),
        })
        .collect();
    let morph_entries: Vec<PmxMorphEntry> = morphs
        .iter()
        .enumerate()
        .map(|(i, (jp, en))| PmxMorphEntry {
            index: i,
            name_jp: (*jp).to_string(),
            name_en: (*en).to_string(),
            raw_bytes_hex: encode_hex(jp.as_bytes()),
            panel: 2,
            morph_type: "vertex".to_string(),
            element_count: 1,
            decode_warnings: Vec::new(),
        })
        .collect();

    PmxAnalysis {
        version: 2.0,
        encoding: "utf16le".to_string(),
        model_name_jp: "テストモデル".to_string(),
        model_name_en: "TestModel".to_string(),
        comment: String::new(),
        comment_en: String::new(),
        vertex_count: 100,
        face_count: 50,
        material_count: 1,
        texture_paths: Vec::new(),
        materials: Vec::new(),
        bone_count: bone_entries.len(),
        bone_names: bones.iter().map(|(jp, _)| (*jp).to_string()).collect(),
        bones: bone_entries,
        ik_count: 0,
        morph_count: morph_entries.len(),
        morph_names: morphs.iter().map(|(jp, _)| (*jp).to_string()).collect(),
        morph_types: vec!["vertex".to_string(); morphs.len()],
        morphs: morph_entries,
        display_frame_count: 1,
        rigid_body_count: 0,
        joint_count: 0,
        soft_body_count: 0,
        decode_warnings: Vec::new(),
    }
}

fn make_vmd_track(name: &str, raw_bytes: Vec<u8>, kf: usize) -> VmdTrackNameEntry {
    let raw_len = raw_bytes.len();
    VmdTrackNameEntry {
        name: name.to_string(),
        raw_bytes_hex: encode_hex(&raw_bytes),
        raw_byte_len: raw_len,
        keyframe_count: kf,
        frame_min: 0,
        frame_max: kf as u32,
        may_be_sjis_truncated: raw_len >= 15,
        decode_warnings: Vec::new(),
    }
}

#[test]
fn test_capabilities_metadata_valid() {
    let caps = capabilities();
    assert_eq!(caps.schema_version, SCHEMA_VERSION);
    assert!(!caps.parser_build_id.is_empty());
    assert!(!caps.arch.is_empty());
    #[cfg(feature = "native-libmmd")]
    {
        assert!(caps.available);
        assert_eq!(caps.backend, "libmmd-cpp");
        assert!(caps.supports_pmx && caps.supports_vmd && caps.supports_pmd && caps.supports_vpd);
        assert!(caps.lib_hash.as_deref().is_some_and(|h| h.len() == 64));
    }
    #[cfg(not(feature = "native-libmmd"))]
    {
        assert!(!caps.available);
        assert_eq!(caps.backend, "unavailable");
        assert!(!caps.supports_pmx && !caps.supports_vmd);
        assert!(caps.lib_hash.is_none());
    }
}

#[cfg(not(feature = "native-libmmd"))]
#[test]
fn test_stub_backend_returns_clean_unavailable_error() {
    let err = analyze_pmx_bytes(b"PMX \x00\x00\x00\x40").unwrap_err();
    assert!(matches!(err, BridgeError::BackendUnavailable(_)));
    assert_eq!(err.error_code(), "BACKEND_UNAVAILABLE");

    let err_vmd = analyze_vmd_bytes(b"Vocaloid Motion Data 0002").unwrap_err();
    assert!(matches!(err_vmd, BridgeError::BackendUnavailable(_)));

    let tmp = tempfile::Builder::new().suffix(".pmx").tempfile().unwrap();
    std::fs::write(tmp.path(), b"PMX \x00\x00\x00\x40").unwrap();
    let report = verify_pmx_assembly(tmp.path(), None, None);
    assert!(!report.ok);
    assert_eq!(report.status, "error");
    assert!(!report.physics_verified);
    assert!(report.errors.iter().any(|e| e.contains("BACKEND_UNAVAILABLE")));

    let exe = env!("CARGO_BIN_EXE_mmd-analyzer");
    let out = Command::new(exe)
        .args(["verify-assembly", "--pmx", tmp.path().to_str().unwrap()])
        .output()
        .expect("run mmd-analyzer verify-assembly in stub mode");
    assert!(!out.status.success());
    let json: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stub verify-assembly stdout must be JSON");
    assert_eq!(json["ok"].as_bool(), Some(false));
    assert_eq!(json["status"].as_str(), Some("error"));
    assert_eq!(json["physicsVerified"].as_bool(), Some(false));
}

#[test]
fn test_assembly_invariants_and_baseline_diff_helpers() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("tex")).unwrap();
    std::fs::write(dir.path().join("tex").join("body.png"), b"png").unwrap();

    let mut base = make_pmx_stub(&[("全ての親", "root"), ("センター", "center")], &[("まばたき", "blink")]);
    base.texture_paths = vec!["tex/body.png".to_string()];

    let mut gen = make_pmx_stub(
        &[("全ての親", "root"), ("センター", "center"), ("追加骨", "extra")],
        &[("まばたき", "blink"), ("笑い", "smile")],
    );
    gen.vertex_count = 150;
    gen.face_count = 70;
    gen.texture_paths = vec!["tex\\body.png".to_string(), "tex/missing.png".to_string()];
    gen.materials = vec![PmxMaterialSummary {
        index: 0,
        name_jp: "body".to_string(),
        name_en: "body".to_string(),
        face_count: 70,
        texture_index: 0,
        sphere_texture_index: -1,
        toon_mode: 1,
        toon_texture_index: 0,
    }];

    let (missing, warnings, errors) = validate_pmx_assembly_invariants(&gen, Some(dir.path()));
    assert!(errors.is_empty(), "expected no hard errors, got {errors:?}");
    assert_eq!(missing, vec!["tex/missing.png".to_string()]);
    assert!(!warnings.is_empty());

    let diff = compute_assembly_baseline_diff(&gen, &base, "abc123".to_string());
    assert_eq!(diff.vertex_delta, 50);
    assert_eq!(diff.face_delta, 20);
    assert_eq!(diff.bone_delta, 1);
    assert_eq!(diff.morph_delta, 1);
    assert_eq!(diff.added_bones, vec!["追加骨".to_string()]);
    assert!(diff.removed_bones.is_empty());
    assert_eq!(diff.added_morphs, vec!["笑い".to_string()]);

    // Verify out-of-bounds texture index & self-parent bone produce hard errors
    gen.materials[0].texture_index = 99;
    gen.bones[0].parent_index = 0;
    let (_, _, bad_errors) = validate_pmx_assembly_invariants(&gen, Some(dir.path()));
    assert!(bad_errors.iter().any(|e| e.contains("textureIndex")));
    assert!(bad_errors.iter().any(|e| e.contains("references itself")));
}

#[test]
fn test_compatibility_exact_alias_duplicate_sjis_truncation_missing() {
    // Long Japanese bone name > 15 Shift-JIS bytes: "左後髪物理補助ボーン01"
    let long_bone = "左後髪物理補助ボーン01";
    let (long_sjis, _) = encode_sjis(long_bone);
    assert!(long_sjis.len() > 15, "test fixture bone must exceed 15 SJIS bytes");
    let truncated_15 = long_sjis[..15].to_vec();
    let truncated_name = encoding_rs::SHIFT_JIS
        .decode_without_bom_handling(&truncated_15)
        .0
        .into_owned();

    let pmx = make_pmx_stub(
        &[
            ("センター", "center"),
            ("重複ボーン", "dup1"),
            ("重複ボーン", "dup2"),
            ("上半身", "upper body"),
            ("左腕", "left arm"),
            (long_bone, "hair_phys_01"),
        ],
        &[
            ("まばたき", "blink"),
            ("あ", "a"),
            ("重複表情", "dup_m1"),
            ("重複表情", "dup_m2"),
        ],
    );

    let (center_sjis, _) = encode_sjis("センター");
    let (dup_sjis, _) = encode_sjis("重複ボーン");
    let (en_upper_sjis, _) = encode_sjis("upper body");
    let (alias_arm_sjis, _) = encode_sjis("arm_L");
    let (missing_bone_sjis, _) = encode_sjis("存在しない骨");

    let (blink_sjis, _) = encode_sjis("まばたき");
    let (dup_m_sjis, _) = encode_sjis("重複表情");
    let (missing_m_sjis, _) = encode_sjis("謎表情");

    let vmd = VmdAnalysis {
        version: "v2".to_string(),
        header_text: "Vocaloid Motion Data 0002".to_string(),
        target_model_name: "テストモデル".to_string(),
        target_model_name_raw_hex: String::new(),
        is_camera_only: false,
        is_pose: false,
        frame_min: Some(0),
        frame_max: Some(120),
        bone_keyframe_count: 60,
        morph_keyframe_count: 15,
        camera_keyframe_count: 0,
        light_keyframe_count: 0,
        shadow_keyframe_count: 0,
        ik_keyframe_count: 0,
        unique_bone_names: vec![
            "センター".into(),
            "重複ボーン".into(),
            "upper body".into(),
            "arm_L".into(),
            truncated_name.to_string(),
            "存在しない骨".into(),
        ],
        unique_morph_names: vec!["まばたき".into(), "重複表情".into(), "謎表情".into()],
        unique_ik_names: Vec::new(),
        bone_tracks: vec![
            make_vmd_track("センター", center_sjis, 10),
            make_vmd_track("重複ボーン", dup_sjis, 10),
            make_vmd_track("upper body", en_upper_sjis, 10),
            make_vmd_track("arm_L", alias_arm_sjis, 10),
            make_vmd_track(&truncated_name, truncated_15, 10),
            make_vmd_track("存在しない骨", missing_bone_sjis, 10),
        ],
        morph_tracks: vec![
            make_vmd_track("まばたき", blink_sjis, 5),
            make_vmd_track("重複表情", dup_m_sjis, 5),
            make_vmd_track("謎表情", missing_m_sjis, 5),
        ],
        decode_warnings: Vec::new(),
    };

    let report = check_motion_compatibility(&pmx, &vmd);
    assert!(!report.not_applicable);
    assert!(!report.physics_verified);
    assert!(report.disclaimer.contains("NOT verified"));

    // Exact match: only センター (duplicate 重複ボーン MUST NOT be in exact matches!)
    assert_eq!(report.exact_bone_matches.len(), 1);
    assert_eq!(report.exact_bone_matches[0].vmd_name, "センター");

    // Duplicate ambiguity
    assert_eq!(report.duplicate_bone_ambiguities.len(), 1);
    assert_eq!(report.duplicate_bone_ambiguities[0].name, "重複ボーン");
    assert_eq!(report.duplicate_bone_ambiguities[0].pmx_indices, vec![1, 2]);

    // Shift-JIS 15-byte truncation warning
    assert_eq!(report.sjis_truncation_warnings.len(), 1);
    assert_eq!(
        report.sjis_truncation_warnings[0].candidate_pmx_names,
        vec![long_bone.to_string()]
    );

    // Alias candidates: "upper body" (english_name) and "arm_L" (standard_alias -> 左腕)
    assert_eq!(report.alias_bone_candidates.len(), 2);
    assert_eq!(report.alias_bone_candidates[0].match_reason, "english_name");
    assert_eq!(report.alias_bone_candidates[1].pmx_name, "左腕");
    assert_eq!(report.alias_bone_candidates[1].match_reason, "standard_alias");

    // Missing bone
    assert_eq!(report.missing_bones.len(), 1);
    assert_eq!(report.missing_bones[0].name, "存在しない骨");

    // Morphs
    assert_eq!(report.exact_morph_matches.len(), 1);
    assert_eq!(report.duplicate_morph_ambiguities.len(), 1);
    assert_eq!(report.missing_morphs.len(), 1);
}

#[test]
fn test_compatibility_pure_camera_vmd_not_applicable() {
    let pmx = make_pmx_stub(&[("センター", "center")], &[]);
    let vmd = VmdAnalysis {
        version: "v2".to_string(),
        header_text: "Vocaloid Motion Data 0002".to_string(),
        target_model_name: "カメラ・照明".to_string(),
        target_model_name_raw_hex: String::new(),
        is_camera_only: true,
        is_pose: false,
        frame_min: Some(0),
        frame_max: Some(300),
        bone_keyframe_count: 0,
        morph_keyframe_count: 0,
        camera_keyframe_count: 15,
        light_keyframe_count: 0,
        shadow_keyframe_count: 0,
        ik_keyframe_count: 0,
        unique_bone_names: Vec::new(),
        unique_morph_names: Vec::new(),
        unique_ik_names: Vec::new(),
        bone_tracks: Vec::new(),
        morph_tracks: Vec::new(),
        decode_warnings: Vec::new(),
    };

    let report = check_motion_compatibility(&pmx, &vmd);
    assert!(report.not_applicable);
    assert!(report.not_applicable_reason.is_some());
    assert!(!report.physics_verified);
}

#[test]
fn test_cli_capabilities_outputs_valid_json() {
    let exe = env!("CARGO_BIN_EXE_mmd-analyzer");
    let out = Command::new(exe)
        .arg("capabilities")
        .output()
        .expect("spawn mmd-analyzer");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let json: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("capabilities stdout must be valid JSON");
    assert_eq!(json["schemaVersion"].as_u64(), Some(SCHEMA_VERSION as u64));
    #[cfg(feature = "native-libmmd")]
    {
        assert_eq!(json["available"].as_bool(), Some(true));
        assert_eq!(json["backend"].as_str(), Some("libmmd-cpp"));
    }
    #[cfg(not(feature = "native-libmmd"))]
    {
        assert_eq!(json["available"].as_bool(), Some(false));
        assert_eq!(json["backend"].as_str(), Some("unavailable"));
    }
}

#[cfg(feature = "native-libmmd")]
mod native_tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use libmmd_bridge::{
        analyze_bytes, analyze_pmx_bytes, analyze_vmd_bytes, blake3_hex, verify_pmx_assembly,
        BridgeError, MmdFormat,
    };

    fn collect_files_with_ext(root: &Path, ext: &str) -> Vec<PathBuf> {
        let mut out = Vec::new();
        fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(&p, ext, out);
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                {
                    out.push(p);
                }
            }
        }
        walk(root, ext, &mut out);
        out.sort();
        out
    }

    fn build_synthetic_camera_vmd() -> Vec<u8> {
        let mut buf = Vec::new();
        let mut header = [0u8; 30];
        let magic = b"Vocaloid Motion Data 0002";
        header[..magic.len()].copy_from_slice(magic);
        buf.extend_from_slice(&header);

        let mut model = [0u8; 20];
        let (cam_sjis, _) = encode_sjis("カメラ・照明");
        model[..cam_sjis.len()].copy_from_slice(&cam_sjis);
        buf.extend_from_slice(&model);

        // 0 bones, 0 morphs
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        // 2 camera keyframes (61 bytes each)
        buf.extend_from_slice(&2u32.to_le_bytes());
        for frame in [0u32, 90u32] {
            buf.extend_from_slice(&frame.to_le_bytes());
            buf.extend_from_slice(&(-45.0f32).to_le_bytes()); // distance
            buf.extend_from_slice(&[0u8; 12]); // interest
            buf.extend_from_slice(&[0u8; 12]); // rotation
            buf.extend_from_slice(&[20u8; 24]); // interpolation
            buf.extend_from_slice(&30u32.to_le_bytes()); // fov
            buf.push(0u8); // perspective
        }
        // 0 lights, 0 shadows, 0 iks
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf
    }

    #[test]
    fn test_real_anchorage_11_pmx_5_vmd_and_9_vpd_readonly() {
        let fixture_root = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX");
        if !fixture_root.is_dir() {
            panic!("Expected read-only test fixture directory at {}", fixture_root.display());
        }

        let pmx_files = collect_files_with_ext(fixture_root, "pmx");
        let vmd_files = collect_files_with_ext(fixture_root, "vmd");
        let vpd_files = collect_files_with_ext(fixture_root, "vpd");

        assert_eq!(pmx_files.len(), 11, "Expected 11 PMX files in 01_PMX");
        assert_eq!(vmd_files.len(), 5, "Expected 5 VMD files in 01_PMX");

        let mut moon_models: Vec<(String, PmxAnalysis)> = Vec::new();

        for pmx_path in &pmx_files {
            let bytes = fs::read(pmx_path).expect("read pmx");
            let hash = blake3_hex(&bytes);
            let output = analyze_bytes(&bytes, Some(MmdFormat::Pmx), Some(pmx_path), Some(&hash))
                .unwrap_or_else(|e| panic!("PMX failed {}: {e}", pmx_path.display()));
            let libmmd_bridge::AnalysisSummary::Pmx(pmx) = output.summary else {
                panic!("Expected PMX summary");
            };
            assert!(pmx.vertex_count > 0);
            assert!(pmx.bone_count > 0);
            assert_eq!(pmx.bone_names.len(), pmx.bone_count);
            assert_eq!(pmx.morph_names.len(), pmx.morph_count);
            assert_eq!(pmx.morph_types.len(), pmx.morph_count);

            let fname = pmx_path.file_name().unwrap().to_string_lossy().to_string();
            if fname == "AC_Sleep_v1.pmx" {
                assert_eq!(pmx.vertex_count, 293567);
                assert_eq!(pmx.bone_count, 427);
                assert_eq!(pmx.morph_count, 124);
                assert_eq!(pmx.rigid_body_count, 254);
                assert_eq!(pmx.joint_count, 332);
                assert_eq!(pmx.material_count, 43);
            }

            let path_str = pmx_path.to_string_lossy();
            if path_str.contains("07_Moon") || path_str.contains("08_Moon_33") {
                moon_models.push((fname, pmx));
            }
        }
        assert_eq!(moon_models.len(), 4, "Expected 4 models in 07_Moon & 08_Moon_33");

        let mut unique_vmd_hashes = BTreeSet::new();
        let mut step_test_vmd: Option<VmdAnalysis> = None;

        for vmd_path in &vmd_files {
            let bytes = fs::read(vmd_path).expect("read vmd");
            let hash = blake3_hex(&bytes);
            unique_vmd_hashes.insert(hash.clone());
            let (vmd, _warnings) = analyze_vmd_bytes(&bytes)
                .unwrap_or_else(|e| panic!("VMD failed {}: {e}", vmd_path.display()));
            assert!(!vmd.is_camera_only);
            assert!(!vmd.is_pose);

            let fname = vmd_path.file_name().unwrap().to_string_lossy();
            if fname == "StepTest.vmd" {
                assert_eq!(vmd.bone_keyframe_count, 455);
                assert_eq!(vmd.morph_keyframe_count, 42);
                assert_eq!(vmd.camera_keyframe_count, 0);
                assert_eq!(vmd.frame_max, Some(240));
                assert_eq!(vmd.unique_bone_names.len(), 31);
                assert_eq!(vmd.unique_morph_names.len(), 5);
                step_test_vmd = Some(vmd);
            } else if fname == "后发检查_84帧.vmd" {
                assert_eq!(vmd.bone_keyframe_count, 84);
                assert_eq!(vmd.morph_keyframe_count, 0);
                assert_eq!(vmd.frame_max, Some(83));
            }
        }
        assert_eq!(unique_vmd_hashes.len(), 2, "Expected 2 unique VMD contents across 5 VMD files");

        let step_vmd = step_test_vmd.expect("StepTest.vmd must be present");
        for (model_name, pmx) in &moon_models {
            let report = check_motion_compatibility(pmx, &step_vmd);
            assert!(!report.not_applicable);
            assert!(!report.physics_verified);
            assert_eq!(report.total_vmd_unique_bones, 31);
            assert_eq!(report.total_vmd_unique_morphs, 5);
            assert!(
                report.missing_bones.is_empty(),
                "Expected 0 missing bones for StepTest.vmd on {model_name}, got {:?}",
                report.missing_bones
            );
            assert!(
                report.missing_morphs.is_empty(),
                "Expected 0 missing morphs for StepTest.vmd on {model_name}, got {:?}",
                report.missing_morphs
            );
            assert_eq!(
                report.exact_bone_matches.len() + report.duplicate_bone_ambiguities.len(),
                31,
                "All 31 bones should resolve on {model_name}"
            );
            assert_eq!(
                report.exact_morph_matches.len() + report.duplicate_morph_ambiguities.len(),
                5,
                "All 5 morphs should resolve on {model_name}"
            );
        }

        // Verify all real VPD poses parse cleanly as static poses
        assert!(!vpd_files.is_empty(), "Expected VPD pose files in 01_PMX");
        for vpd_path in &vpd_files {
            let bytes = fs::read(vpd_path).expect("read vpd");
            let out = analyze_bytes(&bytes, Some(MmdFormat::Vpd), Some(vpd_path), None)
                .unwrap_or_else(|e| panic!("VPD failed {}: {e}", vpd_path.display()));
            let libmmd_bridge::AnalysisSummary::Vpd(vpd) = out.summary else {
                panic!("Expected VPD summary");
            };
            assert!(vpd.is_pose);
            assert!(vpd.bone_count > 0);
        }
    }

    #[test]
    fn test_synthetic_camera_vmd_and_malformed_truncated_buffers_never_crash() {
        // 1. Valid synthetic camera VMD
        let cam_vmd_bytes = build_synthetic_camera_vmd();
        let (cam_vmd, _) = analyze_vmd_bytes(&cam_vmd_bytes).expect("parse synthetic camera vmd");
        assert!(cam_vmd.is_camera_only);
        assert_eq!(cam_vmd.camera_keyframe_count, 2);
        assert_eq!(cam_vmd.frame_min, Some(0));
        assert_eq!(cam_vmd.frame_max, Some(90));

        // 2. Empty buffers
        assert!(analyze_pmx_bytes(&[]).is_err());
        assert!(analyze_vmd_bytes(&[]).is_err());

        // 3. Garbage magic
        assert!(analyze_pmx_bytes(b"NOT_A_PMX_FILE_AT_ALL_1234567890").is_err());
        assert!(analyze_vmd_bytes(b"NOT_A_VMD_FILE_AT_ALL_123456789012345678901234567890").is_err());

        // 4. Malicious VMD with 0x7FFF_FFFF bone count on tiny buffer (must NOT OOM!)
        let mut bogus_vmd = cam_vmd_bytes[..50].to_vec();
        bogus_vmd.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        let err = analyze_vmd_bytes(&bogus_vmd).unwrap_err();
        assert_eq!(err.error_code(), "TRUNCATED_FILE");

        // 5. Truncated real PMX header + partial body
        let pmx_sample = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\01_Body\Anchorage_Body_v1.pmx");
        if pmx_sample.is_file() {
            let full = fs::read(pmx_sample).expect("read pmx sample");
            for cut in [10usize, 32, 128, 4096] {
                let err = analyze_pmx_bytes(&full[..cut]).unwrap_err();
                assert!(
                    matches!(
                        err,
                        BridgeError::TruncatedInput(_)
                            | BridgeError::ParseError { .. }
                            | BridgeError::NativeException(_)
                    ),
                    "Unexpected error kind at cut={cut}: {err:?}"
                );
            }
        }

        // 6. Truncated real VMD
        let vmd_sample = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\07_Moon\check\StepTest.vmd");
        if vmd_sample.is_file() {
            let full = fs::read(vmd_sample).expect("read vmd sample");
            for cut in [20usize, 52, 200, full.len() - 10] {
                let err = analyze_vmd_bytes(&full[..cut]).unwrap_err();
                assert_eq!(err.error_code(), "TRUNCATED_FILE");
            }
        }
    }

    #[test]
    fn test_cli_analyze_compat_and_error_json_end_to_end() {
        let exe = env!("CARGO_BIN_EXE_mmd-analyzer");
        let pmx_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\07_Moon\Anchorage_Moon_v1.pmx");
        let vmd_path = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\07_Moon\check\StepTest.vmd");
        if !pmx_path.is_file() || !vmd_path.is_file() {
            return;
        }

        // 1. analyze with exact BLAKE3 verification
        let vmd_hash = blake3_hex(&fs::read(vmd_path).unwrap());
        let out = Command::new(exe)
            .args([
                "analyze",
                "--file",
                vmd_path.to_str().unwrap(),
                "--format",
                "auto",
                "--expected-blake3",
                &vmd_hash,
            ])
            .output()
            .expect("run mmd-analyzer analyze");
        assert!(out.status.success(), "stdout: {}", String::from_utf8_lossy(&out.stdout));
        let json: serde_json::Value =
            serde_json::from_slice(&out.stdout).expect("analyze stdout must be valid JSON");
        assert_eq!(json["status"].as_str(), Some("ok"));
        assert_eq!(json["fileHash"].as_str(), Some(vmd_hash.as_str()));
        assert_eq!(json["summary"]["boneKeyframeCount"].as_u64(), Some(455));
        assert_eq!(json["summary"]["morphKeyframeCount"].as_u64(), Some(42));
        assert_eq!(json["summary"]["frameMax"].as_u64(), Some(240));

        // 2. analyze with wrong BLAKE3 -> structured HASH_MISMATCH JSON
        let bad_hash = Command::new(exe)
            .args([
                "analyze",
                "--file",
                vmd_path.to_str().unwrap(),
                "--expected-blake3",
                "0000000000000000000000000000000000000000000000000000000000000000",
            ])
            .output()
            .expect("run mmd-analyzer hash mismatch");
        assert!(!bad_hash.status.success());
        let err_json: serde_json::Value =
            serde_json::from_slice(&bad_hash.stdout).expect("error stdout must be valid JSON");
        assert_eq!(err_json["status"].as_str(), Some("error"));
        assert_eq!(err_json["errorCode"].as_str(), Some("HASH_MISMATCH"));

        // 3. analyze corrupt file -> structured PARSE_ERROR/TRUNCATED_FILE JSON (no crash!)
        let tmp = tempfile::Builder::new().suffix(".pmx").tempfile().unwrap();
        fs::write(tmp.path(), b"PMX \x00\x00\x00\x40\x08\x00\x00\x02\x02\x02\x02\x02\x02TRUNCATED")
            .unwrap();
        let corrupt = Command::new(exe)
            .args(["analyze", "--file", tmp.path().to_str().unwrap()])
            .output()
            .expect("run mmd-analyzer on corrupt pmx");
        assert!(!corrupt.status.success());
        let corrupt_json: serde_json::Value =
            serde_json::from_slice(&corrupt.stdout).expect("corrupt stdout must be valid JSON");
        assert_eq!(corrupt_json["status"].as_str(), Some("error"));
        assert!(corrupt_json["errorCode"].as_str().is_some());

        // 4. compat --pmx ... --vmd ...
        let compat = Command::new(exe)
            .args([
                "compat",
                "--pmx",
                pmx_path.to_str().unwrap(),
                "--vmd",
                vmd_path.to_str().unwrap(),
            ])
            .output()
            .expect("run mmd-analyzer compat");
        assert!(compat.status.success(), "stdout: {}", String::from_utf8_lossy(&compat.stdout));
        let compat_json: serde_json::Value =
            serde_json::from_slice(&compat.stdout).expect("compat stdout must be valid JSON");
        assert_eq!(compat_json["status"].as_str(), Some("ok"));
        assert_eq!(compat_json["report"]["physicsVerified"].as_bool(), Some(false));
        assert_eq!(compat_json["report"]["notApplicable"].as_bool(), Some(false));
        assert_eq!(compat_json["report"]["totalVmdUniqueBones"].as_u64(), Some(31));
        assert_eq!(compat_json["report"]["totalVmdUniqueMorphs"].as_u64(), Some(5));
        assert_eq!(compat_json["report"]["missingBones"].as_array().unwrap().len(), 0);
        assert_eq!(compat_json["report"]["missingMorphs"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn test_verify_assembly_real_anchorage_body_baseline_and_steptest_vmd() {
        let body_pmx = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\01_Body\Anchorage_Body_v1.pmx");
        let full_pmx = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\02_Full\Anchorage_Full_v1.pmx");
        let step_vmd = Path::new(r"F:\blender\安克雷奇_正式版1\01_PMX\07_Moon\check\StepTest.vmd");
        if !body_pmx.is_file() || !full_pmx.is_file() || !step_vmd.is_file() {
            return;
        }

        // 1. Direct Rust API check on real Anchorage_Body_v1.pmx + baseline + StepTest.vmd
        let report = verify_pmx_assembly(body_pmx, Some(full_pmx), Some(step_vmd));
        assert!(report.ok, "errors: {:?}", report.errors);
        assert_eq!(report.status, "ok");
        assert!(!report.physics_verified);
        assert!(report.missing_textures.is_empty(), "missing: {:?}", report.missing_textures);
        let summary = report.pmx_summary.as_ref().expect("pmxSummary present");
        assert_eq!(summary.vertex_count, 39409);
        assert_eq!(summary.face_count, 65617);
        assert_eq!(summary.bone_count, 199);
        assert_eq!(summary.material_count, 22);
        let diff = report.baseline_diff.as_ref().expect("baselineDiff present");
        assert_eq!(diff.vertex_delta, 39409i64 - 48384i64);
        assert_eq!(diff.material_delta, 22i64 - 25i64);
        assert_eq!(diff.morph_delta, 115i64 - 116i64);
        let compat = report.motion_compat.as_ref().expect("motionCompat present");
        assert!(!compat.not_applicable);
        assert!(!compat.physics_verified);
        assert_eq!(compat.total_vmd_unique_bones, 31);
        assert_eq!(compat.total_vmd_unique_morphs, 5);

        // 2. CLI `mmd-analyzer verify-assembly` end-to-end
        let exe = env!("CARGO_BIN_EXE_mmd-analyzer");
        let out = Command::new(exe)
            .args([
                "verify-assembly",
                "--pmx",
                body_pmx.to_str().unwrap(),
                "--baseline",
                full_pmx.to_str().unwrap(),
                "--vmd",
                step_vmd.to_str().unwrap(),
            ])
            .output()
            .expect("run mmd-analyzer verify-assembly");
        assert!(out.status.success(), "stdout: {}", String::from_utf8_lossy(&out.stdout));
        let json: serde_json::Value =
            serde_json::from_slice(&out.stdout).expect("verify-assembly stdout must be JSON");
        assert_eq!(json["ok"].as_bool(), Some(true));
        assert_eq!(json["status"].as_str(), Some("ok"));
        assert_eq!(json["physicsVerified"].as_bool(), Some(false));
        assert_eq!(json["missingTextures"].as_array().unwrap().len(), 0);
        assert_eq!(json["pmxSummary"]["vertexCount"].as_u64(), Some(39409));
        assert_eq!(json["baselineDiff"]["vertexDelta"].as_i64(), Some(-8975));
        assert_eq!(json["motionCompat"]["totalVmdUniqueBones"].as_u64(), Some(31));

        // 3. Isolated copy without textures -> missingTextures reported; --strict-textures fails cleanly
        let tmp_dir = tempfile::tempdir().unwrap();
        let orphan_pmx = tmp_dir.path().join("Anchorage_Body_v1.pmx");
        fs::copy(body_pmx, &orphan_pmx).unwrap();
        let strict_out = Command::new(exe)
            .args([
                "verify-assembly",
                "--pmx",
                orphan_pmx.to_str().unwrap(),
                "--strict-textures",
            ])
            .output()
            .expect("run mmd-analyzer verify-assembly --strict-textures");
        assert!(!strict_out.status.success());
        let strict_json: serde_json::Value =
            serde_json::from_slice(&strict_out.stdout).expect("strict json");
        assert_eq!(strict_json["ok"].as_bool(), Some(false));
        assert_eq!(strict_json["status"].as_str(), Some("failed"));
        assert_eq!(strict_json["missingTextures"].as_array().unwrap().len(), 21);

        // 4. Corrupt PMX -> ok: false, status: "error", zero crash
        let corrupt_pmx = tmp_dir.path().join("corrupt.pmx");
        fs::write(&corrupt_pmx, b"PMX \x00\x00\x00\x40\x08\x00\x00\x02\x02\x02\x02\x02\x02BAD").unwrap();
        let corrupt_out = Command::new(exe)
            .args(["verify-assembly", "--pmx", corrupt_pmx.to_str().unwrap()])
            .output()
            .expect("run mmd-analyzer verify-assembly on corrupt pmx");
        assert!(!corrupt_out.status.success());
        let corrupt_json: serde_json::Value =
            serde_json::from_slice(&corrupt_out.stdout).expect("corrupt verify-assembly json");
        assert_eq!(corrupt_json["ok"].as_bool(), Some(false));
        assert_eq!(corrupt_json["status"].as_str(), Some("error"));
        assert_eq!(corrupt_json["physicsVerified"].as_bool(), Some(false));
    }
}
