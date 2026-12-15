"""Optional read-only MMD cross-check adapter (`mmd-analyzer.exe` / optional `libmmd` wheel).

Strictly optional — NEVER required for CLI, MCP server, thumbnail pipeline, or ARM64 NAS
Docker startup. When available on Windows, runs C++ `libMMD` analysis inside a crash-isolated
child subprocess so malformed/corrupt PMX/VMD/PMD/VPD files can never crash the caller.
"""

from __future__ import annotations

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence

from .blake3_verify import blake3_hex_file

SCHEMA_VERSION = 1

COMMON_PMX_FIELDS = (
    "vertexCount",
    "faceCount",
    "materialCount",
    "boneCount",
    "morphCount",
    "rigidBodyCount",
    "jointCount",
    "textureCount",
)

COMMON_VMD_FIELDS = (
    "frameMin",
    "frameMax",
    "boneKeyframeCount",
    "morphKeyframeCount",
    "cameraKeyframeCount",
    "lightKeyframeCount",
    "shadowKeyframeCount",
    "ikKeyframeCount",
)


def _windows_creation_flags() -> int:
    if os.name == "nt":
        return getattr(subprocess, "CREATE_NO_WINDOW", 0)
    return 0


def _file_sha256(path: str | os.PathLike[str]) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def find_mmd_analyzer_exe(explicit_path: Optional[str | os.PathLike[str]] = None) -> Optional[str]:
    """Locate the crash-isolated Rust FFI `mmd-analyzer` binary if built/installed."""
    if explicit_path:
        p = Path(explicit_path)
        if p.is_file():
            return str(p.resolve())

    for env_key in ("MODEL_VAULT_MMD_ANALYZER_PATH", "MODEL_VAULT_MMD_ANALYZER"):
        env_val = os.environ.get(env_key, "").strip()
        if env_val and Path(env_val).is_file():
            return str(Path(env_val).resolve())

    exe_name = "mmd-analyzer.exe" if os.name == "nt" else "mmd-analyzer"
    which = shutil.which(exe_name) or shutil.which("mmd-analyzer")
    if which and Path(which).is_file():
        return str(Path(which).resolve())

    # Check repo build outputs relative to python/model_vault_worker/
    repo_root = Path(__file__).resolve().parents[2]
    candidates = [
        repo_root / "target" / "release" / exe_name,
        repo_root / "target" / "debug" / exe_name,
        repo_root / "crates" / "libmmd-bridge" / "target" / "release" / exe_name,
        repo_root / "crates" / "libmmd-bridge" / "target" / "debug" / exe_name,
    ]
    for cand in candidates:
        if cand.is_file():
            return str(cand.resolve())

    return None


def _find_libmmd_python() -> Optional[str]:
    """Return configured dedicated Python executable for optional `libmmd` wheel, if any."""
    env_py = os.environ.get("MODEL_VAULT_LIBMMD_PYTHON", "").strip()
    if env_py and Path(env_py).is_file():
        return str(Path(env_py).resolve())
    return None


def _run_json_subprocess(
    cmd: Sequence[str],
    timeout: float = 60.0,
) -> Dict[str, Any]:
    try:
        proc = subprocess.run(
            list(cmd),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_windows_creation_flags(),
        )
    except subprocess.TimeoutExpired:
        return {
            "status": "error",
            "errorCode": "ANALYZER_TIMEOUT",
            "message": f"MMD analyzer timed out after {timeout:.0f}s",
        }
    except OSError as exc:
        return {
            "status": "error",
            "errorCode": "ANALYZER_LAUNCH_FAILED",
            "message": f"Failed to launch MMD analyzer: {exc}",
        }

    stdout = (proc.stdout or "").strip()
    stderr = (proc.stderr or "").strip()

    if stdout:
        # Parse last JSON object line in case native lib emitted startup messages
        for candidate in (stdout, *reversed(stdout.splitlines())):
            s = candidate.strip()
            if s.startswith("{") and s.endswith("}"):
                try:
                    parsed = json.loads(s)
                    if isinstance(parsed, dict):
                        return parsed
                except json.JSONDecodeError:
                    continue

    return {
        "status": "error",
        "errorCode": "ANALYZER_CRASHED" if proc.returncode != 0 else "INVALID_OUTPUT",
        "message": stderr or f"MMD analyzer exited with code {proc.returncode}",
        "exitCode": proc.returncode,
    }


def _probe_python_libmmd(python_exe: str, timeout: float = 15.0) -> Optional[Dict[str, Any]]:
    probe_code = (
        "import hashlib, importlib.metadata, json, os, platform, sys;"
        "import libmmd;"
        "mod_file = getattr(libmmd, '__file__', '') or '';"
        "h = hashlib.sha256(open(mod_file, 'rb').read()).hexdigest() if mod_file and os.path.isfile(mod_file) else '';"
        "dist_ver = None;"
        "\ntry:\n dist_ver = importlib.metadata.version('libmmd')\nexcept Exception:\n pass\n"
        "print(json.dumps({"
        "'available': True,"
        "'backend': 'libmmd-python-wheel',"
        "'runtimeVersion': getattr(libmmd, '__version__', None),"
        "'wheelVersion': dist_ver,"
        "'modulePath': mod_file,"
        "'moduleHash': h,"
        "'parserBuildId': f'libmmd-py-{dist_ver or getattr(libmmd, \"__version__\", \"unknown\")}-{h[:12]}',"
        "'schemaVersion': 1,"
        "'arch': platform.machine(),"
        "'pythonAbi': f'cp{sys.version_info.major}{sys.version_info.minor}',"
        "'supportsPmx': hasattr(libmmd, 'PMXFile'),"
        "'supportsVmd': hasattr(libmmd, 'VMDFile'),"
        "'supportsPmd': hasattr(libmmd, 'PMDFile'),"
        "'supportsVpd': hasattr(libmmd, 'VPDFile')"
        "}, ensure_ascii=False))"
    )
    res = _run_json_subprocess([python_exe, "-c", probe_code], timeout=timeout)
    if res.get("available"):
        return res
    return None


def probe_capabilities(
    analyzer_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 15.0,
) -> Dict[str, Any]:
    """Probe available optional MMD native analyzers (Rust `mmd-analyzer` or `libmmd` wheel)."""
    exe = find_mmd_analyzer_exe(analyzer_exe)
    if exe:
        res = _run_json_subprocess([exe, "capabilities"], timeout=timeout)
        if res.get("status") != "error":
            out = dict(res)
            out.setdefault("executable", exe)
            out.setdefault("executableSha256", _file_sha256(exe))
            out.setdefault("schemaVersion", SCHEMA_VERSION)
            return out

    libmmd_py = _find_libmmd_python() or sys.executable
    py_caps = _probe_python_libmmd(libmmd_py, timeout=timeout)
    if py_caps is not None:
        return py_caps

    return {
        "available": False,
        "backend": "unavailable",
        "schemaVersion": SCHEMA_VERSION,
        "arch": platform.machine(),
        "supportsPmx": False,
        "supportsVmd": False,
        "supportsPmd": False,
        "supportsVpd": False,
        "reason": (
            "No native mmd-analyzer binary or optional libmmd wheel found; "
            "pure-Rust scanner-pmx remains active."
        ),
    }


def analyze_mmd_file(
    file_path: str | os.PathLike[str],
    fmt: str = "auto",
    expected_blake3: Optional[str] = None,
    analyzer_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 60.0,
) -> Dict[str, Any]:
    """Run crash-isolated read-only analysis of a PMX/VMD/PMD/VPD file via `mmd-analyzer`."""
    target = Path(file_path)
    if not target.is_file():
        return {
            "status": "error",
            "errorCode": "FILE_NOT_FOUND",
            "message": f"File does not exist: {target}",
        }

    # Verify expected BLAKE3 before launching native code if caller supplied one
    if expected_blake3:
        actual_b3, _method = blake3_hex_file(target)
        if actual_b3 is not None and actual_b3.lower() != expected_blake3.strip().lower():
            return {
                "status": "error",
                "errorCode": "HASH_MISMATCH",
                "message": f"BLAKE3 mismatch: expected {expected_blake3}, got {actual_b3}",
            }

    exe = find_mmd_analyzer_exe(analyzer_exe)
    if not exe:
        return {
            "status": "unavailable",
            "errorCode": "ANALYZER_UNAVAILABLE",
            "message": "mmd-analyzer binary not found (optional on Windows; not required on NAS)",
        }

    cmd: List[str] = [exe, "analyze", "--file", str(target.resolve()), "--format", fmt]
    if expected_blake3:
        cmd.extend(["--expected-blake3", expected_blake3])

    res = _run_json_subprocess(cmd, timeout=timeout)
    res.setdefault("schemaVersion", SCHEMA_VERSION)
    res.setdefault("analyzerPath", exe)
    return res


def check_mmd_file_compatibility(
    pmx_path: str | os.PathLike[str],
    vmd_path: str | os.PathLike[str],
    analyzer_exe: Optional[str | os.PathLike[str]] = None,
    timeout: float = 60.0,
) -> Dict[str, Any]:
    """Run crash-isolated PMX+VMD compatibility check via `mmd-analyzer compat`."""
    pmx_p = Path(pmx_path)
    vmd_p = Path(vmd_path)
    if not pmx_p.is_file():
        return {"status": "error", "errorCode": "FILE_NOT_FOUND", "message": f"PMX not found: {pmx_p}"}
    if not vmd_p.is_file():
        return {"status": "error", "errorCode": "FILE_NOT_FOUND", "message": f"VMD not found: {vmd_p}"}

    exe = find_mmd_analyzer_exe(analyzer_exe)
    if not exe:
        return {
            "status": "unavailable",
            "errorCode": "ANALYZER_UNAVAILABLE",
            "message": "mmd-analyzer binary not found (optional on Windows; use /api/v2/compatibility/preview)",
        }

    cmd = [exe, "compat", "--pmx", str(pmx_p.resolve()), "--vmd", str(vmd_p.resolve())]
    return _run_json_subprocess(cmd, timeout=timeout)


def cross_check_summaries(
    rust_summary: Dict[str, Any],
    libmmd_summary: Dict[str, Any],
    fields: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """Compare common numeric metrics between pure-Rust `scanner-pmx` and C++ `libMMD`.

    Per §6.3: preserves both values and lists every concrete discrepancy rather than
    silently picking one parser over the other.
    """
    if fields is None:
        keys_present = set(rust_summary.keys()) & set(libmmd_summary.keys())
        candidate_fields = [
            f for f in (*COMMON_PMX_FIELDS, *COMMON_VMD_FIELDS) if f in keys_present
        ]
    else:
        candidate_fields = [f for f in fields if f in rust_summary and f in libmmd_summary]

    discrepancies: List[Dict[str, Any]] = []
    for field in candidate_fields:
        rv = rust_summary.get(field)
        lv = libmmd_summary.get(field)
        if rv != lv:
            discrepancies.append({"field": field, "rust": rv, "libmmd": lv})

    return {
        "matched": len(discrepancies) == 0,
        "checkedFields": candidate_fields,
        "discrepancies": discrepancies,
        "rustSummary": rust_summary,
        "libmmdSummary": libmmd_summary,
    }
