"""Zero-dependency MCP (Model Context Protocol) JSON-RPC 2.0 stdio server.

Connects AI coding/3D agents to the local Model Manager HTTP API
(`http://127.0.0.1:17420/api/...`, overridable via `MODEL_VAULT_API_URL` or `--api-url`).

Supports both standard MCP newline-delimited JSON-RPC stdio framing and
LSP-style `Content-Length` framed stdio automatically.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import os
import re
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, BinaryIO, Dict, List, Optional, Sequence, Tuple

try:
    from PIL import Image as _PilImage, ImageOps as _PilImageOps, PngImagePlugin as _PilPng  # type: ignore

    _HAS_PILLOW = True
except ImportError:
    _PilImage = None  # type: ignore
    _PilImageOps = None  # type: ignore
    _PilPng = None  # type: ignore
    _HAS_PILLOW = False

from . import __version__
from .blake3_verify import blake3_hex_file

DEFAULT_API_URL = "http://127.0.0.1:17420"
DEFAULT_LOCAL_CACHE_URL = "http://127.0.0.1:17420"
LOCAL_CACHE_PROBE_TIMEOUT_S = 0.35
LOCAL_CACHE_READ_TIMEOUT_S = 2.0
LOCAL_CACHE_PROBE_TTL_S = 60.0
_DISABLE_LOCAL_CACHE_VALUES = frozenset({"1", "true", "yes", "on"})
_LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})
_SAFE_LOCAL_CACHE_LIST_PATHS = frozenset({
    "/api/v2/skills",
    "/api/v2/skills/search",
    "/api/v2/tools",
})
_RESERVED_SKILL_SLUGS = frozenset({"manifest", "updates", "sync", "search"})
_RESERVED_TOOL_SLUGS = frozenset({"local", "blobs"})
_RESERVED_BLOB_NAMES = frozenset({"download-bundle", "upload-bundle", "exists"})
_RE_SKILL_DETAIL = re.compile(r"^/api/v2/skills/([^/]+)$")
_RE_SKILL_FILE = re.compile(r"^/api/v2/skills/([^/]+)/file$")
_RE_TOOL_DETAIL = re.compile(r"^/api/v2/tools/([^/]+)$")
_RE_BLOB_GET = re.compile(r"^/api/blobs/([^/]+)$")

_LOCAL_CACHE_PROBE_LOCK = threading.Lock()
_LOCAL_CACHE_PROBE_CACHE: Dict[Tuple[str, str, bool], Tuple[float, Optional[str]]] = {}


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Prevent loopback edge-cache requests from following HTTP redirects."""

    def redirect_request(self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> None:
        return None


_LOCAL_CACHE_OPENER = urllib.request.build_opener(
    urllib.request.ProxyHandler({}),
    _NoRedirectHandler(),
)


def _local_cache_disabled() -> bool:
    return os.environ.get("MODEL_VAULT_DISABLE_LOCAL_CACHE", "").strip().lower() in _DISABLE_LOCAL_CACHE_VALUES


def _normalize_origin(raw_url: str) -> Optional[str]:
    text = (raw_url or "").strip()
    if not text:
        return None
    parts = urllib.parse.urlsplit(text)
    scheme = parts.scheme.lower()
    if scheme not in ("http", "https"):
        return None
    host = parts.hostname
    if not host:
        return None
    try:
        port = parts.port
    except ValueError:
        return None
    default_port = 80 if scheme == "http" else 443
    host_fmt = f"[{host}]" if ":" in host else host
    if port is not None and port != default_port:
        return f"{scheme}://{host_fmt}:{port}"
    return f"{scheme}://{host_fmt}"


def _is_loopback_url(raw_url: str) -> bool:
    text = (raw_url or "").strip()
    if not text:
        return False
    host = (urllib.parse.urlsplit(text).hostname or "").lower().strip("[]")
    return host in _LOOPBACK_HOSTS


def _classify_local_cache_path(method: str, path_or_url: str) -> Optional[str]:
    """Return 'list', 'item', or None if the request is not safe for local edge-cache reads."""
    if method.upper() != "GET":
        return None
    if not path_or_url.startswith("/") or path_or_url.startswith("//"):
        return None
    path_part = urllib.parse.urlsplit(path_or_url).path
    if "\\" in path_part:
        return None
    for seg in path_part.split("/"):
        if not seg:
            continue
        decoded = urllib.parse.unquote(seg)
        if decoded in (".", "..") or "/" in decoded or "\\" in decoded:
            return None
    if path_part in _SAFE_LOCAL_CACHE_LIST_PATHS:
        return "list"
    if path_part == "/api/v2/skill-lessons/search":
        return "item"
    m = _RE_SKILL_DETAIL.match(path_part)
    if m and urllib.parse.unquote(m.group(1)).lower() not in _RESERVED_SKILL_SLUGS:
        return "item"
    m = _RE_SKILL_FILE.match(path_part)
    if m and urllib.parse.unquote(m.group(1)).lower() not in _RESERVED_SKILL_SLUGS:
        return "item"
    m = _RE_TOOL_DETAIL.match(path_part)
    if m and urllib.parse.unquote(m.group(1)).lower() not in _RESERVED_TOOL_SLUGS:
        return "item"
    m = _RE_BLOB_GET.match(path_part)
    if m and urllib.parse.unquote(m.group(1)).lower() not in _RESERVED_BLOB_NAMES:
        return "item"
    return None


def _is_empty_cache_list_payload(path_or_url: str, payload: Any) -> bool:
    if isinstance(payload, list):
        return len(payload) == 0
    if not isinstance(payload, dict):
        return False
    path_part = urllib.parse.urlsplit(path_or_url).path
    if path_part in ("/api/v2/skills", "/api/v2/skills/search"):
        items = payload.get("skills")
        return isinstance(items, list) and len(items) == 0
    if path_part == "/api/v2/tools":
        bundles = payload.get("bundles")
        if isinstance(bundles, list):
            return len(bundles) == 0
        tools = payload.get("tools")
        return isinstance(tools, list) and len(tools) == 0
    return False


def _probe_local_json_get(base_url: str, path: str, user_agent: str) -> Optional[Dict[str, Any]]:
    req = urllib.request.Request(
        f"{base_url}{path}",
        headers={"Accept": "application/json", "User-Agent": user_agent},
        method="GET",
    )
    try:
        with _LOCAL_CACHE_OPENER.open(req, timeout=LOCAL_CACHE_PROBE_TIMEOUT_S) as resp:
            if getattr(resp, "status", 200) != 200:
                return None
            parsed = json.loads(resp.read().decode("utf-8", errors="replace"))
            return parsed if isinstance(parsed, dict) else None
    except Exception:
        return None


def _resolve_local_cache_context(
    primary_base_url: str,
    user_agent: str,
) -> Optional[Tuple[Tuple[str, str, bool], str]]:
    """Probe and cache (60s TTL) whether a safe local desktop edge cache can accelerate GET reads."""
    if _local_cache_disabled() or _is_loopback_url(primary_base_url):
        return None
    primary_origin = _normalize_origin(primary_base_url)
    if not primary_origin:
        return None
    env_local = os.environ.get("MODEL_VAULT_LOCAL_CACHE_URL", "").strip()
    explicit_local = bool(env_local)
    candidate_url = (env_local or DEFAULT_LOCAL_CACHE_URL).rstrip("/")
    candidate_origin = _normalize_origin(candidate_url)
    if not candidate_origin or candidate_origin == primary_origin:
        return None

    cache_key = (primary_origin, candidate_url, explicit_local)
    now = time.monotonic()
    with _LOCAL_CACHE_PROBE_LOCK:
        cached = _LOCAL_CACHE_PROBE_CACHE.get(cache_key)
        if cached is not None and now < cached[0]:
            return (cache_key, cached[1]) if cached[1] else None

    health = _probe_local_json_get(candidate_url, "/api/health", user_agent)
    resolved: Optional[str] = None
    if (
        isinstance(health, dict)
        and health.get("ok") is True
        and str(health.get("mode") or "").strip().lower() != "docker"
    ):
        mirror_status = _probe_local_json_get(candidate_url, "/api/v2/mirror/status", user_agent)
        if isinstance(mirror_status, dict):
            if explicit_local:
                resolved = candidate_url
            else:
                mirror_remote = str(
                    mirror_status.get("effectiveRemoteUrl")
                    or mirror_status.get("remoteUrl")
                    or ""
                ).strip()
                mirror_origin = _normalize_origin(mirror_remote) if mirror_remote else None
                if mirror_origin == primary_origin:
                    resolved = candidate_url

    with _LOCAL_CACHE_PROBE_LOCK:
        _LOCAL_CACHE_PROBE_CACHE[cache_key] = (time.monotonic() + LOCAL_CACHE_PROBE_TTL_S, resolved)
    return (cache_key, resolved) if resolved else None


def _invalidate_local_cache_entry(cache_key: Tuple[str, str, bool]) -> None:
    with _LOCAL_CACHE_PROBE_LOCK:
        _LOCAL_CACHE_PROBE_CACHE.pop(cache_key, None)


def _clear_local_cache_probe_cache() -> None:
    with _LOCAL_CACHE_PROBE_LOCK:
        _LOCAL_CACHE_PROBE_CACHE.clear()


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


class _McpRawToolResult:
    """Marker wrapper for MCP tools returning pre-built multimodal content blocks directly."""

    def __init__(self, content: List[Dict[str, Any]], is_error: bool = False) -> None:
        self.content = content
        self.is_error = is_error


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

    def _try_local_cache_get(
        self,
        path: str,
        *,
        accept: str,
        cache_kind: str,
    ) -> Optional[Tuple[bytes, str]]:
        """Attempt a token-free read-only GET against a verified local edge cache."""
        user_agent = f"{SERVER_NAME}/{__version__}"
        ctx = _resolve_local_cache_context(self.base_url, user_agent)
        if ctx is None:
            return None
        cache_key, local_base = ctx
        req = urllib.request.Request(
            f"{local_base}{path}",
            headers={"Accept": accept, "User-Agent": user_agent},
            method="GET",
        )
        try:
            with _LOCAL_CACHE_OPENER.open(req, timeout=LOCAL_CACHE_READ_TIMEOUT_S) as resp:
                if getattr(resp, "status", 200) != 200:
                    return None
                raw = resp.read()
                ctype = (resp.headers.get("Content-Type") or "application/octet-stream").split(";", 1)[0].strip().lower()
        except urllib.error.HTTPError:
            return None
        except (urllib.error.URLError, OSError, TimeoutError):
            _invalidate_local_cache_entry(cache_key)
            return None
        if cache_kind == "list":
            try:
                parsed = json.loads(raw.decode("utf-8", errors="replace")) if raw else []
            except json.JSONDecodeError:
                return None
            if _is_empty_cache_list_payload(path, parsed):
                return None
        return raw, ctype

    def request_raw(
        self,
        method: str,
        path: str,
        data: Optional[bytes] = None,
        content_type: Optional[str] = None,
        *,
        allow_local_cache: bool = True,
    ) -> Any:
        if allow_local_cache and data is None:
            cache_kind = _classify_local_cache_path(method, path)
            if cache_kind is not None:
                hit = self._try_local_cache_get(path, accept="application/json", cache_kind=cache_kind)
                if hit is not None:
                    raw_hit, _ = hit
                    if not raw_hit:
                        return {"ok": True}
                    text_hit = raw_hit.decode("utf-8", errors="replace")
                    try:
                        return json.loads(text_hit)
                    except json.JSONDecodeError:
                        return {"raw": text_hit}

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
        *,
        allow_local_cache: bool = True,
    ) -> Any:
        data: Optional[bytes] = None
        content_type: Optional[str] = None
        if payload is not None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            content_type = "application/json; charset=utf-8"
        return self.request_raw(
            method,
            path,
            data=data,
            content_type=content_type,
            allow_local_cache=allow_local_cache,
        )

    def request_bytes(
        self,
        method: str,
        path_or_url: str,
        *,
        allow_local_cache: bool = True,
    ) -> Tuple[bytes, str]:
        """Fetch raw binary bytes + Content-Type from the Model Manager API."""
        if allow_local_cache and not path_or_url.startswith(("http://", "https://")):
            cache_kind = _classify_local_cache_path(method, path_or_url)
            if cache_kind is not None:
                hit = self._try_local_cache_get(path_or_url, accept="*/*", cache_kind=cache_kind)
                if hit is not None:
                    return hit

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

        req = urllib.request.Request(url, headers=headers, method=method.upper())
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read()
                ctype = (resp.headers.get("Content-Type") or "application/octet-stream").split(";", 1)[0].strip().lower()
                return raw, ctype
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
                    f"HTTP {exc.code} [{error_code}] calling {method.upper()} {path_or_url}: {detail or exc.reason}\n"
                    f"{json.dumps(parsed_body, ensure_ascii=False)}"
                )
            else:
                msg = f"HTTP {exc.code} calling {method.upper()} {path_or_url}: {detail or exc.reason}"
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
                "markShadowSynced": {
                    "type": "boolean",
                    "description": (
                        "On export_shadow branches, record exported_from dependency and align "
                        "lastSyncedBaseCommitId to syncedSourceCommitId (or current upstream head)."
                    ),
                },
                "syncedSourceCommitId": {
                    "type": "string",
                    "description": (
                        "Optional upstream source commit ID to link when markShadowSynced is true."
                    ),
                },
                "generateGlbPreview": {
                    "type": "boolean",
                    "description": (
                        "On desktop hosts with Blender, non-fatally generate a CAS-backed .glb "
                        "preview sidecar for the commit's .blend file before returning."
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
        "name": "verify_commit_integrity",
        "description": (
            "Run lock-free bounded-parallel server-side BLAKE3 integrity verification for a single "
            "commit directly on NAS/local disk without downloading files over the network "
            "(POST /api/v2/commits/:id/verify). Returns hashVerified, composite manifestDigest, "
            "elapsedMs, and per-file actualBlake3 / verifiedSize / status."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "description": "Target commit / version ID to verify on disk.",
                },
                "mode": {
                    "type": "string",
                    "enum": ["full", "fast"],
                    "description": "Verification mode: 'full' (default) decompresses and recomputes BLAKE3 from disk; 'fast' checks file presence & raw lengths only (hashVerified=false).",
                    "default": "full",
                },
                "concurrency": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 4,
                    "description": "Optional bounded server worker thread count (1..4; defaults to auto-tuned for ARM64 NAS).",
                },
                "onlyPaths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional subset of relative paths within the commit to verify.",
                },
            },
            "required": ["commitId"],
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
    {
        "name": "index_parts",
        "description": (
            "Trigger M4 read-only part indexing on a commit (PMX material/bone groups and optional "
            "Blender .blend objects/collections/shape keys via background worker, excluding rigidbody/joint helpers) "
            "(POST /api/v2/parts/index)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "description": "Target commit/version ID to index (or provide assetId to auto-resolve head commit).",
                },
                "assetId": {
                    "type": "string",
                    "description": "Optional asset ID; if commitId is omitted, resolves its active/head commit automatically.",
                },
                "fileId": {
                    "type": "string",
                    "description": "Optional specific file ID or relPath inside the commit.",
                },
                "includeBlend": {
                    "type": "boolean",
                    "description": "Also invoke read-only Blender worker for .blend files when available (default: true).",
                    "default": True,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "search_parts",
        "description": (
            "Search indexed M4 wardrobe parts across PMX and Blender projects by keyword (`q`), slot "
            "(supports built-in & custom slot registry keys such as body/head/hair/top/bottom/outfit/shoes/"
            "accessory/material/physics/other/ears/tail), format (`pmx`|`blend`), character, or level "
            "(GET /api/v2/parts)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "q": {
                    "type": "string",
                    "description": "Optional keyword substring matching part name, display name, material, or tag.",
                },
                "query": {
                    "type": "string",
                    "description": "Alias for `q`.",
                },
                "slot": {
                    "type": "string",
                    "description": (
                        "Optional wardrobe slot filter (any validated registry slot key, e.g. "
                        "'head', 'body', 'hair', 'top', 'bottom', 'outfit', 'shoes', 'accessory', "
                        "'material', 'physics', 'ears', 'tail', 'other')."
                    ),
                },
                "character": {
                    "type": "string",
                    "description": "Optional character name filter.",
                },
                "format": {
                    "type": "string",
                    "enum": ["pmx", "blend"],
                    "description": "Optional source format filter ('pmx' or 'blend').",
                },
                "sourceFormat": {
                    "type": "string",
                    "enum": ["pmx", "blend"],
                    "description": "Alias for `format`.",
                },
                "level": {
                    "type": "string",
                    "enum": ["L1", "L2", "L3"],
                    "description": "Optional extraction maturity level filter.",
                },
                "includeExcluded": {
                    "type": "boolean",
                    "description": "Include manually excluded parts (default: false).",
                    "default": False,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "extract_part_asset",
        "description": (
            "Promote an indexed M4/L1 part occurrence into a standalone M7/L2 reusable Part Asset "
            "with preserved provenance and zero-copy CAS texture reuse "
            "(POST /api/v2/parts/:id/extract)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "partId": {
                    "type": "string",
                    "description": "Indexed part occurrence or wardrobe item ID.",
                },
                "partName": {
                    "type": "string",
                    "description": "Optional display name for the extracted standalone part asset.",
                },
                "name": {
                    "type": "string",
                    "description": "Alias for `partName`.",
                },
                "branchName": {
                    "type": "string",
                    "description": "Optional target branch name for the extracted part asset (default: 'main').",
                },
                "includeBlend": {
                    "type": "boolean",
                    "description": "Also extract isolated standalone .blend part via Blender worker when available (default: false).",
                    "default": False,
                },
            },
            "required": ["partId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "preview_audio_pairings",
        "description": (
            "Preview M5 VMD motion + WAV audio pairing candidates with BLAKE3 identity, "
            "durationDiffMs alignment, and sameNameConflict warnings "
            "(POST /api/v2/media/pairings/preview)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "description": "Target motion/media commit ID containing VMD/WAV files.",
                },
                "extraAudioCommitIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional additional audio commit IDs to match against.",
                },
                "projectCommitId": {
                    "type": "string",
                    "description": "Alias for `commitId`.",
                },
                "motionCommitId": {
                    "type": "string",
                    "description": "Alias for `commitId`.",
                },
                "audioCommitId": {
                    "type": "string",
                    "description": "Optional shorthand single audio commit ID appended to `extraAudioCommitIds`.",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "resolve_outfit_assembly",
        "description": (
            "Resolve M7/M8 outfit assembly dependencies, 4D compatibility (rig/textures/geometry/motion), "
            "slot conflicts, texture collisions, and allowed outputs before building "
            "(POST /api/v2/assemblies/resolve)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Outfit/assembly display name (default: '未命名搭配').",
                },
                "baseAssetId": {
                    "type": "string",
                    "description": "Optional shorthand base body asset ID (prepended as 'body' slot with baseCommitId).",
                },
                "baseCommitId": {
                    "type": "string",
                    "description": "Optional shorthand base body commit ID.",
                },
                "slots": {
                    "type": "array",
                    "description": "Assembly slot inputs [{ slot, assetId, commitId, assetName?, versionLabel?, characterName?, level?, parameters? }].",
                    "items": {
                        "type": "object",
                        "properties": {
                            "slot": {"type": "string"},
                            "assetId": {"type": "string"},
                            "commitId": {"type": "string"},
                            "targetAssetId": {"type": "string"},
                            "targetCommitId": {"type": "string"},
                            "assetName": {"type": "string"},
                            "versionLabel": {"type": "string"},
                            "characterName": {"type": "string"},
                            "level": {"type": "string"},
                            "parameters": {"type": "object"},
                        },
                        "required": ["slot"],
                    },
                },
                "requestedOutputs": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Requested output formats ('sources', 'pmx', 'blend'; default: ['sources', 'pmx', 'blend']).",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "build_outfit_assembly",
        "description": (
            "Build an M8 L3 assembled outfit (`sources` L2 ZIP, `pmx` L3 with libMMD verification, "
            "or `blend` L3 with Blender Pass-2 re-open & pose sanity verification) without mutating "
            "any source archive (POST /api/v2/assemblies/build)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "outfitCommitId": {
                    "type": "string",
                    "description": "Optional saved outfit commit ID (provide either outfitCommitId, resolveRequest, or slots).",
                },
                "resolveRequest": {
                    "type": "object",
                    "description": "Optional inline ResolveAssemblyRequest ({ name, slots, requestedOutputs }).",
                },
                "name": {
                    "type": "string",
                    "description": "Convenience shorthand outfit name (auto-wrapped into resolveRequest with slots).",
                },
                "baseAssetId": {
                    "type": "string",
                    "description": "Optional shorthand base body asset ID.",
                },
                "baseCommitId": {
                    "type": "string",
                    "description": "Optional shorthand base body commit ID.",
                },
                "slots": {
                    "type": "array",
                    "description": "Convenience shorthand slots [{ slot, assetId, commitId, ... }] (auto-wrapped into resolveRequest).",
                    "items": {"type": "object"},
                },
                "targetFormat": {
                    "type": "string",
                    "enum": ["sources", "pmx", "blend", "source_bundle"],
                    "description": "Build target format: 'sources', 'pmx', or 'blend' (default: 'sources').",
                    "default": "sources",
                },
                "runTestMotionCommitId": {
                    "type": "string",
                    "description": "Optional VMD commit ID to include in verification/compatibility check.",
                },
                "vmdCommitId": {
                    "type": "string",
                    "description": "Alias for `runTestMotionCommitId`.",
                },
                "saveAsAssetName": {
                    "type": "string",
                    "description": "Optional asset name to archive the built output into the vault.",
                },
                "allowTextureRewrite": {
                    "type": "boolean",
                    "description": "Allow renaming colliding texture paths during PMX assembly (default: false).",
                    "default": False,
                },
                "recipe": {
                    "type": "object",
                    "description": (
                        "Optional AssemblyRecipeV1 object ({ schemaVersion?, mode: 'free_compose'|'exact_restore'|'file_overlay', "
                        "baseSlot?, strictExactRestore?, blender?, pmx?, slots?, hooks? })."
                    ),
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "manage_part_slots",
        "description": (
            "List or save the extensible part slot registry (GET/PUT /api/v2/parts/slots). "
            "Built-in slots include body, head, top, bottom, outfit, shoes, hair, accessory, "
            "material, physics, and other; custom slots (e.g. ears, tail) must use lowercase "
            "keys matching ^[a-z0-9][a-z0-9_-]{0,31}$."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "save"],
                    "description": "'list' calls GET /api/v2/parts/slots; 'save' calls PUT /api/v2/parts/slots.",
                    "default": "list",
                },
                "slots": {
                    "type": "array",
                    "description": (
                        "Full PartSlotDefinition list to persist when action='save' "
                        "([{ key, label, role: 'base'|'exclusive'|'multi', keywords?, defaultDrawOrder?, builtin? }])."
                    ),
                    "items": {
                        "type": "object",
                        "properties": {
                            "key": {"type": "string"},
                            "label": {"type": "string"},
                            "role": {"type": "string", "enum": ["base", "exclusive", "multi"]},
                            "keywords": {"type": "array", "items": {"type": "string"}},
                            "defaultDrawOrder": {"type": "integer"},
                            "builtin": {"type": "boolean"},
                        },
                        "required": ["key", "label", "role"],
                    },
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "verify_assembly_consistency",
        "description": (
            "Run Pass-2 assembly consistency verification for a commit's .blend (drivers, shape keys, "
            "pose sanity checks, and optional reference parity) or pure-Rust PMX integrity verification "
            "(POST /api/v2/commits/:id/verify-assembly)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Target commit/version ID to verify.",
                },
                "fileId": {
                    "type": "string",
                    "description": "Optional specific file ID inside the commit.",
                },
                "expectObjects": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional list of expected object names.",
                },
                "referenceCommitId": {
                    "type": "string",
                    "description": "Optional reference commit ID for parity comparison.",
                },
                "referenceFileId": {
                    "type": "string",
                    "description": "Optional reference file ID inside referenceCommitId.",
                },
                "referenceBlendPath": {
                    "type": "string",
                    "description": "Optional local reference .blend path for vertex/topology/UV/weight/shape-key/driver parity.",
                },
                "poseTestBones": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional bone names to test rotation deformation and NaN vertex checks.",
                },
                "maxVertexDelta": {
                    "type": "number",
                    "description": "Optional L2 vertex delta tolerance for reference parity (default 1e-4).",
                },
                "checkDrivers": {
                    "type": "boolean",
                    "description": "Audit object/mesh/shape-key/armature drivers (default: true).",
                    "default": True,
                },
                "checkShapeKeys": {
                    "type": "boolean",
                    "description": "Audit Basis presence, NaN/Inf deltas, and sample evaluation (default: true).",
                    "default": True,
                },
            },
            "required": ["commitId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "list_categories",
        "description": (
            "List all custom library groups/categories (name, parentId, kind, color, icon, "
            "assetCount) and multi-category asset memberships (GET /api/v2/categories)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "description": "Optional category kind filter (e.g. 'custom', 'character', 'part', 'motion', 'audio', 'scene', 'outfit').",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "assign_asset_categories",
        "description": (
            "Assign an asset to one or more custom library groups and/or update its custom "
            "assetKind without touching files or changing asset ID (PUT /api/v2/assets/:id/categories); "
            "also supports creating a new custom group (POST /api/v2/categories) via createCategory."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target asset ID (required unless only creating a category via createCategory).",
                },
                "categoryIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Full list of custom category IDs to assign to this asset.",
                },
                "assetKind": {
                    "type": "string",
                    "description": "Optional custom asset kind/type (e.g. 'model', 'part', 'motion', 'audio', 'scene', 'outfit', 'reference', or user custom type).",
                },
                "createCategory": {
                    "type": "object",
                    "description": "Optional new custom group to create via POST /api/v2/categories (if assetId is also provided, automatically appends the new group's ID to categoryIds).",
                    "properties": {
                        "name": {"type": "string"},
                        "parentId": {"type": "string"},
                        "kind": {"type": "string"},
                        "color": {"type": "string"},
                        "icon": {"type": "string"},
                        "sortOrder": {"type": "integer"},
                    },
                    "required": ["name"],
                    "additionalProperties": False,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "list_references",
        "description": (
            "Search and filter the dedicated Reference Image / Concept & 3-View Library "
            "(character turnaround sheets, concept art, outfit/hair/face/prop references) "
            "(GET /api/v2/references)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "q": {
                    "type": "string",
                    "description": "Optional keyword matching title, characterName, notes, tag, or image filename.",
                },
                "query": {
                    "type": "string",
                    "description": "Alias for `q`.",
                },
                "character": {
                    "type": "string",
                    "description": "Optional character name filter (e.g. '安克雷奇').",
                },
                "skin": {
                    "type": "string",
                    "description": "Optional skin sub-classification filter (e.g. '睡衣', or '__none__' for unassigned skin).",
                },
                "refType": {
                    "type": "string",
                    "enum": ["turnaround", "concept", "outfit", "hair", "face", "prop", "other"],
                    "description": "Optional reference sheet category filter.",
                },
                "tag": {
                    "type": "string",
                    "description": "Optional tag filter.",
                },
                "categoryId": {
                    "type": "string",
                    "description": "Optional custom group/category ID filter.",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "create_reference_set",
        "description": (
            "Create a new Reference Image / Concept & 3-View set (POST /api/v2/references) "
            "and optionally archive local PNG/JPEG/WebP/BMP images read-only over HTTP "
            "(POST /api/v2/references/:id/images) directly into the vault without requiring SMB."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Reference set title (e.g. '安克雷奇 · 睡衣三视图').",
                },
                "characterName": {
                    "type": "string",
                    "description": "Optional associated character name.",
                },
                "skinName": {
                    "type": "string",
                    "description": "Optional associated skin sub-classification (e.g. '睡衣', '赛车服').",
                },
                "refType": {
                    "type": "string",
                    "enum": ["turnaround", "concept", "outfit", "hair", "face", "prop", "other"],
                    "description": "Reference category (default: 'concept').",
                    "default": "concept",
                },
                "tags": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional list of tags (e.g. ['三视图', '睡衣', '官方设定']).",
                },
                "notes": {
                    "type": "string",
                    "description": "Optional sculptor/artist notes.",
                },
                "categoryIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional custom library category IDs to bind.",
                },
                "imagePaths": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": (
                        "Optional local PC image file paths (PNG/JPEG/WebP/BMP) read-only uploaded "
                        "over HTTP via POST /api/v2/references/:id/images after set creation."
                    ),
                },
                "sourceDir": {
                    "type": "string",
                    "description": "Optional server-accessible folder path containing reference images.",
                },
                "sourceFiles": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional server-accessible image file paths.",
                },
                "message": {
                    "type": "string",
                    "description": "Optional initial version commit message.",
                },
            },
            "required": ["title"],
            "additionalProperties": False,
        },
    },
    {
        "name": "upload_reference_image",
        "description": (
            "Read a local PNG/JPEG/WebP/BMP image file read-only and upload it into an existing "
            "Reference Image set (POST /api/v2/references/:id/images) with auto Content-Type "
            "and fileName, deduplicating identical BLAKE3 hashes in CAS."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "imagePath": {
                    "type": "string",
                    "description": "Absolute local path to a PNG, JPEG, WebP, or BMP image.",
                },
                "fileName": {
                    "type": "string",
                    "description": "Optional stored filename override (defaults to basename of imagePath).",
                },
                "message": {
                    "type": "string",
                    "description": "Optional commit message for this image addition.",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional explicit version label for the new reference commit (e.g. 'v2').",
                },
                "replaceExisting": {
                    "type": "boolean",
                    "description": (
                        "When true and an image with the same filename (case-insensitive) exists in the "
                        "current version, replace it in the new commit instead of disambiguating to name_2.ext "
                        "(prior version retains the original blob untouched; default: false)."
                    ),
                    "default": False,
                },
            },
            "required": ["assetId", "imagePath"],
            "additionalProperties": False,
        },
    },
    {
        "name": "update_reference_meta",
        "description": (
            "Update metadata for a Reference Image set (title, characterName, refType, tags, "
            "notes, and/or categoryIds) without touching image blobs (PATCH /api/v2/references/:id)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "title": {
                    "type": "string",
                    "description": "Optional updated title.",
                },
                "characterName": {
                    "type": "string",
                    "description": "Optional updated character name.",
                },
                "skinName": {
                    "type": "string",
                    "description": "Optional updated skin sub-classification (pass '' to clear).",
                },
                "refType": {
                    "type": "string",
                    "enum": ["turnaround", "concept", "outfit", "hair", "face", "prop", "other"],
                    "description": "Optional updated reference type.",
                },
                "tags": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional replacement list of tags.",
                },
                "notes": {
                    "type": "string",
                    "description": "Optional updated notes.",
                },
                "categoryIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional replacement list of custom category IDs.",
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "delete_reference_image",
        "description": (
            "Remove one image from the current version of a reference set. "
            "The server creates a new version and keeps the image in older versions. "
            "Use list_references to identify the assetId and the current images[].fileId. "
            "Call only when the user has authorized removing that image."
        ),
        "annotations": {"readOnlyHint": False, "destructiveHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {"type": "string", "minLength": 1},
                "fileId": {"type": "string", "minLength": 1},
            },
            "required": ["assetId", "fileId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "delete_reference_set",
        "description": (
            "Permanently delete one reference set and its entire version history. "
            "Identify the exact set with list_references and ask the user to confirm "
            "that permanent deletion before setting confirmPermanentDeletion to true."
        ),
        "annotations": {"readOnlyHint": False, "destructiveHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {"type": "string", "minLength": 1},
                "confirmPermanentDeletion": {
                    "type": "boolean",
                    "enum": [True],
                    "description": "True only after the user explicitly confirms permanent deletion.",
                },
            },
            "required": ["assetId", "confirmPermanentDeletion"],
            "additionalProperties": False,
        },
    },
    {
        "name": "get_reference_image",
        "description": (
            "Fetch a single image from a Reference Image set (current or any historical `versionId`) "
            "on demand and return it as a standard MCP multimodal image content block (`type: 'image'`, "
            "deterministic EXIF-stripped encoding for KV/prompt cache stability) plus compact metadata. "
            "Use after lightweight `list_references` / `list_reference_versions` / `get_reference_version` "
            "so listings never bloat context with base64."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "ref": {
                    "type": "string",
                    "description": (
                        "Optional compact or legacy mmd-vault:// AI reference URI (e.g. "
                        "'mmd-vault://r/7f8e9a0b/a1b2c3d4' or legacy 'mmd-vault://reference/...'). "
                        "When provided, resolves assetId, versionId, and fileId automatically inside the vault service."
                    ),
                },
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId returned by list_references (optional when 'ref' is provided).",
                },
                "versionId": {
                    "type": "string",
                    "description": (
                        "Optional historical versionId (from list_reference_versions or mmd-vault://reference/... URI); "
                        "when provided, fetches that exact historical snapshot via GET /api/v2/references/:id/versions/:versionId."
                    ),
                },
                "fileId": {
                    "type": "string",
                    "description": "Optional specific image fileId within the reference set/version.",
                },
                "fileName": {
                    "type": "string",
                    "description": "Optional image fileName (or relPath) match when fileId is omitted.",
                },
                "imageIndex": {
                    "type": "integer",
                    "description": "0-based fallback index when fileId and fileName are omitted (default: 0).",
                    "default": 0,
                    "minimum": 0,
                },
                "maxWidth": {
                    "type": "integer",
                    "description": "Maximum longest-edge pixels (clamped 128..4096, default: 1024; never upscales).",
                    "default": 1024,
                    "minimum": 128,
                    "maximum": 4096,
                },
                "format": {
                    "type": "string",
                    "enum": ["jpeg", "png"],
                    "description": "Output encoding format (default: 'jpeg'; composites RGBA onto white #ffffff for lineart visibility).",
                    "default": "jpeg",
                },
                "quality": {
                    "type": "integer",
                    "description": "JPEG quality (clamped 50..95, default: 85; ignored for PNG).",
                    "default": 85,
                    "minimum": 50,
                    "maximum": 95,
                },
                "original": {
                    "type": "boolean",
                    "description": "Return raw original bytes unmodified when PNG/JPEG/WebP and <= 8 MiB (default: false).",
                    "default": False,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "list_reference_versions",
        "description": (
            "List all historical versions of a Reference Image set as lightweight text metadata "
            "(versionId, versionLabel, message, isCurrent, isRelease, imageCount, totalBytes, "
            "createdAt, fileNames; ZERO base64) (GET /api/v2/references/:id/versions)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "get_reference_version",
        "description": (
            "Inspect full metadata and image list (fileId, fileName, blake3Hash, width, height, "
            "format, url; ZERO base64) for any specific historical version of a Reference Image set "
            "(GET /api/v2/references/:id/versions/:versionId)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "versionId": {
                    "type": "string",
                    "description": "Historical versionId from list_reference_versions.",
                },
            },
            "required": ["assetId", "versionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "create_reference_version",
        "description": (
            "Create a named immutable snapshot version cloning the current images of a Reference "
            "Image set (POST /api/v2/references/:id/versions)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional explicit version label (e.g. 'v2.0-定稿'); auto-increments if omitted.",
                },
                "message": {
                    "type": "string",
                    "description": "Optional snapshot changelog or review note.",
                },
                "isRelease": {
                    "type": "boolean",
                    "description": "Mark this snapshot as a formal release/approved sheet (default: false).",
                    "default": False,
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "update_reference_version",
        "description": (
            "Update annotation metadata (versionLabel, message, isRelease) on an existing "
            "Reference Image version without altering its immutable image files "
            "(PATCH /api/v2/references/:id/versions/:versionId)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "versionId": {
                    "type": "string",
                    "description": "Target versionId to annotate.",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional updated version label.",
                },
                "message": {
                    "type": "string",
                    "description": "Optional updated version message/note.",
                },
                "isRelease": {
                    "type": "boolean",
                    "description": "Optional updated formal release flag.",
                },
            },
            "required": ["assetId", "versionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "restore_reference_version",
        "description": (
            "Non-destructively roll back a Reference Image set to a historical version by creating "
            "a new current commit copying all images from versionId (preserves all prior history) "
            "(POST /api/v2/references/:id/versions/:versionId/restore)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "description": "Target reference set assetId.",
                },
                "versionId": {
                    "type": "string",
                    "description": "Historical versionId to restore from.",
                },
                "versionLabel": {
                    "type": "string",
                    "description": "Optional explicit version label for the new restored commit.",
                },
                "message": {
                    "type": "string",
                    "description": "Optional changelog message (defaults server-side to '恢复自版本 <oldLabel>').",
                },
            },
            "required": ["assetId", "versionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "prune_version_history",
        "description": (
            "Preview (dryRun=true) or permanently delete selected old historical versions of a model "
            "asset or reference image set to reclaim unreferenced CAS storage while strictly protecting "
            "branch heads, tags, formal releases, active versions, workspaces, shelves, dependencies, "
            "outfits, media tracks, active leases, and all files/chunks shared with surviving versions "
            "or other assets (POST /api/v2/assets/:id/versions/delete). Does NOT touch local user "
            "download directories. Always run dryRun=true first and obtain explicit user confirmation "
            "before setting dryRun=false and confirmPermanentDeletion=true."
        ),
        "annotations": {"readOnlyHint": False, "destructiveHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Stable asset ID or legacy variant ID (works for both models and reference sets).",
                },
                "versionIds": {
                    "type": "array",
                    "items": {"type": "string", "minLength": 1},
                    "minItems": 1,
                    "description": "Explicit list of historical version/commit IDs to preview or delete.",
                },
                "dryRun": {
                    "type": "boolean",
                    "description": "When true (default), only previews deletable/protected status and reclaimable bytes without modifying data.",
                    "default": True,
                },
                "skipProtected": {
                    "type": "boolean",
                    "description": "When true during execution, skip protected versions and delete only deletable ones (default: false, which rejects the request if any selected version is protected).",
                    "default": False,
                },
                "runGc": {
                    "type": "boolean",
                    "description": "Immediately sweep newly unreferenced CAS blobs/chunks after deleting versions (default: true).",
                    "default": True,
                },
                "confirmPermanentDeletion": {
                    "type": "boolean",
                    "description": "Must be true when dryRun is false, only after the user explicitly confirms permanent deletion.",
                    "default": False,
                },
            },
            "required": ["assetId", "versionIds"],
            "additionalProperties": False,
        },
    },
    {
        "name": "run_vault_gc",
        "description": (
            "Preview (dryRun=true) or execute root-tracing garbage collection to reclaim unreferenced "
            "CAS objects/chunks, unreachable commits from deleted branches, stale disk orphans, expired "
            "download archives, and orphan cached thumbnails (POST /api/v2/vault/gc). Protects all live "
            "branch/tag refs, formal releases, safety backups, workspaces, shelves, outbox, dependencies, "
            "and active leases. Requires confirmPermanentDeletion=true when dryRun=false."
        ),
        "annotations": {"readOnlyHint": False, "destructiveHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "dryRun": {
                    "type": "boolean",
                    "description": "When true (default), only previews reclaimable items and bytes without deleting anything.",
                    "default": True,
                },
                "confirmPermanentDeletion": {
                    "type": "boolean",
                    "description": "Must be true when dryRun is false, only after explicit user confirmation.",
                    "default": False,
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "resolve_ai_ref",
        "description": (
            "Resolve any compact (mmd-vault://r/..., a/..., v/..., m/..., p/...) or legacy "
            "(mmd-vault://reference/..., asset/..., version/..., media/..., part/...) AI reference "
            "URI or full copied reference line directly inside the vault service into exact full "
            "IDs (assetId, variantId, versionId, fileId, blake3Hash, url) with zero external dependencies "
            "(POST /api/v2/refs/resolve)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "ref": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Compact or legacy mmd-vault:// URI (or full copied AI reference string).",
                },
            },
            "required": ["ref"],
            "additionalProperties": False,
        },
    },
    {
        "name": "list_branch_compositions",
        "description": (
            "List composable derivative branch bindings and downstream dependent branches for an asset "
            "(including live driftStatus, base labels, bound slots, and outdatedSlots) "
            "(GET /api/v2/assets/:id/branch-compositions)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Stable asset ID or legacy variant ID.",
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "configure_branch_composition",
        "description": (
            "Create or update a branch composition binding that links a non-main branch to an "
            "upstream base branch and ordered part layers/overlays (PUT /api/v2/assets/:id/branch-compositions), "
            "or unbind composition metadata while preserving the branch and commits when "
            "deleteCompositionId is provided (DELETE /api/v2/assets/:id/branch-compositions/:comp_id)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Target asset ID owning the derivative branch.",
                },
                "deleteCompositionId": {
                    "type": "string",
                    "description": (
                        "Optional composition ID to unbind/delete via DELETE "
                        "/api/v2/assets/:id/branch-compositions/:comp_id (preserves branch ref and commits)."
                    ),
                },
                "branchName": {
                    "type": "string",
                    "description": "Derivative branch name (e.g. 'hair/披发' or 'outfit/睡衣'); required when not deleting.",
                },
                "baseAssetId": {
                    "type": "string",
                    "description": "Upstream base asset ID (defaults to same assetId when omitted).",
                },
                "baseBranchName": {
                    "type": "string",
                    "description": "Upstream base branch name to track (default: 'main').",
                    "default": "main",
                },
                "composeMode": {
                    "type": "string",
                    "enum": ["auto", "file_overlay", "pmx_assemble", "blend_assemble"],
                    "description": "Composition engine mode (default: 'auto').",
                    "default": "auto",
                },
                "autoSync": {
                    "type": "boolean",
                    "description": "Automatically propagate conflict-free updates when the base branch advances (default: false).",
                    "default": False,
                },
                "preserveLocalOverlays": {
                    "type": "boolean",
                    "description": "Preserve branch-local file overlays during 3-way composition (default: true).",
                    "default": True,
                },
                "slots": {
                    "type": "array",
                    "description": (
                        "Ordered composable part layers/slots attached to this branch "
                        "(L2 part_asset, L1 part_occurrence, or branch_overlay)."
                    ),
                    "items": {
                        "type": "object",
                        "properties": {
                            "slot": {"type": "string"},
                            "ordinal": {"type": "integer"},
                            "sourceKind": {
                                "type": "string",
                                "enum": ["part_asset", "part_occurrence", "branch_overlay"],
                            },
                            "targetAssetId": {"type": "string"},
                            "targetBranchName": {"type": "string"},
                            "pinnedCommitId": {"type": "string"},
                            "trackingMode": {
                                "type": "string",
                                "enum": ["follow_branch", "pinned_commit"],
                            },
                            "partOccurrenceId": {"type": "string"},
                            "overlayPaths": {"type": "array", "items": {"type": "string"}},
                            "stripBaseMaterials": {"type": "array", "items": {"type": "string"}},
                            "allowTextureRewrite": {"type": "boolean"},
                            "enabled": {"type": "boolean"},
                            "notes": {"type": "string"},
                        },
                        "required": ["slot"],
                    },
                },
                "createBranchFromBase": {
                    "type": "boolean",
                    "description": "Create the branch pointer from base head (or fromCommitId) if it does not exist yet.",
                    "default": False,
                },
                "fromCommitId": {
                    "type": "string",
                    "description": "Optional starting commit ID when creating the branch.",
                },
                "autoExtractL1": {
                    "type": "boolean",
                    "description": "Automatically extract L1 part_occurrence slots into reusable L2 part assets.",
                    "default": True,
                },
                "runInitialSync": {
                    "type": "boolean",
                    "description": "Immediately synthesize and commit an initial composed snapshot after binding.",
                    "default": False,
                },
                "branchRole": {
                    "type": "string",
                    "enum": ["source", "export_shadow"],
                    "description": (
                        "Composition role: 'source' (default BL/MD composable derivative branch) or "
                        "'export_shadow' (PMX export shadow branch; forces autoSync=false and skips "
                        "automatic overwrites)."
                    ),
                    "default": "source",
                },
                "sourceCommitId": {
                    "type": "string",
                    "description": (
                        "Optional upstream source commit ID to record as exported_from when "
                        "branchRole is 'export_shadow'."
                    ),
                },
                "recipe": {
                    "type": "object",
                    "description": (
                        "Optional AssemblyRecipeV1 object ({ schemaVersion?, mode: 'free_compose'|'exact_restore'|'file_overlay', "
                        "baseSlot?, strictExactRestore?, blender?, pmx?, slots?, hooks? })."
                    ),
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "mark_shadow_synced",
        "description": (
            "Manually align an export_shadow branch composition after re-exporting PMX from the "
            "upstream BL/MD source commit: upserts the exported_from dependency and updates "
            "lastSyncedBaseCommitId/lastSyncedBranchCommitId "
            "(POST /api/v2/branch-compositions/:comp_id/mark-synced)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "compositionId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Branch composition ID of the export_shadow branch.",
                },
                "sourceCommitId": {
                    "type": "string",
                    "description": (
                        "Optional upstream source commit ID (defaults to current HEAD of the "
                        "upstream source branch)."
                    ),
                },
                "shadowCommitId": {
                    "type": "string",
                    "description": (
                        "Optional shadow branch commit ID (defaults to current HEAD of the "
                        "shadow branch)."
                    ),
                },
                "message": {
                    "type": "string",
                    "description": "Optional sync alignment note recorded in lastSyncMessage.",
                },
            },
            "required": ["compositionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "get_commit_preview_sources",
        "description": (
            "Fetch headless-safe 3D preview sources for a commit, including PMX files, .blend "
            "files with CAS-backed .glb sidecar metadata, linked PMX export shadow branches, and "
            "upstream source commit info (GET /api/v2/commits/:commit_id/preview-sources)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Target commit / version ID to inspect preview sources for.",
                },
            },
            "required": ["commitId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "generate_commit_preview_glb",
        "description": (
            "Desktop-only: generate (or return cached) CAS-backed .glb 3D preview sidecar for "
            "a commit's .blend file using Blender in memory without mutating source files "
            "(POST /api/v2/commits/:commit_id/preview-glb)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "commitId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Target commit / version ID containing the .blend file.",
                },
                "fileId": {
                    "type": "string",
                    "description": "Optional specific .blend file ID within the commit.",
                },
                "force": {
                    "type": "boolean",
                    "description": "Regenerate even if a cached .glb sidecar already exists (default: false).",
                    "default": False,
                },
                "maxTextureSize": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Optional max texture edge size in pixels (0 disables downscaling).",
                },
                "imageFormat": {
                    "type": "string",
                    "enum": ["WEBP", "JPEG", "AUTO"],
                    "description": "Optional embedded image format for preview export ('WEBP', 'JPEG', or 'AUTO').",
                },
            },
            "required": ["commitId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "preview_branch_sync",
        "description": (
            "Dry-run an upstream base/part sync for a composed derivative branch, returning "
            "old/new base commits, effective compose mode, file changes, 3-way conflicts, "
            "slot updates, PMX compatibility checks, requiresDesktopRebuild, and warnings "
            "(POST /api/v2/branch-compositions/:comp_id/preview-sync)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "compositionId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Branch composition ID.",
                },
                "overrideComposeMode": {
                    "type": "string",
                    "enum": ["auto", "file_overlay", "pmx_assemble", "blend_assemble"],
                    "description": "Optional compose mode override for this preview.",
                },
                "allowTextureRewrite": {
                    "type": "boolean",
                    "description": "Allow renaming colliding texture paths during PMX assembly preview.",
                },
            },
            "required": ["compositionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "sync_branch_composition",
        "description": (
            "Execute a branch composition sync, synthesizing a new commit on the derivative branch "
            "(with 2-parent DAG merge edge for same-asset base tracking), optionally applying "
            "per-file conflict resolutions and cascading to downstream autoSync child branches "
            "(POST /api/v2/branch-compositions/:comp_id/sync)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "compositionId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Branch composition ID.",
                },
                "resolutions": {
                    "type": "object",
                    "description": "Optional per-file conflict resolutions mapping relPath -> 'base' or 'branch'.",
                    "additionalProperties": {
                        "type": "string",
                        "enum": ["base", "branch"],
                    },
                },
                "overrideComposeMode": {
                    "type": "string",
                    "enum": ["auto", "file_overlay", "pmx_assemble", "blend_assemble"],
                    "description": "Optional compose mode override for this sync.",
                },
                "message": {
                    "type": "string",
                    "description": "Optional commit message for the synthesized sync commit.",
                },
                "allowTextureRewrite": {
                    "type": "boolean",
                    "description": "Allow renaming colliding texture paths during PMX assembly.",
                },
                "cascadeAutoSync": {
                    "type": "boolean",
                    "description": "Cascade sync to downstream child branches with autoSync=true (default: true).",
                    "default": True,
                },
                "recipe": {
                    "type": "object",
                    "description": (
                        "Optional AssemblyRecipeV1 override for this sync (forwarded as overrideRecipe: "
                        "{ mode: 'free_compose'|'exact_restore'|'file_overlay', baseSlot?, blender?, pmx?, slots?, hooks? })."
                    ),
                },
            },
            "required": ["compositionId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "propagate_base_updates",
        "description": (
            "Batch-propagate upstream base branch updates topologically across all or selected "
            "outdated dependent branches, returning per-branch outcomes "
            "(synced/skipped/conflict/needs_desktop_rebuild/error) "
            "(POST /api/v2/assets/:id/propagate-sync)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "assetId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Base asset ID whose dependent branches should sync.",
                },
                "baseBranchName": {
                    "type": "string",
                    "description": "Upstream base branch name (default: 'main').",
                    "default": "main",
                },
                "compositionIds": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional subset of composition IDs to sync.",
                },
                "onlyAutoSync": {
                    "type": "boolean",
                    "description": "Restrict batch sync to dependents with autoSync=true (default: false).",
                    "default": False,
                },
                "message": {
                    "type": "string",
                    "description": "Optional commit message prefix for generated sync commits.",
                },
            },
            "required": ["assetId"],
            "additionalProperties": False,
        },
    },
    {
        "name": "list_saved_assemblies",
        "description": (
            "List saved standalone outfit/scene assemblies together with their latest commit's "
            "assembly_slots and dependencies (GET /api/v2/assemblies)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["outfit", "scene"],
                    "description": "Optional filter by standalone assembly kind ('outfit' or 'scene').",
                },
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "update_part_binding",
        "description": (
            "Update manual curation metadata for an indexed M4 wardrobe part occurrence "
            "(displayName, slot, groupKey, excluded, reviewState, compatibleChars, tags, notes, "
            "or linked partAssetId) (PATCH /api/v2/parts/:id/binding)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "partId": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Indexed part occurrence or wardrobe item ID.",
                },
                "partAssetId": {
                    "type": "string",
                    "description": "Optional linked standalone L2 part asset ID.",
                },
                "displayName": {
                    "type": "string",
                    "description": "Optional display name override.",
                },
                "slot": {
                    "type": "string",
                    "description": (
                        "Optional wardrobe slot reassignment (any validated registry slot key, e.g. "
                        "'head', 'body', 'hair', 'top', 'bottom', 'outfit', 'shoes', 'accessory', "
                        "'material', 'physics', 'ears', 'tail', 'other')."
                    ),
                },
                "groupKey": {
                    "type": "string",
                    "description": "Optional grouping key.",
                },
                "excluded": {
                    "type": "boolean",
                    "description": "Whether to exclude this part from wardrobe searches.",
                },
                "reviewState": {
                    "type": "string",
                    "enum": ["auto", "confirmed", "excluded", "needs_rebind"],
                    "description": "Optional manual review state.",
                },
                "compatibleChars": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional replacement list of compatible character names.",
                },
                "tags": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Optional replacement list of part tags.",
                },
                "notes": {
                    "type": "string",
                    "description": "Optional curation notes.",
                },
            },
            "required": ["partId"],
            "additionalProperties": False,
        },
    },
]


VALID_REFERENCE_TYPES = ("turnaround", "concept", "outfit", "hair", "face", "prop", "other")
MAX_ORIGINAL_MCP_IMAGE_BYTES = 8 * 1024 * 1024
_SLOT_KEY_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")
_HOOK_FILENAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}\.py$")
VALID_HOOK_KEYS = ("preMerge", "postMerge", "postVerify")
VALID_PART_SLOT_ROLES = ("base", "exclusive", "multi")
VALID_ASSEMBLY_RECIPE_MODES = ("free_compose", "exact_restore", "file_overlay")
VALID_ARMATURE_MERGE_POLICIES = ("merge_incremental_bones", "rebind_only", "keep_separate")
VALID_PMX_TEXTURE_POLICIES = ("preserve_aliases", "dedup", "rewrite_on_collision")
VALID_PMX_DISPLAY_FRAME_POLICIES = ("merge_by_name", "prefix")


def _validate_slot_key(raw_key: Any) -> str:
    if not isinstance(raw_key, str):
        raise ValueError("Slot key must be a string")
    key = raw_key.strip().lower()
    if not _SLOT_KEY_RE.match(key):
        raise ValueError(
            f"Invalid slot key '{raw_key}' (must match ^[a-z0-9][a-z0-9_-]{{0,31}}$)"
        )
    return key


def _validate_part_slots_payload(raw_slots: Any) -> List[Dict[str, Any]]:
    if not isinstance(raw_slots, list) or not raw_slots:
        raise ValueError("'slots' must be a non-empty array of PartSlotDefinition objects")
    if len(raw_slots) > 64:
        raise ValueError("At most 64 part slots are allowed")
    seen_keys: set[str] = set()
    normalized: List[Dict[str, Any]] = []
    for idx, entry in enumerate(raw_slots):
        if not isinstance(entry, dict):
            raise ValueError(f"slots[{idx}] must be an object")
        key = _validate_slot_key(entry.get("key"))
        if key in seen_keys:
            raise ValueError(f"Duplicate slot key '{key}'")
        seen_keys.add(key)

        raw_label = entry.get("label")
        if not isinstance(raw_label, str) or not raw_label.strip():
            raise ValueError(f"slots[{idx}].label must be a non-empty string")
        label = raw_label.strip()
        if len(label) > 64:
            raise ValueError(f"slots[{idx}].label exceeds 64 characters")

        role = str(entry.get("role") or "").strip().lower()
        if role not in VALID_PART_SLOT_ROLES:
            raise ValueError(
                f"slots[{idx}].role '{role}' invalid (expected one of {', '.join(VALID_PART_SLOT_ROLES)})"
            )

        slot_obj: Dict[str, Any] = {
            "key": key,
            "label": label,
            "role": role,
        }
        if entry.get("keywords") is not None:
            raw_kw = entry["keywords"]
            if not isinstance(raw_kw, list):
                raise ValueError(f"slots[{idx}].keywords must be a list of strings")
            dedup_kw: List[str] = []
            seen_kw: set[str] = set()
            for kw in raw_kw:
                k_norm = str(kw).strip().lower()
                if not k_norm:
                    continue
                if len(k_norm) > 48:
                    raise ValueError(f"slots[{idx}].keywords entry '{k_norm}' exceeds 48 characters")
                if k_norm not in seen_kw:
                    seen_kw.add(k_norm)
                    dedup_kw.append(k_norm)
            if len(dedup_kw) > 64:
                raise ValueError(f"slots[{idx}].keywords exceeds 64 entries")
            slot_obj["keywords"] = dedup_kw
        if entry.get("defaultDrawOrder") is not None:
            raw_ord = entry["defaultDrawOrder"]
            if isinstance(raw_ord, bool) or not isinstance(raw_ord, int):
                raise ValueError(f"slots[{idx}].defaultDrawOrder must be an integer")
            slot_obj["defaultDrawOrder"] = raw_ord
        if entry.get("builtin") is not None:
            slot_obj["builtin"] = bool(entry["builtin"])
        normalized.append(slot_obj)
    return normalized


def _validate_assembly_recipe(raw_recipe: Any) -> Dict[str, Any]:
    if not isinstance(raw_recipe, dict):
        raise ValueError("'recipe' must be an object (AssemblyRecipeV1)")
    recipe = dict(raw_recipe)
    if recipe.get("schemaVersion") is not None:
        sv = recipe["schemaVersion"]
        if isinstance(sv, bool) or not isinstance(sv, int) or sv < 1:
            raise ValueError("recipe.schemaVersion must be a positive integer")
    if recipe.get("mode") is not None:
        mode = str(recipe["mode"]).strip().lower()
        if mode not in VALID_ASSEMBLY_RECIPE_MODES:
            raise ValueError(
                f"Invalid recipe.mode '{mode}' (expected one of {', '.join(VALID_ASSEMBLY_RECIPE_MODES)})"
            )
        recipe["mode"] = mode
    if recipe.get("baseSlot") is not None:
        base_slot = str(recipe["baseSlot"]).strip()
        if not base_slot:
            raise ValueError("recipe.baseSlot cannot be empty")
        recipe["baseSlot"] = base_slot
    if recipe.get("strictExactRestore") is not None:
        recipe["strictExactRestore"] = bool(recipe["strictExactRestore"])

    for dict_key in ("blender", "pmx", "slots", "hooks"):
        if recipe.get(dict_key) is not None and not isinstance(recipe[dict_key], dict):
            raise ValueError(f"recipe.{dict_key} must be an object")

    blender_cfg = recipe.get("blender")
    if isinstance(blender_cfg, dict) and blender_cfg.get("armatureMergePolicy") is not None:
        pol = str(blender_cfg["armatureMergePolicy"]).strip().lower()
        if pol not in VALID_ARMATURE_MERGE_POLICIES:
            raise ValueError(
                f"Invalid recipe.blender.armatureMergePolicy '{pol}' "
                f"(expected one of {', '.join(VALID_ARMATURE_MERGE_POLICIES)})"
            )
        blender_copy = dict(blender_cfg)
        blender_copy["armatureMergePolicy"] = pol
        recipe["blender"] = blender_copy

    pmx_cfg = recipe.get("pmx")
    if isinstance(pmx_cfg, dict):
        pmx_copy = dict(pmx_cfg)
        if pmx_copy.get("texturePolicy") is not None:
            tpol = str(pmx_copy["texturePolicy"]).strip().lower()
            if tpol not in VALID_PMX_TEXTURE_POLICIES:
                raise ValueError(
                    f"Invalid recipe.pmx.texturePolicy '{tpol}' "
                    f"(expected one of {', '.join(VALID_PMX_TEXTURE_POLICIES)})"
                )
            pmx_copy["texturePolicy"] = tpol
        if pmx_copy.get("displayFramePolicy") is not None:
            dpol = str(pmx_copy["displayFramePolicy"]).strip().lower()
            if dpol not in VALID_PMX_DISPLAY_FRAME_POLICIES:
                raise ValueError(
                    f"Invalid recipe.pmx.displayFramePolicy '{dpol}' "
                    f"(expected one of {', '.join(VALID_PMX_DISPLAY_FRAME_POLICIES)})"
                )
            pmx_copy["displayFramePolicy"] = dpol
        recipe["pmx"] = pmx_copy

    hooks_cfg = recipe.get("hooks")
    if isinstance(hooks_cfg, dict):
        hooks_copy = dict(hooks_cfg)
        for hk, hv in hooks_copy.items():
            if hv is None:
                continue
            if hk not in VALID_HOOK_KEYS:
                raise ValueError(
                    f"Unknown recipe.hooks key '{hk}' (expected one of {', '.join(VALID_HOOK_KEYS)})"
                )
            if not isinstance(hv, str):
                raise ValueError(f"recipe.hooks.{hk} must be a bare .py filename string")
            h_name = hv.strip()
            if not h_name:
                hooks_copy[hk] = None
                continue
            if not _HOOK_FILENAME_RE.match(h_name):
                raise ValueError(
                    f"Invalid recipe.hooks.{hk} '{hv}' "
                    f"(must match ^[A-Za-z0-9][A-Za-z0-9_-]{{0,63}}\\.py$; no path separators or '..')"
                )
            hooks_copy[hk] = h_name
        recipe["hooks"] = hooks_copy

    return recipe


def _encode_reference_image_deterministic(
    raw_bytes: bytes,
    file_name: str,
    http_content_type: str,
    *,
    max_width: int = 1024,
    out_format: str = "jpeg",
    quality: int = 85,
    original: bool = False,
) -> Tuple[bytes, str, Optional[int], Optional[int], Optional[int], Optional[int], bool]:
    """Deterministically transcode/downscale a reference image with EXIF stripped for KV-cache stability.

    Returns (out_bytes, out_mime, orig_w, orig_h, out_w, out_h, returned_original).
    """
    max_w = max(128, min(4096, int(max_width)))
    qual = max(50, min(95, int(quality)))
    fmt = str(out_format or "jpeg").strip().lower()
    if fmt not in ("jpeg", "png"):
        raise ValueError("Argument 'format' must be 'jpeg' or 'png'")

    detected_mime: Optional[str] = None
    try:
        detected_mime = _detect_image_content_type(file_name, raw_bytes, allow_bmp=True)
    except ValueError:
        if http_content_type in ("image/png", "image/jpeg", "image/webp", "image/bmp"):
            detected_mime = http_content_type

    if (
        original
        and detected_mime in ("image/png", "image/jpeg", "image/webp")
        and len(raw_bytes) <= MAX_ORIGINAL_MCP_IMAGE_BYTES
    ):
        orig_w = orig_h = None
        if _HAS_PILLOW and _PilImage is not None:
            try:
                with _PilImage.open(io.BytesIO(raw_bytes)) as probe:
                    orig_w, orig_h = probe.size
            except Exception:
                pass
        return raw_bytes, detected_mime, orig_w, orig_h, orig_w, orig_h, True

    if not _HAS_PILLOW or _PilImage is None or _PilImageOps is None:
        if detected_mime in ("image/png", "image/jpeg", "image/webp") and len(raw_bytes) <= MAX_ORIGINAL_MCP_IMAGE_BYTES:
            return raw_bytes, detected_mime, None, None, None, None, True
        raise ApiError(
            "Pillow is required to downscale or transcode this reference image",
            error_code="PILLOW_UNAVAILABLE",
        )

    with _PilImage.open(io.BytesIO(raw_bytes)) as src:
        im = _PilImageOps.exif_transpose(src)
        orig_w, orig_h = im.size
        if max(orig_w, orig_h) > max_w:
            resample = getattr(_PilImage, "Resampling", _PilImage).LANCZOS
            im.thumbnail((max_w, max_w), resample=resample)
        out_w, out_h = im.size

        buf = io.BytesIO()
        if fmt == "jpeg":
            has_alpha = im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info)
            if has_alpha:
                rgba = im.convert("RGBA")
                bg = _PilImage.new("RGB", rgba.size, (255, 255, 255))
                bg.paste(rgba, mask=rgba.getchannel("A"))
                rgb = bg
            else:
                rgb = im.convert("RGB")
            rgb.save(
                buf,
                format="JPEG",
                quality=qual,
                optimize=True,
                progressive=False,
                subsampling=2,
            )
            return buf.getvalue(), "image/jpeg", orig_w, orig_h, out_w, out_h, False

        # Deterministic PNG: strip all text/EXIF/timestamp chunks via clean pixel buffer + empty PngInfo
        clean_mode = "RGBA" if (im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info)) else "RGB"
        converted = im.convert(clean_mode)
        clean_im = _PilImage.frombytes(clean_mode, converted.size, converted.tobytes())
        pnginfo = _PilPng.PngInfo() if _PilPng is not None else None
        clean_im.save(buf, format="PNG", optimize=True, compress_level=6, pnginfo=pnginfo)
        return buf.getvalue(), "image/png", orig_w, orig_h, out_w, out_h, False


def _detect_image_content_type(image_path: str, raw_bytes: bytes, *, allow_bmp: bool = False) -> str:
    if raw_bytes.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png"
    if raw_bytes.startswith(b"\xff\xd8\xff"):
        return "image/jpeg"
    if len(raw_bytes) >= 12 and raw_bytes[:4] == b"RIFF" and raw_bytes[8:12] == b"WEBP":
        return "image/webp"
    if allow_bmp and raw_bytes.startswith(b"BM"):
        return "image/bmp"
    ext = os.path.splitext(image_path)[1].lower()
    if ext == ".png":
        return "image/png"
    if ext in (".jpg", ".jpeg"):
        return "image/jpeg"
    if ext == ".webp":
        return "image/webp"
    if allow_bmp and ext == ".bmp":
        return "image/bmp"
    expected = "PNG, JPEG, WebP, or BMP" if allow_bmp else "PNG, JPEG, or WebP"
    raise ValueError(f"Unsupported image format (expected {expected}): {image_path}")


def _read_local_image_for_upload(image_path: str, *, allow_bmp: bool = False) -> Tuple[bytes, str, str]:
    img_p = os.fspath(str(image_path))
    if not os.path.isfile(img_p):
        raise ValueError(f"Image file not found: {img_p}")
    with open(img_p, "rb") as f:
        raw_bytes = f.read()
    if not raw_bytes:
        raise ValueError(f"Image file is empty: {img_p}")
    content_type = _detect_image_content_type(img_p, raw_bytes, allow_bmp=allow_bmp)
    return raw_bytes, content_type, os.path.basename(img_p)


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
            if args.get("markShadowSynced") is not None:
                body["markShadowSynced"] = bool(args["markShadowSynced"])
            if args.get("syncedSourceCommitId") is not None and str(args["syncedSourceCommitId"]).strip():
                body["syncedSourceCommitId"] = str(args["syncedSourceCommitId"]).strip()
            if args.get("generateGlbPreview") is not None:
                body["generateGlbPreview"] = bool(args["generateGlbPreview"])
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

        if name == "verify_commit_integrity":
            commit_id = args.get("commitId")
            if commit_id is None or str(commit_id).strip() == "":
                raise ValueError("Missing required argument: commitId")
            encoded_cid = urllib.parse.quote(str(commit_id).strip(), safe="")
            body: Dict[str, Any] = {
                "mode": str(args.get("mode", "full")).strip().lower() or "full",
            }
            if args.get("concurrency") is not None:
                body["concurrency"] = int(args["concurrency"])
            if args.get("onlyPaths") is not None:
                if not isinstance(args["onlyPaths"], list):
                    raise ValueError("'onlyPaths' must be a list of relative file path strings")
                body["onlyPaths"] = [str(p) for p in args["onlyPaths"]]
            return self.api.request_json(
                "POST", f"/api/v2/commits/{encoded_cid}/verify", payload=body
            )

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

        if name == "index_parts":
            commit_id = args.get("commitId")
            if (commit_id is None or str(commit_id).strip() == "") and args.get("assetId"):
                encoded_aid = urllib.parse.quote(str(args["assetId"]).strip(), safe="")
                graph = self.api.request_json("GET", f"/api/v2/assets/{encoded_aid}/graph")
                if isinstance(graph, dict):
                    refs = graph.get("refs") or []
                    main_ref = next((r for r in refs if r.get("kind") == "branch" and r.get("name") == "main"), None)
                    if main_ref and main_ref.get("targetVersionId"):
                        commit_id = main_ref["targetVersionId"]
                    elif refs and refs[0].get("targetVersionId"):
                        commit_id = refs[0]["targetVersionId"]
                    elif graph.get("commits"):
                        commit_id = graph["commits"][0].get("id")
            if commit_id is None or str(commit_id).strip() == "":
                raise ValueError("Missing required argument: commitId (or assetId with existing commits)")
            body = {
                "commitId": str(commit_id).strip(),
                "includeBlend": bool(args.get("includeBlend", True)),
            }
            if args.get("fileId") is not None and str(args["fileId"]).strip():
                body["fileId"] = str(args["fileId"]).strip()
            return self.api.request_json("POST", "/api/v2/parts/index", payload=body)

        if name == "search_parts":
            params: Dict[str, str] = {}
            q_val = args.get("q") if args.get("q") is not None else args.get("query")
            if q_val is not None and str(q_val).strip():
                params["q"] = str(q_val).strip()
            fmt_val = args.get("format") if args.get("format") is not None else args.get("sourceFormat")
            if fmt_val is not None and str(fmt_val).strip():
                params["format"] = str(fmt_val).strip()
            for field in ("slot", "character", "level"):
                val = args.get(field)
                if val is not None and str(val).strip():
                    params[field] = str(val).strip()
            if args.get("includeExcluded"):
                params["includeExcluded"] = "true"
            qs = urllib.parse.urlencode(params)
            path = f"/api/v2/parts?{qs}" if qs else "/api/v2/parts"
            return self.api.request_json("GET", path)

        if name == "extract_part_asset":
            part_id = args.get("partId")
            if part_id is None or str(part_id).strip() == "":
                raise ValueError("Missing required argument: partId")
            encoded_pid = urllib.parse.quote(str(part_id), safe="")
            body = {}
            pname = args.get("partName") if args.get("partName") is not None else args.get("name")
            if pname is not None and str(pname).strip():
                body["partName"] = str(pname).strip()
            if args.get("branchName") is not None and str(args["branchName"]).strip():
                body["branchName"] = str(args["branchName"]).strip()
            if args.get("includeBlend") is not None:
                body["includeBlend"] = bool(args["includeBlend"])
            return self.api.request_json("POST", f"/api/v2/parts/{encoded_pid}/extract", payload=body)

        if name == "preview_audio_pairings":
            commit_id = args.get("commitId") or args.get("projectCommitId") or args.get("motionCommitId")
            if commit_id is None or str(commit_id).strip() == "":
                raise ValueError("Missing required argument: commitId")
            extra_ids: List[str] = []
            raw_extras = args.get("extraAudioCommitIds")
            if raw_extras is not None:
                if not isinstance(raw_extras, list):
                    raise ValueError("'extraAudioCommitIds' must be a list of strings")
                extra_ids.extend(str(c).strip() for c in raw_extras if str(c).strip())
            if args.get("audioCommitId") and str(args["audioCommitId"]).strip():
                aid = str(args["audioCommitId"]).strip()
                if aid not in extra_ids:
                    extra_ids.append(aid)
            body = {
                "commitId": str(commit_id).strip(),
                "extraAudioCommitIds": extra_ids,
            }
            return self.api.request_json("POST", "/api/v2/media/pairings/preview", payload=body)

        if name == "resolve_outfit_assembly":
            asm_name = str(args.get("name") or "未命名搭配").strip() or "未命名搭配"
            slots = self._normalize_assembly_slots(
                args.get("slots") or [],
                base_asset_id=args.get("baseAssetId"),
                base_commit_id=args.get("baseCommitId"),
            )
            if not slots:
                raise ValueError("Provide non-empty 'slots' (or 'baseAssetId' + 'baseCommitId')")
            body = {
                "name": asm_name,
                "slots": slots,
                "requestedOutputs": self._normalize_requested_outputs(args.get("requestedOutputs")),
            }
            return self.api.request_json("POST", "/api/v2/assemblies/resolve", payload=body)

        if name == "build_outfit_assembly":
            raw_fmt = str(args.get("targetFormat", "sources")).strip().lower()
            target_format = "sources" if raw_fmt == "source_bundle" else raw_fmt
            body = {"targetFormat": target_format}
            if args.get("outfitCommitId") is not None and str(args["outfitCommitId"]).strip():
                body["outfitCommitId"] = str(args["outfitCommitId"]).strip()
            resolve_req = args.get("resolveRequest")
            if resolve_req is not None:
                if not isinstance(resolve_req, dict):
                    raise ValueError("'resolveRequest' must be an object")
                norm_req = dict(resolve_req)
                norm_req["name"] = str(norm_req.get("name") or "未命名搭配").strip() or "未命名搭配"
                if isinstance(norm_req.get("slots"), list):
                    norm_req["slots"] = self._normalize_assembly_slots(norm_req["slots"])
                if norm_req.get("requestedOutputs") is not None:
                    norm_req["requestedOutputs"] = self._normalize_requested_outputs(norm_req["requestedOutputs"])
                body["resolveRequest"] = norm_req
            else:
                shorthand_slots = self._normalize_assembly_slots(
                    args.get("slots") or [],
                    base_asset_id=args.get("baseAssetId"),
                    base_commit_id=args.get("baseCommitId"),
                )
                if shorthand_slots:
                    body["resolveRequest"] = {
                        "name": str(args.get("name") or "未命名搭配").strip() or "未命名搭配",
                        "slots": shorthand_slots,
                        "requestedOutputs": [target_format],
                    }
            if not body.get("outfitCommitId") and not body.get("resolveRequest"):
                raise ValueError("Provide 'outfitCommitId', 'resolveRequest', or 'slots'")
            motion_cid = args.get("runTestMotionCommitId") or args.get("vmdCommitId")
            if motion_cid is not None and str(motion_cid).strip():
                body["runTestMotionCommitId"] = str(motion_cid).strip()
            if args.get("saveAsAssetName") is not None and str(args["saveAsAssetName"]).strip():
                body["saveAsAssetName"] = str(args["saveAsAssetName"]).strip()
            if args.get("allowTextureRewrite") is not None:
                body["allowTextureRewrite"] = bool(args["allowTextureRewrite"])
            if args.get("recipe") is not None:
                body["recipe"] = _validate_assembly_recipe(args["recipe"])
            return self.api.request_json("POST", "/api/v2/assemblies/build", payload=body)

        if name == "manage_part_slots":
            action = str(args.get("action", "list")).strip().lower() or "list"
            if action == "list":
                return self.api.request_json("GET", "/api/v2/parts/slots")
            if action == "save":
                slots_payload = _validate_part_slots_payload(args.get("slots"))
                return self.api.request_json(
                    "PUT", "/api/v2/parts/slots", payload={"slots": slots_payload}
                )
            raise ValueError(f"Invalid action '{action}' for manage_part_slots (expected 'list' or 'save')")

        if name == "verify_assembly_consistency":
            commit_id = args.get("commitId") or args.get("commit_id")
            if not isinstance(commit_id, str) or commit_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: commitId")
            encoded_cid = urllib.parse.quote(commit_id.strip(), safe="")
            body = {}
            for camel, snake in (
                ("fileId", "file_id"),
                ("referenceCommitId", "reference_commit_id"),
                ("referenceFileId", "reference_file_id"),
                ("referenceBlendPath", "reference_blend_path"),
            ):
                val = args.get(camel) if args.get(camel) is not None else args.get(snake)
                if val is not None and str(val).strip():
                    body[camel] = str(val).strip()
            for camel, snake in (
                ("expectObjects", "expect_objects"),
                ("poseTestBones", "pose_test_bones"),
            ):
                val = args.get(camel) if args.get(camel) is not None else args.get(snake)
                if val is not None:
                    if not isinstance(val, list):
                        raise ValueError(f"'{camel}' must be a list of strings")
                    body[camel] = [str(item) for item in val if str(item).strip()]
            max_delta = (
                args.get("maxVertexDelta")
                if args.get("maxVertexDelta") is not None
                else args.get("max_vertex_delta")
            )
            if max_delta is not None:
                if isinstance(max_delta, bool) or not isinstance(max_delta, (int, float)):
                    raise ValueError("'maxVertexDelta' must be a number")
                if float(max_delta) < 0.0:
                    raise ValueError("'maxVertexDelta' must be >= 0")
                body["maxVertexDelta"] = float(max_delta)
            for camel, snake in (
                ("checkDrivers", "check_drivers"),
                ("checkShapeKeys", "check_shape_keys"),
            ):
                val = args.get(camel) if args.get(camel) is not None else args.get(snake)
                if val is not None:
                    body[camel] = bool(val)
            return self.api.request_json(
                "POST", f"/api/v2/commits/{encoded_cid}/verify-assembly", payload=body
            )

        if name == "list_categories":
            data = self.api.request_json("GET", "/api/v2/categories")
            kind_filter = (args.get("kind") or "").strip().lower()
            if kind_filter and isinstance(data, dict) and isinstance(data.get("categories"), list):
                out = dict(data)
                out["categories"] = [
                    c for c in data["categories"] if str(c.get("kind", "")).lower() == kind_filter
                ]
                return out
            return data

        if name == "assign_asset_categories":
            asset_id = args.get("assetId")
            create_cat = args.get("createCategory")
            if (asset_id is None or str(asset_id).strip() == "") and create_cat is None:
                raise ValueError("Provide 'assetId' and/or 'createCategory'")

            created_category = None
            if create_cat is not None:
                if not isinstance(create_cat, dict) or not str(create_cat.get("name", "")).strip():
                    raise ValueError("'createCategory' must be an object with a non-empty 'name'")
                cat_body: Dict[str, Any] = {"name": str(create_cat["name"]).strip()}
                for cfield in ("parentId", "kind", "color", "icon"):
                    if create_cat.get(cfield) is not None and str(create_cat[cfield]).strip():
                        cat_body[cfield] = str(create_cat[cfield]).strip()
                if create_cat.get("sortOrder") is not None:
                    cat_body["sortOrder"] = int(create_cat["sortOrder"])
                created_category = self.api.request_json("POST", "/api/v2/categories", payload=cat_body)

            if asset_id is None or str(asset_id).strip() == "":
                return created_category

            raw_cat_ids = args.get("categoryIds")
            if raw_cat_ids is not None and not isinstance(raw_cat_ids, list):
                raise ValueError("'categoryIds' must be a list of strings")
            cat_ids = [str(cid) for cid in (raw_cat_ids or [])]
            if isinstance(created_category, dict) and created_category.get("id"):
                new_id = str(created_category["id"])
                if new_id not in cat_ids:
                    cat_ids.append(new_id)

            assign_body: Dict[str, Any] = {"categoryIds": cat_ids}
            if args.get("assetKind") is not None and str(args["assetKind"]).strip():
                assign_body["assetKind"] = str(args["assetKind"]).strip()

            encoded_aid = urllib.parse.quote(str(asset_id), safe="")
            assign_res = self.api.request_json(
                "PUT", f"/api/v2/assets/{encoded_aid}/categories", payload=assign_body
            )
            if created_category is not None:
                return {"createdCategory": created_category, "assignment": assign_res}
            return assign_res

        if name == "list_references":
            params: Dict[str, str] = {}
            q_val = args.get("q") if args.get("q") is not None else args.get("query")
            if q_val is not None and str(q_val).strip():
                params["q"] = str(q_val).strip()
            for field in ("character", "skin", "refType", "tag", "categoryId"):
                val = args.get(field)
                if val is not None and str(val).strip():
                    params[field] = str(val).strip()
            if "refType" in params and params["refType"] not in VALID_REFERENCE_TYPES:
                raise ValueError(
                    f"Invalid refType '{params['refType']}' (expected one of {', '.join(VALID_REFERENCE_TYPES)})"
                )
            qs = urllib.parse.urlencode(params)
            path = f"/api/v2/references?{qs}" if qs else "/api/v2/references"
            return self.api.request_json("GET", path)

        if name == "create_reference_set":
            title = args.get("title")
            if title is None or str(title).strip() == "":
                raise ValueError("Missing required argument: title")

            image_paths_raw = args.get("imagePaths")
            staged_uploads: List[Tuple[bytes, str, str]] = []
            if image_paths_raw is not None:
                if not isinstance(image_paths_raw, list):
                    raise ValueError("'imagePaths' must be a list of file paths")
                for raw_path in image_paths_raw:
                    if not raw_path or not str(raw_path).strip():
                        raise ValueError("Entries in 'imagePaths' must be non-empty paths")
                    staged_uploads.append(_read_local_image_for_upload(str(raw_path), allow_bmp=True))

            body: Dict[str, Any] = {"title": str(title).strip()}
            if args.get("characterName") is not None:
                body["characterName"] = str(args["characterName"]).strip()
            if args.get("skinName") is not None:
                body["skinName"] = str(args["skinName"]).strip()
            if args.get("refType") is not None and str(args["refType"]).strip():
                rt = str(args["refType"]).strip().lower()
                if rt not in VALID_REFERENCE_TYPES:
                    raise ValueError(
                        f"Invalid refType '{rt}' (expected one of {', '.join(VALID_REFERENCE_TYPES)})"
                    )
                body["refType"] = rt
            if args.get("tags") is not None:
                if not isinstance(args["tags"], list):
                    raise ValueError("'tags' must be a list of strings")
                body["tags"] = [str(t).strip() for t in args["tags"] if str(t).strip()]
            if args.get("notes") is not None:
                body["notes"] = str(args["notes"])
            if args.get("categoryIds") is not None:
                if not isinstance(args["categoryIds"], list):
                    raise ValueError("'categoryIds' must be a list of strings")
                body["categoryIds"] = [str(c).strip() for c in args["categoryIds"] if str(c).strip()]
            if args.get("sourceDir") is not None and str(args["sourceDir"]).strip():
                body["sourceDir"] = str(args["sourceDir"]).strip()
            if args.get("sourceFiles") is not None:
                if not isinstance(args["sourceFiles"], list):
                    raise ValueError("'sourceFiles' must be a list of strings")
                body["sourceFiles"] = [str(p).strip() for p in args["sourceFiles"] if str(p).strip()]
            if args.get("message") is not None and str(args["message"]).strip():
                body["message"] = str(args["message"]).strip()

            created = self.api.request_json("POST", "/api/v2/references", payload=body)
            if not staged_uploads:
                return created

            asset_id = created.get("assetId") or created.get("id") if isinstance(created, dict) else None
            if not asset_id:
                raise ApiError("Reference creation response did not include 'assetId'", body=created)
            encoded_aid = urllib.parse.quote(str(asset_id), safe="")
            latest = created
            upload_msg = str(args["message"]).strip() if args.get("message") else None
            for raw_bytes, content_type, file_name in staged_uploads:
                q_params: Dict[str, str] = {"fileName": file_name}
                if upload_msg:
                    q_params["message"] = upload_msg
                qs = urllib.parse.urlencode(q_params)
                latest = self.api.request_raw(
                    "POST",
                    f"/api/v2/references/{encoded_aid}/images?{qs}",
                    data=raw_bytes,
                    content_type=content_type,
                )
            return latest

        if name == "upload_reference_image":
            asset_id = args.get("assetId")
            image_path = args.get("imagePath")
            if asset_id is None or str(asset_id).strip() == "":
                raise ValueError("Missing required argument: assetId")
            if image_path is None or str(image_path).strip() == "":
                raise ValueError("Missing required argument: imagePath")
            raw_bytes, content_type, default_name = _read_local_image_for_upload(
                str(image_path), allow_bmp=True
            )
            file_name = (
                str(args["fileName"]).strip()
                if args.get("fileName") is not None and str(args["fileName"]).strip()
                else default_name
            )
            q_params = {"fileName": file_name}
            if args.get("message") is not None and str(args["message"]).strip():
                q_params["message"] = str(args["message"]).strip()
            if args.get("versionLabel") is not None and str(args["versionLabel"]).strip():
                q_params["versionLabel"] = str(args["versionLabel"]).strip()
            if args.get("replaceExisting") is True:
                q_params["replaceExisting"] = "true"
            encoded_aid = urllib.parse.quote(str(asset_id).strip(), safe="")
            qs = urllib.parse.urlencode(q_params)
            return self.api.request_raw(
                "POST",
                f"/api/v2/references/{encoded_aid}/images?{qs}",
                data=raw_bytes,
                content_type=content_type,
            )

        if name == "update_reference_meta":
            asset_id = args.get("assetId")
            if asset_id is None or str(asset_id).strip() == "":
                raise ValueError("Missing required argument: assetId")
            body = {}
            if args.get("title") is not None:
                t = str(args["title"]).strip()
                if not t:
                    raise ValueError("'title' cannot be empty")
                body["title"] = t
            if args.get("characterName") is not None:
                body["characterName"] = str(args["characterName"]).strip()
            if args.get("skinName") is not None:
                body["skinName"] = str(args["skinName"]).strip()
            if args.get("refType") is not None:
                rt = str(args["refType"]).strip().lower()
                if rt not in VALID_REFERENCE_TYPES:
                    raise ValueError(
                        f"Invalid refType '{rt}' (expected one of {', '.join(VALID_REFERENCE_TYPES)})"
                    )
                body["refType"] = rt
            if args.get("tags") is not None:
                if not isinstance(args["tags"], list):
                    raise ValueError("'tags' must be a list of strings")
                body["tags"] = [str(t).strip() for t in args["tags"] if str(t).strip()]
            if args.get("notes") is not None:
                body["notes"] = str(args["notes"])
            if args.get("categoryIds") is not None:
                if not isinstance(args["categoryIds"], list):
                    raise ValueError("'categoryIds' must be a list of strings")
                body["categoryIds"] = [str(c).strip() for c in args["categoryIds"] if str(c).strip()]
            if not body:
                raise ValueError(
                    "Provide at least one field to update (title, characterName, skinName, refType, tags, notes, categoryIds)"
                )
            encoded_aid = urllib.parse.quote(str(asset_id).strip(), safe="")
            return self.api.request_json("PATCH", f"/api/v2/references/{encoded_aid}", payload=body)

        if name in ("delete_reference_image", "delete_reference_set"):
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Provide a reference set assetId from list_references")
            encoded_id = urllib.parse.quote(asset_id.strip(), safe="")
            path = f"/api/v2/references/{encoded_id}"
            if name == "delete_reference_image":
                file_id = args.get("fileId")
                if not isinstance(file_id, str) or file_id.strip() in ("", ".", ".."):
                    raise ValueError("Provide an image fileId from the current reference version")
                encoded_file = urllib.parse.quote(file_id.strip(), safe="")
                return self.api.request_json("DELETE", f"{path}/images/{encoded_file}")

            if args.get("confirmPermanentDeletion") is not True:
                raise ValueError("confirmPermanentDeletion must be true to delete a set and its history")
            try:
                result = self.api.request_json("DELETE", path)
            except ApiError as exc:
                if exc.status_code == 405:
                    raise ApiError(
                        "The selected vault server does not support reference set deletion. Update the server.",
                        status_code=exc.status_code,
                        body=exc.body,
                        error_code=exc.error_code,
                    ) from exc
                raise
            return result

        if name == "list_reference_versions":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            return self.api.request_json("GET", f"/api/v2/references/{encoded_aid}/versions")

        if name == "get_reference_version":
            asset_id = args.get("assetId")
            version_id = args.get("versionId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            if not isinstance(version_id, str) or version_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: versionId")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            encoded_vid = urllib.parse.quote(version_id.strip(), safe="")
            return self.api.request_json("GET", f"/api/v2/references/{encoded_aid}/versions/{encoded_vid}")

        if name == "create_reference_version":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            body = {}
            if args.get("versionLabel") is not None and str(args["versionLabel"]).strip():
                body["versionLabel"] = str(args["versionLabel"]).strip()
            if args.get("message") is not None:
                body["message"] = str(args["message"])
            if args.get("isRelease") is not None:
                body["isRelease"] = bool(args["isRelease"])
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            return self.api.request_json("POST", f"/api/v2/references/{encoded_aid}/versions", payload=body)

        if name == "update_reference_version":
            asset_id = args.get("assetId")
            version_id = args.get("versionId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            if not isinstance(version_id, str) or version_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: versionId")
            body = {}
            if args.get("versionLabel") is not None:
                lbl = str(args["versionLabel"]).strip()
                if not lbl:
                    raise ValueError("'versionLabel' cannot be empty")
                body["versionLabel"] = lbl
            if args.get("message") is not None:
                body["message"] = str(args["message"])
            if args.get("isRelease") is not None:
                body["isRelease"] = bool(args["isRelease"])
            if not body:
                raise ValueError("Provide at least one field to update (versionLabel, message, isRelease)")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            encoded_vid = urllib.parse.quote(version_id.strip(), safe="")
            return self.api.request_json(
                "PATCH", f"/api/v2/references/{encoded_aid}/versions/{encoded_vid}", payload=body
            )

        if name == "restore_reference_version":
            asset_id = args.get("assetId")
            version_id = args.get("versionId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            if not isinstance(version_id, str) or version_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: versionId")
            body = {}
            if args.get("versionLabel") is not None and str(args["versionLabel"]).strip():
                body["versionLabel"] = str(args["versionLabel"]).strip()
            if args.get("message") is not None and str(args["message"]).strip():
                body["message"] = str(args["message"]).strip()
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            encoded_vid = urllib.parse.quote(version_id.strip(), safe="")
            return self.api.request_json(
                "POST", f"/api/v2/references/{encoded_aid}/versions/{encoded_vid}/restore", payload=body
            )

        if name == "prune_version_history":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            raw_vids = args.get("versionIds")
            if not isinstance(raw_vids, list) or not raw_vids:
                raise ValueError("Argument 'versionIds' must be a non-empty list of version IDs")
            version_ids = [
                str(v).strip()
                for v in raw_vids
                if isinstance(v, str) and v.strip() not in ("", ".", "..")
            ]
            if not version_ids:
                raise ValueError("Argument 'versionIds' must contain at least one valid version ID")
            dry_run = bool(args.get("dryRun", True))
            if not dry_run and args.get("confirmPermanentDeletion") is not True:
                raise ValueError(
                    "confirmPermanentDeletion must be true when dryRun is false"
                )
            payload = {
                "versionIds": version_ids,
                "dryRun": dry_run,
                "skipProtected": bool(args.get("skipProtected", False)),
                "runGc": bool(args.get("runGc", True)),
            }
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            return self.api.request_json(
                "POST", f"/api/v2/assets/{encoded_aid}/versions/delete", payload=payload
            )

        if name == "run_vault_gc":
            dry_run = bool(args.get("dryRun", True))
            if not dry_run and args.get("confirmPermanentDeletion") is not True:
                raise ValueError(
                    "confirmPermanentDeletion must be true when dryRun is false"
                )
            return self.api.request_json(
                "POST", "/api/v2/vault/gc", payload={"dryRun": dry_run}
            )

        if name == "resolve_ai_ref":
            raw_ref = args.get("ref")
            if not isinstance(raw_ref, str) or not raw_ref.strip():
                raise ValueError("Missing required argument: ref")
            return self.api.request_json(
                "POST", "/api/v2/refs/resolve", payload={"ref": raw_ref.strip()}
            )

        if name == "list_branch_compositions":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            return self.api.request_json("GET", f"/api/v2/assets/{encoded_aid}/branch-compositions")

        if name == "configure_branch_composition":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")

            delete_comp_id = args.get("deleteCompositionId")
            if delete_comp_id is not None and str(delete_comp_id).strip():
                del_id = str(delete_comp_id).strip()
                if del_id in (".", ".."):
                    raise ValueError("Invalid argument: deleteCompositionId")
                encoded_cid = urllib.parse.quote(del_id, safe="")
                return self.api.request_json(
                    "DELETE", f"/api/v2/assets/{encoded_aid}/branch-compositions/{encoded_cid}"
                )

            branch_name = args.get("branchName")
            if not isinstance(branch_name, str) or not branch_name.strip():
                raise ValueError("Missing required argument: branchName (or provide deleteCompositionId)")
            valid_modes = ("auto", "file_overlay", "pmx_assemble", "blend_assemble")
            compose_mode = str(args.get("composeMode", "auto")).strip().lower()
            if compose_mode not in valid_modes:
                raise ValueError(f"Invalid composeMode '{compose_mode}' (expected one of {', '.join(valid_modes)})")

            body: Dict[str, Any] = {
                "branchName": branch_name.strip(),
                "baseBranchName": str(args.get("baseBranchName") or "main").strip() or "main",
                "composeMode": compose_mode,
                "autoSync": bool(args.get("autoSync", False)),
                "preserveLocalOverlays": bool(args.get("preserveLocalOverlays", True)),
            }
            if args.get("baseAssetId") is not None and str(args["baseAssetId"]).strip():
                body["baseAssetId"] = str(args["baseAssetId"]).strip()
            if args.get("slots") is not None:
                if not isinstance(args["slots"], list):
                    raise ValueError("'slots' must be a list of slot objects")
                body["slots"] = list(args["slots"])
            for bool_field in ("createBranchFromBase", "autoExtractL1", "runInitialSync"):
                if args.get(bool_field) is not None:
                    body[bool_field] = bool(args[bool_field])
            if args.get("fromCommitId") is not None and str(args["fromCommitId"]).strip():
                body["fromCommitId"] = str(args["fromCommitId"]).strip()
            if args.get("branchRole") is not None:
                branch_role = str(args["branchRole"]).strip().lower()
                if branch_role not in ("source", "export_shadow"):
                    raise ValueError(
                        f"Invalid branchRole '{branch_role}' (expected 'source' or 'export_shadow')"
                    )
                body["branchRole"] = branch_role
                if branch_role == "export_shadow":
                    body["autoSync"] = False
            if args.get("sourceCommitId") is not None and str(args["sourceCommitId"]).strip():
                body["sourceCommitId"] = str(args["sourceCommitId"]).strip()
            if args.get("recipe") is not None:
                body["recipe"] = _validate_assembly_recipe(args["recipe"])
            return self.api.request_json(
                "PUT", f"/api/v2/assets/{encoded_aid}/branch-compositions", payload=body
            )

        if name == "mark_shadow_synced":
            comp_id = args.get("compositionId")
            if not isinstance(comp_id, str) or comp_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: compositionId")
            encoded_cid = urllib.parse.quote(comp_id.strip(), safe="")
            body = {}
            for str_field in ("sourceCommitId", "shadowCommitId"):
                if args.get(str_field) is not None and str(args[str_field]).strip():
                    body[str_field] = str(args[str_field]).strip()
            if args.get("message") is not None:
                body["message"] = str(args["message"])
            return self.api.request_json(
                "POST", f"/api/v2/branch-compositions/{encoded_cid}/mark-synced", payload=body
            )

        if name == "get_commit_preview_sources":
            commit_id = args.get("commitId")
            if not isinstance(commit_id, str) or commit_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: commitId")
            encoded_cid = urllib.parse.quote(commit_id.strip(), safe="")
            return self.api.request_json(
                "GET", f"/api/v2/commits/{encoded_cid}/preview-sources"
            )

        if name == "generate_commit_preview_glb":
            commit_id = args.get("commitId")
            if not isinstance(commit_id, str) or commit_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: commitId")
            encoded_cid = urllib.parse.quote(commit_id.strip(), safe="")
            body = {}
            if args.get("fileId") is not None and str(args["fileId"]).strip():
                body["fileId"] = str(args["fileId"]).strip()
            if args.get("force") is not None:
                body["force"] = bool(args["force"])
            if args.get("maxTextureSize") is not None:
                raw_mts = args["maxTextureSize"]
                if isinstance(raw_mts, bool) or not isinstance(raw_mts, int):
                    try:
                        if isinstance(raw_mts, bool):
                            raise ValueError("maxTextureSize must be an integer >= 0")
                        raw_mts = int(raw_mts)
                    except (TypeError, ValueError) as exc:
                        raise ValueError("maxTextureSize must be an integer >= 0") from exc
                if raw_mts < 0:
                    raise ValueError("maxTextureSize must be >= 0")
                body["maxTextureSize"] = raw_mts
            if args.get("imageFormat") is not None and str(args["imageFormat"]).strip():
                img_fmt = str(args["imageFormat"]).strip().upper()
                if img_fmt not in ("WEBP", "JPEG", "AUTO"):
                    raise ValueError(
                        f"Invalid imageFormat '{img_fmt}' (expected 'WEBP', 'JPEG', or 'AUTO')"
                    )
                body["imageFormat"] = img_fmt
            return self.api.request_json(
                "POST", f"/api/v2/commits/{encoded_cid}/preview-glb", payload=body
            )

        if name == "preview_branch_sync":
            comp_id = args.get("compositionId")
            if not isinstance(comp_id, str) or comp_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: compositionId")
            encoded_cid = urllib.parse.quote(comp_id.strip(), safe="")
            body = {}
            if args.get("overrideComposeMode") is not None:
                mode = str(args["overrideComposeMode"]).strip().lower()
                if mode not in ("auto", "file_overlay", "pmx_assemble", "blend_assemble"):
                    raise ValueError(f"Invalid overrideComposeMode '{mode}'")
                body["overrideComposeMode"] = mode
            if args.get("allowTextureRewrite") is not None:
                body["allowTextureRewrite"] = bool(args["allowTextureRewrite"])
            return self.api.request_json(
                "POST", f"/api/v2/branch-compositions/{encoded_cid}/preview-sync", payload=body
            )

        if name == "sync_branch_composition":
            comp_id = args.get("compositionId")
            if not isinstance(comp_id, str) or comp_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: compositionId")
            encoded_cid = urllib.parse.quote(comp_id.strip(), safe="")
            body = {}
            if args.get("resolutions") is not None:
                raw_res = args["resolutions"]
                if not isinstance(raw_res, dict):
                    raise ValueError("'resolutions' must be an object mapping relPath -> 'base' or 'branch'")
                norm_res: Dict[str, str] = {}
                for k, v in raw_res.items():
                    choice = str(v).strip().lower()
                    if choice not in ("base", "branch"):
                        raise ValueError(f"Invalid resolution '{v}' for '{k}' (expected 'base' or 'branch')")
                    norm_res[str(k)] = choice
                body["resolutions"] = norm_res
            if args.get("overrideComposeMode") is not None:
                mode = str(args["overrideComposeMode"]).strip().lower()
                if mode not in ("auto", "file_overlay", "pmx_assemble", "blend_assemble"):
                    raise ValueError(f"Invalid overrideComposeMode '{mode}'")
                body["overrideComposeMode"] = mode
            if args.get("message") is not None:
                body["message"] = str(args["message"])
            if args.get("allowTextureRewrite") is not None:
                body["allowTextureRewrite"] = bool(args["allowTextureRewrite"])
            if args.get("cascadeAutoSync") is not None:
                body["cascadeAutoSync"] = bool(args["cascadeAutoSync"])
            raw_recipe = args.get("recipe") if args.get("recipe") is not None else args.get("overrideRecipe")
            if raw_recipe is not None:
                body["overrideRecipe"] = _validate_assembly_recipe(raw_recipe)
            return self.api.request_json(
                "POST", f"/api/v2/branch-compositions/{encoded_cid}/sync", payload=body
            )

        if name == "propagate_base_updates":
            asset_id = args.get("assetId")
            if not isinstance(asset_id, str) or asset_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId")
            encoded_aid = urllib.parse.quote(asset_id.strip(), safe="")
            body = {
                "baseBranchName": str(args.get("baseBranchName") or "main").strip() or "main",
            }
            if args.get("compositionIds") is not None:
                if not isinstance(args["compositionIds"], list):
                    raise ValueError("'compositionIds' must be a list of strings")
                body["compositionIds"] = [str(c).strip() for c in args["compositionIds"] if str(c).strip()]
            if args.get("onlyAutoSync") is not None:
                body["onlyAutoSync"] = bool(args["onlyAutoSync"])
            if args.get("message") is not None:
                body["message"] = str(args["message"])
            return self.api.request_json(
                "POST", f"/api/v2/assets/{encoded_aid}/propagate-sync", payload=body
            )

        if name == "list_saved_assemblies":
            data = self.api.request_json("GET", "/api/v2/assemblies")
            kind_filter = str(args.get("kind") or "").strip().lower()
            if kind_filter:
                if isinstance(data, list):
                    return [a for a in data if str(a.get("kind") or a.get("assetKind") or "").lower() == kind_filter]
                if isinstance(data, dict) and isinstance(data.get("assemblies"), list):
                    out = dict(data)
                    out["assemblies"] = [
                        a
                        for a in data["assemblies"]
                        if str(a.get("kind") or a.get("assetKind") or "").lower() == kind_filter
                    ]
                    return out
            return data

        if name == "update_part_binding":
            part_id = args.get("partId")
            if not isinstance(part_id, str) or part_id.strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: partId")
            encoded_pid = urllib.parse.quote(part_id.strip(), safe="")
            body = {}
            for str_field in ("partAssetId", "displayName", "slot", "groupKey", "reviewState", "notes"):
                if args.get(str_field) is not None:
                    if str_field == "slot":
                        body["slot"] = _validate_slot_key(args["slot"])
                    else:
                        body[str_field] = str(args[str_field])
            if args.get("excluded") is not None:
                body["excluded"] = bool(args["excluded"])
            for list_field in ("compatibleChars", "tags"):
                if args.get(list_field) is not None:
                    if not isinstance(args[list_field], list):
                        raise ValueError(f"'{list_field}' must be a list of strings")
                    body[list_field] = [str(x) for x in args[list_field]]
            if not body:
                raise ValueError(
                    "Provide at least one field to update "
                    "(partAssetId, displayName, slot, groupKey, excluded, reviewState, compatibleChars, tags, notes)"
                )
            return self.api.request_json("PATCH", f"/api/v2/parts/{encoded_pid}/binding", payload=body)

        if name == "get_reference_image":
            raw_ai_ref = args.get("ref")
            resolved_ref_obj: Optional[Dict[str, Any]] = None
            if isinstance(raw_ai_ref, str) and raw_ai_ref.strip():
                resolved_ref_obj = self.api.request_json(
                    "POST", "/api/v2/refs/resolve", payload={"ref": raw_ai_ref.strip()}
                )
                if not isinstance(resolved_ref_obj, dict) or not resolved_ref_obj.get("assetId"):
                    raise ApiError(
                        f"Failed to resolve AI reference: {raw_ai_ref}",
                        status_code=404,
                        error_code="NOT_FOUND",
                    )

            asset_id = args.get("assetId") or (resolved_ref_obj.get("assetId") if resolved_ref_obj else None)
            if asset_id is None or str(asset_id).strip() in ("", ".", ".."):
                raise ValueError("Missing required argument: assetId (or ref)")
            aid_str = str(asset_id).strip()

            out_fmt = str(args.get("format", "jpeg")).strip().lower()
            if out_fmt not in ("jpeg", "png"):
                raise ValueError("Argument 'format' must be 'jpeg' or 'png'")
            try:
                max_width = max(128, min(4096, int(args.get("maxWidth", 1024))))
                quality = max(50, min(95, int(args.get("quality", 85))))
                image_index = int(args.get("imageIndex", 0))
            except (TypeError, ValueError) as exc:
                raise ValueError(f"Invalid numeric parameter: {exc}") from exc
            if image_index < 0:
                raise ValueError("Argument 'imageIndex' must be >= 0")
            want_original = bool(args.get("original", False))

            raw_version_id = args.get("versionId")
            if (raw_version_id is None or not str(raw_version_id).strip()) and resolved_ref_obj:
                if "@" in raw_ai_ref.split("|", 1)[0] or "versionId=" in raw_ai_ref:
                    raw_version_id = resolved_ref_obj.get("versionId")
            version_id_str = (
                str(raw_version_id).strip()
                if raw_version_id is not None and str(raw_version_id).strip()
                else None
            )
            if version_id_str in (".", ".."):
                raise ValueError("Invalid argument: versionId")

            if version_id_str is not None:
                encoded_aid = urllib.parse.quote(aid_str, safe="")
                encoded_vid = urllib.parse.quote(version_id_str, safe="")
                target_ref = self.api.request_json(
                    "GET", f"/api/v2/references/{encoded_aid}/versions/{encoded_vid}"
                )
                if not isinstance(target_ref, dict):
                    raise ApiError(
                        f"Reference version not found: {aid_str}@{version_id_str}",
                        status_code=404,
                        error_code="NOT_FOUND",
                    )
                resolved_version_id = target_ref.get("versionId", version_id_str)
                resolved_version_label = target_ref.get("versionLabel")
            else:
                ref_listing = self.api.request_json("GET", "/api/v2/references")
                refs = ref_listing.get("references") or [] if isinstance(ref_listing, dict) else []
                target_ref = next(
                    (
                        r
                        for r in refs
                        if isinstance(r, dict)
                        and (str(r.get("assetId", "")) == aid_str or str(r.get("variantId", "")) == aid_str)
                    ),
                    None,
                )
                if target_ref is None:
                    raise ApiError(
                        f"Reference set not found: {aid_str}",
                        status_code=404,
                        error_code="NOT_FOUND",
                    )
                resolved_version_id = target_ref.get("activeVersionId")
                resolved_version_label = target_ref.get("activeVersionLabel")

            images = target_ref.get("images") or []
            if not images:
                raise ApiError(
                    f"Reference set '{aid_str}' does not contain any images",
                    status_code=404,
                    error_code="NO_IMAGES",
                )

            raw_file_id = args.get("fileId")
            if (raw_file_id is None or not str(raw_file_id).strip()) and resolved_ref_obj:
                raw_file_id = resolved_ref_obj.get("fileId")
            file_id = str(raw_file_id).strip() if raw_file_id is not None and str(raw_file_id).strip() else None
            file_name = str(args["fileName"]).strip() if args.get("fileName") is not None and str(args["fileName"]).strip() else None

            selected_idx = -1
            if file_id is not None:
                for idx, im in enumerate(images):
                    if str(im.get("fileId", "")) == file_id:
                        selected_idx = idx
                        break
                if selected_idx < 0:
                    raise ValueError(f"Image fileId '{file_id}' not found in reference set '{aid_str}'")
            elif file_name is not None:
                for idx, im in enumerate(images):
                    if str(im.get("fileName", "")) == file_name or str(im.get("relPath", "")) == file_name:
                        selected_idx = idx
                        break
                if selected_idx < 0:
                    fn_lower = file_name.lower()
                    for idx, im in enumerate(images):
                        if str(im.get("fileName", "")).lower() == fn_lower or str(im.get("relPath", "")).lower() == fn_lower:
                            selected_idx = idx
                            break
                if selected_idx < 0:
                    raise ValueError(f"Image fileName '{file_name}' not found in reference set '{aid_str}'")
            else:
                if image_index >= len(images):
                    raise ValueError(
                        f"imageIndex {image_index} out of range (reference set '{aid_str}' has {len(images)} image(s))"
                    )
                selected_idx = image_index

            target_img = images[selected_idx]
            img_url = target_img.get("url")
            if not img_url and target_img.get("blake3Hash"):
                img_url = f"/api/blobs/{urllib.parse.quote(str(target_img['blake3Hash']), safe='')}"
            if not img_url:
                raise ApiError("Selected reference image has neither 'url' nor 'blake3Hash'", body=target_img)

            raw_bytes, http_ctype = self.api.request_bytes("GET", str(img_url))
            if not raw_bytes:
                raise ApiError(f"Downloaded empty image payload from {img_url}", error_code="EMPTY_IMAGE")

            out_bytes, out_mime, orig_w, orig_h, out_w, out_h, returned_orig = _encode_reference_image_deterministic(
                raw_bytes,
                str(target_img.get("fileName") or target_img.get("relPath") or "reference.png"),
                http_ctype,
                max_width=max_width,
                out_format=out_fmt,
                quality=quality,
                original=want_original,
            )
            b64_data = base64.b64encode(out_bytes).decode("ascii")
            meta = {
                "assetId": target_ref.get("assetId", aid_str),
                "title": target_ref.get("title"),
                "characterName": target_ref.get("characterName"),
                "skinName": target_ref.get("skinName") or "",
                "refType": target_ref.get("refType"),
                "versionId": resolved_version_id,
                "versionLabel": resolved_version_label,
                "fileId": target_img.get("fileId"),
                "fileName": target_img.get("fileName"),
                "blake3Hash": target_img.get("blake3Hash"),
                "imageIndex": selected_idx,
                "imageCount": len(images),
                "originalWidth": orig_w if orig_w is not None else target_img.get("width"),
                "originalHeight": orig_h if orig_h is not None else target_img.get("height"),
                "width": out_w if out_w is not None else target_img.get("width"),
                "height": out_h if out_h is not None else target_img.get("height"),
                "mimeType": out_mime,
                "encodedBytes": len(out_bytes),
                "originalBytes": len(raw_bytes),
                "originalReturned": returned_orig,
                "maxWidth": max_width,
                "quality": quality if (out_mime == "image/jpeg" and not returned_orig) else None,
            }
            return _McpRawToolResult(
                content=[
                    {"type": "image", "data": b64_data, "mimeType": out_mime},
                    {"type": "text", "text": json.dumps(meta, ensure_ascii=False, indent=2)},
                ],
                is_error=False,
            )

        raise KeyError(f"Unknown tool: {name}")

    @staticmethod
    def _normalize_assembly_slots(
        slots: Sequence[Dict[str, Any]],
        base_asset_id: Optional[str] = None,
        base_commit_id: Optional[str] = None,
    ) -> List[Dict[str, Any]]:
        out: List[Dict[str, Any]] = []
        has_body = False
        for raw in slots:
            if not isinstance(raw, dict):
                raise ValueError("Each slot entry must be an object")
            slot_name = str(raw.get("slot") or "").strip()
            asset_id = str(raw.get("assetId") or raw.get("targetAssetId") or "").strip()
            commit_id = str(raw.get("commitId") or raw.get("targetCommitId") or "").strip()
            if not slot_name or not asset_id or not commit_id:
                raise ValueError("Each slot requires 'slot', 'assetId', and 'commitId'")
            if slot_name.lower() == "body":
                has_body = True
            entry: Dict[str, Any] = {
                "slot": slot_name,
                "assetId": asset_id,
                "commitId": commit_id,
            }
            for opt in ("assetName", "versionLabel", "characterName", "level"):
                if raw.get(opt) is not None:
                    entry[opt] = str(raw[opt])
            if raw.get("parameters") is not None:
                entry["parameters"] = raw["parameters"]
            out.append(entry)
        if base_asset_id and base_commit_id and not has_body:
            out.insert(
                0,
                {
                    "slot": "body",
                    "assetId": str(base_asset_id).strip(),
                    "commitId": str(base_commit_id).strip(),
                },
            )
        return out

    @staticmethod
    def _normalize_requested_outputs(raw_outputs: Any) -> List[str]:
        if not raw_outputs:
            return ["sources", "pmx", "blend"]
        out: List[str] = []
        for item in raw_outputs:
            val = str(item).strip().lower()
            if val == "source_bundle":
                val = "sources"
            if val == "both":
                for sub in ("pmx", "blend"):
                    if sub not in out:
                        out.append(sub)
            elif val and val not in out:
                out.append(val)
        return out or ["sources", "pmx", "blend"]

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
                if isinstance(tool_result, _McpRawToolResult):
                    return self._result_response(
                        req_id,
                        {
                            "content": tool_result.content,
                            "isError": tool_result.is_error,
                        },
                    )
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
