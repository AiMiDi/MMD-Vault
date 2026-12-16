use crate::service::ApiError;
use chrono::Utc;
use scanner_pmx::audio::parse_wav_bytes;
use scanner_pmx::media_pairing::{recommend_audio_pairings, VmdMediaCandidate, WavMediaCandidate};
use scanner_pmx::vmd::parse_motion_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use uuid::Uuid;
use vault_core::{
    CommitEntrySource, DependencyRecord, FileRole, MediaTrackRecord, SynthesizedCommitEntry,
    VaultEngine, VersionFile,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInfoResponse {
    pub file_id: String,
    pub commit_id: String,
    pub file_name: String,
    pub blake3_hash: String,
    pub format_tag: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub channels: u16,
    pub sample_count: u64,
    pub duration_us: u64,
    pub waveform_peaks: Vec<f32>,
    pub riff_chunks: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTrackItemDto {
    pub id: String,
    pub track_kind: String, // "motion" | "camera" | "morph" | "light" | "audio" | "dancer"
    pub track_name: String,
    pub target_asset_id: Option<String>,
    pub target_commit_id: Option<String>,
    pub file_id: Option<String>,
    pub rel_path: Option<String>,
    pub blake3_hash: Option<String>,
    #[serde(default)]
    pub offset_us: i64,
    #[serde(default = "default_fps_num")]
    pub fps_num: i64,
    #[serde(default = "default_fps_den")]
    pub fps_den: i64,
    pub in_us: Option<i64>,
    pub out_us: Option<i64>,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default)]
    pub loop_flag: bool,
    pub frame_max: Option<u64>,
    pub keyframe_count: Option<u64>,
    pub is_camera_only: Option<bool>,
    pub is_pose: Option<bool>,
    #[serde(default)]
    pub metadata: Value,
}

fn default_fps_num() -> i64 {
    30
}

fn default_fps_den() -> i64 {
    1
}

fn default_speed() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioPairingCandidateDto {
    pub vmd_file_id: String,
    pub vmd_rel_path: String,
    pub wav_file_id: String,
    pub wav_rel_path: String,
    pub wav_blake3_hash: String,
    pub confidence: f64,
    pub duration_diff_ms: Option<i64>,
    pub reasons: Vec<String>,
    pub same_name_conflict: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTracksResponse {
    pub asset_id: String,
    pub asset_name: String,
    pub commit_id: String,
    pub version_label: String,
    pub tracks: Vec<MediaTrackItemDto>,
    pub audio_infos: Vec<AudioInfoResponse>,
    pub pairings: Vec<AudioPairingCandidateDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAudioPairingsRequest {
    pub commit_id: String,
    #[serde(default)]
    pub extra_audio_commit_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMediaTracksRequest {
    pub base_commit_id: Option<String>,
    pub branch_name: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub tracks: Vec<MediaTrackItemDto>,
    pub audio_commit_id: Option<String>,
    pub audio_file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMediaTracksResponse {
    pub commit_id: String,
    pub version_label: String,
    pub branch_name: String,
    pub reused_audio_blob: bool,
    pub track_count: u64,
}

pub fn is_wav_rel_path(rel_path: &str) -> bool {
    Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("wav"))
        .unwrap_or(false)
}

pub fn is_motion_rel_path(rel_path: &str) -> bool {
    Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("vmd") || s.eq_ignore_ascii_case("vpd"))
        .unwrap_or(false)
}

pub fn get_audio_info_v2(
    engine: &VaultEngine,
    commit_id: &str,
    file_id: &str,
) -> Result<AudioInfoResponse, ApiError> {
    let files = engine.db().list_version_files(commit_id)?;
    let vf = files
        .iter()
        .find(|f| f.id == file_id || f.rel_path == file_id)
        .ok_or_else(|| {
            ApiError::not_found(format!("Audio file '{file_id}' not found in commit {commit_id}"))
        })?;
    analyze_wav_version_file(engine, commit_id, vf)
}

fn analyze_wav_version_file(
    engine: &VaultEngine,
    commit_id: &str,
    vf: &VersionFile,
) -> Result<AudioInfoResponse, ApiError> {
    let bytes = engine.read_blob(&vf.blake3_hash)?;
    let parsed = parse_wav_bytes(&bytes)
        .map_err(|e| ApiError::bad_request(format!("Failed to parse WAV '{}': {e}", vf.rel_path)))?;
    let file_name = Path::new(&vf.rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&vf.rel_path)
        .to_string();

    Ok(AudioInfoResponse {
        file_id: vf.id.clone(),
        commit_id: commit_id.to_string(),
        file_name,
        blake3_hash: vf.blake3_hash.clone(),
        format_tag: format!("{} (0x{:04X})", parsed.format_name, parsed.format_tag),
        sample_rate: parsed.sample_rate,
        bits_per_sample: parsed.bits_per_sample,
        channels: parsed.channels,
        sample_count: parsed.sample_count,
        duration_us: parsed.duration_us,
        waveform_peaks: parsed.waveform_peaks,
        riff_chunks: parsed.riff_chunks.into_iter().map(|c| c.id).collect(),
        warnings: parsed.warnings,
    })
}

fn resolve_asset_and_commit(
    engine: &VaultEngine,
    asset_or_commit_id: &str,
) -> Result<(String, String, String, String), ApiError> {
    // Try direct commit ID first
    if let Ok(ver) = engine.db().get_version(asset_or_commit_id) {
        let (asset_id, _) = engine.db().resolve_asset_ids(&ver.variant_id)?;
        let asset = engine.db().get_asset_record(&asset_id)?;
        return Ok((asset.id, asset.name, ver.id, ver.version_label));
    }

    // Otherwise resolve asset/variant ID -> latest/active commit
    let (asset_id, variant_opt) = engine.db().resolve_asset_ids(asset_or_commit_id)?;
    let asset = engine.db().get_asset_record(&asset_id)?;
    let variant_id = variant_opt.unwrap_or_else(|| asset_id.clone());
    let variant = engine.db().get_variant(&variant_id)?;
    let versions = engine.db().list_versions(&variant_id)?;
    let ver = variant
        .active_version_id
        .as_deref()
        .and_then(|aid| versions.iter().find(|v| v.id == aid))
        .or_else(|| versions.first())
        .ok_or_else(|| {
            ApiError::not_found(format!("Asset '{asset_id}' has no commits yet"))
        })?;
    Ok((asset.id, asset.name, ver.id.clone(), ver.version_label.clone()))
}

pub fn preview_audio_pairings_v2(
    engine: &VaultEngine,
    req: PreviewAudioPairingsRequest,
) -> Result<Vec<AudioPairingCandidateDto>, ApiError> {
    let mut vmd_candidates = Vec::new();
    let mut wav_candidates = Vec::new();
    let mut seen_wav_ids = HashSet::new();

    let commit_files = engine.db().list_version_files(&req.commit_id)?;
    collect_media_candidates_from_files(
        engine,
        &commit_files,
        &mut vmd_candidates,
        &mut wav_candidates,
        &mut seen_wav_ids,
    );

    // Also include explicit extra audio commits or standalone audio/motion assets in vault
    let mut extra_commits: Vec<String> = req.extra_audio_commit_ids;
    if wav_candidates.is_empty() || !vmd_candidates.is_empty() {
        if let Ok(assets) = engine.list_assets() {
            for a in assets {
                if a.kind == "audio" || a.kind == "motion" {
                    if let Some(vid) = a.legacy_variant_id {
                        if let Ok(v) = engine.db().get_variant(&vid) {
                            if let Some(cid) = v.active_version_id {
                                if cid != req.commit_id && !extra_commits.contains(&cid) {
                                    extra_commits.push(cid);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for extra_cid in extra_commits {
        if let Ok(extra_files) = engine.db().list_version_files(&extra_cid) {
            let mut dummy_vmds = Vec::new();
            collect_media_candidates_from_files(
                engine,
                &extra_files,
                &mut dummy_vmds,
                &mut wav_candidates,
                &mut seen_wav_ids,
            );
        }
    }

    let recs = recommend_audio_pairings(&vmd_candidates, &wav_candidates);
    Ok(recs
        .into_iter()
        .map(|r| AudioPairingCandidateDto {
            vmd_file_id: r.vmd_id,
            vmd_rel_path: r.vmd_path,
            wav_file_id: r.wav_id,
            wav_rel_path: r.wav_path,
            wav_blake3_hash: r.wav_blake3_hash,
            confidence: (r.confidence * 1000.0).round() / 1000.0,
            duration_diff_ms: r.duration_diff_us.map(|us| us / 1000),
            reasons: r.reasons,
            same_name_conflict: r.duplicate_wav_name_warning,
        })
        .collect())
}

fn collect_media_candidates_from_files(
    engine: &VaultEngine,
    files: &[VersionFile],
    vmds: &mut Vec<VmdMediaCandidate>,
    wavs: &mut Vec<WavMediaCandidate>,
    seen_wav_ids: &mut HashSet<String>,
) {
    for f in files {
        let dir_path = Path::new(&f.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let file_name = Path::new(&f.rel_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&f.rel_path)
            .to_string();

        if is_motion_rel_path(&f.rel_path) || f.role == FileRole::Vmd {
            if let Ok(bytes) = engine.read_blob(&f.blake3_hash) {
                let ext = Path::new(&f.rel_path)
                    .extension()
                    .and_then(|e| e.to_str());
                if let Ok(parsed) = parse_motion_bytes(&bytes, ext) {
                    vmds.push(VmdMediaCandidate {
                        id: f.id.clone(),
                        rel_path: f.rel_path.clone(),
                        dir_path,
                        file_name,
                        blake3_hash: f.blake3_hash.clone(),
                        frame_max: parsed.frame_max,
                        fps_num: 30,
                        fps_den: 1,
                        is_camera_only: parsed.is_camera_only,
                        is_pose: parsed.is_pose,
                        target_model_name: parsed.target_model_name,
                    });
                }
            }
        } else if is_wav_rel_path(&f.rel_path) && seen_wav_ids.insert(f.id.clone()) {
            if let Ok(bytes) = engine.read_blob(&f.blake3_hash) {
                if let Ok(parsed) = parse_wav_bytes(&bytes) {
                    wavs.push(WavMediaCandidate {
                        id: f.id.clone(),
                        rel_path: f.rel_path.clone(),
                        dir_path,
                        file_name,
                        blake3_hash: f.blake3_hash.clone(),
                        duration_us: parsed.duration_us,
                        sample_rate: parsed.sample_rate,
                        channels: parsed.channels,
                    });
                }
            }
        }
    }
}

pub fn get_media_tracks_v2(
    engine: &VaultEngine,
    asset_or_commit_id: &str,
    analyze_media: bool,
) -> Result<MediaTracksResponse, ApiError> {
    let (asset_id, asset_name, commit_id, version_label) =
        resolve_asset_and_commit(engine, asset_or_commit_id)?;
    let files = engine.db().list_version_files(&commit_id)?;
    let files_by_id: HashMap<&str, &VersionFile> =
        files.iter().map(|f| (f.id.as_str(), f)).collect();

    let mut audio_infos: Vec<AudioInfoResponse> = Vec::new();
    let mut seen_audio = HashSet::new();
    for f in &files {
        if analyze_media && is_wav_rel_path(&f.rel_path) && seen_audio.insert(f.id.clone()) {
            if let Ok(info) = analyze_wav_version_file(engine, &commit_id, f) {
                audio_infos.push(info);
            }
        }
    }

    let persisted = engine.db().list_media_tracks(&commit_id)?;
    let mut tracks: Vec<MediaTrackItemDto> = Vec::new();

    if !persisted.is_empty() {
        for t in persisted {
            let mut rel_path = t
                .metadata
                .get("relPath")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let mut blake3_hash = t
                .metadata
                .get("blake3Hash")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);

            if let Some(ref fid) = t.file_id {
                if let Some(f) = files_by_id.get(fid.as_str()) {
                    rel_path = Some(f.rel_path.clone());
                    blake3_hash = Some(f.blake3_hash.clone());
                } else if let Some(ref target_cid) = t.target_commit_id {
                    if let Ok(ext_files) = engine.db().list_version_files(target_cid) {
                        if let Some(ef) = ext_files.iter().find(|x| x.id == *fid) {
                            rel_path = Some(ef.rel_path.clone());
                            blake3_hash = Some(ef.blake3_hash.clone());
                            if analyze_media && is_wav_rel_path(&ef.rel_path) && seen_audio.insert(ef.id.clone()) {
                                if let Ok(info) = analyze_wav_version_file(engine, target_cid, ef) {
                                    audio_infos.push(info);
                                }
                            }
                        }
                    }
                }
            }

            tracks.push(MediaTrackItemDto {
                id: t.id,
                track_kind: t.track_kind,
                track_name: t.track_name,
                target_asset_id: t.target_asset_id,
                target_commit_id: t.target_commit_id,
                file_id: t.file_id,
                rel_path,
                blake3_hash,
                offset_us: t.offset_us,
                fps_num: t.fps_num,
                fps_den: t.fps_den,
                in_us: Some(t.in_us),
                out_us: t.out_us,
                speed: t.speed,
                loop_flag: t.loop_flag,
                frame_max: t.metadata.get("frameMax").and_then(Value::as_u64),
                keyframe_count: t.metadata.get("keyframeCount").and_then(Value::as_u64),
                is_camera_only: t.metadata.get("isCameraOnly").and_then(Value::as_bool),
                is_pose: t.metadata.get("isPose").and_then(Value::as_bool),
                metadata: t.metadata,
            });
        }
    } else {
        // Synthesize initial read-only track list from commit's VMD/VPD/WAV files
        for f in &files {
            if is_motion_rel_path(&f.rel_path) || f.role == FileRole::Vmd {
                let parsed = if analyze_media {
                    engine.read_blob(&f.blake3_hash).ok().and_then(|b| {
                        let ext = Path::new(&f.rel_path).extension().and_then(|e| e.to_str());
                        parse_motion_bytes(&b, ext).ok()
                    })
                } else {
                    None
                };
                let (track_kind, frame_max, kf_count, is_cam, is_pose) = match parsed {
                    Some(p) => {
                        let kind = if p.is_camera_only {
                            "camera"
                        } else if p.bone_keyframe_count == 0 && p.morph_keyframe_count > 0 {
                            "morph"
                        } else {
                            "motion"
                        };
                        (
                            kind.to_string(),
                            p.frame_max.map(|v| v as u64),
                            Some((p.bone_keyframe_count + p.morph_keyframe_count + p.camera_keyframe_count) as u64),
                            Some(p.is_camera_only),
                            Some(p.is_pose),
                        )
                    }
                    None => ("motion".to_string(), None, None, None, Some(f.rel_path.to_lowercase().ends_with(".vpd"))),
                };
                tracks.push(MediaTrackItemDto {
                    id: format!("auto-{}", f.id),
                    track_kind,
                    track_name: Path::new(&f.rel_path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&f.rel_path)
                        .to_string(),
                    target_asset_id: Some(asset_id.clone()),
                    target_commit_id: Some(commit_id.clone()),
                    file_id: Some(f.id.clone()),
                    rel_path: Some(f.rel_path.clone()),
                    blake3_hash: Some(f.blake3_hash.clone()),
                    offset_us: 0,
                    fps_num: 30,
                    fps_den: 1,
                    in_us: Some(0),
                    out_us: frame_max.map(|fm| (fm as i64) * 1_000_000 / 30),
                    speed: 1.0,
                    loop_flag: false,
                    frame_max,
                    keyframe_count: kf_count,
                    is_camera_only: is_cam,
                    is_pose,
                    metadata: json!({ "relPath": f.rel_path, "blake3Hash": f.blake3_hash }),
                });
            } else if is_wav_rel_path(&f.rel_path) {
                let dur = audio_infos
                    .iter()
                    .find(|a| a.file_id == f.id)
                    .map(|a| a.duration_us as i64);
                tracks.push(MediaTrackItemDto {
                    id: format!("auto-{}", f.id),
                    track_kind: "audio".to_string(),
                    track_name: Path::new(&f.rel_path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&f.rel_path)
                        .to_string(),
                    target_asset_id: Some(asset_id.clone()),
                    target_commit_id: Some(commit_id.clone()),
                    file_id: Some(f.id.clone()),
                    rel_path: Some(f.rel_path.clone()),
                    blake3_hash: Some(f.blake3_hash.clone()),
                    offset_us: 0,
                    fps_num: 30,
                    fps_den: 1,
                    in_us: Some(0),
                    out_us: dur,
                    speed: 1.0,
                    loop_flag: false,
                    frame_max: None,
                    keyframe_count: None,
                    is_camera_only: Some(false),
                    is_pose: Some(false),
                    metadata: json!({ "relPath": f.rel_path, "blake3Hash": f.blake3_hash }),
                });
            }
        }
    }

    let pairings = if analyze_media {
        preview_audio_pairings_v2(
            engine,
            PreviewAudioPairingsRequest {
                commit_id: commit_id.clone(),
                extra_audio_commit_ids: Vec::new(),
            },
        )
        .unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok(MediaTracksResponse {
        asset_id,
        asset_name,
        commit_id,
        version_label,
        tracks,
        audio_infos,
        pairings,
    })
}

pub fn save_media_tracks_v2(
    engine: &VaultEngine,
    asset_or_commit_id: &str,
    req: SaveMediaTracksRequest,
) -> Result<SaveMediaTracksResponse, ApiError> {
    let (asset_id, _asset_name, default_commit_id, _) =
        resolve_asset_and_commit(engine, asset_or_commit_id)?;
    let base_commit_id = req
        .base_commit_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(default_commit_id);
    let base_ver = engine.db().get_version(&base_commit_id)?;
    let base_files = engine.db().list_version_files(&base_commit_id)?;

    let branch_name = req
        .branch_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&base_ver.branch_name);

    // 1. Reuse ALL base commit files zero-copy by CAS hash!
    let mut entries: Vec<SynthesizedCommitEntry> = Vec::with_capacity(base_files.len() + 2);
    let mut existing_paths: HashSet<String> = HashSet::new();
    let mut reused_audio_blob = false;

    for f in &base_files {
        if f.rel_path == "media_tracks.json" {
            continue;
        }
        if is_wav_rel_path(&f.rel_path) {
            reused_audio_blob = true;
        }
        existing_paths.insert(f.rel_path.to_ascii_lowercase());
        entries.push(SynthesizedCommitEntry {
            rel_path: f.rel_path.clone(),
            role: f.role,
            source: CommitEntrySource::ExistingHash {
                blake3_hash: f.blake3_hash.clone(),
                raw_size: f.raw_size,
            },
        });
    }

    // 2. If an external shared WAV audio file was paired (`audioCommitId` + `audioFileId`),
    //    link it ZERO-COPY via `ExistingHash` (0 bytes re-uploaded or re-stored!)
    let mut dependencies: Vec<DependencyRecord> = Vec::new();
    let mut dep_seen: HashSet<(String, String)> = HashSet::new();

    if let (Some(ref acid), Some(ref afid)) = (
        req.audio_commit_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        req.audio_file_id.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        let ext_files = engine.db().list_version_files(acid)?;
        if let Some(af) = ext_files.iter().find(|f| f.id == *afid || f.rel_path == *afid) {
            reused_audio_blob = true;
            if !existing_paths.contains(&af.rel_path.to_ascii_lowercase()) {
                entries.push(SynthesizedCommitEntry {
                    rel_path: af.rel_path.clone(),
                    role: af.role,
                    source: CommitEntrySource::ExistingHash {
                        blake3_hash: af.blake3_hash.clone(),
                        raw_size: af.raw_size,
                    },
                });
            }
            if let Ok(aver) = engine.db().get_version(acid) {
                if let Ok((audio_asset_id, _)) = engine.db().resolve_asset_ids(&aver.variant_id) {
                    if dep_seen.insert((audio_asset_id.clone(), acid.to_string())) {
                        dependencies.push(DependencyRecord {
                            id: Uuid::new_v4().to_string(),
                            owner_commit_id: String::new(), // filled after commit created
                            target_asset_id: audio_asset_id,
                            target_commit_id: acid.to_string(),
                            role: "audio".to_string(),
                            required: true,
                            rel_path_override: Some(af.rel_path.clone()),
                            notes: "Shared WAV audio track (zero-copy CAS reuse)".to_string(),
                        });
                    }
                }
            }
        }
    }

    // Also inspect tracks for any external audio/motion commit references
    for t in &req.tracks {
        if t.track_kind == "audio" {
            reused_audio_blob = true;
        }
        if let (Some(ref taid), Some(ref tcid)) = (
            t.target_asset_id.as_deref().filter(|s| !s.is_empty()),
            t.target_commit_id.as_deref().filter(|s| !s.is_empty()),
        ) {
            if *tcid != base_commit_id && dep_seen.insert((taid.to_string(), tcid.to_string())) {
                if engine.db().get_version(tcid).is_ok() {
                    dependencies.push(DependencyRecord {
                        id: Uuid::new_v4().to_string(),
                        owner_commit_id: String::new(),
                        target_asset_id: taid.to_string(),
                        target_commit_id: tcid.to_string(),
                        role: t.track_kind.clone(),
                        required: true,
                        rel_path_override: t.rel_path.clone(),
                        notes: format!("Media track '{}'", t.track_name),
                    });
                }
            }
        }
    }

    // 3. Serialize deterministic `media_tracks.json` with integer microsecond offsets!
    let tracks_manifest = serde_json::to_vec_pretty(&json!({
        "schemaVersion": 1,
        "baseCommitId": base_commit_id,
        "tracks": req.tracks,
        "savedAt": Utc::now().to_rfc3339(),
    }))
    .map_err(|e| ApiError::internal(e.to_string()))?;

    entries.push(SynthesizedCommitEntry {
        rel_path: "media_tracks.json".to_string(),
        role: FileRole::Other,
        source: CommitEntrySource::RawBytes {
            bytes: tracks_manifest,
        },
    });

    let msg = if req.message.trim().is_empty() {
        format!("保存音画轨道同步方案 ({} 条轨道)", req.tracks.len())
    } else {
        req.message.trim().to_string()
    };

    let commit_res = engine.create_commit_from_entries(
        &asset_id,
        branch_name,
        &[base_commit_id],
        None,
        &msg,
        false,
        Some("media_tracks"),
        entries,
    )?;

    // 4. Persist structured `media_tracks` + `dependencies` rows on the new commit
    let new_commit_id = commit_res.commit.id.clone();
    let track_records: Vec<MediaTrackRecord> = req
        .tracks
        .iter()
        .map(|t| {
            let mut meta = if t.metadata.is_object() {
                t.metadata.clone()
            } else {
                json!({})
            };
            if let Some(obj) = meta.as_object_mut() {
                if let Some(ref rp) = t.rel_path {
                    obj.insert("relPath".to_string(), json!(rp));
                }
                if let Some(ref h) = t.blake3_hash {
                    obj.insert("blake3Hash".to_string(), json!(h));
                }
                if let Some(fm) = t.frame_max {
                    obj.insert("frameMax".to_string(), json!(fm));
                }
                if let Some(kf) = t.keyframe_count {
                    obj.insert("keyframeCount".to_string(), json!(kf));
                }
                if let Some(ic) = t.is_camera_only {
                    obj.insert("isCameraOnly".to_string(), json!(ic));
                }
                if let Some(ip) = t.is_pose {
                    obj.insert("isPose".to_string(), json!(ip));
                }
            }
            MediaTrackRecord {
                id: Uuid::new_v4().to_string(),
                project_commit_id: new_commit_id.clone(),
                track_kind: t.track_kind.clone(),
                track_name: t.track_name.clone(),
                target_asset_id: t.target_asset_id.clone(),
                target_commit_id: t.target_commit_id.clone(),
                file_id: t.file_id.clone(),
                offset_us: t.offset_us,
                fps_num: if t.fps_num > 0 { t.fps_num } else { 30 },
                fps_den: if t.fps_den > 0 { t.fps_den } else { 1 },
                in_us: t.in_us.unwrap_or(0),
                out_us: t.out_us,
                speed: if t.speed > 0.0 { t.speed } else { 1.0 },
                loop_flag: t.loop_flag,
                metadata: meta,
            }
        })
        .collect();

    engine
        .db()
        .replace_media_tracks(&new_commit_id, &track_records)?;

    for d in &mut dependencies {
        d.owner_commit_id = new_commit_id.clone();
    }
    if !dependencies.is_empty() {
        engine
            .db()
            .replace_commit_dependencies(&new_commit_id, &dependencies)?;
    }

    Ok(SaveMediaTracksResponse {
        commit_id: new_commit_id,
        version_label: commit_res.commit.version_label,
        branch_name: branch_name.to_string(),
        reused_audio_blob,
        track_count: track_records.len() as u64,
    })
}
