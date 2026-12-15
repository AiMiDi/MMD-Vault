"""Unit tests for the optional crash-isolated `mmd_analyzer_client.py` adapter."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path
from unittest import mock

import pytest

from model_vault_worker.blake3_verify import blake3_hex_bytes
from model_vault_worker.mmd_analyzer_client import (
    analyze_mmd_file,
    check_mmd_file_compatibility,
    cross_check_summaries,
    find_mmd_analyzer_exe,
    probe_capabilities,
)

REAL_PMX_MOON = Path(r"F:\blender\安克雷奇_正式版1\01_PMX\08_Moon_33\Anchorage_Moon_33_v1.pmx")
REAL_VMD_STEP = Path(r"F:\blender\安克雷奇_正式版1\01_PMX\08_Moon_33\check\StepTest.vmd")


def test_probe_capabilities_graceful_when_unavailable(monkeypatch):
    monkeypatch.setattr("model_vault_worker.mmd_analyzer_client.find_mmd_analyzer_exe", lambda _=None: None)
    monkeypatch.setattr("model_vault_worker.mmd_analyzer_client._probe_python_libmmd", lambda *a, **kw: None)

    caps = probe_capabilities()
    assert caps["available"] is False
    assert caps["backend"] == "unavailable"
    assert caps["schemaVersion"] == 1


def test_probe_capabilities_invokes_mmd_analyzer_exe(tmp_path: Path):
    fake_exe = tmp_path / "mmd-analyzer.exe"
    fake_exe.write_bytes(b"MZ-fake-analyzer")

    fake_proc = subprocess.CompletedProcess(
        args=[str(fake_exe), "capabilities"],
        returncode=0,
        stdout=json.dumps(
            {
                "available": True,
                "backend": "libmmd-cpp",
                "parserBuildId": "libmmd-cpp-0.3.0",
                "schemaVersion": 1,
                "arch": "x86_64",
                "supportsPmx": True,
                "supportsVmd": True,
                "supportsPmd": True,
                "supportsVpd": True,
            }
        ),
        stderr="",
    )
    with mock.patch("model_vault_worker.mmd_analyzer_client.subprocess.run", return_value=fake_proc):
        caps = probe_capabilities(analyzer_exe=fake_exe)

    assert caps["available"] is True
    assert caps["backend"] == "libmmd-cpp"
    assert caps["supportsPmx"] is True
    assert caps["supportsVmd"] is True
    assert len(caps["executableSha256"]) == 64


def test_analyze_mmd_file_verifies_hash_and_handles_crash(tmp_path: Path):
    sample = tmp_path / "test.pmx"
    payload = b"PMX \x00\x00\x00@"
    sample.write_bytes(payload)
    good_b3 = blake3_hex_bytes(payload)

    # Wrong expected hash is rejected BEFORE launching native binary
    bad = analyze_mmd_file(sample, expected_blake3="0" * 64)
    assert bad["status"] == "error"
    assert bad["errorCode"] == "HASH_MISMATCH"

    # Simulated native child crash is isolated cleanly
    fake_exe = tmp_path / "mmd-analyzer.exe"
    fake_exe.write_bytes(b"MZ")
    crash_proc = subprocess.CompletedProcess(
        args=[str(fake_exe)],
        returncode=-1073741819,  # Windows STATUS_ACCESS_VIOLATION
        stdout="",
        stderr="access violation",
    )
    with mock.patch("model_vault_worker.mmd_analyzer_client.subprocess.run", return_value=crash_proc):
        res = analyze_mmd_file(sample, expected_blake3=good_b3, analyzer_exe=fake_exe)
    assert res["status"] == "error"
    assert res["errorCode"] == "ANALYZER_CRASHED"
    assert res["exitCode"] == -1073741819


def test_check_mmd_file_compatibility_missing_and_mocked(tmp_path: Path):
    assert check_mmd_file_compatibility(tmp_path / "a.pmx", tmp_path / "b.vmd")["errorCode"] == "FILE_NOT_FOUND"

    pmx = tmp_path / "model.pmx"
    vmd = tmp_path / "step.vmd"
    pmx.write_bytes(b"PMX ")
    vmd.write_bytes(b"Vocaloid Motion Data 0002")
    fake_exe = tmp_path / "mmd-analyzer.exe"
    fake_exe.write_bytes(b"MZ")

    fake_proc = subprocess.CompletedProcess(
        args=[str(fake_exe)],
        returncode=0,
        stdout=json.dumps(
            {
                "boneCoverage": 1.0,
                "morphCoverage": 1.0,
                "missingBones": [],
                "missingMorphs": [],
                "physicsVerified": False,
            }
        ),
        stderr="",
    )
    with mock.patch("model_vault_worker.mmd_analyzer_client.subprocess.run", return_value=fake_proc):
        rep = check_mmd_file_compatibility(pmx, vmd, analyzer_exe=fake_exe)
    assert rep["boneCoverage"] == 1.0
    assert rep["physicsVerified"] is False


def test_cross_check_summaries_detects_exact_match_and_discrepancies():
    rust_s = {"vertexCount": 1000, "boneCount": 200, "rigidBodyCount": 90}
    libmmd_same = {"vertexCount": 1000, "boneCount": 200, "rigidBodyCount": 90}
    ok = cross_check_summaries(rust_s, libmmd_same)
    assert ok["matched"] is True
    assert ok["discrepancies"] == []

    libmmd_diff = {"vertexCount": 1000, "boneCount": 201, "rigidBodyCount": 90}
    diff = cross_check_summaries(rust_s, libmmd_diff)
    assert diff["matched"] is False
    assert diff["discrepancies"] == [{"field": "boneCount", "rust": 200, "libmmd": 201}]


@pytest.mark.skipif(
    find_mmd_analyzer_exe() is None or not REAL_PMX_MOON.is_file() or not REAL_VMD_STEP.is_file(),
    reason="Real mmd-analyzer.exe or read-only PMX/VMD fixtures not present",
)
def test_real_mmd_analyzer_exe_readonly_cross_check():
    caps = probe_capabilities()
    assert caps["available"] is True
    assert caps["backend"] == "libmmd-cpp"

    pmx_res = analyze_mmd_file(REAL_PMX_MOON)
    assert pmx_res["status"] == "ok"
    assert pmx_res["summary"]["vertexCount"] == 298143
    assert pmx_res["summary"]["boneCount"] == 513

    compat_res = check_mmd_file_compatibility(REAL_PMX_MOON, REAL_VMD_STEP)
    assert compat_res["status"] == "ok"
    report = compat_res["report"]
    assert report["boneExactCoverage"] == 1.0
    assert report["morphExactCoverage"] == 1.0
    assert report["physicsVerified"] is False
