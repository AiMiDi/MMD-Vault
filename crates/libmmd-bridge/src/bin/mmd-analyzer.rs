use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use chrono::Utc;
use libmmd_bridge::{
    analyze_bytes, analyze_pmx_bytes, analyze_vmd_bytes, blake3_hex, capabilities,
    check_motion_compatibility, verify_blake3, verify_pmx_assembly, BridgeError,
    CompatibilityReport, MmdFormat,
};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorEnvelope {
    status: &'static str,
    error_code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_hash: Option<String>,
    parser_build_id: String,
    backend: String,
    schema_version: u32,
    generated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompatEnvelope {
    status: &'static str,
    pmx_file_hash: String,
    vmd_file_hash: String,
    parser_build_id: String,
    backend: String,
    schema_version: u32,
    generated_at: String,
    warnings: Vec<String>,
    report: CompatibilityReport,
}

fn print_json<T: Serialize>(val: &T) {
    match serde_json::to_string_pretty(val) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            println!(
                r#"{{"status":"error","errorCode":"SERIALIZE_ERROR","message":{}}}"#,
                serde_json::to_string(&e.to_string()).unwrap_or_else(|_| "\"unknown\"".to_string())
            );
        }
    }
}

fn emit_error(code: &str, message: impl Into<String>, file_hash: Option<String>) -> ExitCode {
    let caps = capabilities();
    print_json(&ErrorEnvelope {
        status: "error",
        error_code: code.to_string(),
        message: message.into(),
        file_hash,
        parser_build_id: caps.parser_build_id,
        backend: caps.backend,
        schema_version: caps.schema_version,
        generated_at: Utc::now().to_rfc3339(),
    });
    ExitCode::from(2)
}

fn emit_bridge_error(err: &BridgeError, file_hash: Option<String>) -> ExitCode {
    emit_error(err.error_code(), err.to_string(), file_hash)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return emit_error(
            "INVALID_ARGS",
            "Usage: mmd-analyzer <capabilities | analyze --file <path> [--format pmx|vmd|pmd|vpd|auto] [--expected-blake3 <hash>] | compat --pmx <pmx_path> --vmd <vmd_path> | verify-assembly --pmx <generated.pmx> [--baseline <orig.pmx>] [--vmd <test.vmd>] [--strict-textures]>",
            None,
        );
    }

    match args[0].as_str() {
        "capabilities" => {
            print_json(&capabilities());
            ExitCode::SUCCESS
        }
        "analyze" => run_analyze(&args[1..]),
        "compat" => run_compat(&args[1..]),
        "verify-assembly" => run_verify_assembly(&args[1..]),
        other => emit_error(
            "INVALID_ARGS",
            format!("Unknown subcommand '{other}'. Expected: capabilities, analyze, compat, verify-assembly"),
            None,
        ),
    }
}

fn run_analyze(args: &[String]) -> ExitCode {
    let mut file_path: Option<PathBuf> = None;
    let mut format_str: Option<String> = None;
    let mut expected_blake3: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--file" | "-f" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--file requires a path argument", None);
                }
                file_path = Some(PathBuf::from(&args[i]));
            }
            "--format" => {
                i += 1;
                if i >= args.len() {
                    return emit_error(
                        "INVALID_ARGS",
                        "--format requires pmx|vmd|pmd|vpd|auto",
                        None,
                    );
                }
                format_str = Some(args[i].clone());
            }
            "--expected-blake3" => {
                i += 1;
                if i >= args.len() {
                    return emit_error(
                        "INVALID_ARGS",
                        "--expected-blake3 requires a hex hash",
                        None,
                    );
                }
                expected_blake3 = Some(args[i].clone());
            }
            unknown => {
                return emit_error(
                    "INVALID_ARGS",
                    format!("Unknown analyze flag: '{unknown}'"),
                    None,
                );
            }
        }
        i += 1;
    }

    let Some(path) = file_path else {
        return emit_error(
            "INVALID_ARGS",
            "analyze requires --file <path>",
            None,
        );
    };

    let format_hint = match format_str.as_deref() {
        None | Some("auto") | Some("AUTO") => None,
        Some(s) => match MmdFormat::from_name(s) {
            Some(fmt) => Some(fmt),
            None => {
                return emit_error(
                    "UNSUPPORTED_FORMAT",
                    format!("Unsupported --format '{s}'. Expected pmx|vmd|pmd|vpd|auto"),
                    None,
                );
            }
        },
    };

    let data = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => return emit_error("IO_ERROR", format!("Failed to read '{}': {e}", path.display()), None),
    };
    let actual_hash = blake3_hex(&data);

    match analyze_bytes(&data, format_hint, Some(&path), expected_blake3.as_deref()) {
        Ok(output) => {
            print_json(&output);
            ExitCode::SUCCESS
        }
        Err(e) => emit_bridge_error(&e, Some(actual_hash)),
    }
}

fn run_compat(args: &[String]) -> ExitCode {
    let mut pmx_path: Option<PathBuf> = None;
    let mut vmd_path: Option<PathBuf> = None;
    let mut expected_pmx_hash: Option<String> = None;
    let mut expected_vmd_hash: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pmx" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--pmx requires a path", None);
                }
                pmx_path = Some(PathBuf::from(&args[i]));
            }
            "--vmd" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--vmd requires a path", None);
                }
                vmd_path = Some(PathBuf::from(&args[i]));
            }
            "--expected-pmx-blake3" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--expected-pmx-blake3 requires a hash", None);
                }
                expected_pmx_hash = Some(args[i].clone());
            }
            "--expected-vmd-blake3" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--expected-vmd-blake3 requires a hash", None);
                }
                expected_vmd_hash = Some(args[i].clone());
            }
            unknown => {
                return emit_error(
                    "INVALID_ARGS",
                    format!("Unknown compat flag: '{unknown}'"),
                    None,
                );
            }
        }
        i += 1;
    }

    let (Some(pmx_path), Some(vmd_path)) = (pmx_path, vmd_path) else {
        return emit_error(
            "INVALID_ARGS",
            "compat requires --pmx <pmx_path> and --vmd <vmd_path>",
            None,
        );
    };

    let pmx_bytes = match fs::read(&pmx_path) {
        Ok(b) => b,
        Err(e) => {
            return emit_error(
                "IO_ERROR",
                format!("Failed to read PMX '{}': {e}", pmx_path.display()),
                None,
            );
        }
    };
    let vmd_bytes = match fs::read(&vmd_path) {
        Ok(b) => b,
        Err(e) => {
            return emit_error(
                "IO_ERROR",
                format!("Failed to read VMD '{}': {e}", vmd_path.display()),
                None,
            );
        }
    };

    let pmx_hash = blake3_hex(&pmx_bytes);
    if let Err(e) = verify_blake3(&pmx_hash, expected_pmx_hash.as_deref()) {
        return emit_bridge_error(&e, Some(pmx_hash));
    }
    let vmd_hash = blake3_hex(&vmd_bytes);
    if let Err(e) = verify_blake3(&vmd_hash, expected_vmd_hash.as_deref()) {
        return emit_bridge_error(&e, Some(vmd_hash));
    }

    let (pmx, mut warnings) = match analyze_pmx_bytes(&pmx_bytes) {
        Ok(r) => r,
        Err(e) => return emit_bridge_error(&e, Some(pmx_hash)),
    };
    let (vmd, vmd_warnings) = match analyze_vmd_bytes(&vmd_bytes) {
        Ok(r) => r,
        Err(e) => return emit_bridge_error(&e, Some(vmd_hash)),
    };
    warnings.extend(vmd_warnings);

    let report = check_motion_compatibility(&pmx, &vmd);
    let caps = capabilities();
    print_json(&CompatEnvelope {
        status: "ok",
        pmx_file_hash: pmx_hash,
        vmd_file_hash: vmd_hash,
        parser_build_id: caps.parser_build_id,
        backend: caps.backend,
        schema_version: caps.schema_version,
        generated_at: Utc::now().to_rfc3339(),
        warnings,
        report,
    });
    ExitCode::SUCCESS
}

fn run_verify_assembly(args: &[String]) -> ExitCode {
    let mut pmx_path: Option<PathBuf> = None;
    let mut baseline_path: Option<PathBuf> = None;
    let mut vmd_path: Option<PathBuf> = None;
    let mut strict_textures = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pmx" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--pmx requires a path", None);
                }
                pmx_path = Some(PathBuf::from(&args[i]));
            }
            "--baseline" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--baseline requires a path", None);
                }
                baseline_path = Some(PathBuf::from(&args[i]));
            }
            "--vmd" => {
                i += 1;
                if i >= args.len() {
                    return emit_error("INVALID_ARGS", "--vmd requires a path", None);
                }
                vmd_path = Some(PathBuf::from(&args[i]));
            }
            "--strict-textures" => {
                strict_textures = true;
            }
            unknown => {
                return emit_error(
                    "INVALID_ARGS",
                    format!("Unknown verify-assembly flag: '{unknown}'"),
                    None,
                );
            }
        }
        i += 1;
    }

    let Some(pmx_path) = pmx_path else {
        return emit_error(
            "INVALID_ARGS",
            "verify-assembly requires --pmx <generated.pmx>",
            None,
        );
    };

    let mut report = verify_pmx_assembly(
        &pmx_path,
        baseline_path.as_deref(),
        vmd_path.as_deref(),
    );

    if strict_textures && !report.missing_textures.is_empty() {
        report.errors.push(format!(
            "Strict texture check failed: {} missing texture(s): {:?}",
            report.missing_textures.len(),
            report.missing_textures
        ));
        report.ok = false;
        report.status = "failed".to_string();
    }

    let ok = report.ok;
    print_json(&report);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}
