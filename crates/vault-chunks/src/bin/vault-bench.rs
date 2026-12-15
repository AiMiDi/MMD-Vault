use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use vault_chunks::{
    chunk_bytes, decode_chunk, encode_raw_chunk, ChunkingConfig, EncodedChunk,
};
use walkdir::WalkDir;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CategoryBreakdown {
    file_count: usize,
    unique_files: usize,
    logical_bytes: u64,
    whole_file_unique_bytes: u64,
    whole_file_zstd_bytes: u64,
    chunked_unique_chunks: usize,
    chunked_raw_unique_bytes: u64,
    chunked_stored_bytes: u64,
    savings_vs_logical_pct: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Section43Report {
    sample_root: PathBuf,
    matched_pmx_dirs: usize,
    total_files: usize,
    logical_bytes: u64,
    whole_file_unique_files: usize,
    whole_file_unique_bytes: u64,
    whole_file_zstd_payload_bytes: u64,
    global_unique_chunks: usize,
    global_unique_chunk_raw_bytes: u64,
    compressed_payload_bytes: u64,
    savings_vs_logical_pct: f64,
    zstd_frames_total: usize,
    zstd_frames_unique: usize,
    by_category: BTreeMap<String, CategoryBreakdown>,
    verified_files: usize,
    verification_failures: usize,
    elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CrossCharDatasetReport {
    name: String,
    g3_vmd_enabled: bool,
    total_files: usize,
    logical_bytes: u64,
    per_character_unique_files: BTreeMap<String, usize>,
    per_character_unique_bytes: BTreeMap<String, u64>,
    per_character_unique_sum_bytes: u64,
    global_unique_files: usize,
    global_unique_file_bytes: u64,
    cross_character_extra_savings_bytes: u64,
    global_unique_chunks: usize,
    global_unique_chunk_raw_bytes: u64,
    compressed_payload_bytes: u64,
    savings_vs_logical_pct: f64,
    verified_files: usize,
    verification_failures: usize,
    elapsed_ms: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PairExperimentReport {
    label: String,
    file_a: PathBuf,
    file_b: PathBuf,
    size_a: u64,
    size_b: u64,
    hash_a: String,
    hash_b: String,
    same_file_hash: bool,
    chunks_a: usize,
    chunks_b: usize,
    shared_chunk_count: usize,
    shared_raw_bytes: u64,
    unique_raw_bytes: u64,
    unique_stored_bytes: u64,
    both_reconstructed_exact: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BenchSuiteReport {
    workspace_root: PathBuf,
    section_4_3: Option<Section43Report>,
    section_4_6_textures: Option<CrossCharDatasetReport>,
    section_4_6_vmd_default: Option<CrossCharDatasetReport>,
    section_4_6_vmd_g3: Option<CrossCharDatasetReport>,
    g3_pair_experiments: Vec<PairExperimentReport>,
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut root = PathBuf::from(r"F:\blender");
    let mut suite = "all".to_string();
    let mut json_only = false;
    let mut verify = true;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--root" if i + 1 < args.len() => {
                root = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--suite" if i + 1 < args.len() => {
                suite = args[i + 1].to_lowercase();
                i += 2;
            }
            "--json" => {
                json_only = true;
                i += 1;
            }
            "--no-verify" => {
                verify = false;
                i += 1;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: vault-bench [--root <F:\\blender>] [--suite all|s43|s46] [--json] [--no-verify]"
                );
                return;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let run_s43 = suite == "all" || suite == "s43";
    let run_s46 = suite == "all" || suite == "s46";

    let s43 = if run_s43 {
        Some(run_section_4_3(&root, verify))
    } else {
        None
    };

    let (s46_tex, s46_vmd_def, s46_vmd_g3, pairs) = if run_s46 {
        let tex = run_section_4_6_textures(&root, verify);
        let vmd_def = run_section_4_6_vmd(&root, false, verify);
        let vmd_g3 = run_section_4_6_vmd(&root, true, verify);
        let pairs = run_g3_pair_experiments(&root);
        (Some(tex), Some(vmd_def), Some(vmd_g3), pairs)
    } else {
        (None, None, None, Vec::new())
    };

    let report = BenchSuiteReport {
        workspace_root: root,
        section_4_3: s43,
        section_4_6_textures: s46_tex,
        section_4_6_vmd_default: s46_vmd_def,
        section_4_6_vmd_g3: s46_vmd_g3,
        g3_pair_experiments: pairs,
    };

    if json_only {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        return;
    }

    print_human_report(&report);
}

fn run_section_4_3(root: &Path, verify: bool) -> Section43Report {
    let started = Instant::now();
    let sample_root = root.join("睡衣皮肤版");
    let cfg = ChunkingConfig::default();

    let mut pmx_files: Vec<PathBuf> = Vec::new();
    if sample_root.is_dir() {
        for entry in WalkDir::new(&sample_root)
            .into_iter()
            .filter_entry(|e| {
                if !e.file_type().is_dir() || e.depth() == 0 {
                    return true;
                }
                let name = e.file_name().to_string_lossy();
                if e.depth() == 1 {
                    return name.starts_with("正式版");
                }
                !name.contains("制作记录")
            })
            .flatten()
        {
            if entry.file_type().is_file()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("AC_Sleep_v1.pmx")
            {
                pmx_files.push(entry.into_path());
            }
        }
    }
    pmx_files.sort();

    let mut collected: Vec<(String, PathBuf)> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for pmx in &pmx_files {
        if seen_paths.insert(pmx.to_string_lossy().to_lowercase()) {
            collected.push(("PMX".to_string(), pmx.clone()));
        }
        // PNGs recursively inside PMX's directory
        if let Some(pmx_dir) = pmx.parent() {
            for entry in WalkDir::new(pmx_dir).into_iter().flatten() {
                if entry.file_type().is_file() {
                    let p = entry.path();
                    if p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("png"))
                        .unwrap_or(false)
                    {
                        if seen_paths.insert(p.to_string_lossy().to_lowercase()) {
                            collected.push(("PNG".to_string(), p.to_path_buf()));
                        }
                    }
                }
            }
            // Associated `安克雷奇_*.blend` up to 2 ancestor dirs above PMX dir
            let mut ancestor = Some(pmx_dir);
            for _ in 0..3 {
                if let Some(dir) = ancestor {
                    if let Ok(rd) = fs::read_dir(dir) {
                        for item in rd.flatten() {
                            let p = item.path();
                            if !p.is_file() {
                                continue;
                            }
                            let fname = item.file_name().to_string_lossy().to_string();
                            if fname.starts_with("安克雷奇_")
                                && fname.to_lowercase().ends_with(".blend")
                                && !fname.contains("试播")
                            {
                                if seen_paths.insert(p.to_string_lossy().to_lowercase()) {
                                    collected.push(("BL".to_string(), p));
                                }
                            }
                        }
                    }
                    ancestor = dir.parent();
                }
            }
        }
    }

    collected.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut global_files: HashMap<String, (u64, u64)> = HashMap::new(); // file_hash -> (raw, whole_zstd)
    let mut global_chunks: HashMap<String, (u64, u64)> = HashMap::new(); // chunk_hash -> (raw, stored)
    let mut bl_frames_total = 0usize;
    let mut bl_frames_unique: HashSet<String> = HashSet::new();

    // Per-category accumulators
    #[derive(Default)]
    struct CatAcc {
        file_count: usize,
        logical_bytes: u64,
        unique_files: HashMap<String, (u64, u64)>,
        unique_chunks: HashMap<String, (u64, u64)>,
    }
    let mut cats: BTreeMap<String, CatAcc> = BTreeMap::new();

    let mut total_logical = 0u64;
    let mut verified_files = 0usize;
    let mut verification_failures = 0usize;

    for (cat, path) in &collected {
        let Ok(raw) = fs::read(path) else {
            verification_failures += 1;
            continue;
        };
        let raw_len = raw.len() as u64;
        total_logical += raw_len;

        let res = match chunk_bytes(path, &raw, &cfg) {
            Ok(r) => r,
            Err(_) => {
                verification_failures += 1;
                continue;
            }
        };

        if verify {
            match res.verify_and_reconstruct() {
                Ok(rebuilt) if rebuilt == raw => verified_files += 1,
                _ => verification_failures += 1,
            }
        }

        // Whole-file baseline: PNG stays raw; BL/PMX try Zstd 3 keeping smaller
        let whole_stored = if let Some(&(_, cached)) = global_files.get(&res.file_hash) {
            cached
        } else {
            let try_zstd = cat != "PNG";
            let enc = encode_raw_chunk(res.file_hash.clone(), &raw, try_zstd, cfg.zstd_level)
                .unwrap();
            global_files.insert(res.file_hash.clone(), (raw_len, enc.stored_size));
            enc.stored_size
        };

        let acc = cats.entry(cat.clone()).or_default();
        acc.file_count += 1;
        acc.logical_bytes += raw_len;
        acc.unique_files
            .entry(res.file_hash.clone())
            .or_insert((raw_len, whole_stored));

        if cat == "BL" {
            bl_frames_total += res.refs.len();
            for r in &res.refs {
                bl_frames_unique.insert(r.chunk_hash.clone());
            }
        }

        for chunk in &res.unique_chunks {
            global_chunks
                .entry(chunk.chunk_hash.clone())
                .or_insert((chunk.raw_size, chunk.stored_size));
            acc.unique_chunks
                .entry(chunk.chunk_hash.clone())
                .or_insert((chunk.raw_size, chunk.stored_size));
        }
    }

    let whole_file_unique_bytes: u64 = global_files.values().map(|(r, _)| *r).sum();
    let whole_file_zstd_payload_bytes: u64 = global_files.values().map(|(_, s)| *s).sum();
    let global_unique_chunk_raw_bytes: u64 = global_chunks.values().map(|(r, _)| *r).sum();
    let compressed_payload_bytes: u64 = global_chunks.values().map(|(_, s)| *s).sum();

    let mut by_category = BTreeMap::new();
    for (cat, acc) in cats {
        let wf_raw: u64 = acc.unique_files.values().map(|(r, _)| *r).sum();
        let wf_zst: u64 = acc.unique_files.values().map(|(_, s)| *s).sum();
        let ch_raw: u64 = acc.unique_chunks.values().map(|(r, _)| *r).sum();
        let ch_sto: u64 = acc.unique_chunks.values().map(|(_, s)| *s).sum();
        by_category.insert(
            cat,
            CategoryBreakdown {
                file_count: acc.file_count,
                unique_files: acc.unique_files.len(),
                logical_bytes: acc.logical_bytes,
                whole_file_unique_bytes: wf_raw,
                whole_file_zstd_bytes: wf_zst,
                chunked_unique_chunks: acc.unique_chunks.len(),
                chunked_raw_unique_bytes: ch_raw,
                chunked_stored_bytes: ch_sto,
                savings_vs_logical_pct: pct_savings(acc.logical_bytes, ch_sto),
            },
        );
    }

    Section43Report {
        sample_root,
        matched_pmx_dirs: pmx_files.len(),
        total_files: collected.len(),
        logical_bytes: total_logical,
        whole_file_unique_files: global_files.len(),
        whole_file_unique_bytes,
        whole_file_zstd_payload_bytes,
        global_unique_chunks: global_chunks.len(),
        global_unique_chunk_raw_bytes,
        compressed_payload_bytes,
        savings_vs_logical_pct: pct_savings(total_logical, compressed_payload_bytes),
        zstd_frames_total: bl_frames_total,
        zstd_frames_unique: bl_frames_unique.len(),
        by_category,
        verified_files,
        verification_failures,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn run_section_4_6_textures(root: &Path, verify: bool) -> CrossCharDatasetReport {
    let roots: Vec<(&str, PathBuf)> = vec![
        ("安克雷奇", root.join(r"安克雷奇_正式版1\01_PMX")),
        ("纳西莫夫", root.join("纳西莫夫睡衣_PMX")),
        ("纳西莫夫", root.join("纳西莫夫睡衣_屈膝优化版")),
        ("纳西莫夫", root.join("纳西莫夫睡衣_裙摆加密版")),
        ("纳西莫夫", root.join("纳西莫夫赛车服_PMX")),
    ];
    let exts = [
        "png", "jpg", "jpeg", "sph", "spa", "bmp", "tga", "dds", "webp",
    ];
    let mut items = Vec::new();
    for (char_name, dir) in roots {
        if !dir.is_dir() {
            continue;
        }
        for entry in WalkDir::new(&dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                let p = entry.path();
                if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                    if exts.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
                        items.push((char_name.to_string(), p.to_path_buf()));
                    }
                }
            }
        }
    }
    evaluate_cross_char_dataset("§4.6 Cross-Character PMX Textures", items, false, verify)
}

fn run_section_4_6_vmd(root: &Path, enable_g3: bool, verify: bool) -> CrossCharDatasetReport {
    let prefixes = ["00_安克", "安克", "睡衣", "舟畔", "纳西"];
    let mut items = Vec::new();
    if let Ok(rd) = fs::read_dir(root) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if !prefixes.iter().any(|p| name.starts_with(p)) {
                continue;
            }
            let char_name = if name.starts_with("纳西") {
                "纳西莫夫"
            } else {
                "安克雷奇"
            };
            for entry in WalkDir::new(&dir).into_iter().flatten() {
                if entry.file_type().is_file() {
                    let p = entry.path();
                    if p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("vmd"))
                        .unwrap_or(false)
                    {
                        items.push((char_name.to_string(), p.to_path_buf()));
                    }
                }
            }
        }
    }
    let label = if enable_g3 {
        "§4.6 Workspace VMDs (G3 Format-Aware)"
    } else {
        "§4.6 Workspace VMDs (Default M3)"
    };
    evaluate_cross_char_dataset(label, items, enable_g3, verify)
}

fn evaluate_cross_char_dataset(
    name: &str,
    mut items: Vec<(String, PathBuf)>,
    enable_g3: bool,
    verify: bool,
) -> CrossCharDatasetReport {
    let started = Instant::now();
    items.sort();

    let mut cfg = ChunkingConfig::default();
    cfg.enable_g3_vmd_splitter = enable_g3;
    if enable_g3 {
        cfg.g3_vmd_min_size = 0;
    }

    let mut logical_bytes = 0u64;
    let mut per_char_files: BTreeMap<String, HashMap<String, u64>> = BTreeMap::new();
    let mut global_files: HashMap<String, u64> = HashMap::new();
    let mut global_chunks: HashMap<String, (u64, u64)> = HashMap::new();
    let mut verified_files = 0usize;
    let mut verification_failures = 0usize;

    for (char_name, path) in &items {
        let Ok(raw) = fs::read(path) else {
            verification_failures += 1;
            continue;
        };
        let raw_len = raw.len() as u64;
        logical_bytes += raw_len;

        let res = match chunk_bytes(path, &raw, &cfg) {
            Ok(r) => r,
            Err(_) => {
                verification_failures += 1;
                continue;
            }
        };

        if verify {
            match res.verify_and_reconstruct() {
                Ok(rebuilt) if rebuilt == raw => verified_files += 1,
                _ => verification_failures += 1,
            }
        }

        per_char_files
            .entry(char_name.clone())
            .or_default()
            .entry(res.file_hash.clone())
            .or_insert(raw_len);
        global_files.entry(res.file_hash.clone()).or_insert(raw_len);

        for c in &res.unique_chunks {
            global_chunks
                .entry(c.chunk_hash.clone())
                .or_insert((c.raw_size, c.stored_size));
        }
    }

    let mut per_character_unique_files = BTreeMap::new();
    let mut per_character_unique_bytes = BTreeMap::new();
    let mut per_char_sum = 0u64;
    for (c, map) in per_char_files {
        let sum: u64 = map.values().sum();
        per_char_sum += sum;
        per_character_unique_files.insert(c.clone(), map.len());
        per_character_unique_bytes.insert(c, sum);
    }

    let global_unique_file_bytes: u64 = global_files.values().sum();
    let cross_extra = per_char_sum.saturating_sub(global_unique_file_bytes);
    let global_unique_chunk_raw_bytes: u64 = global_chunks.values().map(|(r, _)| *r).sum();
    let compressed_payload_bytes: u64 = global_chunks.values().map(|(_, s)| *s).sum();

    CrossCharDatasetReport {
        name: name.to_string(),
        g3_vmd_enabled: enable_g3,
        total_files: items.len(),
        logical_bytes,
        per_character_unique_files,
        per_character_unique_bytes,
        per_character_unique_sum_bytes: per_char_sum,
        global_unique_files: global_files.len(),
        global_unique_file_bytes,
        cross_character_extra_savings_bytes: cross_extra,
        global_unique_chunks: global_chunks.len(),
        global_unique_chunk_raw_bytes,
        compressed_payload_bytes,
        savings_vs_logical_pct: pct_savings(logical_bytes, compressed_payload_bytes),
        verified_files,
        verification_failures,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

fn run_g3_pair_experiments(root: &Path) -> Vec<PairExperimentReport> {
    let pairs = [
        (
            "Hair_Test.vmd (Sleepwear vs Racing — G3 shared body)",
            root.join(r"纳西莫夫睡衣_PMX\演示\Hair_Test.vmd"),
            root.join(r"纳西莫夫赛车服_PMX\演示\Hair_Test.vmd"),
        ),
        (
            "Toon_Camera.vmd (Sleepwear vs Racing — G3 counterexample)",
            root.join(r"纳西莫夫睡衣_PMX\演示\Toon_Camera.vmd"),
            root.join(r"纳西莫夫赛车服_PMX\演示\Toon_Camera.vmd"),
        ),
    ];

    let mut cfg = ChunkingConfig::default();
    cfg.enable_g3_vmd_splitter = true;
    cfg.g3_vmd_min_size = 0;

    let mut out = Vec::new();
    for (label, a, b) in pairs {
        if !a.is_file() || !b.is_file() {
            continue;
        }
        let Ok(raw_a) = fs::read(&a) else { continue };
        let Ok(raw_b) = fs::read(&b) else { continue };
        let Ok(res_a) = chunk_bytes(&a, &raw_a, &cfg) else { continue };
        let Ok(res_b) = chunk_bytes(&b, &raw_b, &cfg) else { continue };

        let mut pool: HashMap<String, EncodedChunk> = HashMap::new();
        for c in res_a.unique_chunks.iter().chain(res_b.unique_chunks.iter()) {
            pool.entry(c.chunk_hash.clone()).or_insert_with(|| c.clone());
        }

        let set_a: HashSet<&str> = res_a.refs.iter().map(|r| r.chunk_hash.as_str()).collect();
        let set_b: HashSet<&str> = res_b.refs.iter().map(|r| r.chunk_hash.as_str()).collect();
        let mut shared_count = 0usize;
        let mut shared_raw = 0u64;
        for h in set_a.intersection(&set_b) {
            shared_count += 1;
            if let Some(c) = pool.get(*h) {
                shared_raw += c.raw_size;
            }
        }

        let unique_raw: u64 = pool.values().map(|c| c.raw_size).sum();
        let unique_stored: u64 = pool.values().map(|c| c.stored_size).sum();

        let ok_a = res_a
            .verify_and_reconstruct()
            .map(|r| r == raw_a)
            .unwrap_or(false)
            && res_a
                .unique_chunks
                .iter()
                .all(|c| decode_chunk(c).is_ok());
        let ok_b = res_b
            .verify_and_reconstruct()
            .map(|r| r == raw_b)
            .unwrap_or(false);

        out.push(PairExperimentReport {
            label: label.to_string(),
            file_a: a,
            file_b: b,
            size_a: res_a.raw_size,
            size_b: res_b.raw_size,
            hash_a: res_a.file_hash.clone(),
            hash_b: res_b.file_hash.clone(),
            same_file_hash: res_a.file_hash == res_b.file_hash,
            chunks_a: res_a.refs.len(),
            chunks_b: res_b.refs.len(),
            shared_chunk_count: shared_count,
            shared_raw_bytes: shared_raw,
            unique_raw_bytes: unique_raw,
            unique_stored_bytes: unique_stored,
            both_reconstructed_exact: ok_a && ok_b,
        });
    }
    out
}

fn pct_savings(logical: u64, stored: u64) -> f64 {
    if logical == 0 {
        return 0.0;
    }
    let ratio = 1.0 - (stored as f64 / logical as f64);
    (ratio * 1000.0).round() / 10.0
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn print_human_report(report: &BenchSuiteReport) {
    println!("=== Model Vault M3 / M3G Reproducible Benchmark ===");
    println!("Workspace root: {}", report.workspace_root.display());

    if let Some(s43) = &report.section_4_3 {
        println!("\n[§4.3 Long-Shirt Sample ({} PMX dirs, {} files)]", s43.matched_pmx_dirs, s43.total_files);
        println!(
            "  Logical: {:.2} MiB | Whole-file+Zstd3: {:.2} MiB | M3 Chunked+Zstd3: {:.2} MiB ({:.1}% saved)",
            mib(s43.logical_bytes),
            mib(s43.whole_file_zstd_payload_bytes),
            mib(s43.compressed_payload_bytes),
            s43.savings_vs_logical_pct
        );
        println!(
            "  Unique files: {} | Unique chunks: {} (raw {:.2} MiB) | BL Zstd frames: {} total -> {} unique",
            s43.whole_file_unique_files,
            s43.global_unique_chunks,
            mib(s43.global_unique_chunk_raw_bytes),
            s43.zstd_frames_total,
            s43.zstd_frames_unique
        );
        for (k, v) in &s43.by_category {
            println!(
                "    - {k:3}: {} files ({} unique) | logical {:.2} MiB -> chunked stored {:.2} MiB ({:.1}% saved, {} chunks)",
                v.file_count,
                v.unique_files,
                mib(v.logical_bytes),
                mib(v.chunked_stored_bytes),
                v.savings_vs_logical_pct,
                v.chunked_unique_chunks
            );
        }
        println!(
            "  Reconstruction verified: {}/{} (failures={}) | Elapsed: {} ms",
            s43.verified_files, s43.total_files, s43.verification_failures, s43.elapsed_ms
        );
    }

    for ds in [
        &report.section_4_6_textures,
        &report.section_4_6_vmd_default,
        &report.section_4_6_vmd_g3,
    ]
    .into_iter()
    .flatten()
    {
        println!("\n[{} ({} files)]", ds.name, ds.total_files);
        println!(
            "  Logical: {:.2} MiB | Per-char unique sum: {:.2} MiB | Global unique files ({}): {:.2} MiB | Cross-char extra savings: {} B ({:.2} KiB)",
            mib(ds.logical_bytes),
            mib(ds.per_character_unique_sum_bytes),
            ds.global_unique_files,
            mib(ds.global_unique_file_bytes),
            ds.cross_character_extra_savings_bytes,
            ds.cross_character_extra_savings_bytes as f64 / 1024.0
        );
        println!(
            "  Global unique chunks: {} (raw {:.2} MiB) | Compressed payload: {:.2} MiB ({:.1}% saved) | Verified: {}/{} | Elapsed: {} ms",
            ds.global_unique_chunks,
            mib(ds.global_unique_chunk_raw_bytes),
            mib(ds.compressed_payload_bytes),
            ds.savings_vs_logical_pct,
            ds.verified_files,
            ds.total_files,
            ds.elapsed_ms
        );
    }

    if !report.g3_pair_experiments.is_empty() {
        println!("\n[G3 VMD Format-Aware Pair Experiments]");
        for p in &report.g3_pair_experiments {
            println!(
                "  - {}: size={} / {} B | chunks={}/{} | shared={} chunks ({} B) | unique_raw={} B -> stored={} B | exact_reconstruct={}",
                p.label,
                p.size_a,
                p.size_b,
                p.chunks_a,
                p.chunks_b,
                p.shared_chunk_count,
                p.shared_raw_bytes,
                p.unique_raw_bytes,
                p.unique_stored_bytes,
                p.both_reconstructed_exact
            );
        }
    }
}
