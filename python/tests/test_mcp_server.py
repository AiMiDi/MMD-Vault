"""Tests for the zero-dependency MCP JSON-RPC 2.0 stdio server (`mcp_server.py`)."""

from __future__ import annotations

import io
import json
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Tuple

import pytest

from model_vault_worker.mcp_server import (
    ModelVaultApiClient,
    ModelVaultMcpServer,
)

PYTHON_ROOT = Path(__file__).resolve().parent.parent


class _MockApiState:
    def __init__(self) -> None:
        self.requests: List[Tuple[str, str, Any]] = []
        self.headers: List[Dict[str, str]] = []
        self.fail_next_status: int = 0


def _start_mock_api_server() -> Tuple[ThreadingHTTPServer, _MockApiState, str]:
    state = _MockApiState()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return

        def _handle(self, method: str) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            raw_body = self.rfile.read(length) if length > 0 else b""
            body = json.loads(raw_body.decode("utf-8")) if raw_body else None
            state.requests.append((method, self.path, body))
            state.headers.append({k.lower(): v for k, v in self.headers.items()})

            if state.fail_next_status:
                code = state.fail_next_status
                state.fail_next_status = 0
                self._send_json(code, {"error": f"Simulated HTTP {code}"})
                return

            if method == "GET" and self.path == "/api/library":
                self._send_json(
                    200,
                    {
                        "characters": [
                            {
                                "id": "char-anchorage",
                                "name": "安克雷奇",
                                "skins": [
                                    {
                                        "id": "skin-sleep",
                                        "name": "睡衣",
                                        "variants": [
                                            {"id": "var-1", "name": "长上衣版", "workDir": r"F:\blender\睡衣皮肤版"}
                                        ],
                                    }
                                ],
                            },
                            {
                                "id": "char-nakhimov",
                                "name": "纳西莫夫",
                                "skins": [
                                    {
                                        "id": "skin-race",
                                        "name": "赛车服",
                                        "variants": [
                                            {"id": "var-2", "name": "赛车服_PMX", "workDir": r"F:\blender\纳西莫夫赛车服_PMX"}
                                        ],
                                    }
                                ],
                            },
                        ],
                        "stats": {"totalCharacters": 2, "totalVariants": 2, "dedupRatio": 0.62},
                    },
                )
                return

            if method == "POST" and self.path == "/api/scan":
                self._send_json(200, {"charactersFound": 2, "variantsFound": 14, "durationMs": 420})
                return

            if method == "GET" and self.path == "/api/variants/var-1":
                self._send_json(
                    200,
                    {
                        "variant": {"id": "var-1", "name": "长上衣版"},
                        "versions": [{"id": "ver-1", "versionLabel": "v1.0", "isRelease": True}],
                        "currentFiles": [],
                        "workingFiles": [],
                    },
                )
                return

            if method == "POST" and self.path == "/api/variants/var-1/versions":
                self._send_json(
                    200,
                    {
                        "id": "ver-2",
                        "variantId": "var-1",
                        "versionLabel": body.get("versionLabel", "v1.1"),
                        "branchName": body.get("branchName", "main"),
                        "message": body.get("message", ""),
                        "isRelease": body.get("isRelease", False),
                    },
                )
                return

            if method == "POST" and self.path == "/api/versions/compare":
                self._send_json(
                    200,
                    {
                        "fromVersion": {"id": body["fromVersionId"]},
                        "toVersion": {"id": body["toVersionId"]},
                        "pmxDiff": {"vertices": {"before": 85000, "after": 85032, "delta": 32}},
                        "fileDiffs": [],
                    },
                )
                return

            if method == "POST" and self.path == "/api/thumbnails/generate":
                self._send_json(200, {"generated": 1, "skipped": 0, "failed": 0})
                return

            if method == "POST" and self.path == "/api/versions/ver-2/export":
                self._send_json(
                    200,
                    {
                        "outputPath": body.get("outputDir", r"C:\export\release.zip"),
                        "fileCount": 18,
                        "totalBytes": 42_000_000,
                        "isZip": body.get("asZip", False),
                    },
                )
                return

            self._send_json(404, {"error": f"Unknown route {method} {self.path}"})

        def _send_json(self, status: int, obj: Any) -> None:
            data = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self) -> None:  # noqa: N802
            self._handle("GET")

        def do_POST(self) -> None:  # noqa: N802
            self._handle("POST")

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, state, f"http://127.0.0.1:{port}"


@pytest.fixture()
def mock_api():
    server, state, url = _start_mock_api_server()
    try:
        yield url, state
    finally:
        server.shutdown()
        server.server_close()


def test_mcp_initialize_and_tools_list(mock_api):
    url, _state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    init_resp = mcp.handle_message(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2024-11-05", "clientInfo": {"name": "pytest"}},
        }
    )
    assert init_resp is not None
    assert init_resp["result"]["protocolVersion"] == "2024-11-05"
    assert init_resp["result"]["serverInfo"]["name"] == "model-vault-mcp"

    # Notification produces no response
    assert mcp.handle_message({"jsonrpc": "2.0", "method": "notifications/initialized"}) is None
    assert mcp.initialized is True

    # Ping
    assert mcp.handle_message({"jsonrpc": "2.0", "id": 2, "method": "ping"})["result"] == {}

    # List tools
    list_resp = mcp.handle_message({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})
    tools = list_resp["result"]["tools"]
    names = {t["name"] for t in tools}
    assert names == {
        "list_models",
        "scan_workspace",
        "get_variant_versions",
        "create_version_snapshot",
        "compare_model_versions",
        "generate_preview_thumbnail",
        "export_release_package",
    }


def test_mcp_all_seven_tools_dispatch_to_http_api(mock_api):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    def call_tool(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = mcp.handle_message(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }
        )
        assert resp is not None
        assert resp["result"]["isError"] is False
        return json.loads(resp["result"]["content"][0]["text"])

    # 1. list_models (unfiltered + filtered)
    lib_all = call_tool(1, "list_models", {})
    assert len(lib_all["characters"]) == 2
    lib_filtered = call_tool(2, "list_models", {"character": "安克雷奇"})
    assert len(lib_filtered["characters"]) == 1
    assert lib_filtered["characters"][0]["name"] == "安克雷奇"

    # 2. scan_workspace
    scan = call_tool(3, "scan_workspace", {"workspaceRoot": r"F:\blender"})
    assert scan["variantsFound"] == 14

    # 3. get_variant_versions
    detail = call_tool(4, "get_variant_versions", {"variantId": "var-1"})
    assert detail["variant"]["id"] == "var-1"

    # 4. create_version_snapshot
    created = call_tool(
        5,
        "create_version_snapshot",
        {
            "variantId": "var-1",
            "versionLabel": "v1.4",
            "branchName": "main",
            "message": "腰部物理优化",
            "isRelease": True,
        },
    )
    assert created["versionLabel"] == "v1.4"
    assert created["isRelease"] is True

    # 5. compare_model_versions
    diff = call_tool(
        6,
        "compare_model_versions",
        {"fromVersionId": "ver-1", "toVersionId": "ver-2"},
    )
    assert diff["pmxDiff"]["vertices"]["delta"] == 32

    # 6. generate_preview_thumbnail
    thumb = call_tool(
        7,
        "generate_preview_thumbnail",
        {"variantId": "var-1", "mode": "fast", "force": True},
    )
    assert thumb["generated"] == 1

    # 7. export_release_package
    exported = call_tool(
        8,
        "export_release_package",
        {
            "versionId": "ver-2",
            "outputDir": r"C:\export\anchorage_v14",
            "includeReadme": True,
            "asZip": True,
            "includeBlend": False,
        },
    )
    assert exported["isZip"] is True
    assert exported["fileCount"] == 18

    # Confirm exact HTTP methods & endpoints hit
    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/library") in seen
    assert ("POST", "/api/scan") in seen
    assert ("GET", "/api/variants/var-1") in seen
    assert ("POST", "/api/variants/var-1/versions") in seen
    assert ("POST", "/api/versions/compare") in seen
    assert ("POST", "/api/thumbnails/generate") in seen
    assert ("POST", "/api/versions/ver-2/export") in seen


def test_mcp_error_handling_http_500_and_unreachable(mock_api):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    state.fail_next_status = 500
    resp = mcp.handle_message(
        {
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {"name": "list_models", "arguments": {}},
        }
    )
    assert resp["result"]["isError"] is True
    assert "HTTP 500" in resp["result"]["content"][0]["text"]

    # Unreachable server returns clean isError=True rather than crashing
    dead_mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url="http://127.0.0.1:1", timeout=1.0))
    resp_dead = dead_mcp.handle_message(
        {
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {"name": "list_models", "arguments": {}},
        }
    )
    assert resp_dead["result"]["isError"] is True
    assert "Cannot reach" in resp_dead["result"]["content"][0]["text"]


def test_mcp_stdio_both_jsonl_and_content_length_framing(mock_api):
    url, _state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    # 1. Newline-delimited JSON-RPC (standard MCP stdio spec)
    jsonl_in = io.BytesIO(
        (
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}) + "\n"
            + json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"
            + json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}) + "\n"
        ).encode("utf-8")
    )
    jsonl_out = io.BytesIO()
    mcp.serve_streams(jsonl_in, jsonl_out)
    lines = [ln for ln in jsonl_out.getvalue().decode("utf-8").splitlines() if ln.strip()]
    assert len(lines) == 2
    assert json.loads(lines[0])["id"] == 1
    assert len(json.loads(lines[1])["result"]["tools"]) == 7

    # 2. Content-Length framed JSON-RPC
    msg = json.dumps({"jsonrpc": "2.0", "id": 9, "method": "ping"}).encode("utf-8")
    framed_in = io.BytesIO(f"Content-Length: {len(msg)}\r\n\r\n".encode("ascii") + msg)
    framed_out = io.BytesIO()
    mcp.serve_streams(framed_in, framed_out)
    raw = framed_out.getvalue()
    assert raw.startswith(b"Content-Length:")
    _hdr, body = raw.split(b"\r\n\r\n", 1)
    assert json.loads(body.decode("utf-8")) == {"jsonrpc": "2.0", "id": 9, "result": {}}


def test_mcp_stdio_handles_utf8_bom_and_api_token(mock_api):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url, api_token="secret-nas-token"))

    # Simulate Windows PowerShell 5.1 piping UTF-8 BOM on line 1 (JSONL)
    bom_jsonl = io.BytesIO(
        b"\xef\xbb\xbf"
        + (json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}) + "\n").encode("utf-8")
        + (
            json.dumps(
                {
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "tools/call",
                    "params": {"name": "list_models", "arguments": {}},
                }
            )
            + "\n"
        ).encode("utf-8")
    )
    out = io.BytesIO()
    mcp.serve_streams(bom_jsonl, out)
    lines = [ln for ln in out.getvalue().decode("utf-8").splitlines() if ln.strip()]
    assert len(lines) == 2
    assert json.loads(lines[0])["id"] == 1
    assert "error" not in json.loads(lines[0])
    assert json.loads(lines[1])["result"]["isError"] is False

    # Verify API token headers forwarded cleanly
    assert state.headers[-1].get("x-vault-token") == "secret-nas-token"
    assert state.headers[-1].get("authorization") == "Bearer secret-nas-token"

    # Also verify BOM before Content-Length header and inside Content-Length body
    bom_body = b"\xef\xbb\xbf" + json.dumps({"jsonrpc": "2.0", "id": 3, "method": "ping"}).encode("utf-8")
    bom_framed = io.BytesIO(
        b"\xef\xbb\xbf" + f"Content-Length: {len(bom_body)}\r\n\r\n".encode("ascii") + bom_body
    )
    out_framed = io.BytesIO()
    mcp.serve_streams(bom_framed, out_framed)
    raw = out_framed.getvalue()
    assert raw.startswith(b"Content-Length:")
    _hdr, body = raw.split(b"\r\n\r\n", 1)
    assert json.loads(body.decode("utf-8")) == {"jsonrpc": "2.0", "id": 3, "result": {}}


def test_mcp_subprocess_stdio_roundtrip(mock_api):
    url, _state = mock_api
    env = dict(os.environ)
    env["PYTHONPATH"] = str(PYTHON_ROOT)
    env["MODEL_VAULT_API_URL"] = url

    stdin_payload = (
        json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}) + "\n"
        + json.dumps(
            {
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "list_models", "arguments": {}},
            }
        )
        + "\n"
    )
    proc = subprocess.run(
        [sys.executable, "-m", "model_vault_worker.mcp_server"],
        input=stdin_payload,
        capture_output=True,
        text=True,
        encoding="utf-8",
        env=env,
        timeout=15,
        check=True,
    )
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(lines) == 2
    r1 = json.loads(lines[0])
    r2 = json.loads(lines[1])
    assert r1["id"] == 1
    assert r2["id"] == 2
    assert r2["result"]["isError"] is False
    lib = json.loads(r2["result"]["content"][0]["text"])
    assert len(lib["characters"]) == 2
