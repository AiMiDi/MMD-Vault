"""Wrapper around Blender background-mode (`blender -b`) studio thumbnail rendering.

Strictly read-only on `.blend` files: passes `--factory-startup` and never saves the file.
"""

from __future__ import annotations

import glob
import json
import os
import re
import shutil
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path
from typing import List, Optional

SCRIPT_PATH = Path(__file__).resolve().parent / "blender_script.py"


@dataclass(frozen=True)
class BlenderRenderResult:
    """Structured result from invoking Blender background render."""

    ok: bool
    output_path: Optional[str] = None
    width: int = 0
    height: int = 0
    blender_exe: Optional[str] = None
    engine: Optional[str] = None
    elapsed_ms: int = 0
    error: Optional[str] = None
    stderr_tail: Optional[str] = None


def _windows_creation_flags() -> int:
    if os.name == "nt":
        return getattr(subprocess, "CREATE_NO_WINDOW", 0)
    return 0


def _version_sort_key(path_str: str) -> List[int]:
    nums = [int(x) for x in re.findall(r"\d+", path_str)]
    return nums if nums else [0]


def find_blender_executable(explicit_path: Optional[str | os.PathLike[str]] = None) -> Optional[str]:
    """Locate a Blender executable on Windows/Linux/macOS.

    Priority:
    1. Explicit path argument
    2. Environment variable (`MODEL_VAULT_BLENDER_PATH` or `BLENDER_EXE`)
    3. `PATH` lookup (`shutil.which("blender")`)
    4. Standard install directories (highest version first)
    """
    candidates: List[str] = []

    if explicit_path:
        p = Path(explicit_path)
        if p.is_file():
            return str(p)

    for env_key in ("MODEL_VAULT_BLENDER_PATH", "BLENDER_EXE", "BLENDER_PATH"):
        env_val = os.environ.get(env_key)
        if env_val and Path(env_val).is_file():
            return str(Path(env_val))

    which_path = shutil.which("blender")
    if which_path and Path(which_path).is_file():
        return which_path

    if os.name == "nt":
        patterns = [
            r"C:\Program Files\Blender Foundation\Blender*\blender.exe",
            r"D:\Program Files\Blender Foundation\Blender*\blender.exe",
            r"E:\Program Files\Blender Foundation\Blender*\blender.exe",
            r"D:\Blender*\blender.exe",
            r"E:\Blender*\blender.exe",
            r"F:\Blender*\blender.exe",
            r"C:\Blender*\blender.exe",
        ]
        for pattern in patterns:
            for match in glob.glob(pattern):
                if Path(match).is_file():
                    candidates.append(match)
        # Prefer Steam / Scoop / custom nested Blender folders if present
        local_app = os.environ.get("LOCALAPPDATA")
        if local_app:
            for match in glob.glob(os.path.join(local_app, "Programs", "Blender*", "blender.exe")):
                if Path(match).is_file():
                    candidates.append(match)
    else:
        for p in ("/usr/bin/blender", "/usr/local/bin/blender", "/Applications/Blender.app/Contents/MacOS/Blender"):
            if Path(p).is_file():
                candidates.append(p)

    if not candidates:
        return None

    # Sort descending by version digits so Blender 4.5 / 5.0 is chosen over older installs
    candidates.sort(key=_version_sort_key, reverse=True)
    return candidates[0]


def get_blender_version(blender_exe: str, timeout: float = 10.0) -> Optional[str]:
    """Query `blender --version` and return the first line (e.g. `Blender 4.3.2`)."""
    try:
        proc = subprocess.run(
            [blender_exe, "--version"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_windows_creation_flags(),
        )
        if proc.returncode == 0 and proc.stdout:
            first_line = proc.stdout.strip().splitlines()[0].strip()
            return first_line or None
    except Exception:
        pass
    return None


def build_blender_command(
    blender_exe: str,
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    width: int = 512,
    height: int = 512,
    engine: str = "auto",
    samples: int = 16,
    opaque: bool = False,
    script_path: Path = SCRIPT_PATH,
) -> List[str]:
    """Build the exact CLI argument vector for Blender background rendering."""
    cmd = [
        str(blender_exe),
        "-b",
        str(Path(blend_path).resolve()),
        "--factory-startup",
        "--disable-autoexec",
        "--python",
        str(Path(script_path).resolve()),
        "--",
        "--out",
        str(Path(out_path).resolve()),
        "--width",
        str(int(width)),
        "--height",
        str(int(height)),
        "--engine",
        engine,
        "--samples",
        str(int(samples)),
    ]
    if opaque:
        cmd.append("--opaque")
    return cmd


def render_blend_thumbnail(
    blend_path: str | os.PathLike[str],
    out_path: str | os.PathLike[str],
    width: int = 512,
    height: int = 512,
    blender_exe: Optional[str | os.PathLike[str]] = None,
    engine: str = "auto",
    samples: int = 16,
    opaque: bool = False,
    timeout: float = 90.0,
) -> BlenderRenderResult:
    """Launch Blender in background mode to render a clean studio thumbnail PNG."""
    blend_file = Path(blend_path)
    if not blend_file.is_file():
        return BlenderRenderResult(
            ok=False,
            error=f"Blend file does not exist: {blend_file}",
        )

    exe = find_blender_executable(blender_exe)
    if not exe:
        return BlenderRenderResult(
            ok=False,
            error="Blender executable not found (pass --blender-exe or set MODEL_VAULT_BLENDER_PATH)",
        )

    out_file = Path(out_path)
    out_file.parent.mkdir(parents=True, exist_ok=True)

    cmd = build_blender_command(
        blender_exe=exe,
        blend_path=blend_file,
        out_path=out_file,
        width=width,
        height=height,
        engine=engine,
        samples=samples,
        opaque=opaque,
    )

    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            creationflags=_windows_creation_flags(),
        )
    except subprocess.TimeoutExpired:
        elapsed_ms = int((time.monotonic() - t0) * 1000)
        return BlenderRenderResult(
            ok=False,
            blender_exe=exe,
            elapsed_ms=elapsed_ms,
            error=f"Blender thumbnail render timed out after {timeout:.0f}s",
        )
    except OSError as exc:
        elapsed_ms = int((time.monotonic() - t0) * 1000)
        return BlenderRenderResult(
            ok=False,
            blender_exe=exe,
            elapsed_ms=elapsed_ms,
            error=f"Failed to launch Blender: {exc}",
        )

    elapsed_ms = int((time.monotonic() - t0) * 1000)
    stderr_tail = "\n".join((proc.stderr or "").strip().splitlines()[-8:]) or None

    parsed_meta = {}
    for line in (proc.stdout or "").splitlines():
        if line.startswith("MV_RENDER_RESULT:"):
            try:
                parsed_meta = json.loads(line[len("MV_RENDER_RESULT:") :])
            except json.JSONDecodeError:
                pass

    if proc.returncode != 0:
        return BlenderRenderResult(
            ok=False,
            blender_exe=exe,
            elapsed_ms=elapsed_ms,
            error=f"Blender exited with code {proc.returncode}",
            stderr_tail=stderr_tail,
        )

    if not out_file.is_file() or out_file.stat().st_size == 0:
        return BlenderRenderResult(
            ok=False,
            blender_exe=exe,
            elapsed_ms=elapsed_ms,
            error="Blender finished without producing an output PNG",
            stderr_tail=stderr_tail,
        )

    return BlenderRenderResult(
        ok=True,
        output_path=str(out_file.resolve()),
        width=int(parsed_meta.get("width", width)),
        height=int(parsed_meta.get("height", height)),
        blender_exe=exe,
        engine=parsed_meta.get("engine"),
        elapsed_ms=elapsed_ms,
    )
