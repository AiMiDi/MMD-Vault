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

from model_vault_worker.blake3_verify import blake3_hex_bytes
from model_vault_worker.mcp_server import (
    ModelVaultApiClient,
    ModelVaultMcpServer,
)

PYTHON_ROOT = Path(__file__).resolve().parent.parent
SAMPLE_ZIP_PAYLOAD = b"PK\x03\x04" + b"model-vault-v2-sample-zip-payload-" * 80
SAMPLE_ZIP_BLAKE3 = blake3_hex_bytes(SAMPLE_ZIP_PAYLOAD)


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
            ctype = (self.headers.get("Content-Type") or "").lower()
            if raw_body and "json" in ctype:
                body: Any = json.loads(raw_body.decode("utf-8"))
            elif raw_body:
                body = raw_body
            else:
                body = None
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

            if method == "PATCH" and self.path == "/api/variants/var-1":
                self._send_json(
                    200,
                    {
                        "id": "var-1",
                        "characterName": body.get("characterName", "安克雷奇"),
                        "skinName": body.get("skinName", "睡衣"),
                        "name": body.get("name", "偏肩长上衣"),
                        "tags": body.get("tags", []),
                    },
                )
                return

            if method == "PUT" and self.path == "/api/variants/var-1/thumbnail":
                self._send_json(
                    200,
                    {
                        "variantId": "var-1",
                        "thumbnailPath": "/data/vault/cache/thumbnails/var-1.png",
                        "sizeBytes": len(raw_body),
                    },
                )
                return

            if method == "POST" and self.path == "/api/variants/prune-empty":
                self._send_json(
                    200,
                    {
                        "prunedVariants": 55,
                        "prunedSkins": 7,
                        "prunedCharacters": 1,
                    },
                )
                return

            # --- v2 M1+M2 endpoints ---
            if method == "GET" and self.path == "/api/v2/assets/asset-1/graph":
                self._send_json(
                    200,
                    {
                        "asset": {"id": "asset-1", "name": "偏肩长上衣", "legacyVariantId": "var-1"},
                        "refs": [
                            {"kind": "branch", "name": "main", "targetVersionId": "c-2", "isProtected": False},
                            {"kind": "branch", "name": "实验/发片优化", "targetVersionId": "c-3", "isProtected": False},
                            {"kind": "tag", "name": "release-v2.0", "targetVersionId": "c-1", "isProtected": True},
                        ],
                        "commits": [
                            {
                                "id": "c-1",
                                "versionLabel": "v2.0",
                                "parents": [],
                                "branchPins": [],
                                "tagPins": ["release-v2.0"],
                                "fileCount": 12,
                                "totalRawSize": 50_000_000,
                                "totalStoredSize": 22_000_000,
                                "isRelease": True,
                                "availability": "archived",
                            },
                            {
                                "id": "c-2",
                                "versionLabel": "v2.1",
                                "parents": ["c-1"],
                                "branchPins": ["main"],
                                "tagPins": [],
                                "fileCount": 12,
                                "totalRawSize": 50_100_000,
                                "totalStoredSize": 4_000_000,
                                "isRelease": False,
                                "availability": "archived",
                            },
                            {
                                "id": "c-3",
                                "versionLabel": "v2.1-exp",
                                "parents": ["c-1"],
                                "branchPins": ["实验/发片优化"],
                                "tagPins": [],
                                "fileCount": 12,
                                "totalRawSize": 50_200_000,
                                "totalStoredSize": 3_500_000,
                                "isRelease": False,
                                "availability": "archived",
                            },
                        ],
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/assets/asset-1/refs":
                self._send_json(
                    200,
                    {
                        "assetId": "asset-1",
                        "kind": body.get("kind", "branch"),
                        "name": body["name"],
                        "targetVersionId": body["fromCommitId"],
                        "isProtected": bool(body.get("isProtected", False)),
                        "generation": 1,
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/assets/asset-1/commits":
                if body.get("expectedHeadId") == "c-stale":
                    self._send_json(
                        409,
                        {
                            "errorCode": "HEAD_MOVED",
                            "message": "Branch 'main' head moved from c-stale to c-2",
                            "expectedHeadId": "c-stale",
                            "actualHeadId": "c-2",
                        },
                    )
                    return
                self._send_json(
                    200,
                    {
                        "id": "c-4",
                        "versionLabel": body.get("versionLabel", "v2.2"),
                        "branchName": body.get("branchName", "main"),
                        "message": body.get("message", ""),
                        "isRelease": bool(body.get("isRelease", False)),
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/downloads/plan":
                first_commit = (body.get("items") or [{}])[0].get("commitId")
                if first_commit == "c-missing-dep-422":
                    self._send_json(
                        422,
                        {
                            "errorCode": "MISSING_DEPENDENCY",
                            "message": "Required texture tex/hair_albedo.png is missing from archive",
                            "missingDependencies": ["tex/hair_albedo.png"],
                        },
                    )
                    return
                if first_commit == "c-missing-dep-plan":
                    self._send_json(
                        200,
                        {
                            "planId": "plan-incomplete",
                            "expiresAt": "2026-12-16T03:00:00Z",
                            "totalFiles": 2,
                            "totalBytes": len(SAMPLE_ZIP_PAYLOAD),
                            "missingDependencies": ["tex/missing_cloth.png"],
                            "collisions": [],
                            "warnings": ["1 missing texture"],
                            "entries": [],
                        },
                    )
                    return
                self._send_json(
                    200,
                    {
                        "planId": "plan-corrupt" if first_commit == "c-corrupt" else "plan-1",
                        "expiresAt": "2026-12-16T03:00:00Z",
                        "totalFiles": 12,
                        "totalBytes": len(SAMPLE_ZIP_PAYLOAD),
                        "missingDependencies": [],
                        "collisions": [],
                        "warnings": [],
                        "entries": [
                            {"relPath": "PMX/AC_Sleep_v1.pmx", "rawSize": 1024},
                            {"relPath": "manifest.json", "rawSize": 256},
                        ],
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/downloads":
                pid = body.get("planId")
                if pid == "plan-corrupt":
                    self._send_json(
                        200,
                        {
                            "downloadId": "dl-corrupt",
                            "status": "ready",
                            "fileName": "corrupt.zip",
                            "totalBytes": len(SAMPLE_ZIP_PAYLOAD),
                            "blake3Hash": "0" * 64,
                            "downloadUrl": "/api/v2/downloads/dl-corrupt/content",
                        },
                    )
                    return
                self._send_json(
                    200,
                    {
                        "downloadId": "dl-1",
                        "status": "ready",
                        "fileName": "偏肩长上衣_v2.0.zip",
                        "totalBytes": len(SAMPLE_ZIP_PAYLOAD),
                        "blake3Hash": SAMPLE_ZIP_BLAKE3,
                        "downloadUrl": "/api/v2/downloads/dl-1/content",
                    },
                )
                return

            if method == "GET" and self.path in (
                "/api/v2/downloads/dl-1/content",
                "/api/v2/downloads/dl-corrupt/content",
            ):
                self.send_response(200)
                self.send_header("Content-Type", "application/zip")
                self.send_header("Content-Length", str(len(SAMPLE_ZIP_PAYLOAD)))
                self.send_header("ETag", f'"{SAMPLE_ZIP_BLAKE3}"')
                self.end_headers()
                self.wfile.write(SAMPLE_ZIP_PAYLOAD)
                return

            # --- v2 M2W / M3G / M4L endpoints (exact #91 vault-engine DTO shapes) ---
            if method == "GET" and self.path == "/api/v2/workspaces/ws-1/status":
                self._send_json(
                    200,
                    {
                        "workspace": {
                            "id": "ws-1",
                            "name": "本地 SSD 工作区",
                            "localRoot": r"D:\mv-work",
                            "vaultId": "vault-local",
                            "copyCount": 1,
                        },
                        "copies": [
                            {
                                "id": "cp-1",
                                "workspaceId": "ws-1",
                                "assetId": "asset-1",
                                "assetName": "偏肩长上衣",
                                "branchName": "main",
                                "baseCommitId": "c-2",
                                "baseVersionLabel": "v2.1",
                                "localDir": r"D:\mv-work\anchorage_sleep",
                                "managed": True,
                                "status": "modified",
                                "visibleStatus": "modified",
                                "files": [
                                    {"relPath": "PMX/AC_Sleep_v1.pmx", "role": "pmx", "status": "modified", "selectableForCommit": True},
                                    {"relPath": "安克雷奇_偏肩长上衣_正式版1.blend", "role": "blend", "status": "modified", "selectableForCommit": True},
                                ],
                                "modifiedCount": 2,
                                "releasableBytes": 0,
                            }
                        ],
                        "outbox": [],
                        "shelves": [],
                        "nasReachable": True,
                        "lastVerifiedAt": "2026-12-16T02:10:00Z",
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/workspaces/ws-1/submit":
                if body.get("expectedHeadId") == "c-stale":
                    self._send_json(
                        409,
                        {
                            "errorCode": "HEAD_MOVED",
                            "message": "Remote head moved before workspace submit",
                            "expectedHeadId": "c-stale",
                            "actualHeadId": "c-2",
                        },
                    )
                    return
                self._send_json(
                    201,
                    {
                        "commitId": "c-5",
                        "versionLabel": body.get("versionLabel", "v2.3"),
                        "branchName": body.get("branchName", "main"),
                        "outboxId": "ob-1",
                        "outboxStatus": "confirmed" if body.get("pushToNas", True) else "pending",
                        "totalFiles": 35,
                        "baselineReusedCount": 34,
                        "modifiedCommittedCount": 1,
                        "uploadedBytes": 120_000,
                        "idempotentReplay": False,
                        "remainingModifiedCount": 1,
                        "errorCode": None,
                        "errorMessage": None,
                        "selectedPaths": body.get("selectedPaths", []),
                    },
                )
                return

            if method == "GET" and self.path == "/api/v2/storage/stats":
                self._send_json(
                    200,
                    {
                        "totalLogicalBytes": 10_000_000_000,
                        "perCharacterUniqueSumBytes": 6_500_000_000,
                        "globalUniqueFileBytes": 6_100_000_000,
                        "crossCharacterSavedBytes": 400_000_000,
                        "globalUniqueChunkBytes": 2_400_000_000,
                        "compressedPayloadBytes": 1_850_000_000,
                        "wholeBlobStoredBytes": 450_000_000,
                        "chunkedStoredBytes": 1_400_000_000,
                        "dbAndIndexBytes": 12_000_000,
                        "cacheBytes": 30_000_000,
                        "exportsBytes": 0,
                        "workspaceCopiesBytes": 0,
                        "totalVaultDiskBytes": 1_892_000_000,
                        "totalFiles": 2518,
                        "uniqueFiles": 561,
                        "totalChunks": 9800,
                        "uniqueChunks": 3420,
                        "wholeBlobFiles": 120,
                        "chunkedFiles": 441,
                        "dedupRatio": 0.815,
                        "perCharacter": [],
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/compatibility/preview":
                if body.get("vmdFileId") == "vmd-cam":
                    self._send_json(
                        200,
                        {
                            "notApplicable": True,
                            "isCameraOnly": True,
                            "isPose": False,
                            "notApplicableReason": "纯镜头动作，不适用骨骼/表情覆盖检查",
                            "physicsVerified": False,
                            "disclaimer": "仅名称覆盖检查 · 物理与穿模需独立验收",
                        },
                    )
                    return
                self._send_json(
                    200,
                    {
                        "pmxFileName": "Anchorage_Moon_33_v1.pmx",
                        "vmdFileName": "StepTest.vmd",
                        "analyzerEngine": "libmmd-cpp",
                        "parserBuild": "scanner-pmx/0.1.0",
                        "isCameraOnly": False,
                        "isPose": False,
                        "notApplicable": False,
                        "boneCoveragePct": 100.0,
                        "morphCoveragePct": 80.0,
                        "totalVmdBones": 31,
                        "matchedBonesCount": 31,
                        "totalVmdMorphs": 5,
                        "matchedMorphsCount": 4,
                        "totalBoneKeyframes": 455,
                        "totalMorphKeyframes": 42,
                        "maxFrame": 240,
                        "matchedBones": [],
                        "missingBones": [],
                        "matchedMorphs": [],
                        "missingMorphs": ["ウィンク２"],
                        "warnings": [],
                        "physicsVerified": False,
                        "disclaimer": "仅名称覆盖检查 · 物理与穿模需独立验收",
                        "discrepancyNotes": [],
                    },
                )
                return

            # --- Wave 3 M4-M9 & Custom Categories endpoints (exact #115 vault-engine DTOs) ---
            if method == "POST" and self.path == "/api/v2/parts/index":
                assert body.get("commitId"), "IndexPartsRequest requires commitId"
                self._send_json(
                    200,
                    {
                        "commitId": body["commitId"],
                        "indexedCount": 2,
                        "preservedBindings": 1,
                        "needsRebindCount": 0,
                        "parts": [
                            {
                                "id": "part-occ-1",
                                "name": "AC_T_01_偏肩长上衣",
                                "displayName": "偏肩长上衣",
                                "slot": "top",
                                "sourceFormat": "blend",
                                "vertexCount": 41052,
                            },
                            {
                                "id": "part-occ-2",
                                "name": "AC_Full",
                                "displayName": "原服装完整版",
                                "slot": "outfit",
                                "sourceFormat": "pmx",
                                "vertexCount": 43731,
                            },
                        ],
                        "warnings": [],
                    },
                )
                return

            if method == "GET" and self.path.startswith("/api/v2/parts"):
                self._send_json(
                    200,
                    {
                        "parts": [
                            {
                                "id": "part-occ-1",
                                "occurrenceId": "part-occ-1",
                                "assetId": "asset-1",
                                "assetName": "安克雷奇_睡衣",
                                "slot": "top",
                                "level": "L1",
                                "sourceFormat": "blend",
                                "name": "AC_T_01_偏肩长上衣",
                                "displayName": "偏肩长上衣",
                                "vertexCount": 41052,
                                "needsReview": False,
                            }
                        ],
                        "total": 1,
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/parts/part-occ-1/extract":
                self._send_json(
                    201,
                    {
                        "partAssetId": "part-asset-1",
                        "commitId": "part-commit-1",
                        "versionLabel": "v1.0",
                        "partName": body.get("partName", "偏肩长上衣"),
                        "level": "L2",
                        "fileCount": 4,
                        "totalBytes": 14_108_513,
                        "warnings": [],
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/media/pairings/preview":
                assert body.get("commitId"), "PreviewAudioPairingsRequest requires commitId"
                self._send_json(
                    200,
                    [
                        {
                            "vmdFileId": "vmd-1",
                            "vmdRelPath": "StepTest.vmd",
                            "wavFileId": "wav-1",
                            "wavRelPath": "StepTest.wav",
                            "wavBlake3Hash": "ab" * 32,
                            "confidence": 0.96,
                            "durationDiffMs": 12,
                            "reasons": ["same_directory", "stem_match"],
                            "sameNameConflict": False,
                        }
                    ],
                )
                return

            if method == "POST" and self.path == "/api/v2/assemblies/resolve":
                assert body.get("name"), "ResolveAssemblyRequest requires name"
                assert isinstance(body.get("slots"), list) and body["slots"]
                for s in body["slots"]:
                    assert s.get("slot") and s.get("assetId") and s.get("commitId")
                self._send_json(
                    200,
                    {
                        "name": body["name"],
                        "slots": body["slots"],
                        "dependencies": [],
                        "totalBytes": 63_400_000,
                        "compatibility": {
                            "overall": "compatible",
                            "rig": "compatible",
                            "textures": "compatible",
                            "geometry": "compatible",
                            "motion": "unverified",
                            "issues": [],
                        },
                        "allowedOutputs": ["sources", "pmx", "blend"],
                        "manifestHash": "cd" * 32,
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/assemblies/build":
                assert body.get("targetFormat") in ("sources", "pmx", "blend")
                assert body.get("outfitCommitId") or body.get("resolveRequest")
                self._send_json(
                    200,
                    {
                        "jobId": "job-asm-1",
                        "status": "succeeded",
                        "targetFormat": body["targetFormat"],
                        "downloadUrl": "/api/v2/downloads/dl-asm-1/content",
                        "outputAssetId": None,
                        "outputCommitId": None,
                        "verificationReport": {
                            "ok": True,
                            "engine": "blender-5.3.1",
                            "vertexCount": 78850,
                            "boneCount": 267,
                            "materialCount": 27,
                            "missingTextures": [],
                            "warnings": [],
                            "errors": [],
                            "physicsVerified": False,
                        },
                    },
                )
                return

            if method == "GET" and self.path == "/api/v2/categories":
                self._send_json(
                    200,
                    {
                        "categories": [
                            {
                                "id": "cat-1",
                                "parentId": None,
                                "name": "碧蓝航线",
                                "kind": "custom",
                                "color": "#38bdf8",
                                "icon": "folder",
                                "sortOrder": 0,
                                "assetCount": 4,
                            },
                            {
                                "id": "cat-2",
                                "parentId": "cat-1",
                                "name": "动作音频",
                                "kind": "motion",
                                "color": "#a855f7",
                                "icon": "music",
                                "sortOrder": 1,
                                "assetCount": 2,
                            },
                        ],
                        "assetCategories": {"asset-1": ["cat-1"]},
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/categories":
                self._send_json(
                    201,
                    {
                        "id": "cat-new",
                        "parentId": body.get("parentId"),
                        "name": body["name"],
                        "kind": body.get("kind", "custom"),
                        "color": body.get("color", "#38bdf8"),
                        "icon": body.get("icon", "folder"),
                        "sortOrder": body.get("sortOrder", 0),
                        "assetCount": 0,
                    },
                )
                return

            if method == "PUT" and self.path == "/api/v2/assets/asset-1/categories":
                self._send_json(
                    200,
                    {
                        "assetId": "asset-1",
                        "categoryIds": body.get("categoryIds", []),
                        "assetKind": body.get("assetKind", "model"),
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

        def do_PATCH(self) -> None:  # noqa: N802
            self._handle("PATCH")

        def do_PUT(self) -> None:  # noqa: N802
            self._handle("PUT")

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
        "organize_variant",
        "update_variant_thumbnail",
        "prune_empty_variants",
        "get_asset_graph",
        "create_branch_or_tag",
        "plan_version_download",
        "download_version_package",
        "get_workspace_status",
        "submit_workspace_changes",
        "get_storage_stats",
        "check_mmd_compatibility",
        "index_parts",
        "search_parts",
        "extract_part_asset",
        "preview_audio_pairings",
        "resolve_outfit_assembly",
        "build_outfit_assembly",
        "list_categories",
        "assign_asset_categories",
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
    assert len(json.loads(lines[1])["result"]["tools"]) == 26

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


def test_mcp_organize_thumbnail_and_prune_tools(mock_api, tmp_path: Path):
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

    # 8. organize_variant (PATCH /api/variants/:id)
    org = call_tool(
        101,
        "organize_variant",
        {
            "variantId": "var-1",
            "name": "偏肩长上衣",
            "characterName": "安克雷奇",
            "skinName": "睡衣",
            "tags": ["睡衣", "PMX", "Blender"],
        },
    )
    assert org["name"] == "偏肩长上衣"
    assert org["tags"] == ["睡衣", "PMX", "Blender"]
    assert ("PATCH", "/api/variants/var-1") in [(m, p) for m, p, _ in state.requests]

    # 9. update_variant_thumbnail (PUT /api/variants/:id/thumbnail)
    png_file = tmp_path / "cover.png"
    png_bytes = b"\x89PNG\r\n\x1a\n" + b"\x00" * 32
    png_file.write_bytes(png_bytes)

    thumb_res = call_tool(
        102,
        "update_variant_thumbnail",
        {"variantId": "var-1", "imagePath": str(png_file)},
    )
    assert thumb_res["variantId"] == "var-1"
    assert thumb_res["sizeBytes"] == len(png_bytes)
    assert state.requests[-1][0] == "PUT"
    assert state.requests[-1][1] == "/api/variants/var-1/thumbnail"
    assert state.requests[-1][2] == png_bytes
    assert state.headers[-1].get("content-type") == "image/png"

    # 10. prune_empty_variants (POST /api/variants/prune-empty)
    pruned = call_tool(103, "prune_empty_variants", {})
    assert pruned["prunedVariants"] == 55
    assert ("POST", "/api/variants/prune-empty") in [(m, p) for m, p, _ in state.requests]


def test_mcp_v2_graph_refs_downloads_and_error_propagation(mock_api, tmp_path: Path):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    def call_raw(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = mcp.handle_message(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }
        )
        assert resp is not None
        return resp["result"]

    # 11. get_asset_graph
    g_res = call_raw(201, "get_asset_graph", {"assetId": "asset-1"})
    assert g_res["isError"] is False
    graph = json.loads(g_res["content"][0]["text"])
    assert len(graph["refs"]) == 3
    assert len(graph["commits"]) == 3

    # 12. create_branch_or_tag (branch + protected tag)
    br_res = call_raw(
        202,
        "create_branch_or_tag",
        {
            "assetId": "asset-1",
            "kind": "branch",
            "name": "实验/腰部联动",
            "fromCommitId": "c-1",
        },
    )
    assert br_res["isError"] is False
    br = json.loads(br_res["content"][0]["text"])
    assert br["kind"] == "branch"
    assert br["targetVersionId"] == "c-1"

    tag_res = call_raw(
        203,
        "create_branch_or_tag",
        {
            "assetId": "asset-1",
            "kind": "tag",
            "name": "release-v2.0",
            "fromCommitId": "c-1",
            "isProtected": True,
        },
    )
    assert tag_res["isError"] is False
    tg = json.loads(tag_res["content"][0]["text"])
    assert tg["kind"] == "tag"
    assert tg["isProtected"] is True

    # 13. plan_version_download
    plan_res = call_raw(
        204,
        "plan_version_download",
        {
            "assetId": "asset-1",
            "commitId": "c-1",
            "scope": "full_project",
            "format": "zip",
            "includeManifest": True,
        },
    )
    assert plan_res["isError"] is False
    plan = json.loads(plan_res["content"][0]["text"])
    assert plan["planId"] == "plan-1"
    assert plan["totalFiles"] == 12
    assert plan["missingDependencies"] == []

    # 14. download_version_package -> streams to explicit outputPath & verifies BLAKE3 + byte length
    out_zip = tmp_path / "out" / "偏肩长上衣_v2.0.zip"
    dl_res = call_raw(
        205,
        "download_version_package",
        {"planId": "plan-1", "outputPath": str(out_zip)},
    )
    assert dl_res["isError"] is False
    dl = json.loads(dl_res["content"][0]["text"])
    assert dl["ok"] is True
    assert dl["bytesWritten"] == len(SAMPLE_ZIP_PAYLOAD)
    assert dl["blake3Hash"] == SAMPLE_ZIP_BLAKE3
    assert dl["hashVerified"] is True
    assert out_zip.is_file()
    assert out_zip.read_bytes() == SAMPLE_ZIP_PAYLOAD

    # Corrupt BLAKE3 rejection must NOT write a corrupt file
    bad_zip = tmp_path / "out" / "corrupt.zip"
    bad_res = call_raw(
        206,
        "download_version_package",
        {"planId": "plan-corrupt", "outputPath": str(bad_zip)},
    )
    assert bad_res["isError"] is True
    assert "BLAKE3 hash mismatch" in bad_res["content"][0]["text"]
    assert not bad_zip.exists()

    # HEAD_MOVED (409) structured error propagation on v2 commit
    head_err = call_raw(
        207,
        "create_version_snapshot",
        {
            "variantId": "asset-1",
            "branchName": "main",
            "message": "stale head commit",
            "expectedHeadId": "c-stale",
            "idempotencyKey": "idem-001",
        },
    )
    assert head_err["isError"] is True
    head_txt = head_err["content"][0]["text"]
    assert "409" in head_txt
    assert "HEAD_MOVED" in head_txt
    assert "c-stale" in head_txt
    assert "c-2" in head_txt

    # MISSING_DEPENDENCY (422) server error propagation on plan_version_download
    miss_422 = call_raw(
        208,
        "plan_version_download",
        {"assetId": "asset-1", "commitId": "c-missing-dep-422"},
    )
    assert miss_422["isError"] is True
    miss_txt = miss_422["content"][0]["text"]
    assert "422" in miss_txt
    assert "MISSING_DEPENDENCY" in miss_txt
    assert "tex/hair_albedo.png" in miss_txt

    # MISSING_DEPENDENCY auto-plan guard in download_version_package
    miss_auto = call_raw(
        209,
        "download_version_package",
        {
            "assetId": "asset-1",
            "commitId": "c-missing-dep-plan",
            "outputPath": str(tmp_path / "blocked.zip"),
        },
    )
    assert miss_auto["isError"] is True
    assert "MISSING_DEPENDENCY" in miss_auto["content"][0]["text"]
    assert not (tmp_path / "blocked.zip").exists()

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/v2/assets/asset-1/graph") in seen
    assert ("POST", "/api/v2/assets/asset-1/refs") in seen
    assert ("POST", "/api/v2/assets/asset-1/commits") in seen
    assert ("POST", "/api/v2/downloads/plan") in seen
    assert ("POST", "/api/v2/downloads") in seen
    assert ("GET", "/api/v2/downloads/dl-1/content") in seen


def test_mvault_cli_v2_subcommands_against_mock_api(mock_api, tmp_path: Path):
    url, _state = mock_api
    mv_script = Path(r"f:\blender\.agents\skills\model-vault\scripts\mvault.py")
    if not mv_script.is_file():
        pytest.skip("Workspace skill mvault.py not present")

    def run_mv(*mv_args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(mv_script), "--url", url, *mv_args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=15,
            check=True,
        )

    p_graph = run_mv("graph", "asset-1")
    assert "偏肩长上衣" in p_graph.stdout
    assert "实验/发片优化" in p_graph.stdout

    p_br = run_mv("branch", "asset-1", "实验/新分支", "--from", "c-1")
    assert "分支创建成功" in p_br.stdout

    p_tg = run_mv("tag", "asset-1", "release-v2.0", "--from", "c-1", "--protected")
    assert "标签创建成功" in p_tg.stdout

    p_plan = run_mv("download-plan", "asset-1", "c-1", "--json")
    assert json.loads(p_plan.stdout)["planId"] == "plan-1"

    cli_zip = tmp_path / "cli_dl.zip"
    p_dl = run_mv("download", "--plan", "plan-1", "--out", str(cli_zip), "--json")
    dl_obj = json.loads(p_dl.stdout)
    assert dl_obj["ok"] is True
    assert dl_obj["bytesWritten"] == len(SAMPLE_ZIP_PAYLOAD)
    assert dl_obj["hashVerified"] is True
    assert cli_zip.read_bytes() == SAMPLE_ZIP_PAYLOAD

    p_ws = run_mv("ws-status", "ws-1")
    assert "本地 SSD 工作区" in p_ws.stdout
    assert "PMX/AC_Sleep_v1.pmx" in p_ws.stdout

    p_wsub = run_mv(
        "ws-submit",
        "ws-1",
        "-m",
        "部分提交仅含PMX",
        "--copy",
        "cp-1",
        "--path",
        "PMX/AC_Sleep_v1.pmx",
        "--json",
    )
    assert json.loads(p_wsub.stdout)["commitId"] == "c-5"

    p_st = run_mv("storage-stats")
    assert "跨角色额外节省" in p_st.stdout

    p_cp = run_mv(
        "compat",
        "--pmx-commit",
        "c-1",
        "--pmx-file",
        "pmx-1",
        "--vmd-commit",
        "c-vmd",
        "--vmd-file",
        "vmd-1",
    )
    assert "骨骼覆盖率: 100.0%" in p_cp.stdout
    assert "ウィンク２" in p_cp.stdout

    # Wave 3 M4-M9 + Custom Categories mvault subcommands (exact #115 DTOs)
    p_pi = run_mv("parts-index", "--commit", "c-1")
    assert "偏肩长上衣" in p_pi.stdout

    p_ps = run_mv("parts-search", "--slot", "top", "--q", "上衣", "--format", "blend")
    assert "AC_T_01_偏肩长上衣" in p_ps.stdout or "偏肩长上衣" in p_ps.stdout

    p_pe = run_mv("part-extract", "part-occ-1", "--name", "偏肩长上衣", "--include-blend", "--json")
    assert json.loads(p_pe.stdout)["partAssetId"] == "part-asset-1"

    p_ap = run_mv("audio-pairings", "--commit", "c-vmd", "--extra-audio-commit", "c-wav")
    assert "StepTest.wav" in p_ap.stdout

    p_or = run_mv(
        "outfit-resolve",
        "--name",
        "睡衣搭配",
        "--slot",
        "body:asset-body:c-body",
        "--slot",
        "top:part-asset-1:part-commit-1",
    )
    assert "compatible" in p_or.stdout

    p_ob = run_mv(
        "outfit-build",
        "--name",
        "睡衣搭配",
        "--slot",
        "body:asset-body:c-body",
        "--slot",
        "top:part-asset-1:part-commit-1",
        "--format",
        "blend",
        "--json",
    )
    assert json.loads(p_ob.stdout)["jobId"] == "job-asm-1"

    p_cats = run_mv("categories")
    assert "碧蓝航线" in p_cats.stdout

    p_cat_new = run_mv("categories", "--create", "精修合集", "--color", "#f43f5e", "--json")
    assert json.loads(p_cat_new.stdout)["id"] == "cat-new"

    p_ag = run_mv("assign-group", "asset-1", "--category-ids", "cat-1,cat-new", "--kind", "outfit", "--json")
    ag_obj = json.loads(p_ag.stdout)
    assert ag_obj["categoryIds"] == ["cat-1", "cat-new"]
    assert ag_obj["assetKind"] == "outfit"


def test_mcp_wave2_workspace_storage_and_compat_tools(mock_api):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    def call_raw(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = mcp.handle_message(
            {
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }
        )
        assert resp is not None
        return resp["result"]

    # 15. get_workspace_status
    ws_res = call_raw(301, "get_workspace_status", {"workspaceId": "ws-1"})
    assert ws_res["isError"] is False
    ws = json.loads(ws_res["content"][0]["text"])
    assert ws["workspace"]["id"] == "ws-1"
    assert len(ws["copies"]) == 1

    # 16. submit_workspace_changes (partial commit + stale HEAD_MOVED error)
    sub_res = call_raw(
        302,
        "submit_workspace_changes",
        {
            "workspaceId": "ws-1",
            "copyId": "cp-1",
            "message": "仅提交 PMX 权重调整",
            "selectedPaths": ["PMX/AC_Sleep_v1.pmx"],
            "pushToNas": True,
        },
    )
    assert sub_res["isError"] is False
    sub_data = json.loads(sub_res["content"][0]["text"])
    assert sub_data["commitId"] == "c-5"
    assert sub_data["baselineReusedCount"] == 34
    assert sub_data["selectedPaths"] == ["PMX/AC_Sleep_v1.pmx"]

    stale_res = call_raw(
        303,
        "submit_workspace_changes",
        {
            "workspaceId": "ws-1",
            "message": "stale submit",
            "expectedHeadId": "c-stale",
        },
    )
    assert stale_res["isError"] is True
    assert "HEAD_MOVED" in stale_res["content"][0]["text"]

    # 17. get_storage_stats
    st_res = call_raw(304, "get_storage_stats", {})
    assert st_res["isError"] is False
    stats = json.loads(st_res["content"][0]["text"])
    assert stats["crossCharacterSavedBytes"] == 400_000_000
    assert stats["uniqueChunks"] == 3420

    # 18. check_mmd_compatibility (regular + pure-camera VMD)
    cp_res = call_raw(
        305,
        "check_mmd_compatibility",
        {
            "pmxCommitId": "c-1",
            "pmxFileId": "pmx-1",
            "vmdCommitId": "c-vmd",
            "vmdFileId": "vmd-1",
        },
    )
    assert cp_res["isError"] is False
    compat = json.loads(cp_res["content"][0]["text"])
    assert compat["boneCoveragePct"] == 100.0
    assert compat["physicsVerified"] is False

    cam_res = call_raw(
        306,
        "check_mmd_compatibility",
        {
            "pmxCommitId": "c-1",
            "pmxFileId": "pmx-1",
            "vmdCommitId": "c-vmd",
            "vmdFileId": "vmd-cam",
        },
    )
    assert cam_res["isError"] is False
    assert json.loads(cam_res["content"][0]["text"])["notApplicable"] is True

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/v2/workspaces/ws-1/status") in seen
    assert ("POST", "/api/v2/workspaces/ws-1/submit") in seen
    assert ("GET", "/api/v2/storage/stats") in seen
    assert ("POST", "/api/v2/compatibility/preview") in seen


def test_mcp_wave3_parts_media_assembly_and_custom_categories_tools(mock_api):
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
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        return json.loads(resp["result"]["content"][0]["text"])

    # 19. index_parts (direct commitId + auto-resolving assetId -> head commit)
    idx = call_tool(401, "index_parts", {"commitId": "c-1", "includeBlend": True})
    assert idx["indexedCount"] == 2
    assert idx["preservedBindings"] == 1
    idx_from_asset = call_tool(4011, "index_parts", {"assetId": "asset-1"})
    assert idx_from_asset["commitId"] == "c-2"

    # 20. search_parts (verifies exact ?q=...&format=... query params for both primary & alias keys)
    found = call_tool(402, "search_parts", {"slot": "top", "q": "上衣", "format": "blend"})
    assert found["total"] == 1
    assert found["parts"][0]["name"] == "AC_T_01_偏肩长上衣"
    search_reqs = [p for m, p, _ in state.requests if m == "GET" and p.startswith("/api/v2/parts?")]
    assert search_reqs and "q=" in search_reqs[-1] and "format=blend" in search_reqs[-1]
    call_tool(4021, "search_parts", {"query": "旗袍", "sourceFormat": "pmx"})
    search_reqs2 = [p for m, p, _ in state.requests if m == "GET" and p.startswith("/api/v2/parts?")]
    assert "q=" in search_reqs2[-1] and "format=pmx" in search_reqs2[-1]

    # 21. extract_part_asset
    ext = call_tool(
        403,
        "extract_part_asset",
        {"partId": "part-occ-1", "partName": "偏肩长上衣", "includeBlend": True},
    )
    assert ext["partAssetId"] == "part-asset-1"
    assert ext["level"] == "L2"

    # 22. preview_audio_pairings
    pair = call_tool(
        404,
        "preview_audio_pairings",
        {"commitId": "c-vmd", "extraAudioCommitIds": ["c-wav"]},
    )
    assert isinstance(pair, list) and len(pair) == 1
    assert pair[0]["wavRelPath"] == "StepTest.wav"

    # 23. resolve_outfit_assembly (explicit slots + baseAssetId/source_bundle/both normalization)
    slots = [
        {"slot": "body", "assetId": "asset-body", "commitId": "c-body"},
        {"slot": "top", "assetId": "part-asset-1", "commitId": "part-commit-1"},
    ]
    res = call_tool(
        405,
        "resolve_outfit_assembly",
        {"name": "安克雷奇_睡衣组合", "slots": slots, "requestedOutputs": ["sources", "pmx", "blend"]},
    )
    assert res["compatibility"]["overall"] == "compatible"
    assert "blend" in res["allowedOutputs"]

    res_norm = call_tool(
        4051,
        "resolve_outfit_assembly",
        {
            "baseAssetId": "asset-body",
            "baseCommitId": "c-body",
            "slots": [{"slot": "top", "targetAssetId": "part-asset-1", "targetCommitId": "part-commit-1"}],
            "requestedOutputs": ["source_bundle", "both"],
        },
    )
    assert res_norm["name"] == "未命名搭配"
    assert [s["slot"] for s in res_norm["slots"]] == ["body", "top"]

    # 24. build_outfit_assembly (shorthand slots auto-wrapped into resolveRequest + source_bundle normalization)
    built = call_tool(
        406,
        "build_outfit_assembly",
        {
            "name": "安克雷奇_睡衣组合",
            "slots": slots,
            "targetFormat": "blend",
            "runTestMotionCommitId": "c-vmd",
        },
    )
    assert built["jobId"] == "job-asm-1"
    assert built["verificationReport"]["ok"] is True
    assert built["verificationReport"]["physicsVerified"] is False

    built_src = call_tool(
        4061,
        "build_outfit_assembly",
        {"outfitCommitId": "c-outfit-1", "targetFormat": "source_bundle", "vmdCommitId": "c-vmd"},
    )
    assert built_src["targetFormat"] == "sources"

    # 25. list_categories (all + kind filter)
    cats_all = call_tool(407, "list_categories", {})
    assert len(cats_all["categories"]) == 2
    cats_motion = call_tool(408, "list_categories", {"kind": "motion"})
    assert len(cats_motion["categories"]) == 1
    assert cats_motion["categories"][0]["id"] == "cat-2"

    # 26. assign_asset_categories (standalone create + direct assign + create-and-assign)
    created_only = call_tool(
        409,
        "assign_asset_categories",
        {"createCategory": {"name": "精修收藏", "kind": "custom", "color": "#f43f5e"}},
    )
    assert created_only["id"] == "cat-new"

    assigned = call_tool(
        410,
        "assign_asset_categories",
        {"assetId": "asset-1", "categoryIds": ["cat-1"], "assetKind": "outfit"},
    )
    assert assigned["categoryIds"] == ["cat-1"]
    assert assigned["assetKind"] == "outfit"

    combo = call_tool(
        411,
        "assign_asset_categories",
        {
            "assetId": "asset-1",
            "categoryIds": ["cat-1"],
            "createCategory": {"name": "新建并归组", "color": "#22c55e"},
        },
    )
    assert combo["createdCategory"]["id"] == "cat-new"
    assert combo["assignment"]["categoryIds"] == ["cat-1", "cat-new"]

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("POST", "/api/v2/parts/index") in seen
    assert any(m == "GET" and p.startswith("/api/v2/parts?") for m, p in seen)
    assert ("POST", "/api/v2/parts/part-occ-1/extract") in seen
    assert ("POST", "/api/v2/media/pairings/preview") in seen
    assert ("POST", "/api/v2/assemblies/resolve") in seen
    assert ("POST", "/api/v2/assemblies/build") in seen
    assert ("GET", "/api/v2/categories") in seen
    assert ("POST", "/api/v2/categories") in seen
    assert ("PUT", "/api/v2/assets/asset-1/categories") in seen
