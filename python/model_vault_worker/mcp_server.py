"""Zero-dependency MCP (Model Context Protocol) JSON-RPC 2.0 stdio server.

Connects AI coding/3D agents to the local Model Manager HTTP API
(`http://127.0.0.1:17420/api/...`, overridable via `MODEL_VAULT_API_URL` or `--api-url`).

Supports both standard MCP newline-delimited JSON-RPC stdio framing and
LSP-style `Content-Length` framed stdio automatically.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, BinaryIO, Dict, List, Optional, Sequence, Tuple

from . import __version__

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

    def __init__(self, message: str, status_code: Optional[int] = None, body: Any = None) -> None:
        super().__init__(message)
        self.status_code = status_code
        self.body = body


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

    def request_json(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]] = None,
    ) -> Any:
        url = f"{self.base_url}{path}"
        headers = {
            "Accept": "application/json",
            "User-Agent": f"{SERVER_NAME}/{__version__}",
        }
        if self.api_token:
            headers["X-Vault-Token"] = self.api_token
            headers["Authorization"] = f"Bearer {self.api_token}"
        data: Optional[bytes] = None
        if payload is not None:
            data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            headers["Content-Type"] = "application/json; charset=utf-8"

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
            detail = (
                parsed_body.get("error") or parsed_body.get("message")
                if isinstance(parsed_body, dict)
                else err_body_raw
            )
            raise ApiError(
                f"HTTP {exc.code} calling {method.upper()} {path}: {detail or exc.reason}",
                status_code=exc.code,
                body=parsed_body,
            ) from exc
        except urllib.error.URLError as exc:
            raise ApiError(
                f"Cannot reach Model Manager API at {self.base_url} ({exc.reason}). "
                "Ensure the Model Manager desktop app or vault-server is running."
            ) from exc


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
]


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

        raise KeyError(f"Unknown tool: {name}")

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
