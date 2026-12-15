"""Zero-dependency MCP (Model Context Protocol) JSON-RPC 2.0 stdio server.

Connects AI coding/3D agents to the local Model Manager HTTP API
(`http://127.0.0.1:17420/api/...`, overridable via `MODEL_VAULT_API_URL` or `--api-url`).

Supports both standard MCP newline-delimited JSON-RPC stdio framing and
LSP-style `Content-Length` framed stdio automatically.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, BinaryIO, Dict, List, Optional, Sequence, Tuple

from . import __version__
from .blake3_verify import blake3_hex_file

DEFAULT_API_URL = "http://127.0.0.1:17420"
SERVER_NAME = "model-vault-mcp"
SUPPORTED_PROTOCOL_VERSIONS = ("2025-03-26", "2024-11-05")
DEFAULT_PROTOCOL_VERSION = "2024-11-05"

JSONRPC_PARSE_ERROR = -32700
JSONRPC_INVALID_REQUEST = -32600
JSONRPC_METHOD_NOT_FOUND = -32601
JSONRPC_INVALID_PARAMS = -32602
JSONRPC_INTERNAL_ERROR = -32603


class ApiError(RuntimeError):
    """Raised when the local Model Manager HTTP API returns an error or is unreachable."""

    def __init__(
        self,
        message: str,
        status_code: Optional[int] = None,
        body: Any = None,
        error_code: Optional[str] = None,
    ) -> None:
        super().__init__(message)
        self.status_code = status_code
        self.body = body
        self.error_code = error_code


class ModelVaultApiClient:
    """Thin stdlib HTTP JSON client for the Model Manager local/NAS Axum API."""

    def __init__(
        self,
        base_url: Optional[str] = None,
        api_token: Optional[str] = None,
        timeout: Optional[float] = None,
    ) -> None:
        resolved = base_url or os.environ.get("MODEL_VAULT_API_URL") or DEFAULT_API_URL
        self.base_url = resolved.rstrip("/")
        raw_token = api_token if api_token is not None else os.environ.get("MODEL_VAULT_API_TOKEN", "")
        self.api_token = raw_token.strip()
        if timeout is not None:
            self.timeout = float(timeout)
        else:
            env_timeout = os.environ.get("MODEL_VAULT_API_TIMEOUT", "").strip()
            try:
                self.timeout = float(env_timeout) if env_timeout else 300.0
            except ValueError:
                self.timeout = 300.0

    def request_raw(
        self,
        method: str,
        path: str,
        data: Optional[bytes] = None,
        content_type: Optional[str] = None,
    ) -> Any:
        url = f"{self.base_url}{path}"
        headers = {
            "Accept": "application/json",
            "User-Agent": f"{SERVER_NAME}/{__version__}",
        }
        if self.api_token:
            headers["X-Vault-Token"] = self.api_token
            headers["Authorization"] = f"Bearer {self.api_token}"
        if content_type:
            headers["Content-Type"] = content_type

        req = urllib.request.Request(url, data=data, headers=headers, method=method.upper())
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read()
                if not raw:
                    return {"ok": True}
                text = raw.decode("utf-8", errors="replace")
                try:
                    return json.loads(text)
                except json.JSONDecodeError:
                    return {"raw": text}
        except urllib.error.HTTPError as exc:
            err_body_raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            parsed_body: Any = err_body_raw
            try:
                parsed_body = json.loads(err_body_raw)
            except Exception:
                pass
            error_code = None
            if isinstance(parsed_body, dict):
                error_code = parsed_body.get("errorCode") or parsed_body.get("code")
                detail = parsed_body.get("error") or parsed_body.get("message") or exc.reason
            else:
                detail = err_body_raw or exc.reason
            if error_code:
                msg = (
                    f"HTTP {exc.code} [{error_code}] calling {method.upper()} {path}: {detail}\n"
                    f"{json.dumps(parsed_body, ensure_ascii=False)}"
                )
            else:
                msg = f"HTTP {exc.code} calling {method.upper()} {path}: {detail}"
            raise ApiError(
                msg,
                status_code=exc.code,
                body=parsed_body,
                error_code=str(error_code) if error_code else None,
            ) from exc
        except urllib.error.URLError as exc:
            raise ApiError(
                f"Cannot reach Model Manager API at {self.base_url} ({exc.reason}). "
                "Ensure the Model Manager desktop app or vault-server is running."
            ) from exc

    def request_json(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]] = None,
    ) -> Any:
        data: Optional[bytes] = None
        content_type: Optional[str] = None
        if payload is not None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            content_type = "application/json; charset=utf-8"
        return self.request_raw(method, path, data=data, content_type=content_type)

    def download_to_file(
        self,
        path_or_url: str,
        output_path: str | os.PathLike[str],
        expected_bytes: Optional[int] = None,
        expected_blake3: Optional[str] = None,
        default_filename: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Stream a binary download to `output_path` atomically and verify byte length & BLAKE3 hash."""
        url = (
            path_or_url
            if path_or_url.startswith(("http://", "https://"))
            else f"{self.base_url}{path_or_url}"
        )
        headers = {
            "Accept": "*/*",
            "User-Agent": f"{SERVER_NAME}/{__version__}",
        }
        if self.api_token:
            headers["X-Vault-Token"] = self.api_token
            headers["Authorization"] = f"Bearer {self.api_token}"

        raw_out = str(output_path)
        out_path = Path(raw_out)
        if out_path.is_dir() or raw_out.endswith(("/", "\\")):
            fname = os.path.basename(default_filename or "download.zip") or "download.zip"
            out_path = out_path / fname
        out_path.parent.mkdir(parents=True, exist_ok=True)
        tmp_path = out_path.with_name(f".{out_path.name}.mvpart.{os.getpid()}")

        req = urllib.request.Request(url, headers=headers, method="GET")
        sha256 = hashlib.sha256()
        bytes_written = 0
        resp_etag: Optional[str] = None
        resp_content_len: Optional[int] = None

        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw_etag = resp.headers.get("ETag")
                if raw_etag:
                    resp_etag = raw_etag.strip().strip('"').removeprefix("W/").strip('"')
                cl = resp.headers.get("Content-Length")
                if cl and cl.isdigit():
                    resp_content_len = int(cl)

                with open(tmp_path, "wb") as dst:
                    while True:
                        chunk = resp.read(65536)
                        if not chunk:
                            break
                        dst.write(chunk)
                        sha256.update(chunk)
                        bytes_written += len(chunk)

            if resp_content_len is not None and bytes_written != resp_content_len:
                raise ApiError(
                    f"Download truncated for {path_or_url}: received {bytes_written} bytes, "
                    f"expected Content-Length {resp_content_len}",
                    error_code="CORRUPT_DOWNLOAD",
                )
            if expected_bytes is not None and bytes_written != int(expected_bytes):
                raise ApiError(
                    f"Download byte length mismatch for {path_or_url}: received {bytes_written} bytes, "
                    f"expected {expected_bytes}",
                    error_code="CORRUPT_DOWNLOAD",
                )

            computed_b3, hash_method = blake3_hex_file(tmp_path)
            target_b3 = (expected_blake3 or "").strip().lower() or None
            hash_verified = False

            if target_b3:
                if computed_b3 is not None:
                    if computed_b3.lower() != target_b3:
                        raise ApiError(
                            f"Download BLAKE3 hash mismatch for {path_or_url}: "
                            f"expected {target_b3}, got {computed_b3}",
                            error_code="CORRUPT_DOWNLOAD",
                        )
                    hash_verified = True
                elif resp_etag and resp_etag.lower() == target_b3:
                    hash_method = "etag_and_length"
                    hash_verified = True

            os.replace(tmp_path, out_path)
            return {
                "outputPath": str(out_path.resolve()),
                "bytesWritten": bytes_written,
                "expectedBytes": expected_bytes if expected_bytes is not None else resp_content_len,
                "blake3Hash": target_b3 or computed_b3,
                "computedBlake3": computed_b3,
                "sha256": sha256.hexdigest(),
                "etag": resp_etag,
                "hashVerified": hash_verified,
                "hashMethod": hash_method,
            }
        except urllib.error.HTTPError as exc:
            err_body_raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            parsed_body: Any = err_body_raw
            try:
                parsed_body = json.loads(err_body_raw)
            except Exception:
                pass
            error_code = (
                parsed_body.get("errorCode") or parsed_body.get("code")
                if isinstance(parsed_body, dict)
                else None
            )
            detail = (
                parsed_body.get("error") or parsed_body.get("message")
                if isinstance(parsed_body, dict)
                else err_body_raw
            )
            if error_code:
                msg = (
                    f"HTTP {exc.code} [{error_code}] downloading {path_or_url}: {detail or exc.reason}\n"
                    f"{json.dumps(parsed_body, ensure_ascii=False)}"
                )
            else:
                msg = f"HTTP {exc.code} downloading {path_or_url}: {detail or exc.reason}"
            raise ApiError(
                msg,
                status_code=exc.code,
                body=parsed_body,
                error_code=str(error_code) if error_code else None,
            ) from exc
        except urllib.error.URLError as exc:
            raise ApiError(
                f"Cannot reach Model Manager API at {self.base_url} ({exc.reason}). "
                "Ensure the Model Manager desktop app or vault-server is running."
            ) from exc
        finally:
            if tmp_path.exists():
                try:
                    tmp_path.unlink()
                except OSError:
                    pass


MCP_TOOL_DEFINITIONS: List[Dict[str, Any]] = [
    {
        "name": "list_models",
        "description": (
            "List all 3D character models, skins, variants, and vault deduplication stats "
            "from the Model Manager library (GET /api/library)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "character": {
                    "type": "string",
                    "description": "Optional substring filter by character name (e.g. '安克雷奇').",
                },
                "search": {
                    "type": "string",
                    "description": "Optional substring filter matching character, skin, or variant name.",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "scan_workspace",
        "description": (
            "Scan the configured 3D workspace directory (read-only) to discover new characters, "
            "skins, variants, PMX stats, and SavePoints histories (POST /api/scan)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "workspaceRoot": {
                    "type": "string",
                    "description": "Optional workspace directory path override (read-only scan).",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "get_variant_versions",
        "description": (
            "Retrieve detailed version history, active branch, PMX stats, and associated files "
            "for a specific model variant (GET /api/variants/:id)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "variantId": {
                    "type": "string",
                    "description": "Variant ID returned by list_models.",
                },
            },
            "required": ["variantId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "create_version_snapshot",
        "description": (
            "Create a new content-addressed deduplicated version snapshot of a model variant "
            "after editing in Blender/PMXEditor, with changelog and optional release flag "
            "(POST /api/variants/:id/versions)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "variantId": {
                    "type": "string",
                    "description": "Target variant ID.",
                },
                "message": {
                    "type": "string",
                    "description": "Changelog description (e.g. '腰部刚体物理优化').",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional explicit version label (e.g. 'v1.4'); auto-increments if omitted.",
                },
                "branchName": {
                    "type": "string",
                    "description": "Branch name (default: 'main').",
                    "default": "main",
                },
                "isRelease": {
                    "type": "boolean",
                    "description": "Mark this snapshot as a formal release version.",
                    "default": False,
                },
                "expectedHeadId": {
                    "type": "string",
                    "description": (
                        "Optional optimistic-concurrency head commit ID; when provided, routes to "
                        "POST /api/v2/assets/:id/commits and returns HEAD_MOVED (409) if stale."
                    ),
                },
                "idempotencyKey": {
                    "type": "string",
                    "description": (
                        "Optional idempotency key for safe retries via POST /api/v2/assets/:id/commits."
                    ),
                },
            },
            "required": ["variantId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "compare_model_versions",
        "description": (
            "Compare two model versions to inspect exact PMX structural differences "
            "(vertices, materials, bones, morphs, rigid bodies, joints, weights, textures) "
            "and BLAKE3 file changes (POST /api/versions/compare)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "fromVersionId": {
                    "type": "string",
                    "description": "Baseline (older) version ID.",
                },
                "toVersionId": {
                    "type": "string",
                    "description": "Target (newer) version ID.",
                },
            },
            "required": ["fromVersionId", "toVersionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "generate_preview_thumbnail",
        "description": (
            "Generate or refresh preview thumbnails for a variant (or entire library) using "
            "fast .blend embedded extraction or Blender studio rendering (POST /api/thumbnails/generate)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "variantId": {
                    "type": "string",
                    "description": "Optional variant ID; omit to refresh missing thumbnails across the library.",
                },
                "mode": {
                    "type": "string",
                    "enum": ["auto", "fast", "blender"],
                    "description": "Thumbnail generation strategy (default: 'auto').",
                    "default": "auto",
                },
                "force": {
                    "type": "boolean",
                    "description": "Regenerate even if a cached thumbnail already exists.",
                    "default": False,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "export_release_package",
        "description": (
            "Export a clean release package containing PMX model, referenced textures, "
            "optional .blend source, and auto-generated README (folder or ZIP) "
            "(POST /api/versions/:id/export)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "versionId": {
                    "type": "string",
                    "description": "Version ID to export.",
                },
                "outputDir": {
                    "type": "string",
                    "description": "Destination folder path for the exported release package.",
                },
                "includeReadme": {
                    "type": "boolean",
                    "description": "Generate README.txt with changelog and PMX stats (default: true).",
                    "default": True,
                },
                "asZip": {
                    "type": "boolean",
                    "description": "Bundle output as a .zip archive (default: false).",
                    "default": False,
                },
                "includeBlend": {
                    "type": "boolean",
                    "description": "Include .blend source file alongside PMX/textures (default: false).",
                    "default": False,
                },
            },
            "required": ["versionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "organize_variant",
        "description": (
            "Rename, re-tag, or move a model variant to another character or skin "
            "(upserts target character/skin if needed) (PATCH /api/variants/:id)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "variantId": {
                    "type": "string",
                    "description": "Target variant ID.",
                },
                "name": {
                    "type": "string",
                    "description": "Optional new display name for the variant.",
                },
                "characterName": {
                    "type": "string",
                    "description": "Optional target character name (e.g. '安克雷奇').",
                },
                "skinName": {
                    "type": "string",
                    "description": "Optional target skin name (e.g. '睡衣').",
                },
                "workDir": {
                    "type": "string",
                    "description": "Optional updated working directory path.",
                },
                "tags": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional replacement tag list (e.g. ['睡衣', 'PMX', 'Blender']).",
                },
            },
            "required": ["variantId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "update_variant_thumbnail",
        "description": (
            "Upload a local PNG/JPEG/WebP image file as the cover thumbnail for a variant "
            "(reads local file read-only and uploads raw bytes to PUT /api/variants/:id/thumbnail)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "variantId": {
                    "type": "string",
                    "description": "Target variant ID.",
                },
                "imagePath": {
                    "type": "string",
                    "description": "Absolute local path to a PNG, JPEG, or WebP cover image.",
                },
            },
            "required": ["variantId", "imagePath"],
            "additionalProperties": False,
        },
    },
    {
        "name": "prune_empty_variants",
        "description": (
            "Delete all variants that have 0 version snapshots and clean up any resulting "
            "empty skins or characters (POST /api/variants/prune-empty)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": False,
        },
    },
    {
        "name": "get_asset_graph",
        "description": (
            "Retrieve the v2 branch/tag refs and full commit DAG (with multi-parent links, "
            "file counts, sizes, and offline availability) for an asset or legacy variant ID "
            "(GET /api/v2/assets/:id/graph)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Stable asset ID or legacy variant ID.",
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "create_branch_or_tag",
        "description": (
            "Create a lightweight branch or tag pointer from any historical commit "
            "(0 bytes new model payload; does not mutate working files or move main) "
            "(POST /api/v2/assets/:id/refs)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Stable asset ID or legacy variant ID.",
                },
                "kind": {
                    "type": "string",
                    "enum": ["branch", "tag"],
                    "description": "Reference kind: 'branch' or 'tag' (default: 'branch').",
                    "default": "branch",
                },
                "name": {
                    "type": "string",
                    "description": "Branch or tag name (e.g. '实验/发片优化' or 'release-v2.0').",
                },
                "fromCommitId": {
                    "type": "string",
                    "description": "Historical commit/version ID to point to.",
                },
                "isProtected": {
                    "type": "boolean",
                    "description": "Protect this ref against accidental deletion (useful for formal tags).",
                    "default": False,
                },
            },
            "required": ["assetId", "name", "fromCommitId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "plan_version_download",
        "description": (
            "Create a frozen v2 download plan previewing files, total byte size, missing "
            "dependencies, and path collisions for one or more locked commits without mutating "
            "any branch head (POST /api/v2/downloads/plan)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "description": "Explicit list of { assetId, commitId, fileIds? } entries.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "assetId": {"type": "string"},
                            "commitId": {"type": "string"},
                            "fileIds": {
                                "type": "array",
                                "items": {"type": "string"},
                            },
                        },
                        "required": ["assetId", "commitId"],
                    },
                },
                "assetId": {
                    "type": "string",
                    "description": "Shorthand single-item asset ID (used when 'items' is omitted).",
                },
                "commitId": {
                    "type": "string",
                    "description": "Shorthand single-item commit/version ID (used when 'items' is omitted).",
                },
                "fileIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional specific fileIds for single-file download shorthand.",
                },
                "scope": {
                    "type": "string",
                    "enum": [
                        "single",
                        "with_dependencies",
                        "full_project",
                        "compare_ab",
                        "release_package",
                    ],
                    "description": "Download bundle scope (default: 'full_project').",
                    "default": "full_project",
                },
                "compareWithCommitId": {
                    "type": "string",
                    "description": "Second commit ID when scope is 'compare_ab'.",
                },
                "format": {
                    "type": "string",
                    "enum": ["zip", "raw"],
                    "description": "Archive format: 'zip' (ZIP64) or 'raw' (single file) (default: 'zip').",
                    "default": "zip",
                },
                "includeManifest": {
                    "type": "boolean",
                    "description": "Include deterministic manifest.json inside ZIP64 archive (default: true).",
                    "default": True,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "download_version_package",
        "description": (
            "Execute a frozen v2 download plan (POST /api/v2/downloads) and stream the immutable "
            "archive/file (GET /api/v2/downloads/:id/content) directly to an explicit local outputPath, "
            "verifying downloaded byte length and BLAKE3 hash."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "outputPath": {
                    "type": "string",
                    "description": "Explicit local destination file path (or existing directory) to write.",
                },
                "planId": {
                    "type": "string",
                    "description": "Frozen planId returned by plan_version_download.",
                },
                "assetId": {
                    "type": "string",
                    "description": "Optional shorthand assetId if planId is omitted (auto-plans first).",
                },
                "commitId": {
                    "type": "string",
                    "description": "Optional shorthand commitId if planId is omitted (auto-plans first).",
                },
                "fileIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional fileIds when auto-planning.",
                },
                "scope": {
                    "type": "string",
                    "enum": [
                        "single",
                        "with_dependencies",
                        "full_project",
                        "compare_ab",
                        "release_package",
                    ],
                    "default": "full_project",
                },
                "compareWithCommitId": {
                    "type": "string",
                },
                "format": {
                    "type": "string",
                    "enum": ["zip", "raw"],
                    "default": "zip",
                },
                "includeManifest": {
                    "type": "boolean",
                    "default": True,
                },
                "allowIncomplete": {
                    "type": "boolean",
                    "description": "Proceed even if auto-plan reports missingDependencies (default: false).",
                    "default": False,
                },
            },
            "required": ["outputPath"],
            "additionalProperties": False,
        },
    },
    {
        "name": "get_workspace_status",
        "description": (
            "Inspect a personal P4-style local workspace's working copies, sync state "
            "(nas_only/local_only/synced/modified/nas_ahead/conflict/offline), pending file "
            "changes, and outbox queue (GET /api/v2/workspaces/:id/status)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "workspaceId": {
                    "type": "string",
                    "description": "Workspace ID (e.g. 'default' or workspace UUID).",
                },
            },
            "required": ["workspaceId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "submit_workspace_changes",
        "description": (
            "Synthesize a partial or full commit from the workspace baseline (preserving "
            "unselected/unfetched baseline files without touching disk), enqueue in the "
            "restart-safe outbox, and push to NAS if online (POST /api/v2/workspaces/:id/submit)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "workspaceId": {
                    "type": "string",
                    "description": "Target workspace ID.",
                },
                "copyId": {
                    "type": "string",
                    "description": "Optional working copy ID inside the workspace.",
                },
                "assetId": {
                    "type": "string",
                    "description": "Optional asset ID to target within the workspace.",
                },
                "message": {
                    "type": "string",
                    "description": "Commit changelog message.",
                },
                "branchName": {
                    "type": "string",
                    "description": "Optional target branch override.",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional explicit version label.",
                },
                "selectedPaths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Relative file paths to include in this partial commit; omitted paths retain baseline refs.",
                },
                "deletedPaths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Explicitly confirmed relative paths to delete from the new commit.",
                },
                "expectedHeadId": {
                    "type": "string",
                    "description": "Optional optimistic-concurrency head commit ID (409 HEAD_MOVED if stale).",
                },
                "idempotencyKey": {
                    "type": "string",
                    "description": "Optional idempotency key for safe retries.",
                },
                "isRelease": {
                    "type": "boolean",
                    "default": False,
                },
                "pushToNas": {
                    "type": "boolean",
                    "description": "Push committed snapshot to configured NAS immediately when online (default: true).",
                    "default": True,
                },
            },
            "required": ["workspaceId", "message"],
            "additionalProperties": False,
        },
    },
    {
        "name": "get_storage_stats",
        "description": (
            "Retrieve M3/M3G global cross-character deduplication & chunked storage statistics "
            "(logical bytes, per-character unique sum, global unique files/chunks, cross-character "
            "extra savings, compressed payload, DB/cache footprint) (GET /api/v2/storage/stats)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": False,
        },
    },
    {
        "name": "check_mmd_compatibility",
        "description": (
            "Preview PMX + VMD bone/morph name compatibility between an archived PMX file and "
            "VMD motion file (exact matches, alias candidates, Shift-JIS truncation/duplicate "
            "warnings, missing tracks, coverage %, pure-camera handling; name coverage only, "
            "physics requires separate verification) (POST /api/v2/compatibility/preview)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "pmxCommitId": {
                    "type": "string",
                    "description": "Commit/version ID containing the PMX model.",
                },
                "pmxFileId": {
                    "type": "string",
                    "description": "Optional PMX file ID inside pmxCommitId (auto-picks primary PMX if omitted).",
                },
                "vmdCommitId": {
                    "type": "string",
                    "description": "Commit/version ID containing the VMD motion.",
                },
                "vmdFileId": {
                    "type": "string",
                    "description": "Optional VMD file ID inside vmdCommitId (auto-picks primary VMD if omitted).",
                },
            },
            "required": ["pmxCommitId", "vmdCommitId"],
            "additionalProperties": False,
        },
    },
]


def _detect_image_content_type(image_path: str, raw_bytes: bytes) -> str:
    if raw_bytes.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if raw_bytes.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if len(raw_bytes) >= 12 and raw_bytes[:4] == b"RIFF" and raw_bytes[8:12] == b"WEBP":
        return "image/webp"
    ext = os.path.splitext(image_path)[1].lower()
    if ext == ".png":
        return "image/png"
    if ext in (".jpg", ".jpeg"):
        return "image/jpeg"
    if ext == ".webp":
        return "image/webp"
    raise ValueError(f"Unsupported thumbnail format (expected PNG, JPEG, or WebP): {image_path}")


def _filter_library_result(
    data: Any,
    character: Optional[str] = None,
    search: Optional[str] = None,
) -> Any:
    if not isinstance(data, dict) or "characters" not in data:
        return data
    if not character and not search:
        return data

    char_q = (character or "").strip().lower()
    search_q = (search or "").strip().lower()
    filtered_chars = []

    for ch in data.get("characters") or []:
        ch_name = str(ch.get("name", ""))
        if char_q and char_q not in ch_name.lower():
            continue
        if not search_q or search_q in ch_name.lower():
            filtered_chars.append(ch)
            continue

        matched_skins = []
        for skin in ch.get("skins") or []:
            skin_name = str(skin.get("name", ""))
            if search_q in skin_name.lower():
                matched_skins.append(skin)
                continue
            matched_variants = [
                v
                for v in (skin.get("variants") or [])
                if search_q in str(v.get("name", "")).lower()
                or search_q in str(v.get("workDir", "")).lower()
            ]
            if matched_variants:
                skin_copy = dict(skin)
                skin_copy["variants"] = matched_variants
                matched_skins.append(skin_copy)

        if matched_skins:
            ch_copy = dict(ch)
            ch_copy["skins"] = matched_skins
            filtered_chars.append(ch_copy)

    out = dict(data)
    out["characters"] = filtered_chars
    return out


class ModelVaultMcpServer:
    """Stateless JSON-RPC 2.0 MCP server dispatching tools to `ModelVaultApiClient`."""

    def __init__(self, api_client: Optional[ModelVaultApiClient] = None) -> None:
        self.api = api_client or ModelVaultApiClient()
        self.initialized = False

    def _call_tool(self, name: str, arguments: Dict[str, Any]) -> Any:
        args = arguments or {}

        if name == "list_models":
            res = self.api.request_json("GET", "/api/library")
            return _filter_library_result(
                res,
                character=args.get("character"),
                search=args.get("search"),
            )

        if name == "scan_workspace":
            body: Dict[str, Any] = {}
            if args.get("workspaceRoot"):
                body["workspaceRoot"] = str(args["workspaceRoot"])
            return self.api.request_json("POST", "/api/scan", payload=body)

        if name == "get_variant_versions":
            variant_id = args.get("variantId")
            if variant_id is None or str(variant_id).strip() == "":
                raise ValueError("Missing required argument: variantId")
            encoded_id = urllib.parse.quote(str(variant_id), safe="")
            return self.api.request_json("GET", f"/api/variants/{encoded_id}")

        if name == "create_version_snapshot":
            variant_id = args.get("variantId")
            if variant_id is None or str(variant_id).strip() == "":
                raise ValueError("Missing required argument: variantId")
            encoded_id = urllib.parse.quote(str(variant_id), safe="")
            body = {
                "message": str(args.get("message", "")),
                "branchName": str(args.get("branchName", "main")),
                "isRelease": bool(args.get("isRelease", False)),
            }
            if args.get("versionLabel"):
                body["versionLabel"] = str(args["versionLabel"])
            if args.get("expectedHeadId") is not None or args.get("idempotencyKey") is not None:
                if args.get("expectedHeadId") is not None:
                    body["expectedHeadId"] = str(args["expectedHeadId"])
                if args.get("idempotencyKey") is not None:
                    body["idempotencyKey"] = str(args["idempotencyKey"])
                return self.api.request_json("POST", f"/api/v2/assets/{encoded_id}/commits", payload=body)
            return self.api.request_json("POST", f"/api/variants/{encoded_id}/versions", payload=body)

        if name == "compare_model_versions":
            from_id = args.get("fromVersionId")
            to_id = args.get("toVersionId")
            if not from_id or not to_id:
                raise ValueError("Both fromVersionId and toVersionId are required")
            body = {
                "fromVersionId": str(from_id),
                "toVersionId": str(to_id),
            }
            return self.api.request_json("POST", "/api/versions/compare", payload=body)

        if name == "generate_preview_thumbnail":
            body = {
                "mode": str(args.get("mode", "auto")),
                "force": bool(args.get("force", False)),
            }
            if args.get("variantId"):
                body["variantId"] = str(args["variantId"])
            return self.api.request_json("POST", "/api/thumbnails/generate", payload=body)

        if name == "export_release_package":
            version_id = args.get("versionId")
            if version_id is None or str(version_id).strip() == "":
                raise ValueError("Missing required argument: versionId")
            encoded_id = urllib.parse.quote(str(version_id), safe="")
            body = {
                "includeReadme": bool(args.get("includeReadme", True)),
                "asZip": bool(args.get("asZip", False)),
                "includeBlend": bool(args.get("includeBlend", False)),
            }
            if args.get("outputDir"):
                body["outputDir"] = str(args["outputDir"])
            return self.api.request_json("POST", f"/api/versions/{encoded_id}/export", payload=body)

        if name == "organize_variant":
            variant_id = args.get("variantId")
            if variant_id is None or str(variant_id).strip() == "":
                raise ValueError("Missing required argument: variantId")
            encoded_id = urllib.parse.quote(str(variant_id), safe="")
            body = {}
            for field in ("name", "characterName", "skinName", "workDir"):
                if args.get(field) is not None:
                    body[field] = str(args[field])
            if args.get("tags") is not None:
                if not isinstance(args["tags"], list):
                    raise ValueError("'tags' must be a list of strings")
                body["tags"] = [str(t) for t in args["tags"]]
            if not body:
                raise ValueError("Provide at least one field to update (name, characterName, skinName, workDir, tags)")
            return self.api.request_json("PATCH", f"/api/variants/{encoded_id}", payload=body)

        if name == "update_variant_thumbnail":
            variant_id = args.get("variantId")
            image_path = args.get("imagePath")
            if variant_id is None or str(variant_id).strip() == "":
                raise ValueError("Missing required argument: variantId")
            if not image_path or not str(image_path).strip():
                raise ValueError("Missing required argument: imagePath")
            img_p = os.fspath(str(image_path))
            if not os.path.isfile(img_p):
                raise ValueError(f"Image file not found: {img_p}")
            with open(img_p, "rb") as f:
                raw_bytes = f.read()
            if not raw_bytes:
                raise ValueError(f"Image file is empty: {img_p}")
            content_type = _detect_image_content_type(img_p, raw_bytes)
            encoded_id = urllib.parse.quote(str(variant_id), safe="")
            return self.api.request_raw(
                "PUT",
                f"/api/variants/{encoded_id}/thumbnail",
                data=raw_bytes,
                content_type=content_type,
            )

        if name == "prune_empty_variants":
            return self.api.request_json("POST", "/api/variants/prune-empty", payload={})

        if name == "get_asset_graph":
            asset_id = args.get("assetId")
            if asset_id is None or str(asset_id).strip() == "":
                raise ValueError("Missing required argument: assetId")
            encoded_id = urllib.parse.quote(str(asset_id), safe="")
            return self.api.request_json("GET", f"/api/v2/assets/{encoded_id}/graph")

        if name == "create_branch_or_tag":
            asset_id = args.get("assetId")
            ref_name = args.get("name")
            from_commit = args.get("fromCommitId")
            if asset_id is None or str(asset_id).strip() == "":
                raise ValueError("Missing required argument: assetId")
            if not ref_name or not str(ref_name).strip():
                raise ValueError("Missing required argument: name")
            if not from_commit or not str(from_commit).strip():
                raise ValueError("Missing required argument: fromCommitId")
            kind = str(args.get("kind", "branch")).strip().lower()
            if kind not in ("branch", "tag"):
                raise ValueError("Argument 'kind' must be 'branch' or 'tag'")
            encoded_id = urllib.parse.quote(str(asset_id), safe="")
            body = {
                "kind": kind,
                "name": str(ref_name),
                "fromCommitId": str(from_commit),
                "isProtected": bool(args.get("isProtected", False)),
            }
            return self.api.request_json("POST", f"/api/v2/assets/{encoded_id}/refs", payload=body)

        if name == "plan_version_download":
            body = self._build_download_plan_payload(args)
            return self.api.request_json("POST", "/api/v2/downloads/plan", payload=body)

        if name == "download_version_package":
            output_path = args.get("outputPath")
            if not output_path or not str(output_path).strip():
                raise ValueError("Missing required argument: outputPath")
            plan_id = args.get("planId")
            plan_res: Optional[Dict[str, Any]] = None
            if not plan_id:
                plan_payload = self._build_download_plan_payload(args)
                plan_res = self.api.request_json("POST", "/api/v2/downloads/plan", payload=plan_payload)
                collisions = plan_res.get("collisions") or []
                if collisions:
                    raise ApiError(
                        f"HTTP 409 [PATH_COLLISION] download plan has {len(collisions)} path collisions\n"
                        f"{json.dumps(plan_res, ensure_ascii=False)}",
                        status_code=409,
                        body=plan_res,
                        error_code="PATH_COLLISION",
                    )
                missing_deps = plan_res.get("missingDependencies") or []
                if missing_deps and not bool(args.get("allowIncomplete", False)):
                    raise ApiError(
                        f"HTTP 422 [MISSING_DEPENDENCY] download plan has {len(missing_deps)} missing dependencies "
                        f"(pass allowIncomplete=true to download source anyway)\n"
                        f"{json.dumps(plan_res, ensure_ascii=False)}",
                        status_code=422,
                        body=plan_res,
                        error_code="MISSING_DEPENDENCY",
                    )
                plan_id = plan_res.get("planId")
                if not plan_id:
                    raise ApiError("Download plan response did not include 'planId'", body=plan_res)

            dl_meta = self.api.request_json("POST", "/api/v2/downloads", payload={"planId": str(plan_id)})
            download_id = dl_meta.get("downloadId")
            if not download_id:
                raise ApiError("Download execution response did not include 'downloadId'", body=dl_meta)
            encoded_dl = urllib.parse.quote(str(download_id), safe="")
            content_url = dl_meta.get("downloadUrl") or f"/api/v2/downloads/{encoded_dl}/content"

            file_res = self.api.download_to_file(
                content_url,
                output_path=str(output_path),
                expected_bytes=dl_meta.get("totalBytes"),
                expected_blake3=dl_meta.get("blake3Hash"),
                default_filename=dl_meta.get("fileName"),
            )
            return {
                "ok": True,
                "planId": str(plan_id),
                "downloadId": str(download_id),
                "status": dl_meta.get("status", "ready"),
                "fileName": dl_meta.get("fileName"),
                **file_res,
            }

        if name == "get_workspace_status":
            ws_id = args.get("workspaceId")
            if ws_id is None or str(ws_id).strip() == "":
                raise ValueError("Missing required argument: workspaceId")
            encoded_ws = urllib.parse.quote(str(ws_id), safe="")
            return self.api.request_json("GET", f"/api/v2/workspaces/{encoded_ws}/status")

        if name == "submit_workspace_changes":
            ws_id = args.get("workspaceId")
            message = args.get("message")
            if ws_id is None or str(ws_id).strip() == "":
                raise ValueError("Missing required argument: workspaceId")
            if message is None:
                raise ValueError("Missing required argument: message")
            encoded_ws = urllib.parse.quote(str(ws_id), safe="")
            body: Dict[str, Any] = {
                "message": str(message),
                "isRelease": bool(args.get("isRelease", False)),
                "pushToNas": bool(args.get("pushToNas", True)),
            }
            for field in ("copyId", "assetId", "branchName", "versionLabel", "expectedHeadId", "idempotencyKey"):
                if args.get(field) is not None:
                    body[field] = str(args[field])
            for list_field in ("selectedPaths", "deletedPaths"):
                if args.get(list_field) is not None:
                    if not isinstance(args[list_field], list):
                        raise ValueError(f"'{list_field}' must be a list of strings")
                    body[list_field] = [str(p) for p in args[list_field]]
            return self.api.request_json("POST", f"/api/v2/workspaces/{encoded_ws}/submit", payload=body)

        if name == "get_storage_stats":
            return self.api.request_json("GET", "/api/v2/storage/stats")

        if name == "check_mmd_compatibility":
            pmx_cid = args.get("pmxCommitId")
            vmd_cid = args.get("vmdCommitId")
            if pmx_cid is None or str(pmx_cid).strip() == "":
                raise ValueError("Missing required argument: pmxCommitId")
            if vmd_cid is None or str(vmd_cid).strip() == "":
                raise ValueError("Missing required argument: vmdCommitId")
            body = {
                "pmxCommitId": str(pmx_cid),
                "vmdCommitId": str(vmd_cid),
            }
            if args.get("pmxFileId"):
                body["pmxFileId"] = str(args["pmxFileId"])
            if args.get("vmdFileId"):
                body["vmdFileId"] = str(args["vmdFileId"])
            return self.api.request_json("POST", "/api/v2/compatibility/preview", payload=body)

        raise KeyError(f"Unknown tool: {name}")

    @staticmethod
    def _build_download_plan_payload(args: Dict[str, Any]) -> Dict[str, Any]:
        items = args.get("items")
        if items is None:
            asset_id = args.get("assetId")
            commit_id = args.get("commitId")
            if not asset_id or not commit_id:
                raise ValueError("Provide either 'items' or both 'assetId' and 'commitId'")
            item: Dict[str, Any] = {"assetId": str(asset_id), "commitId": str(commit_id)}
            if args.get("fileIds"):
                item["fileIds"] = [str(f) for f in args["fileIds"]]
            items = [item]
        elif not isinstance(items, list) or not items:
            raise ValueError("'items' must be a non-empty array")

        body: Dict[str, Any] = {
            "items": items,
            "scope": str(args.get("scope", "full_project")),
            "format": str(args.get("format", "zip")),
            "includeManifest": bool(args.get("includeManifest", True)),
        }
        if args.get("compareWithCommitId"):
            body["compareWithCommitId"] = str(args["compareWithCommitId"])
        return body

    def handle_message(self, message: Dict[str, Any]) -> Optional[Dict[str, Any]]:
        """Process a single JSON-RPC 2.0 request or notification dict."""
        if not isinstance(message, dict):
            return self._error_response(None, JSONRPC_INVALID_REQUEST, "JSON-RPC message must be an object")

        has_id = "id" in message
        req_id = message.get("id")
        method = message.get("method")
        params = message.get("params")

        if not isinstance(method, str) or not method:
            if not has_id:
                return None
            return self._error_response(req_id, JSONRPC_INVALID_REQUEST, "Missing or invalid 'method'")

        # Notifications do not receive a JSON-RPC response
        if method.startswith("notifications/"):
            if method == "notifications/initialized":
                self.initialized = True
            return None

        if not has_id:
            return None

        if method == "initialize":
            client_version = None
            if isinstance(params, dict):
                client_version = params.get("protocolVersion")
            negotiated = (
                client_version
                if client_version in SUPPORTED_PROTOCOL_VERSIONS
                else DEFAULT_PROTOCOL_VERSION
            )
            return self._result_response(
                req_id,
                {
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": {"listChanged": False},
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": __version__,
                    },
                },
            )

        if method == "ping":
            return self._result_response(req_id, {})

        if method == "tools/list":
            return self._result_response(req_id, {"tools": MCP_TOOL_DEFINITIONS})

        if method == "tools/call":
            if not isinstance(params, dict):
                return self._error_response(req_id, JSONRPC_INVALID_PARAMS, "tools/call params must be an object")
            tool_name = params.get("name")
            arguments = params.get("arguments") or {}
            if not isinstance(tool_name, str) or not tool_name:
                return self._error_response(req_id, JSONRPC_INVALID_PARAMS, "tools/call requires 'name'")
            if not isinstance(arguments, dict):
                return self._error_response(req_id, JSONRPC_INVALID_PARAMS, "tools/call 'arguments' must be an object")

            try:
                tool_result = self._call_tool(tool_name, arguments)
                return self._result_response(
                    req_id,
                    {
                        "content": [
                            {
                                "type": "text",
                                "text": json.dumps(tool_result, ensure_ascii=False, indent=2),
                            }
                        ],
                        "isError": False,
                    },
                )
            except KeyError as exc:
                return self._error_response(req_id, JSONRPC_METHOD_NOT_FOUND, str(exc))
            except ValueError as exc:
                return self._error_response(req_id, JSONRPC_INVALID_PARAMS, str(exc))
            except ApiError as exc:
                return self._result_response(
                    req_id,
                    {
                        "content": [
                            {
                                "type": "text",
                                "text": str(exc),
                            }
                        ],
                        "isError": True,
                    },
                )
            except Exception as exc:
                return self._result_response(
                    req_id,
                    {
                        "content": [
                            {
                                "type": "text",
                                "text": f"Unexpected tool error: {exc}",
                            }
                        ],
                        "isError": True,
                    },
                )

        return self._error_response(req_id, JSONRPC_METHOD_NOT_FOUND, f"Method not found: {method}")

    @staticmethod
    def _result_response(req_id: Any, result: Dict[str, Any]) -> Dict[str, Any]:
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": result,
        }

    @staticmethod
    def _error_response(req_id: Any, code: int, message: str) -> Dict[str, Any]:
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {
                "code": code,
                "message": message,
            },
        }

    def serve_streams(self, in_stream: BinaryIO, out_stream: BinaryIO) -> None:
        """Read JSON-RPC messages from `in_stream` and write responses to `out_stream`."""
        while True:
            msg_bytes, framing = _read_stdio_message(in_stream)
            if msg_bytes is None:
                break

            try:
                parsed = json.loads(msg_bytes.decode("utf-8-sig"))
            except Exception as exc:
                err_resp = self._error_response(None, JSONRPC_PARSE_ERROR, f"Invalid JSON: {exc}")
                _write_stdio_message(out_stream, err_resp, framing)
                continue

            if isinstance(parsed, list):
                responses = []
                for item in parsed:
                    resp = self.handle_message(item)
                    if resp is not None:
                        responses.append(resp)
                if responses:
                    _write_stdio_message(out_stream, responses, framing)
            else:
                resp = self.handle_message(parsed)
                if resp is not None:
                    _write_stdio_message(out_stream, resp, framing)


def _read_stdio_message(in_stream: BinaryIO) -> Tuple[Optional[bytes], str]:
    """Read one JSON-RPC message supporting both newline-delimited JSON and Content-Length framing."""
    while True:
        line = in_stream.readline()
        if not line:
            return None, "jsonl"
        stripped = line.strip()
        if stripped.startswith(b"\xef\xbb\xbf"):
            stripped = stripped[3:]
        if not stripped:
            continue

        lower = stripped.lower()
        if lower.startswith(b"content-length:"):
            try:
                length = int(stripped.split(b":", 1)[1].strip())
            except ValueError:
                return stripped, "jsonl"
            # Consume remaining headers until empty line
            while True:
                hdr = in_stream.readline()
                if not hdr or hdr in (b"\r\n", b"\n"):
                    break
            body = in_stream.read(length)
            if not body:
                return None, "content-length"
            return body, "content-length"

        return stripped, "jsonl"


def _write_stdio_message(out_stream: BinaryIO, payload: Any, framing: str) -> None:
    body = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if framing == "content-length":
        header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
        out_stream.write(header + body)
    else:
        out_stream.write(body + b"\n")
    out_stream.flush()


def run_stdio_server(api_url: Optional[str] = None, api_token: Optional[str] = None) -> None:
    """Start the MCP server over process stdin/stdout binary streams."""
    client = ModelVaultApiClient(base_url=api_url, api_token=api_token)
    server = ModelVaultMcpServer(api_client=client)
    server.serve_streams(sys.stdin.buffer, sys.stdout.buffer)


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Model Manager MCP JSON-RPC 2.0 stdio server")
    parser.add_argument(
        "--api-url",
        dest="api_url",
        default=None,
        help=f"Model Manager HTTP API base URL (default: env MODEL_VAULT_API_URL or {DEFAULT_API_URL})",
    )
    parser.add_argument(
        "--api-token",
        dest="api_token",
        default=None,
        help="Optional API token for NAS Docker auth (default: env MODEL_VAULT_API_TOKEN)",
    )
    args = parser.parse_args(argv)
    run_stdio_server(api_url=args.api_url, api_token=args.api_token)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
