"""Tests for the zero-dependency MCP JSON-RPC 2.0 stdio server (`mcp_server.py`)."""

from __future__ import annotations

import base64
import io
import json
import os
import subprocess
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Tuple

import pytest
from PIL import Image, PngImagePlugin

from model_vault_worker.blake3_verify import blake3_hex_bytes
from model_vault_worker.mcp_server import (
    ModelVaultApiClient,
    ModelVaultMcpServer,
)

PYTHON_ROOT = Path(__file__).resolve().parent.parent
SAMPLE_ZIP_PAYLOAD = b"PK\x03\x04" + b"model-vault-v2-sample-zip-payload-" * 80
SAMPLE_ZIP_BLAKE3 = blake3_hex_bytes(SAMPLE_ZIP_PAYLOAD)


def _make_sample_rgba_turnaround_png(width: int = 1600, height: int = 900) -> bytes:
    """Create a real RGBA PNG with transparent margin, dark black ink center square, and tEXt metadata."""
    im = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    # Paint an opaque black ink rectangle in the center (representing lineart)
    for x in range(width // 2 - 40, width // 2 + 40):
        for y in range(height // 2 - 40, height // 2 + 40):
            im.putpixel((x, y), (10, 10, 10, 255))
    info = PngImagePlugin.PngInfo()
    info.add_text("Comment", "secret-exif-comment-to-strip")
    buf = io.BytesIO()
    im.save(buf, format="PNG", pnginfo=info)
    return buf.getvalue()


SAMPLE_REF_PNG_BYTES = _make_sample_rgba_turnaround_png(1600, 900)
SAMPLE_REF_PNG_HASH = blake3_hex_bytes(SAMPLE_REF_PNG_BYTES)


class _MockApiState:
    def __init__(self) -> None:
        self.requests: List[Tuple[str, str, Any]] = []
        self.headers: List[Dict[str, str]] = []
        self.fail_next_status: int = 0
        self.blobs: Dict[str, Tuple[bytes, str]] = {
            SAMPLE_REF_PNG_HASH: (SAMPLE_REF_PNG_BYTES, "image/png"),
        }
        self.references: Dict[str, Dict[str, Any]] = {
            "ref-1": {
                "assetId": "ref-1",
                "variantId": "var-ref-1",
                "title": "安克雷奇 · 睡衣三视图",
                "characterName": "安克雷奇",
                "skinName": "睡衣",
                "refType": "turnaround",
                "tags": ["三视图", "睡衣"],
                "notes": "官方正侧背设定",
                "categoryIds": ["cat-1"],
                "activeVersionId": "ref-ver-1",
                "activeVersionLabel": "v1.0",
                "versionCount": 1,
                "imageCount": 1,
                "totalBytes": len(SAMPLE_REF_PNG_BYTES),
                "coverUrl": f"/api/blobs/{SAMPLE_REF_PNG_HASH}",
                "previewImages": [f"/api/blobs/{SAMPLE_REF_PNG_HASH}"],
                "images": [
                    {
                        "fileId": "rf-1",
                        "relPath": "front.png",
                        "fileName": "front.png",
                        "blake3Hash": SAMPLE_REF_PNG_HASH,
                        "rawSize": len(SAMPLE_REF_PNG_BYTES),
                        "width": 1600,
                        "height": 900,
                        "format": "PNG",
                        "url": f"/api/blobs/{SAMPLE_REF_PNG_HASH}",
                    }
                ],
                "createdAt": "2026-12-16T06:00:00Z",
                "updatedAt": "2026-12-16T06:00:00Z",
            }
        }
        self.ref_versions: Dict[str, List[Dict[str, Any]]] = {
            "ref-1": [
                {
                    "versionId": "ref-ver-1",
                    "versionLabel": "v1.0",
                    "message": "初始三视图",
                    "isRelease": False,
                    "createdAt": "2026-12-16T06:00:00Z",
                    "images": [dict(self.references["ref-1"]["images"][0])],
                }
            ]
        }
        self.ref_seq: int = 1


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
                resp_obj: Dict[str, Any] = {
                    "id": "ver-2",
                    "variantId": "var-1",
                    "versionLabel": body.get("versionLabel", "v1.1"),
                    "branchName": body.get("branchName", "main"),
                    "message": body.get("message", ""),
                    "isRelease": body.get("isRelease", False),
                }
                for opt in ("markShadowSynced", "syncedSourceCommitId", "generateGlbPreview"):
                    if opt in body:
                        resp_obj[opt] = body[opt]
                self._send_json(200, resp_obj)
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
                v2_resp: Dict[str, Any] = {
                    "id": "c-4",
                    "versionLabel": body.get("versionLabel", "v2.2"),
                    "branchName": body.get("branchName", "main"),
                    "message": body.get("message", ""),
                    "isRelease": bool(body.get("isRelease", False)),
                }
                for opt in ("markShadowSynced", "syncedSourceCommitId", "generateGlbPreview"):
                    if opt in body:
                        v2_resp[opt] = body[opt]
                self._send_json(200, v2_resp)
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

            if method == "GET" and self.path == "/api/v2/parts/slots":
                default_slots = [
                    {"key": "body", "label": "素体", "role": "base", "keywords": ["body"], "defaultDrawOrder": 10, "builtin": True},
                    {"key": "head", "label": "头/脸", "role": "exclusive", "keywords": ["head", "face"], "defaultDrawOrder": 20, "builtin": True},
                    {"key": "hair", "label": "发型", "role": "exclusive", "keywords": ["hair"], "defaultDrawOrder": 60, "builtin": True},
                ]
                stored = getattr(state, "part_slots", None) or list(default_slots)
                self._send_json(200, {"slots": stored, "defaults": default_slots})
                return

            if method == "PUT" and self.path == "/api/v2/parts/slots":
                saved_slots = list((body or {}).get("slots") or [])
                state.part_slots = saved_slots
                default_slots = [
                    {"key": "body", "label": "素体", "role": "base", "keywords": ["body"], "defaultDrawOrder": 10, "builtin": True},
                    {"key": "head", "label": "头/脸", "role": "exclusive", "keywords": ["head", "face"], "defaultDrawOrder": 20, "builtin": True},
                    {"key": "hair", "label": "发型", "role": "exclusive", "keywords": ["hair"], "defaultDrawOrder": 60, "builtin": True},
                ]
                self._send_json(200, {"slots": saved_slots, "defaults": default_slots})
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
                asm_resp: Dict[str, Any] = {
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
                }
                if "recipe" in body:
                    asm_resp["recipe"] = body["recipe"]
                self._send_json(200, asm_resp)
                return

            if method == "POST" and self.path == "/api/v2/commits/c-2/verify-assembly":
                self._send_json(
                    200,
                    {
                        "schemaVersion": 1,
                        "passed": True,
                        "ok": True,
                        "engine": "blender-consistency-v1",
                        "blenderVersion": "5.0.1",
                        "blendPath": "source/model.blend",
                        "summary": {
                            "meshCount": 3,
                            "armatureCount": 1,
                            "totalVertices": 42000,
                            "totalFaces": 38000,
                            "totalShapeKeys": 24,
                            "totalBones": 180,
                            "totalUvLayers": 3,
                            "totalVertexGroups": 96,
                        },
                        "driversChecked": 12,
                        "brokenDrivers": [],
                        "shapeKeyErrors": [],
                        "poseChecks": [
                            {"boneName": b, "angleDeg": 25.0, "passed": True, "nanVertices": 0}
                            for b in ((body or {}).get("poseTestBones") or ["頭"])
                        ],
                        "referenceParity": {
                            "referencePath": (body or {}).get("referenceBlendPath") or "ref.blend",
                            "vertexCountMatch": True,
                            "topologyMatch": True,
                            "uvMatch": True,
                            "weightMatch": True,
                            "shapeKeyMatch": True,
                            "driverMatch": True,
                            "maxVertexDelta": 1e-6,
                            "tolerance": (body or {}).get("maxVertexDelta", 1e-4),
                            "mismatches": [],
                        }
                        if (body or {}).get("referenceBlendPath") or (body or {}).get("referenceCommitId")
                        else None,
                        "warnings": [],
                        "errors": [],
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

            # --- v2 history prune, GC, and in-service AI ref resolve ---
            if method == "POST" and self.path == "/api/v2/vault/gc":
                dry_run = bool((body or {}).get("dryRun", True))
                self._send_json(
                    200,
                    {
                        "dryRun": dry_run,
                        "reachableCommits": 10,
                        "reachableFiles": 40,
                        "reachableChunks": 80,
                        "candidateVersions": 2,
                        "removedVersions": 0 if dry_run else 2,
                        "candidateBlobs": 3,
                        "candidateChunks": 1,
                        "removedBlobs": 0 if dry_run else 3,
                        "removedChunks": 0 if dry_run else 1,
                        "reclaimedBytes": 4_194_304,
                        "orphanDiskFiles": 1,
                        "orphanDiskBytes": 1024,
                        "expiredExportFiles": 1,
                        "expiredExportBytes": 2048,
                        "orphanThumbnailFiles": 0,
                        "orphanThumbnailBytes": 0,
                    },
                )
                return

            if method == "POST" and self.path.startswith("/api/v2/assets/") and self.path.endswith("/versions/delete"):
                aid = self.path[len("/api/v2/assets/") : -len("/versions/delete")]
                dry_run = bool((body or {}).get("dryRun", True))
                vids = list((body or {}).get("versionIds") or [])
                self._send_json(
                    200,
                    {
                        "assetId": aid,
                        "dryRun": dry_run,
                        "requestedCount": len(vids),
                        "deletable": [
                            {
                                "versionId": v,
                                "versionLabel": "v1.0",
                                "branchName": "main",
                                "message": "旧版本",
                                "createdAt": "2026-12-10T00:00:00Z",
                                "fileCount": 3,
                                "rawSize": 2_097_152,
                                "exclusiveBytes": 1_048_576,
                            }
                            for v in vids
                            if v != "c-head"
                        ],
                        "protected": [
                            {
                                "versionId": v,
                                "versionLabel": "v2.0",
                                "branchName": "main",
                                "reasons": ["分支头引用: main"],
                            }
                            for v in vids
                            if v == "c-head"
                        ],
                        "deletedVersionIds": [] if dry_run else [v for v in vids if v != "c-head"],
                        "reparentedCommits": [],
                        "estimatedReclaimableBytes": 1_048_576,
                        "reclaimableBlobs": 1,
                        "reclaimableChunks": 0,
                        "sharedProtectedFiles": 2,
                        "sharedProtectedChunks": 0,
                        "removedBlobs": 0 if dry_run else 1,
                        "removedChunks": 0,
                        "reclaimedBytes": 0 if dry_run else 1_048_576,
                        "remainingVersions": 2 if dry_run else 1,
                    },
                )
                return

            if (method == "POST" and self.path == "/api/v2/refs/resolve") or (
                method == "GET" and self.path.startswith("/api/v2/refs/resolve")
            ):
                raw_ref = (body or {}).get("ref", "") if method == "POST" else (
                    urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query).get("ref", [""])[0]
                )
                is_legacy = "mmd-vault://reference/" in raw_ref or "mmd-vault://asset/" in raw_ref
                self._send_json(
                    200,
                    {
                        "rawRef": raw_ref,
                        "canonicalShortRef": "mmd-vault://r/ref-1/rf-1",
                        "legacyUri": "mmd-vault://reference/ref-1/rf-1",
                        "kind": "reference",
                        "isLegacyFormat": is_legacy,
                        "assetId": "ref-1",
                        "variantId": "var-ref-1",
                        "versionId": "ref-ver-1",
                        "versionLabel": "v1.0",
                        "fileId": "rf-1",
                        "partId": None,
                        "blake3Hash": SAMPLE_REF_PNG_HASH,
                        "relPath": "front.png",
                        "fileName": "front.png",
                        "url": f"/api/blobs/{SAMPLE_REF_PNG_HASH}",
                        "title": "安克雷奇 · 睡衣三视图",
                        "characterName": "安克雷奇",
                        "skinName": "睡衣",
                        "workDir": None,
                    },
                )
                return

            # --- Reference Image / Concept & 3-View Library endpoints (#202 + #233) ---
            parsed_url = urllib.parse.urlsplit(self.path)
            route_path = parsed_url.path
            query_map = urllib.parse.parse_qs(parsed_url.query)

            def _record_ref_version(
                ref_obj: Dict[str, Any],
                images_snapshot: List[Dict[str, Any]],
                *,
                version_label: str | None = None,
                message: str = "",
                is_release: bool = False,
            ) -> Dict[str, Any]:
                aid_k = ref_obj["assetId"]
                hist = state.ref_versions.setdefault(aid_k, [])
                next_num = len(hist) + 1
                vid = f"{aid_k}-v{next_num}"
                lbl = version_label or f"v{next_num}"
                cloned = [dict(im) for im in images_snapshot]
                v_rec = {
                    "versionId": vid,
                    "versionLabel": lbl,
                    "message": message,
                    "isRelease": bool(is_release),
                    "createdAt": f"2026-12-17T02:{next_num:02d}:00Z",
                    "images": cloned,
                }
                hist.append(v_rec)
                ref_obj["images"] = [dict(im) for im in cloned]
                ref_obj["imageCount"] = len(cloned)
                ref_obj["totalBytes"] = sum(int(im.get("rawSize", 0)) for im in cloned)
                ref_obj["versionCount"] = len(hist)
                ref_obj["activeVersionId"] = vid
                ref_obj["activeVersionLabel"] = lbl
                ref_obj["previewImages"] = [im["url"] for im in cloned[:2]]
                ref_obj["coverUrl"] = ref_obj["previewImages"][0] if ref_obj["previewImages"] else None
                ref_obj["updatedAt"] = v_rec["createdAt"]
                return v_rec

            def _build_version_detail(ref_obj: Dict[str, Any], v_rec: Dict[str, Any]) -> Dict[str, Any]:
                imgs = [dict(im) for im in v_rec["images"]]
                return {
                    "assetId": ref_obj["assetId"],
                    "variantId": ref_obj["variantId"],
                    "title": ref_obj["title"],
                    "characterName": ref_obj.get("characterName", ""),
                    "skinName": ref_obj.get("skinName", ""),
                    "refType": ref_obj.get("refType", "concept"),
                    "versionId": v_rec["versionId"],
                    "versionLabel": v_rec["versionLabel"],
                    "message": v_rec.get("message", ""),
                    "isCurrent": v_rec["versionId"] == ref_obj.get("activeVersionId"),
                    "isRelease": bool(v_rec.get("isRelease", False)),
                    "imageCount": len(imgs),
                    "totalBytes": sum(int(im.get("rawSize", 0)) for im in imgs),
                    "createdAt": v_rec["createdAt"],
                    "coverUrl": imgs[0]["url"] if imgs else None,
                    "images": imgs,
                }

            if method == "GET" and route_path == "/api/v2/references":
                q_kw = (query_map.get("q", [""])[0] or "").strip().lower()
                ch_f = (query_map.get("character", [""])[0] or "").strip().lower()
                skin_f = (query_map.get("skin", [""])[0] or "").strip()
                rt_f = (query_map.get("refType", [""])[0] or "").strip().lower()
                tag_f = (query_map.get("tag", [""])[0] or "").strip().lower()
                cat_f = (query_map.get("categoryId", [""])[0] or "").strip()

                matched = []
                for ref in state.references.values():
                    if ch_f and ch_f not in str(ref.get("characterName", "")).lower():
                        continue
                    if skin_f:
                        ref_skin = str(ref.get("skinName", "")).strip()
                        if skin_f == "__none__":
                            if ref_skin != "":
                                continue
                        elif ref_skin.lower() != skin_f.lower():
                            continue
                    if rt_f and str(ref.get("refType", "")).lower() != rt_f:
                        continue
                    if tag_f and not any(tag_f == str(t).lower() for t in ref.get("tags", [])):
                        continue
                    if cat_f and cat_f not in (ref.get("categoryIds") or []):
                        continue
                    if q_kw:
                        hay = " ".join(
                            [
                                str(ref.get("title", "")),
                                str(ref.get("characterName", "")),
                                str(ref.get("skinName", "")),
                                str(ref.get("notes", "")),
                                " ".join(ref.get("tags") or []),
                            ]
                        ).lower()
                        if q_kw not in hay:
                            continue
                    matched.append(ref)

                all_chars = sorted({r["characterName"] for r in state.references.values() if r.get("characterName")})
                all_skins = sorted({r.get("skinName", "") for r in state.references.values() if r.get("skinName")})
                skins_by_char: Dict[str, List[str]] = {}
                for r in state.references.values():
                    cn = str(r.get("characterName") or "").strip()
                    sn = str(r.get("skinName") or "").strip()
                    if cn and sn:
                        lst = skins_by_char.setdefault(cn, [])
                        if sn not in lst:
                            lst.append(sn)
                for cn in skins_by_char:
                    skins_by_char[cn].sort()
                all_types = sorted({r["refType"] for r in state.references.values() if r.get("refType")})
                all_tags = sorted({t for r in state.references.values() for t in (r.get("tags") or [])})
                self._send_json(
                    200,
                    {
                        "references": matched,
                        "total": len(matched),
                        "characters": all_chars,
                        "skins": all_skins,
                        "skinsByCharacter": skins_by_char,
                        "refTypes": all_types,
                        "allTags": all_tags,
                    },
                )
                return

            if method == "POST" and route_path.startswith("/api/v2/commits/") and route_path.endswith("/verify"):
                cid = urllib.parse.unquote(route_path[len("/api/v2/commits/") : -len("/verify")])
                mode = str((body or {}).get("mode") or "full").strip().lower()
                is_full = mode != "fast"
                self._send_json(
                    200,
                    {
                        "ok": True,
                        "hashVerified": is_full,
                        "mode": "full" if is_full else "fast",
                        "commitId": cid,
                        "variantId": "var-1",
                        "versionLabel": "v2",
                        "branchName": "main",
                        "parents": ["c-1"],
                        "message": "server-side verify test",
                        "manifestDigest": ("a" * 64) if is_full else None,
                        "totalFiles": 2,
                        "verifiedFiles": 2,
                        "missingFiles": 0,
                        "corruptedFiles": 0,
                        "uniqueObjectsChecked": 2,
                        "deduplicatedReadsSkipped": 0,
                        "totalBytesVerified": 4096,
                        "concurrency": int((body or {}).get("concurrency") or 2),
                        "elapsedMs": 12,
                        "files": [
                            {
                                "fileId": "f-1",
                                "relPath": "PMX/model.pmx",
                                "role": "pmx",
                                "expectedBlake3": "1" * 64,
                                "actualBlake3": ("1" * 64) if is_full else None,
                                "rawSize": 3072,
                                "verifiedSize": 3072,
                                "layoutKind": "chunked",
                                "status": "ok",
                                "error": None,
                            },
                            {
                                "fileId": "f-2",
                                "relPath": "PMX/tex/face.png",
                                "role": "texture",
                                "expectedBlake3": "2" * 64,
                                "actualBlake3": ("2" * 64) if is_full else None,
                                "rawSize": 1024,
                                "verifiedSize": 1024,
                                "layoutKind": "wholeBlob",
                                "status": "ok",
                                "error": None,
                            },
                        ],
                    },
                )
                return

            if method == "POST" and route_path == "/api/v2/references":
                state.ref_seq += 1
                aid = f"ref-{state.ref_seq}"
                new_ref = {
                    "assetId": aid,
                    "variantId": f"var-{aid}",
                    "title": body["title"],
                    "characterName": body.get("characterName", ""),
                    "skinName": body.get("skinName", ""),
                    "refType": body.get("refType", "concept"),
                    "tags": list(body.get("tags") or []),
                    "notes": body.get("notes", ""),
                    "categoryIds": list(body.get("categoryIds") or []),
                    "activeVersionId": None,
                    "activeVersionLabel": None,
                    "versionCount": 0,
                    "imageCount": 0,
                    "totalBytes": 0,
                    "coverUrl": None,
                    "previewImages": [],
                    "images": [],
                    "createdAt": "2026-12-16T06:30:00Z",
                    "updatedAt": "2026-12-16T06:30:00Z",
                }
                state.references[aid] = new_ref
                state.ref_versions[aid] = []
                self._send_json(201, new_ref)
                return

            if method == "GET" and route_path.startswith("/api/blobs/"):
                digest = urllib.parse.unquote(route_path[len("/api/blobs/") :])
                blob = state.blobs.get(digest)
                if not blob:
                    self._send_json(404, {"error": f"Blob {digest} not found"})
                    return
                payload_bytes, mime = blob
                self.send_response(200)
                self.send_header("Content-Type", mime)
                self.send_header("Content-Length", str(len(payload_bytes)))
                self.end_headers()
                self.wfile.write(payload_bytes)
                return

            if method == "POST" and route_path.startswith("/api/v2/references/") and route_path.endswith("/images"):
                aid = urllib.parse.unquote(route_path[len("/api/v2/references/") : -len("/images")])
                ref = state.references.get(aid)
                if not ref:
                    self._send_json(404, {"error": f"Reference {aid} not found"})
                    return
                fname = (query_map.get("fileName", ["image.png"])[0] or "image.png").strip()
                msg = (query_map.get("message", [""])[0] or "").strip()
                v_lbl = (query_map.get("versionLabel", [""])[0] or "").strip() or None
                replace_existing = (query_map.get("replaceExisting", ["false"])[0] or "").lower() == "true"
                digest = blake3_hex_bytes(raw_body)
                state.blobs[digest] = (raw_body, ctype or "application/octet-stream")
                fmt = ctype.split("/", 1)[-1].upper() if "/" in ctype else "PNG"
                img_url = f"/api/blobs/{digest}"
                next_imgs = [dict(im) for im in ref["images"]]
                new_entry = {
                    "fileId": f"rf-{len(state.ref_versions.get(aid, [])) + 1}-{len(next_imgs) + 1}",
                    "relPath": fname,
                    "fileName": fname,
                    "blake3Hash": digest,
                    "rawSize": len(raw_body),
                    "width": 512,
                    "height": 512,
                    "format": fmt,
                    "url": img_url,
                }
                if replace_existing:
                    replaced = False
                    for i, im in enumerate(next_imgs):
                        if str(im.get("fileName", "")).lower() == fname.lower():
                            next_imgs[i] = new_entry
                            replaced = True
                            break
                    if not replaced:
                        next_imgs.append(new_entry)
                elif not any(im["blake3Hash"] == digest for im in next_imgs):
                    next_imgs.append(new_entry)
                _record_ref_version(ref, next_imgs, version_label=v_lbl, message=msg)
                self._send_json(201, ref)
                return

            if route_path.startswith("/api/v2/references/"):
                rest = route_path[len("/api/v2/references/") :]
                parts = [urllib.parse.unquote(p) for p in rest.split("/") if p]

                # GET / POST /api/v2/references/:id/versions
                if len(parts) == 2 and parts[1] == "versions":
                    aid = parts[0]
                    ref = state.references.get(aid)
                    if not ref:
                        self._send_json(404, {"error": f"Reference {aid} not found"})
                        return
                    if method == "GET":
                        hist = state.ref_versions.get(aid, [])
                        summaries = []
                        for v_rec in reversed(hist):
                            imgs = v_rec["images"]
                            summaries.append(
                                {
                                    "versionId": v_rec["versionId"],
                                    "versionLabel": v_rec["versionLabel"],
                                    "message": v_rec.get("message", ""),
                                    "isCurrent": v_rec["versionId"] == ref.get("activeVersionId"),
                                    "isRelease": bool(v_rec.get("isRelease", False)),
                                    "imageCount": len(imgs),
                                    "totalBytes": sum(int(im.get("rawSize", 0)) for im in imgs),
                                    "createdAt": v_rec["createdAt"],
                                    "coverUrl": imgs[0]["url"] if imgs else None,
                                    "fileNames": [im["fileName"] for im in imgs],
                                }
                            )
                        self._send_json(
                            200,
                            {
                                "assetId": ref["assetId"],
                                "variantId": ref["variantId"],
                                "title": ref["title"],
                                "characterName": ref.get("characterName", ""),
                                "skinName": ref.get("skinName", ""),
                                "activeVersionId": ref.get("activeVersionId"),
                                "activeVersionLabel": ref.get("activeVersionLabel"),
                                "versions": summaries,
                            },
                        )
                        return
                    if method == "POST":
                        v_lbl = (body or {}).get("versionLabel")
                        msg = (body or {}).get("message", "")
                        is_rel = bool((body or {}).get("isRelease", False))
                        _record_ref_version(
                            ref, ref["images"], version_label=v_lbl, message=msg, is_release=is_rel
                        )
                        self._send_json(201, ref)
                        return

                # GET / PATCH /api/v2/references/:id/versions/:version_id
                if len(parts) == 3 and parts[1] == "versions":
                    aid, vid = parts[0], parts[2]
                    ref = state.references.get(aid)
                    if not ref:
                        self._send_json(404, {"error": f"Reference {aid} not found"})
                        return
                    hist = state.ref_versions.get(aid, [])
                    v_rec = next((x for x in hist if x["versionId"] == vid), None)
                    if not v_rec:
                        self._send_json(404, {"error": f"Version {vid} not found for reference {aid}"})
                        return
                    if method == "GET":
                        self._send_json(200, _build_version_detail(ref, v_rec))
                        return
                    if method == "PATCH":
                        if "versionLabel" in (body or {}):
                            v_rec["versionLabel"] = body["versionLabel"]
                            if ref.get("activeVersionId") == vid:
                                ref["activeVersionLabel"] = body["versionLabel"]
                        if "message" in (body or {}):
                            v_rec["message"] = body["message"]
                        if "isRelease" in (body or {}):
                            v_rec["isRelease"] = bool(body["isRelease"])
                        self._send_json(200, _build_version_detail(ref, v_rec))
                        return

                # POST /api/v2/references/:id/versions/:version_id/restore
                if len(parts) == 4 and parts[1] == "versions" and parts[3] == "restore" and method == "POST":
                    aid, vid = parts[0], parts[2]
                    ref = state.references.get(aid)
                    if not ref:
                        self._send_json(404, {"error": f"Reference {aid} not found"})
                        return
                    hist = state.ref_versions.get(aid, [])
                    v_rec = next((x for x in hist if x["versionId"] == vid), None)
                    if not v_rec:
                        self._send_json(404, {"error": f"Version {vid} not found for reference {aid}"})
                        return
                    v_lbl = (body or {}).get("versionLabel")
                    msg = (body or {}).get("message") or f"恢复自版本 {v_rec['versionLabel']}"
                    _record_ref_version(ref, v_rec["images"], version_label=v_lbl, message=msg)
                    self._send_json(200, ref)
                    return

                # PATCH /api/v2/references/:id
                if len(parts) == 1 and method == "PATCH":
                    aid = parts[0]
                    ref = state.references.get(aid)
                    if not ref:
                        self._send_json(404, {"error": f"Reference {aid} not found"})
                        return
                    for field in ("title", "characterName", "skinName", "refType", "notes"):
                        if field in body:
                            ref[field] = body[field]
                    if "tags" in body:
                        ref["tags"] = list(body["tags"])
                    if "categoryIds" in body:
                        ref["categoryIds"] = list(body["categoryIds"])
                    ref["updatedAt"] = "2026-12-16T06:45:00Z"
                    self._send_json(200, ref)
                    return

            # --- Wave 4 Branch Compositions, Auto-Propagation, Saved Assemblies & Part Binding ---
            if method == "GET" and self.path == "/api/v2/assets/asset-1/branch-compositions":
                self._send_json(
                    200,
                    {
                        "compositions": [
                            {
                                "id": "comp-1",
                                "assetId": "asset-1",
                                "branchName": "hair/披发",
                                "baseAssetId": "asset-1",
                                "baseBranchName": "main",
                                "composeMode": "auto",
                                "autoSync": True,
                                "preserveLocalOverlays": True,
                                "lastSyncedBaseCommitId": "c-1",
                                "lastSyncedBaseLabel": "v2.0",
                                "lastSyncedBranchCommitId": "c-3",
                                "baseHeadCommitId": "c-2",
                                "baseHeadLabel": "v2.1",
                                "driftStatus": "base_updated",
                                "outdatedSlots": ["hair"],
                                "slots": [
                                    {
                                        "id": "slot-1",
                                        "slot": "hair",
                                        "ordinal": 0,
                                        "sourceKind": "part_asset",
                                        "targetAssetId": "part-hair-1",
                                        "targetAssetName": "披发部件",
                                        "targetBranchName": "main",
                                        "trackingMode": "follow_branch",
                                        "enabled": True,
                                        "outdated": True,
                                    }
                                ],
                            }
                        ],
                        "dependents": [
                            {
                                "compositionId": "comp-2",
                                "assetId": "asset-child",
                                "assetName": "睡衣变体",
                                "branchName": "outfit/睡衣",
                                "baseBranchName": "main",
                                "driftStatus": "up_to_date",
                                "autoSync": False,
                            }
                        ],
                    },
                )
                return

            if method == "PUT" and self.path == "/api/v2/assets/asset-1/branch-compositions":
                role = body.get("branchRole", "source")
                self._send_json(
                    200,
                    {
                        "id": "comp-shadow" if role == "export_shadow" else "comp-1",
                        "assetId": "asset-1",
                        "branchName": body["branchName"],
                        "baseAssetId": body.get("baseAssetId", "asset-1"),
                        "baseBranchName": body.get("baseBranchName", "main"),
                        "branchRole": role,
                        "composeMode": body.get("composeMode", "auto"),
                        "autoSync": False if role == "export_shadow" else bool(body.get("autoSync", False)),
                        "preserveLocalOverlays": bool(body.get("preserveLocalOverlays", True)),
                        "lastSyncedBaseCommitId": body.get("sourceCommitId"),
                        "driftStatus": "up_to_date",
                        "outdatedSlots": [],
                        "slots": body.get("slots", []),
                        **({"recipe": body["recipe"]} if "recipe" in body else {}),
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/branch-compositions/comp-shadow/mark-synced":
                self._send_json(
                    200,
                    {
                        "id": "comp-shadow",
                        "assetId": "pmx-asset-1",
                        "branchName": "pmx/main",
                        "baseAssetId": "asset-1",
                        "baseBranchName": "main",
                        "branchRole": "export_shadow",
                        "autoSync": False,
                        "lastSyncedBaseCommitId": (body or {}).get("sourceCommitId") or "c-2",
                        "lastSyncedBranchCommitId": (body or {}).get("shadowCommitId") or "sh-2",
                        "lastSyncStatus": "synced",
                        "lastSyncMessage": (body or {}).get("message") or "",
                        "driftStatus": "up_to_date",
                        "slots": [],
                    },
                )
                return

            if method == "GET" and self.path == "/api/v2/commits/c-2/preview-sources":
                self._send_json(
                    200,
                    {
                        "commitId": "c-2",
                        "assetId": "asset-1",
                        "branchName": "main",
                        "versionLabel": "v2.1",
                        "canGenerateGlbOnServer": False,
                        "pmxFiles": [
                            {
                                "fileId": "pmx-1",
                                "relPath": "PMX/model.pmx",
                                "fileName": "model.pmx",
                                "blake3Hash": "1" * 64,
                                "rawSize": 1024,
                                "isPrimary": True,
                                "availableInVault": True,
                            }
                        ],
                        "blendFiles": [
                            {
                                "fileId": "bl-1",
                                "relPath": "source/model.blend",
                                "fileName": "model.blend",
                                "blake3Hash": "2" * 64,
                                "rawSize": 4096,
                                "isPrimary": True,
                                "availableInVault": True,
                                "glbPreview": {
                                    "sourceBlake3Hash": "2" * 64,
                                    "glbBlake3Hash": "3" * 64,
                                    "glbUrl": "/api/blobs/" + "3" * 64,
                                    "vertexCount": 42000,
                                    "faceCount": 38000,
                                    "fileSize": 3145728,
                                    "generator": "blender-4.2-preview-v2",
                                    "createdAt": "2026-12-25T07:00:00Z",
                                    "availableInVault": True,
                                },
                            }
                        ],
                        "linkedShadows": [
                            {
                                "compositionId": "comp-shadow",
                                "assetId": "pmx-asset-1",
                                "assetName": "安克雷奇_PMX",
                                "branchName": "pmx/main",
                                "shadowCommitId": "sh-1",
                                "shadowVersionLabel": "v1.1",
                                "driftStatus": "base_updated",
                                "lastSyncedBaseCommitId": "c-1",
                                "lastSyncedBaseLabel": "v2.0",
                                "isSyncedToThisCommit": False,
                                "hasPmx": True,
                                "primaryPmxFileId": "pmx-1",
                                "primaryPmxFileName": "model.pmx",
                            }
                        ],
                        "upstreamSource": None,
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/commits/c-2/preview-glb":
                self._send_json(
                    200,
                    {
                        "commitId": "c-2",
                        "fileId": (body or {}).get("fileId") or "bl-1",
                        "fileName": "model.blend",
                        "generated": True,
                        "cached": False,
                        "preview": {
                            "sourceBlake3Hash": "2" * 64,
                            "glbBlake3Hash": "3" * 64,
                            "glbUrl": "/api/blobs/" + "3" * 64,
                            "vertexCount": 42000,
                            "faceCount": 38000,
                            "fileSize": 3145728,
                            "generator": "blender-4.2-preview-v2",
                            "createdAt": "2026-12-25T07:00:00Z",
                            "availableInVault": True,
                        },
                    },
                )
                return

            if method == "DELETE" and self.path == "/api/v2/assets/asset-1/branch-compositions/comp-1":
                self._send_json(200, {"deleted": True, "compositionId": "comp-1"})
                return

            if method == "POST" and self.path == "/api/v2/branch-compositions/comp-1/preview-sync":
                self._send_json(
                    200,
                    {
                        "compositionId": "comp-1",
                        "oldBaseCommitId": "c-1",
                        "newBaseCommitId": "c-2",
                        "effectiveComposeMode": (body or {}).get("overrideComposeMode") or "pmx_assemble",
                        "fileChanges": [
                            {"relPath": "PMX/AC_Sleep_v1.pmx", "action": "modified"},
                            {"relPath": "tex/body.png", "action": "updated"},
                        ],
                        "conflicts": [
                            {"relPath": "tex/shared.png", "reason": "base 与分支同时修改"}
                        ],
                        "slotUpdates": [
                            {"slot": "hair", "targetAssetId": "part-hair-1", "fromCommitId": "ph-1", "toCommitId": "ph-2"}
                        ],
                        "requiresDesktopRebuild": True,
                        "warnings": ["BLEND_NEEDS_DESKTOP_REBUILD: 含 .blend 组合修改，需桌面端 Blender 重建"],
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/branch-compositions/comp-1/sync":
                self._send_json(
                    200,
                    {
                        "compositionId": "comp-1",
                        "assetId": "asset-1",
                        "branchName": "hair/披发",
                        "status": "synced",
                        "effectiveComposeMode": (body or {}).get("overrideComposeMode") or "pmx_assemble",
                        "commit": {
                            "id": "c-sync-1",
                            "versionLabel": "v2.2-sync",
                        },
                        "appliedResolutions": (body or {}).get("resolutions") or {},
                        "requiresDesktopRebuild": False,
                        "conflictCount": 0,
                        "warnings": [],
                        "cascadedOutcomes": [
                            {"branchName": "outfit/睡衣", "status": "synced"}
                        ]
                        if (body or {}).get("cascadeAutoSync", True)
                        else [],
                        **({"overrideRecipe": body["overrideRecipe"]} if "overrideRecipe" in (body or {}) else {}),
                    },
                )
                return

            if method == "POST" and self.path == "/api/v2/assets/asset-1/propagate-sync":
                self._send_json(
                    200,
                    {
                        "assetId": "asset-1",
                        "baseBranchName": (body or {}).get("baseBranchName", "main"),
                        "syncedCount": 1,
                        "skippedCount": 0,
                        "conflictCount": 1,
                        "needsDesktopCount": 0,
                        "errorCount": 0,
                        "outcomes": [
                            {"compositionId": "comp-1", "branchName": "hair/披发", "status": "synced", "newCommitId": "c-sync-1"},
                            {"compositionId": "comp-2", "branchName": "outfit/睡衣", "status": "conflict", "message": "tex/shared.png 冲突"},
                        ],
                    },
                )
                return

            if method == "GET" and self.path == "/api/v2/assemblies":
                self._send_json(
                    200,
                    [
                        {
                            "assetId": "asm-1",
                            "name": "睡衣搭配_正式",
                            "kind": "outfit",
                            "latestCommitId": "asm-c-1",
                            "latestVersionLabel": "v1.0",
                            "slots": [{"slot": "body", "targetAssetId": "asset-1", "targetCommitId": "c-2"}],
                            "dependencies": [],
                        },
                        {
                            "assetId": "asm-2",
                            "name": "舞台演出_A",
                            "kind": "scene",
                            "latestCommitId": "asm-c-2",
                            "latestVersionLabel": "v1.0",
                            "slots": [{"slot": "stage", "targetAssetId": "stage-1", "targetCommitId": "st-1"}],
                            "dependencies": [],
                        },
                    ],
                )
                return

            if method == "PATCH" and self.path == "/api/v2/parts/part-occ-1/binding":
                self._send_json(
                    200,
                    {
                        "id": "part-occ-1",
                        "displayName": body.get("displayName", "偏肩长上衣"),
                        "slot": body.get("slot", "top"),
                        "reviewState": body.get("reviewState", "confirmed"),
                        "excluded": bool(body.get("excluded", False)),
                        "compatibleChars": body.get("compatibleChars", []),
                        "tags": body.get("tags", []),
                        "notes": body.get("notes", ""),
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

        def do_DELETE(self) -> None:  # noqa: N802
            self._handle("DELETE")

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
        "verify_commit_integrity",
        "check_mmd_compatibility",
        "index_parts",
        "search_parts",
        "extract_part_asset",
        "preview_audio_pairings",
        "resolve_outfit_assembly",
        "build_outfit_assembly",
        "list_categories",
        "assign_asset_categories",
        "list_references",
        "create_reference_set",
        "upload_reference_image",
        "update_reference_meta",
        "get_reference_image",
        "delete_reference_image",
        "delete_reference_set",
        "list_reference_versions",
        "get_reference_version",
        "create_reference_version",
        "update_reference_version",
        "restore_reference_version",
        "prune_version_history",
        "run_vault_gc",
        "resolve_ai_ref",
        "list_branch_compositions",
        "configure_branch_composition",
        "mark_shadow_synced",
        "preview_branch_sync",
        "sync_branch_composition",
        "propagate_base_updates",
        "get_commit_preview_sources",
        "generate_commit_preview_glb",
        "list_saved_assemblies",
        "update_part_binding",
        "manage_part_slots",
        "verify_assembly_consistency",
    }
    assert len(tools) == 54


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
    assert len(json.loads(lines[1])["result"]["tools"]) == 54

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


def test_mcp_reference_library_tools(mock_api, tmp_path: Path):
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
        return resp

    def call_tool(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = call_raw(req_id, name, args)
        assert "result" in resp, resp
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        return json.loads(resp["result"]["content"][0]["text"])

    # 27. list_references (unfiltered + multi-param query)
    all_refs = call_tool(501, "list_references", {})
    assert all_refs["total"] == 1
    assert all_refs["references"][0]["assetId"] == "ref-1"

    filtered = call_tool(
        502,
        "list_references",
        {
            "q": "睡衣",
            "character": "安克雷奇",
            "refType": "turnaround",
            "tag": "三视图",
            "categoryId": "cat-1",
        },
    )
    assert filtered["total"] == 1
    ref_get_paths = [p for m, p, _ in state.requests if m == "GET" and p.startswith("/api/v2/references?")]
    assert ref_get_paths
    assert "refType=turnaround" in ref_get_paths[-1]
    assert "categoryId=cat-1" in ref_get_paths[-1]

    # 28. create_reference_set with local imagePaths (PNG + JPEG read-only HTTP upload, no SMB)
    front_png = tmp_path / "nakhimov_front.png"
    side_jpg = tmp_path / "nakhimov_side.jpg"
    back_bmp = tmp_path / "nakhimov_back.bmp"
    front_bytes = b"\x89PNG\r\n\x1a\n" + b"front-sheet-data"
    side_bytes = b"\xff\xd8\xff\xe0" + b"side-sheet-data"
    back_bytes = b"BM" + b"\x00" * 24 + b"back-sheet-data"
    front_png.write_bytes(front_bytes)
    side_jpg.write_bytes(side_bytes)
    back_bmp.write_bytes(back_bytes)

    # Guard: missing local image fails BEFORE creating an orphan remote set
    bad_create = call_raw(
        503,
        "create_reference_set",
        {"title": "不应创建空壳", "imagePaths": [str(tmp_path / "missing.png")]},
    )
    assert bad_create["error"]["code"] == -32602
    assert not any(m == "POST" and p == "/api/v2/references" for m, p, _ in state.requests)

    created = call_tool(
        504,
        "create_reference_set",
        {
            "title": "纳西莫夫 · 赛车服三视图",
            "characterName": "纳西莫夫",
            "refType": "turnaround",
            "tags": ["三视图", "赛车服"],
            "notes": "头身比与头饰参考",
            "categoryIds": ["cat-1"],
            "imagePaths": [str(front_png), str(side_jpg)],
            "message": "初始导入三视图",
        },
    )
    assert created["assetId"] == "ref-2"
    assert created["imageCount"] == 2
    assert len(created["previewImages"]) == 2
    assert [im["fileName"] for im in created["images"]] == ["nakhimov_front.png", "nakhimov_side.jpg"]

    # Confirm exact raw-bytes MIME headers sent for PNG and JPEG
    img_uploads = [
        (p, b, hdr)
        for (m, p, b), hdr in zip(state.requests, state.headers)
        if m == "POST" and p.startswith("/api/v2/references/ref-2/images")
    ]
    assert len(img_uploads) == 2
    assert img_uploads[0][1] == front_bytes and img_uploads[0][2].get("content-type") == "image/png"
    assert img_uploads[1][1] == side_bytes and img_uploads[1][2].get("content-type") == "image/jpeg"

    # 29. upload_reference_image (BMP + custom fileName + message)
    uploaded = call_tool(
        505,
        "upload_reference_image",
        {
            "assetId": "ref-2",
            "imagePath": str(back_bmp),
            "fileName": "rear_detail.bmp",
            "message": "补传背面参考图",
        },
    )
    assert uploaded["imageCount"] == 3
    assert uploaded["images"][-1]["fileName"] == "rear_detail.bmp"
    assert state.headers[-1].get("content-type") == "image/bmp"
    assert "fileName=rear_detail.bmp" in state.requests[-1][1]

    # 30. update_reference_meta (PATCH /api/v2/references/:id)
    updated = call_tool(
        506,
        "update_reference_meta",
        {
            "assetId": "ref-2",
            "title": "纳西莫夫 · 赛车服完整三视图",
            "characterName": "纳西莫夫",
            "refType": "outfit",
            "tags": ["三视图", "赛车服", "已核对"],
            "notes": "含正侧背全部细节",
            "categoryIds": ["cat-1", "cat-2"],
        },
    )
    assert updated["title"] == "纳西莫夫 · 赛车服完整三视图"
    assert updated["refType"] == "outfit"
    assert updated["tags"] == ["三视图", "赛车服", "已核对"]
    assert updated["categoryIds"] == ["cat-1", "cat-2"]
    assert ("PATCH", "/api/v2/references/ref-2") in [(m, p) for m, p, _ in state.requests]

    # Invalid update (no fields) -> JSON-RPC -32602
    bad_upd = call_raw(507, "update_reference_meta", {"assetId": "ref-2"})
    assert bad_upd["error"]["code"] == -32602


def test_mcp_reference_delete_dispatch_and_confirmation(monkeypatch):
    api = ModelVaultApiClient(base_url="http://127.0.0.1:17420")
    mcp = ModelVaultMcpServer(api)
    calls = []

    def request_json(method, path):
        calls.append((method, path))
        return {"imageCount": 0, "versionCount": 2} if "/images/" in path else {"deleted": True}

    monkeypatch.setattr(api, "request_json", request_json)

    def call(name, args):
        return mcp.handle_message({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        })

    for invalid in (None, False, "true", 1):
        resp = call("delete_reference_set", {"assetId": "ref-1", "confirmPermanentDeletion": invalid})
        assert resp["error"]["code"] == -32602
    assert call("delete_reference_image", {"assetId": "ref-1"})["error"]["code"] == -32602
    assert not calls

    image = call("delete_reference_image", {"assetId": "ref 1", "fileId": "f+1"})["result"]
    assert image["isError"] is False
    assert json.loads(image["content"][0]["text"]) == {"imageCount": 0, "versionCount": 2}
    deleted = call("delete_reference_set", {"assetId": "ref 1", "confirmPermanentDeletion": True})["result"]
    assert deleted["isError"] is False
    assert json.loads(deleted["content"][0]["text"]) == {"deleted": True}
    assert calls == [
        ("DELETE", "/api/v2/references/ref%201/images/f%2B1"),
        ("DELETE", "/api/v2/references/ref%201"),
    ]


def test_mcp_get_reference_image_multimodal_deterministic_and_original(mock_api):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url, api_token="ref-token-123"))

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
        return resp

    # (e) list_references stays lightweight metadata-only with zero base64 or image blocks
    list_resp = call_raw(600, "list_references", {"character": "安克雷奇"})
    assert list_resp["result"]["isError"] is False
    assert len(list_resp["result"]["content"]) == 1
    assert list_resp["result"]["content"][0]["type"] == "text"
    list_text = list_resp["result"]["content"][0]["text"]
    assert "data:image" not in list_text
    assert "iVBORw0KGgo" not in list_text

    # (a) & (c) get_reference_image returns native MCP multimodal image block + downscales 1600x900 RGBA PNG onto white JPEG
    img_resp1 = call_raw(
        601,
        "get_reference_image",
        {"assetId": "ref-1", "fileId": "rf-1", "maxWidth": 512, "format": "jpeg", "quality": 85},
    )
    assert img_resp1["result"]["isError"] is False
    blocks1 = img_resp1["result"]["content"]
    assert len(blocks1) == 2
    assert blocks1[0]["type"] == "image"
    assert blocks1[0]["mimeType"] == "image/jpeg"
    b64_1 = blocks1[0]["data"]
    assert isinstance(b64_1, str) and len(b64_1) > 100
    assert blocks1[1]["type"] == "text"
    # Ensure base64 is NOT duplicated inside the text metadata block
    assert b64_1[:40] not in blocks1[1]["text"]
    meta1 = json.loads(blocks1[1]["text"])
    assert meta1["assetId"] == "ref-1"
    assert meta1["fileId"] == "rf-1"
    assert meta1["originalWidth"] == 1600 and meta1["originalHeight"] == 900
    assert meta1["width"] == 512 and meta1["height"] == 288
    assert meta1["mimeType"] == "image/jpeg"
    assert meta1["originalReturned"] is False

    # Verify decoded JPEG dimensions and white background flattening + dark center ink preserved
    decoded1 = base64.b64decode(b64_1)
    assert decoded1.startswith(b"\xff\xd8\xff")
    with Image.open(io.BytesIO(decoded1)) as im_out:
        assert im_out.size == (512, 288)
        assert im_out.mode == "RGB"
        # Transparent corner (0,0) must composite cleanly onto pure white (#ffffff)
        r_bg, g_bg, b_bg = im_out.getpixel((0, 0))
        assert r_bg >= 250 and g_bg >= 250 and b_bg >= 250
        # Center black ink lineart must remain dark
        r_ink, g_ink, b_ink = im_out.getpixel((256, 144))
        assert r_ink <= 30 and g_ink <= 30 and b_ink <= 30
        # Verify EXIF stripped
        assert len(im_out.getexif()) == 0

    # Verify API token forwarded on blob fetch
    assert state.headers[-1].get("x-vault-token") == "ref-token-123"

    # (b) Two repeated calls produce byte-identical base64 (KV/prompt cache stability)
    img_resp2 = call_raw(
        602,
        "get_reference_image",
        {"assetId": "ref-1", "fileName": "front.png", "maxWidth": 512, "format": "jpeg", "quality": 85},
    )
    assert img_resp2["result"]["content"][0]["data"] == b64_1

    # Also test deterministic PNG output with metadata stripped
    png_resp1 = call_raw(
        603,
        "get_reference_image",
        {"assetId": "ref-1", "imageIndex": 0, "maxWidth": 400, "format": "png"},
    )
    png_resp2 = call_raw(
        604,
        "get_reference_image",
        {"assetId": "ref-1", "imageIndex": 0, "maxWidth": 400, "format": "png"},
    )
    assert png_resp1["result"]["content"][0]["mimeType"] == "image/png"
    assert png_resp1["result"]["content"][0]["data"] == png_resp2["result"]["content"][0]["data"]
    decoded_png = base64.b64decode(png_resp1["result"]["content"][0]["data"])
    assert b"secret-exif-comment-to-strip" not in decoded_png

    # (d) original=True returns exact original bytes unmodified
    orig_resp = call_raw(
        605,
        "get_reference_image",
        {"assetId": "ref-1", "original": True},
    )
    assert orig_resp["result"]["isError"] is False
    orig_blocks = orig_resp["result"]["content"]
    assert orig_blocks[0]["type"] == "image"
    assert orig_blocks[0]["mimeType"] == "image/png"
    assert base64.b64decode(orig_blocks[0]["data"]) == SAMPLE_REF_PNG_BYTES
    orig_meta = json.loads(orig_blocks[1]["text"])
    assert orig_meta["originalReturned"] is True
    assert orig_meta["width"] == 1600 and orig_meta["height"] == 900
    assert orig_meta["skinName"] == "睡衣"
    assert orig_meta["versionId"] == "ref-ver-1"
    assert orig_meta["versionLabel"] == "v1.0"


def test_mcp_reference_versioning_historical_image_and_skin_classification(mock_api, tmp_path: Path):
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
        return resp

    def call_json(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = call_raw(req_id, name, args)
        assert "result" in resp, resp
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        assert len(resp["result"]["content"]) == 1
        assert resp["result"]["content"][0]["type"] == "text"
        return json.loads(resp["result"]["content"][0]["text"])

    # 1. Create a set with skinName + an unassigned-skin set and verify skin filtering & skinsByCharacter
    v1_png = tmp_path / "turnaround.png"
    v2_png = tmp_path / "turnaround_v2.png"
    v1_bytes = SAMPLE_REF_PNG_BYTES  # 1600x900 dark-ink center on transparent bg
    # Create a visually distinct 800x600 solid crimson PNG for v2 replacement
    v2_im = Image.new("RGBA", (800, 600), (220, 20, 40, 255))
    v2_buf = io.BytesIO()
    v2_im.save(v2_buf, format="PNG")
    v2_bytes = v2_buf.getvalue()
    v1_png.write_bytes(v1_bytes)
    v2_png.write_bytes(v2_bytes)

    created = call_json(
        701,
        "create_reference_set",
        {
            "title": "安克雷奇 · 舟畔共明月三视图",
            "characterName": "安克雷奇",
            "skinName": "舟畔共明月",
            "refType": "turnaround",
            "imagePaths": [str(v1_png)],
            "message": "初版三视图",
        },
    )
    aid = created["assetId"]
    v1_id = created["activeVersionId"]
    assert created["skinName"] == "舟畔共明月"
    assert created["imageCount"] == 1

    unassigned = call_json(
        702,
        "create_reference_set",
        {"title": "未分皮肤草图", "characterName": "安克雷奇", "refType": "concept"},
    )
    assert unassigned["skinName"] == ""

    # Filter by skin + check skinsByCharacter
    by_skin = call_json(703, "list_references", {"character": "安克雷奇", "skin": "舟畔共明月"})
    assert by_skin["total"] == 1
    assert by_skin["references"][0]["assetId"] == aid
    assert "舟畔共明月" in by_skin["skins"]
    assert "舟畔共明月" in by_skin["skinsByCharacter"]["安克雷奇"]
    assert "睡衣" in by_skin["skinsByCharacter"]["安克雷奇"]

    by_none = call_json(704, "list_references", {"character": "安克雷奇", "skin": "__none__"})
    assert by_none["total"] == 1
    assert by_none["references"][0]["assetId"] == unassigned["assetId"]

    # update_reference_meta supports updating skinName
    patched_meta = call_json(705, "update_reference_meta", {"assetId": unassigned["assetId"], "skinName": "泳装"})
    assert patched_meta["skinName"] == "泳装"

    # 2. Replace same filename as v2 (replaceExisting=True + versionLabel="v2") while preserving v1 intact!
    replaced = call_json(
        706,
        "upload_reference_image",
        {
            "assetId": aid,
            "imagePath": str(v2_png),
            "fileName": "turnaround.png",
            "versionLabel": "v2",
            "replaceExisting": True,
            "message": "重绘正面比例",
        },
    )
    v2_id = replaced["activeVersionId"]
    assert v2_id != v1_id
    assert replaced["activeVersionLabel"] == "v2"
    assert replaced["imageCount"] == 1
    assert replaced["images"][0]["fileName"] == "turnaround.png"
    assert replaced["images"][0]["blake3Hash"] == blake3_hex_bytes(v2_bytes)
    assert "replaceExisting=true" in state.requests[-1][1]
    assert "versionLabel=v2" in state.requests[-1][1]

    # 3. list_reference_versions & get_reference_version (ZERO base64, newest-first)
    ver_list = call_json(707, "list_reference_versions", {"assetId": aid})
    assert ver_list["skinName"] == "舟畔共明月"
    assert len(ver_list["versions"]) == 2
    assert ver_list["versions"][0]["versionId"] == v2_id
    assert ver_list["versions"][0]["isCurrent"] is True
    assert ver_list["versions"][1]["versionId"] == v1_id
    assert ver_list["versions"][1]["isCurrent"] is False

    v1_detail = call_json(708, "get_reference_version", {"assetId": aid, "versionId": v1_id})
    assert v1_detail["versionId"] == v1_id
    assert v1_detail["isCurrent"] is False
    assert v1_detail["images"][0]["blake3Hash"] == SAMPLE_REF_PNG_HASH

    # 4. get_reference_image(versionId=v1_id) inspects HISTORICAL v1 image with deterministic MCP type:image block!
    hist_resp1 = call_raw(
        709,
        "get_reference_image",
        {"assetId": aid, "versionId": v1_id, "maxWidth": 512, "format": "jpeg", "quality": 85},
    )
    hist_resp2 = call_raw(
        710,
        "get_reference_image",
        {"assetId": aid, "versionId": v1_id, "maxWidth": 512, "format": "jpeg", "quality": 85},
    )
    assert hist_resp1["result"]["isError"] is False
    h_blocks = hist_resp1["result"]["content"]
    assert len(h_blocks) == 2
    assert h_blocks[0]["type"] == "image" and h_blocks[0]["mimeType"] == "image/jpeg"
    assert h_blocks[0]["data"] == hist_resp2["result"]["content"][0]["data"]
    h_meta = json.loads(h_blocks[1]["text"])
    assert h_meta["versionId"] == v1_id
    assert h_meta["skinName"] == "舟畔共明月"
    assert h_meta["originalWidth"] == 1600 and h_meta["originalHeight"] == 900
    assert h_meta["width"] == 512 and h_meta["height"] == 288

    # Confirm current (v2) image is visually different (crimson 800x600 -> 512x384)
    cur_resp = call_raw(
        711,
        "get_reference_image",
        {"assetId": aid, "maxWidth": 512, "format": "jpeg", "quality": 85},
    )
    cur_blocks = cur_resp["result"]["content"]
    cur_meta = json.loads(cur_blocks[1]["text"])
    assert cur_meta["versionId"] == v2_id
    assert cur_meta["versionLabel"] == "v2"
    assert cur_meta["width"] == 512 and cur_meta["height"] == 384
    assert cur_blocks[0]["data"] != h_blocks[0]["data"]

    # 5. create_reference_version + update_reference_version + restore_reference_version
    snap = call_json(
        712,
        "create_reference_version",
        {"assetId": aid, "versionLabel": "v2.0-定稿", "message": "定稿备份", "isRelease": True},
    )
    v3_id = snap["activeVersionId"]
    assert snap["activeVersionLabel"] == "v2.0-定稿"
    assert snap["versionCount"] == 3

    upd_v = call_json(
        713,
        "update_reference_version",
        {"assetId": aid, "versionId": v3_id, "message": "已核对全部比例", "isRelease": False},
    )
    assert upd_v["message"] == "已核对全部比例"
    assert upd_v["isRelease"] is False

    # Empty update_reference_version rejected with -32602
    bad_uv = call_raw(714, "update_reference_version", {"assetId": aid, "versionId": v3_id})
    assert bad_uv["error"]["code"] == -32602

    restored = call_json(
        715,
        "restore_reference_version",
        {"assetId": aid, "versionId": v1_id, "versionLabel": "v4-restore", "message": "回退到初版三视图"},
    )
    assert restored["versionCount"] == 4
    assert restored["activeVersionLabel"] == "v4-restore"
    assert restored["images"][0]["blake3Hash"] == SAMPLE_REF_PNG_HASH

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", f"/api/v2/references/{aid}/versions") in seen
    assert ("GET", f"/api/v2/references/{aid}/versions/{v1_id}") in seen
    assert ("POST", f"/api/v2/references/{aid}/versions") in seen
    assert ("PATCH", f"/api/v2/references/{aid}/versions/{v3_id}") in seen
    assert ("POST", f"/api/v2/references/{aid}/versions/{v1_id}/restore") in seen


def test_mvault_cli_reference_subcommands_against_mock_api(mock_api, tmp_path: Path):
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

    img1 = tmp_path / "sheet_front.png"
    img2 = tmp_path / "sheet_side.webp"
    img3 = tmp_path / "sheet_hair.jpg"
    img1.write_bytes(b"\x89PNG\r\n\x1a\n" + b"cli-front")
    img2.write_bytes(b"RIFF\x10\x00\x00\x00WEBP" + b"cli-side")
    img3.write_bytes(b"\xff\xd8\xff\xe0" + b"cli-hair")

    p_list = run_mv("refs", "--character", "安克雷奇", "--skin", "睡衣", "--type", "turnaround")
    assert "安克雷奇 · 睡衣三视图" in p_list.stdout
    assert "睡衣" in p_list.stdout

    p_create = run_mv(
        "ref-create",
        "--title",
        "安克雷奇 · 发型细节",
        "--character",
        "安克雷奇",
        "--skin",
        "睡衣",
        "--type",
        "hair",
        "--tags",
        "双马尾,发片",
        "--notes",
        "前刘海分组参考",
        "--images",
        str(img1),
        str(img2),
        "--json",
    )
    created = json.loads(p_create.stdout)
    assert created["assetId"] == "ref-2"
    assert created["skinName"] == "睡衣"
    assert created["refType"] == "hair"
    assert created["imageCount"] == 2
    v_before_replace = created["activeVersionId"]

    p_up = run_mv(
        "ref-upload",
        "ref-2",
        "--file",
        str(img3),
        "--file-name",
        "sheet_front.png",
        "--version-label",
        "v3-revised",
        "--replace",
        "--json",
    )
    uploaded = json.loads(p_up.stdout)
    assert uploaded["imageCount"] == 2
    assert uploaded["activeVersionLabel"] == "v3-revised"

    p_upd = run_mv(
        "ref-update",
        "ref-2",
        "--title",
        "安克雷奇 · 发型精修参考",
        "--skin",
        "舟畔共明月",
        "--type",
        "face",
        "--tags",
        "刘海,表情",
        "--notes",
        "已补全侧面发束",
    )
    assert "安克雷奇 · 发型精修参考" in p_upd.stdout
    assert "舟畔共明月" in p_upd.stdout
    assert "五官表情" in p_upd.stdout

    p_vers = run_mv("ref-versions", "ref-2")
    assert "v3-revised" in p_vers.stdout

    p_vdet = run_mv("ref-version", "ref-2", v_before_replace)
    assert "sheet_front.png" in p_vdet.stdout

    p_snap = run_mv("ref-snapshot", "ref-2", "--version-label", "v4-release", "-m", "定稿", "--release", "--json")
    assert json.loads(p_snap.stdout)["activeVersionLabel"] == "v4-release"

    p_rest = run_mv("ref-restore", "ref-2", v_before_replace, "-m", "回滚测试", "--json")
    assert json.loads(p_rest.stdout)["versionCount"] == 5

    fetched_jpg = tmp_path / "fetched_front.jpg"
    p_fetch = run_mv(
        "ref-fetch",
        "ref-1",
        "--version-id",
        "ref-ver-1",
        "--index",
        "0",
        "--max-width",
        "512",
        "--format",
        "jpeg",
        "--out",
        str(fetched_jpg),
        "--json",
    )
    fetch_obj = json.loads(p_fetch.stdout)
    assert fetch_obj["ok"] is True
    assert fetch_obj["versionId"] == "ref-ver-1"
    assert fetch_obj["skinName"] == "睡衣"
    assert fetch_obj["width"] == 512 and fetch_obj["height"] == 288
    assert fetch_obj["mimeType"] == "image/jpeg"
    assert fetched_jpg.is_file() and fetched_jpg.read_bytes().startswith(b"\xff\xd8\xff")

    fetched_orig = tmp_path / "fetched_orig.png"
    p_orig = run_mv("ref-image", "ref-1", "--file-id", "rf-1", "--original", "--out", str(fetched_orig), "--json")
    orig_obj = json.loads(p_orig.stdout)
    assert orig_obj["originalReturned"] is True
    assert fetched_orig.read_bytes() == SAMPLE_REF_PNG_BYTES


def test_mcp_history_prune_gc_and_ai_ref_resolution(mock_api):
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
        return resp

    # 1. prune_version_history defaults to dryRun=True
    r_dry = call_raw(
        901,
        "prune_version_history",
        {"assetId": "asset-1", "versionIds": ["c-old-1", "c-head"]},
    )
    assert r_dry["result"]["isError"] is False
    dry_data = json.loads(r_dry["result"]["content"][0]["text"])
    assert dry_data["dryRun"] is True
    assert len(dry_data["protected"]) == 1

    # 2. prune_version_history with dryRun=False WITHOUT confirmPermanentDeletion=True MUST be rejected!
    r_guard = call_raw(
        902,
        "prune_version_history",
        {"assetId": "asset-1", "versionIds": ["c-old-1"], "dryRun": False},
    )
    assert r_guard["error"]["code"] == -32602

    # 3. prune_version_history with dryRun=False AND confirmPermanentDeletion=True executes cleanly
    r_exec = call_raw(
        903,
        "prune_version_history",
        {
            "assetId": "asset-1",
            "versionIds": ["c-old-1"],
            "dryRun": False,
            "confirmPermanentDeletion": True,
        },
    )
    assert r_exec["result"]["isError"] is False
    exec_data = json.loads(r_exec["result"]["content"][0]["text"])
    assert exec_data["dryRun"] is False
    assert exec_data["deletedVersionIds"] == ["c-old-1"]

    # 4. run_vault_gc dryRun=True + safety guard + execute
    gc_dry = call_raw(904, "run_vault_gc", {})
    assert json.loads(gc_dry["result"]["content"][0]["text"])["dryRun"] is True
    gc_guard = call_raw(905, "run_vault_gc", {"dryRun": False})
    assert gc_guard["error"]["code"] == -32602
    gc_exec = call_raw(906, "run_vault_gc", {"dryRun": False, "confirmPermanentDeletion": True})
    assert json.loads(gc_exec["result"]["content"][0]["text"])["removedBlobs"] == 3

    # 5. resolve_ai_ref resolves both new compact and legacy mmd-vault:// references
    res_new = call_raw(
        907,
        "resolve_ai_ref",
        {"ref": "mmd-vault://r/ref-1/rf-1 | 安克雷奇三视图/front.png"},
    )
    new_obj = json.loads(res_new["result"]["content"][0]["text"])
    assert new_obj["isLegacyFormat"] is False
    assert new_obj["assetId"] == "ref-1"
    assert new_obj["fileId"] == "rf-1"

    res_old = call_raw(
        908,
        "resolve_ai_ref",
        {"ref": "mmd-vault://reference/ref-1/rf-1 | 安克雷奇三视图/front.png [assetId=ref-1, fileId=rf-1]"},
    )
    old_obj = json.loads(res_old["result"]["content"][0]["text"])
    assert old_obj["isLegacyFormat"] is True
    assert old_obj["assetId"] == "ref-1"
    assert old_obj["fileId"] == "rf-1"

    # 6. get_reference_image accepts compact & legacy `ref` directly!
    img_from_compact = call_raw(
        909,
        "get_reference_image",
        {"ref": "mmd-vault://r/ref-1/rf-1 | 安克雷奇三视图/front.png", "maxWidth": 512},
    )
    assert img_from_compact["result"]["isError"] is False
    blocks = img_from_compact["result"]["content"]
    assert blocks[0]["type"] == "image"
    meta = json.loads(blocks[1]["text"])
    assert meta["assetId"] == "ref-1"
    assert meta["fileId"] == "rf-1"
    assert ("POST", "/api/v2/refs/resolve") in [(m, p) for m, p, _ in state.requests]


def test_mcp_and_cli_verify_commit_integrity(mock_api, capsys):
    url, state = mock_api
    mcp = ModelVaultMcpServer(ModelVaultApiClient(base_url=url))

    resp = mcp.handle_message(
        {
            "jsonrpc": "2.0",
            "id": 910,
            "method": "tools/call",
            "params": {
                "name": "verify_commit_integrity",
                "arguments": {"commitId": "c-nas-2", "mode": "full", "concurrency": 2},
            },
        }
    )
    assert resp is not None
    assert resp["result"]["isError"] is False
    data = json.loads(resp["result"]["content"][0]["text"])
    assert data["ok"] is True
    assert data["hashVerified"] is True
    assert data["manifestDigest"] == "a" * 64
    assert ("POST", "/api/v2/commits/c-nas-2/verify") in [(m, p) for m, p, _ in state.requests]

    # mvault.py verify-commit with --compare-local against the mock server
    mvault_path = Path(__file__).resolve().parents[2].parent / ".agents" / "skills" / "model-vault" / "scripts" / "mvault.py"
    if mvault_path.is_file():
        import importlib.util

        spec = importlib.util.spec_from_file_location("mvault_verify_test", str(mvault_path))
        assert spec and spec.loader
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        rc = mod.main(
            [
                "--url",
                url,
                "--json",
                "verify-commit",
                "c-nas-2",
                "--compare-local",
                "c-local-2",
                "--local-url",
                url,
            ]
        )
        assert rc == 0
        out = json.loads(capsys.readouterr().out)
        assert out["ok"] is True
        assert out["comparison"]["matched"] is True
        assert out["comparison"]["digestMatched"] is True


def test_mcp_branch_composition_sync_assemblies_and_part_binding_tools(mock_api):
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
        return resp

    def call_tool(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = call_raw(req_id, name, args)
        assert "result" in resp, resp
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        return json.loads(resp["result"]["content"][0]["text"])

    # 1. list_branch_compositions
    listed = call_tool(1001, "list_branch_compositions", {"assetId": "asset-1"})
    assert len(listed["compositions"]) == 1
    assert listed["compositions"][0]["driftStatus"] == "base_updated"
    assert listed["compositions"][0]["outdatedSlots"] == ["hair"]
    assert len(listed["dependents"]) == 1

    # 2. configure_branch_composition (PUT upsert + DELETE unbind)
    upserted = call_tool(
        1002,
        "configure_branch_composition",
        {
            "assetId": "asset-1",
            "branchName": "hair/披发",
            "baseBranchName": "main",
            "composeMode": "auto",
            "autoSync": True,
            "preserveLocalOverlays": True,
            "createBranchFromBase": True,
            "autoExtractL1": True,
            "runInitialSync": False,
            "slots": [
                {
                    "slot": "hair",
                    "sourceKind": "part_asset",
                    "targetAssetId": "part-hair-1",
                    "targetBranchName": "main",
                    "trackingMode": "follow_branch",
                }
            ],
        },
    )
    assert upserted["branchName"] == "hair/披发"
    assert upserted["autoSync"] is True

    unbound = call_tool(
        1003,
        "configure_branch_composition",
        {"assetId": "asset-1", "deleteCompositionId": "comp-1"},
    )
    assert unbound["deleted"] is True
    assert unbound["compositionId"] == "comp-1"

    # Validation guard: missing branchName without deleteCompositionId -> -32602
    bad_cfg = call_raw(1004, "configure_branch_composition", {"assetId": "asset-1"})
    assert bad_cfg["error"]["code"] == -32602

    # 3. preview_branch_sync
    preview = call_tool(
        1005,
        "preview_branch_sync",
        {"compositionId": "comp-1", "overrideComposeMode": "pmx_assemble", "allowTextureRewrite": True},
    )
    assert preview["effectiveComposeMode"] == "pmx_assemble"
    assert preview["requiresDesktopRebuild"] is True
    assert len(preview["conflicts"]) == 1

    # 4. sync_branch_composition
    synced = call_tool(
        1006,
        "sync_branch_composition",
        {
            "compositionId": "comp-1",
            "resolutions": {"tex/shared.png": "base"},
            "message": "同步素体 v2.1",
            "cascadeAutoSync": True,
        },
    )
    assert synced["status"] == "synced"
    assert synced["commit"]["id"] == "c-sync-1"
    assert synced["commit"]["versionLabel"] == "v2.2-sync"
    assert synced["appliedResolutions"] == {"tex/shared.png": "base"}
    assert len(synced["cascadedOutcomes"]) == 1

    # Validation guard: invalid resolution choice -> -32602
    bad_sync = call_raw(
        1007,
        "sync_branch_composition",
        {"compositionId": "comp-1", "resolutions": {"tex/shared.png": "theirs"}},
    )
    assert bad_sync["error"]["code"] == -32602

    # 5. propagate_base_updates
    prop = call_tool(
        1008,
        "propagate_base_updates",
        {"assetId": "asset-1", "baseBranchName": "main", "onlyAutoSync": False, "message": "batch sync"},
    )
    assert prop["syncedCount"] == 1
    assert prop["conflictCount"] == 1
    assert len(prop["outcomes"]) == 2

    # 6. list_saved_assemblies (all + kind filter)
    asm_all = call_tool(1009, "list_saved_assemblies", {})
    assert len(asm_all) == 2
    asm_outfit = call_tool(1010, "list_saved_assemblies", {"kind": "outfit"})
    assert len(asm_outfit) == 1
    assert asm_outfit[0]["assetId"] == "asm-1"

    # 7. update_part_binding
    bound = call_tool(
        1011,
        "update_part_binding",
        {
            "partId": "part-occ-1",
            "displayName": "睡衣长上衣",
            "slot": "top",
            "reviewState": "confirmed",
            "excluded": False,
            "compatibleChars": ["安克雷奇"],
            "tags": ["睡衣", "上衣"],
            "notes": "已人工核验",
        },
    )
    assert bound["displayName"] == "睡衣长上衣"
    assert bound["reviewState"] == "confirmed"
    assert bound["compatibleChars"] == ["安克雷奇"]

    # Validation guard: empty update_part_binding -> -32602
    bad_bind = call_raw(1012, "update_part_binding", {"partId": "part-occ-1"})
    assert bad_bind["error"]["code"] == -32602

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/v2/assets/asset-1/branch-compositions") in seen
    assert ("PUT", "/api/v2/assets/asset-1/branch-compositions") in seen
    assert ("DELETE", "/api/v2/assets/asset-1/branch-compositions/comp-1") in seen
    assert ("POST", "/api/v2/branch-compositions/comp-1/preview-sync") in seen
    assert ("POST", "/api/v2/branch-compositions/comp-1/sync") in seen
    assert ("POST", "/api/v2/assets/asset-1/propagate-sync") in seen
    assert ("GET", "/api/v2/assemblies") in seen
    assert ("PATCH", "/api/v2/parts/part-occ-1/binding") in seen


def test_mvault_cli_branch_composition_and_outfits_subcommands(mock_api):
    url, state = mock_api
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

    # branch-parts (text + json)
    p_bp = run_mv("branch-parts", "asset-1")
    assert "hair/披发" in p_bp.stdout
    assert "main@v2.1" in p_bp.stdout
    assert "[已更新]" in p_bp.stdout
    assert "素体已更新" in p_bp.stdout
    assert "睡衣变体" in p_bp.stdout
    p_bp_json = run_mv("branch-parts", "asset-1", "--json")
    assert json.loads(p_bp_json.stdout)["compositions"][0]["id"] == "comp-1"

    # branch-bind (L2 follow + L1 + overlay + unbind)
    p_bb = run_mv(
        "branch-bind",
        "asset-1",
        "outfit/长上衣",
        "--base-branch",
        "main",
        "--mode",
        "auto",
        "--auto-sync",
        "--slot",
        "hair:part-hair-1@main",
        "--slot",
        "top:l1:part-occ-1",
        "--slot",
        "accessory:overlay:tex/ribbon.png,PMX/ribbon.pmx",
        "--strip-materials",
        "旧头发,旧上衣",
        "--create-branch",
        "--auto-extract-l1",
        "--json",
    )
    bb_obj = json.loads(p_bb.stdout)
    assert bb_obj["branchName"] == "outfit/长上衣"
    assert len(bb_obj["slots"]) == 3
    assert bb_obj["slots"][0]["trackingMode"] == "follow_branch"
    assert bb_obj["slots"][1]["sourceKind"] == "part_occurrence"
    assert bb_obj["slots"][2]["sourceKind"] == "branch_overlay"
    assert bb_obj["slots"][2]["overlayPaths"] == ["tex/ribbon.png", "PMX/ribbon.pmx"]
    assert bb_obj["slots"][0]["stripBaseMaterials"] == ["旧头发", "旧上衣"]

    p_unbind = run_mv("branch-bind", "asset-1", "--unbind", "comp-1")
    assert "已解绑分支部件配置" in p_unbind.stdout

    # branch-sync-preview
    p_prev = run_mv("branch-sync-preview", "comp-1", "--mode", "pmx_assemble", "--allow-texture-rewrite")
    assert "分支同步预览" in p_prev.stdout
    assert "需桌面Blender重建" in p_prev.stdout
    assert "tex/shared.png" in p_prev.stdout

    # branch-sync
    p_sync = run_mv(
        "branch-sync",
        "comp-1",
        "--resolve",
        "tex/shared.png=base",
        "-m",
        "同步素体",
    )
    assert "分支同步完成 [synced]" in p_sync.stdout
    assert "c-sync-1" in p_sync.stdout
    assert "v2.2-sync" in p_sync.stdout
    assert "outfit/睡衣" in p_sync.stdout

    # branch-propagate
    p_prop = run_mv("branch-propagate", "asset-1", "--base-branch", "main")
    assert "批量传播同步完成" in p_prop.stdout
    assert "已同步: 1" in p_prop.stdout
    assert "冲突: 1" in p_prop.stdout

    # outfits (all + kind filter)
    p_out = run_mv("outfits")
    assert "睡衣搭配_正式" in p_out.stdout
    assert "v1.0, commit `asm-c-1`" in p_out.stdout
    assert "舞台演出_A" in p_out.stdout
    p_out_f = run_mv("outfits", "--kind", "outfit", "--json")
    assert len(json.loads(p_out_f.stdout)) == 1

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/v2/assets/asset-1/branch-compositions") in seen
    assert ("PUT", "/api/v2/assets/asset-1/branch-compositions") in seen
    assert ("DELETE", "/api/v2/assets/asset-1/branch-compositions/comp-1") in seen
    assert ("POST", "/api/v2/branch-compositions/comp-1/preview-sync") in seen
    assert ("POST", "/api/v2/branch-compositions/comp-1/sync") in seen
    assert ("POST", "/api/v2/assets/asset-1/propagate-sync") in seen
    assert ("GET", "/api/v2/assemblies") in seen


def test_mcp_export_shadow_and_glb_preview_tools(mock_api):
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
        return resp

    def call_tool(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = call_raw(req_id, name, args)
        assert "result" in resp, resp
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        return json.loads(resp["result"]["content"][0]["text"])

    # 1. configure_branch_composition with branchRole='export_shadow' forces autoSync=False
    shadow_cfg = call_tool(
        1101,
        "configure_branch_composition",
        {
            "assetId": "asset-1",
            "branchName": "pmx/main",
            "baseAssetId": "asset-1",
            "baseBranchName": "main",
            "branchRole": "export_shadow",
            "sourceCommitId": "c-1",
            "autoSync": True,
        },
    )
    assert shadow_cfg["id"] == "comp-shadow"
    assert shadow_cfg["branchRole"] == "export_shadow"
    assert shadow_cfg["autoSync"] is False
    assert shadow_cfg["lastSyncedBaseCommitId"] == "c-1"
    put_req = next(b for m, p, b in reversed(state.requests) if m == "PUT" and p == "/api/v2/assets/asset-1/branch-compositions")
    assert put_req["branchRole"] == "export_shadow"
    assert put_req["sourceCommitId"] == "c-1"
    assert put_req["autoSync"] is False

    bad_role = call_raw(
        1102,
        "configure_branch_composition",
        {"assetId": "asset-1", "branchName": "pmx/bad", "branchRole": "invalid_role"},
    )
    assert bad_role["error"]["code"] == -32602

    # 2. mark_shadow_synced
    synced = call_tool(
        1103,
        "mark_shadow_synced",
        {
            "compositionId": "comp-shadow",
            "sourceCommitId": "c-2",
            "shadowCommitId": "sh-2",
            "message": "重导 PMX 完成",
        },
    )
    assert synced["lastSyncedBaseCommitId"] == "c-2"
    assert synced["lastSyncedBranchCommitId"] == "sh-2"
    assert synced["lastSyncStatus"] == "synced"
    assert synced["lastSyncMessage"] == "重导 PMX 完成"
    ms_body = next(b for m, p, b in reversed(state.requests) if m == "POST" and p == "/api/v2/branch-compositions/comp-shadow/mark-synced")
    assert ms_body == {"sourceCommitId": "c-2", "shadowCommitId": "sh-2", "message": "重导 PMX 完成"}

    assert call_raw(1104, "mark_shadow_synced", {"compositionId": ".."})["error"]["code"] == -32602

    # 3. get_commit_preview_sources
    sources = call_tool(1105, "get_commit_preview_sources", {"commitId": "c-2"})
    assert sources["commitId"] == "c-2"
    assert sources["canGenerateGlbOnServer"] is False
    assert sources["blendFiles"][0]["glbPreview"]["glbUrl"] == "/api/blobs/" + "3" * 64
    assert sources["linkedShadows"][0]["compositionId"] == "comp-shadow"
    assert call_raw(1106, "get_commit_preview_sources", {"commitId": ""})["error"]["code"] == -32602

    # 4. generate_commit_preview_glb
    glb_res = call_tool(
        1107,
        "generate_commit_preview_glb",
        {
            "commitId": "c-2",
            "fileId": "bl-1",
            "force": True,
            "maxTextureSize": 1024,
            "imageFormat": "webp",
        },
    )
    assert glb_res["generated"] is True
    assert glb_res["preview"]["generator"] == "blender-4.2-preview-v2"
    glb_body = next(b for m, p, b in reversed(state.requests) if m == "POST" and p == "/api/v2/commits/c-2/preview-glb")
    assert glb_body == {
        "fileId": "bl-1",
        "force": True,
        "maxTextureSize": 1024,
        "imageFormat": "WEBP",
    }

    assert call_raw(1108, "generate_commit_preview_glb", {"commitId": "c-2", "maxTextureSize": -1})["error"]["code"] == -32602
    assert call_raw(1109, "generate_commit_preview_glb", {"commitId": "c-2", "maxTextureSize": True})["error"]["code"] == -32602
    assert call_raw(1110, "generate_commit_preview_glb", {"commitId": "c-2", "imageFormat": "PNG"})["error"]["code"] == -32602

    # 5. create_version_snapshot (v1 & v2) forwards shadow & GLB preview hooks
    snap_v1 = call_tool(
        1111,
        "create_version_snapshot",
        {
            "variantId": "var-1",
            "branchName": "pmx/main",
            "message": "重导 PMX",
            "markShadowSynced": True,
            "syncedSourceCommitId": "c-2",
            "generateGlbPreview": True,
        },
    )
    assert snap_v1["markShadowSynced"] is True
    assert snap_v1["syncedSourceCommitId"] == "c-2"
    assert snap_v1["generateGlbPreview"] is True

    snap_v2 = call_tool(
        1112,
        "create_version_snapshot",
        {
            "variantId": "asset-1",
            "branchName": "pmx/main",
            "message": "v2 commit",
            "expectedHeadId": "c-2",
            "markShadowSynced": True,
            "syncedSourceCommitId": "c-2",
            "generateGlbPreview": False,
        },
    )
    assert snap_v2["markShadowSynced"] is True
    assert snap_v2["syncedSourceCommitId"] == "c-2"
    assert snap_v2["generateGlbPreview"] is False


def test_mvault_cli_shadow_and_glb_preview_subcommands(mock_api):
    url, state = mock_api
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

    # branch-bind with --branch-role export_shadow & --source-commit-id
    p_bb = run_mv(
        "branch-bind",
        "asset-1",
        "pmx/main",
        "--branch-role",
        "export_shadow",
        "--source-commit-id",
        "c-1",
        "--auto-sync",
        "--json",
    )
    bb_obj = json.loads(p_bb.stdout)
    assert bb_obj["branchRole"] == "export_shadow"
    assert bb_obj["autoSync"] is False
    assert bb_obj["lastSyncedBaseCommitId"] == "c-1"

    # mark-shadow-synced
    p_mss = run_mv(
        "mark-shadow-synced",
        "comp-shadow",
        "--source-commit-id",
        "c-2",
        "--shadow-commit-id",
        "sh-2",
        "-m",
        "对齐 c-2",
    )
    assert "PMX 导出影子对齐完成" in p_mss.stdout
    assert "comp-shadow" in p_mss.stdout

    # preview-sources
    p_ps = run_mv("preview-sources", "c-2")
    assert "3D 预览源" in p_ps.stdout
    assert "无头只读" in p_ps.stdout
    assert "model.blend" in p_ps.stdout
    assert "comp-shadow" in p_ps.stdout

    # generate-preview-glb
    p_gpg = run_mv(
        "generate-preview-glb",
        "c-2",
        "--file-id",
        "bl-1",
        "--force",
        "--max-texture-size",
        "1024",
        "--image-format",
        "WEBP",
    )
    assert "GLB 预览侧车新生成" in p_gpg.stdout
    assert "blender-4.2-preview-v2" in p_gpg.stdout

    # snapshot with shadow & GLB flags
    p_snap = run_mv(
        "snapshot",
        "var-1",
        "-m",
        "重导并生成 GLB",
        "--branch",
        "pmx/main",
        "--mark-shadow-synced",
        "--synced-source-commit-id",
        "c-2",
        "--generate-glb-preview",
        "--json",
    )
    snap_obj = json.loads(p_snap.stdout)
    assert snap_obj["markShadowSynced"] is True
    assert snap_obj["syncedSourceCommitId"] == "c-2"
    assert snap_obj["generateGlbPreview"] is True

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("POST", "/api/v2/branch-compositions/comp-shadow/mark-synced") in seen
    assert ("GET", "/api/v2/commits/c-2/preview-sources") in seen
    assert ("POST", "/api/v2/commits/c-2/preview-glb") in seen


def test_mcp_custom_slots_manage_slots_verify_assembly_and_recipes(mock_api):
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
        return resp

    def call_tool(req_id: int, name: str, args: Dict[str, Any]) -> Dict[str, Any]:
        resp = call_raw(req_id, name, args)
        assert "result" in resp, resp
        assert resp["result"]["isError"] is False, resp["result"]["content"][0]["text"]
        return json.loads(resp["result"]["content"][0]["text"])

    # 1. Verify search_parts & update_part_binding schemas have NO hardcoded slot enum
    tools = mcp.handle_message({"jsonrpc": "2.0", "id": 1200, "method": "tools/list"})["result"]["tools"]
    tools_by_name = {t["name"]: t for t in tools}
    assert "enum" not in tools_by_name["search_parts"]["inputSchema"]["properties"]["slot"]
    assert "enum" not in tools_by_name["update_part_binding"]["inputSchema"]["properties"]["slot"]

    # 2. manage_part_slots list + save + validation
    listed = call_tool(1201, "manage_part_slots", {"action": "list"})
    assert any(s["key"] == "head" for s in listed["slots"])

    saved = call_tool(
        1202,
        "manage_part_slots",
        {
            "action": "save",
            "slots": [
                {"key": "body", "label": "素体", "role": "base", "keywords": ["Body", "body"]},
                {"key": "head", "label": "头/脸", "role": "exclusive", "keywords": ["head", "face"]},
                {"key": "ears", "label": "兽耳", "role": "exclusive", "keywords": ["Ears", "兽耳"], "defaultDrawOrder": 65},
            ],
        },
    )
    assert any(s["key"] == "ears" for s in saved["slots"])
    put_slots_body = next(b for m, p, b in reversed(state.requests) if m == "PUT" and p == "/api/v2/parts/slots")
    assert put_slots_body["slots"][0]["keywords"] == ["body"]  # lowercased & deduplicated
    assert put_slots_body["slots"][2]["key"] == "ears"

    # Invalid key / duplicate key rejected with -32602
    assert call_raw(
        1203,
        "manage_part_slots",
        {"action": "save", "slots": [{"key": "BAD KEY!", "label": "Bad", "role": "multi"}]},
    )["error"]["code"] == -32602
    assert call_raw(
        1204,
        "manage_part_slots",
        {
            "action": "save",
            "slots": [
                {"key": "ears", "label": "兽耳", "role": "multi"},
                {"key": "ears", "label": "兽耳2", "role": "multi"},
            ],
        },
    )["error"]["code"] == -32602

    # 3. search_parts & update_part_binding accept custom slot strings ('head', 'ears')
    call_tool(1205, "search_parts", {"slot": "head", "q": "eye"})
    call_tool(1206, "search_parts", {"slot": "ears"})
    seen_paths = [p for m, p, _ in state.requests if m == "GET"]
    assert any(p.startswith("/api/v2/parts?") and "slot=head" in p for p in seen_paths)
    assert "/api/v2/parts?slot=ears" in seen_paths

    bound_head = call_tool(1207, "update_part_binding", {"partId": "part-occ-1", "slot": "head"})
    assert bound_head["slot"] == "head"
    bound_ears = call_tool(1208, "update_part_binding", {"partId": "part-occ-1", "slot": "ears"})
    assert bound_ears["slot"] == "ears"

    # 4. verify_assembly_consistency (camelCase + snake_case aliases)
    v_res = call_tool(
        1209,
        "verify_assembly_consistency",
        {
            "commitId": "c-2",
            "referenceBlendPath": r"D:\refs\orig.blend",
            "poseTestBones": ["頭", "腕.L"],
            "maxVertexDelta": 0.0002,
            "checkDrivers": True,
            "checkShapeKeys": False,
        },
    )
    assert v_res["passed"] is True
    assert v_res["engine"] == "blender-consistency-v1"
    assert v_res["referenceParity"]["vertexCountMatch"] is True
    va_body = next(b for m, p, b in reversed(state.requests) if m == "POST" and p == "/api/v2/commits/c-2/verify-assembly")
    assert va_body == {
        "referenceBlendPath": r"D:\refs\orig.blend",
        "poseTestBones": ["頭", "腕.L"],
        "maxVertexDelta": 0.0002,
        "checkDrivers": True,
        "checkShapeKeys": False,
    }
    assert call_raw(1210, "verify_assembly_consistency", {"commitId": "c-2", "maxVertexDelta": -1})["error"]["code"] == -32602

    # 5. Recipe forwarding on configure_branch_composition, build_outfit_assembly, sync_branch_composition
    sample_recipe = {
        "schemaVersion": 1,
        "mode": "exact_restore",
        "baseSlot": "body",
        "strictExactRestore": True,
        "blender": {"armatureMergePolicy": "merge_incremental_bones", "preservePhysicsHelpers": True},
        "pmx": {"texturePolicy": "preserve_aliases", "displayFramePolicy": "merge_by_name"},
        "slots": {"ears": {"hideBaseObjects": ["Base_Ear_Dummy"]}},
    }
    cfg = call_tool(
        1211,
        "configure_branch_composition",
        {
            "assetId": "asset-1",
            "branchName": "custom/ears",
            "recipe": sample_recipe,
        },
    )
    assert cfg["recipe"]["mode"] == "exact_restore"

    built = call_tool(
        1212,
        "build_outfit_assembly",
        {
            "name": "Exact Restore Test",
            "targetFormat": "pmx",
            "slots": [{"slot": "body", "assetId": "a1", "commitId": "c1"}],
            "recipe": sample_recipe,
        },
    )
    assert built["recipe"]["mode"] == "exact_restore"
    assert built["recipe"]["pmx"]["texturePolicy"] == "preserve_aliases"

    synced = call_tool(
        1213,
        "sync_branch_composition",
        {
            "compositionId": "comp-1",
            "recipe": {**sample_recipe, "mode": "free_compose"},
        },
    )
    assert synced["overrideRecipe"]["mode"] == "free_compose"
    sync_body = next(b for m, p, b in reversed(state.requests) if m == "POST" and p == "/api/v2/branch-compositions/comp-1/sync")
    assert sync_body["overrideRecipe"]["mode"] == "free_compose"

    # Invalid recipe mode rejected with -32602
    assert call_raw(
        1214,
        "build_outfit_assembly",
        {
            "name": "Bad",
            "slots": [{"slot": "body", "assetId": "a1", "commitId": "c1"}],
            "recipe": {"mode": "invalid_mode"},
        },
    )["error"]["code"] == -32602

    # 6. BLOCKING #2 regression: invalid hook filenames rejected on all recipe routes
    for bad_hook in ("../evil.py", "sub/evil.py", r"C:\evil.py", "evil.sh"):
        assert call_raw(
            1215,
            "configure_branch_composition",
            {
                "assetId": "asset-1",
                "branchName": "custom/bad-hook",
                "recipe": {"mode": "free_compose", "hooks": {"preMerge": bad_hook}},
            },
        )["error"]["code"] == -32602
        assert call_raw(
            1216,
            "build_outfit_assembly",
            {
                "name": "Bad Hook",
                "slots": [{"slot": "body", "assetId": "a1", "commitId": "c1"}],
                "recipe": {"mode": "free_compose", "hooks": {"postMerge": bad_hook}},
            },
        )["error"]["code"] == -32602
        assert call_raw(
            1217,
            "sync_branch_composition",
            {
                "compositionId": "comp-1",
                "recipe": {"mode": "free_compose", "hooks": {"postVerify": bad_hook}},
            },
        )["error"]["code"] == -32602

    valid_hook_cfg = call_tool(
        1218,
        "configure_branch_composition",
        {
            "assetId": "asset-1",
            "branchName": "custom/ok-hook",
            "recipe": {"mode": "free_compose", "hooks": {"preMerge": "fix_bones_v1.py"}},
        },
    )
    assert valid_hook_cfg["recipe"]["hooks"]["preMerge"] == "fix_bones_v1.py"

    # 7. NON-BLOCKING #3 regression: update_part_binding normalizes & validates slot keys
    norm_slot = call_tool(1219, "update_part_binding", {"partId": "part-occ-1", "slot": "  Ears  "})
    assert norm_slot["slot"] == "ears"
    for bad_slot in ("BAD KEY!", "../head", "", "a" * 33):
        assert call_raw(
            1220,
            "update_part_binding",
            {"partId": "part-occ-1", "slot": bad_slot},
        )["error"]["code"] == -32602


def test_mvault_cli_custom_slots_verify_assembly_and_recipes(mock_api, tmp_path: Path):
    url, state = mock_api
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

    # 1. part-slots list / add / set-json
    p_list = run_mv("part-slots", "list")
    assert "head" in p_list.stdout
    assert "头/脸" in p_list.stdout

    p_add = run_mv(
        "part-slots",
        "add",
        "--key",
        "ears",
        "--label",
        "兽耳",
        "--role",
        "exclusive",
        "--keywords",
        "ear,ears,兽耳",
        "--draw-order",
        "65",
        "--json",
    )
    add_obj = json.loads(p_add.stdout)
    assert any(s["key"] == "ears" for s in add_obj["slots"])

    slots_file = tmp_path / "slots.json"
    slots_file.write_text(
        json.dumps(
            [{"key": "body", "label": "素体", "role": "base"}, {"key": "tail", "label": "尾巴", "role": "multi"}],
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    p_set = run_mv("part-slots", "set-json", str(slots_file), "--json")
    assert any(s["key"] == "tail" for s in json.loads(p_set.stdout)["slots"])

    # 2. parts-search / part-search / part-bind accept arbitrary custom slot strings
    run_mv("parts-search", "--slot", "head", "--json")
    run_mv("part-search", "--slot", "ears", "--json")
    p_pb = run_mv("part-bind", "part-occ-1", "--slot", "head", "--review-state", "confirmed", "--json")
    assert json.loads(p_pb.stdout)["slot"] == "head"

    # 3. verify-assembly
    p_va = run_mv(
        "verify-assembly",
        "c-2",
        "--reference-blend",
        r"D:\refs\orig.blend",
        "--pose-bones",
        "頭,腕.L",
        "--max-vertex-delta",
        "0.0005",
    )
    assert "[PASS] 装配一致性验收" in p_va.stdout
    assert "blender-consistency-v1" in p_va.stdout
    assert "vertexMatch=True" in p_va.stdout

    # 4. --recipe-json / --assembly-mode on branch-bind, branch-sync, outfit-build
    recipe_file = tmp_path / "recipe.json"
    recipe_file.write_text(
        json.dumps({"schemaVersion": 1, "mode": "exact_restore", "baseSlot": "body"}, ensure_ascii=False),
        encoding="utf-8",
    )
    p_bb = run_mv(
        "branch-bind",
        "asset-1",
        "custom/exact",
        "--recipe-json",
        str(recipe_file),
        "--json",
    )
    assert json.loads(p_bb.stdout)["recipe"]["mode"] == "exact_restore"

    p_bs = run_mv(
        "branch-sync",
        "comp-1",
        "--assembly-mode",
        "free_compose",
        "--json",
    )
    assert json.loads(p_bs.stdout)["overrideRecipe"]["mode"] == "free_compose"

    p_ob = run_mv(
        "outfit-build",
        "--name",
        "Exact Build",
        "--slot",
        "body:a1:c1",
        "--format",
        "pmx",
        "--recipe-json",
        str(recipe_file),
        "--json",
    )
    assert json.loads(p_ob.stdout)["recipe"]["mode"] == "exact_restore"

    seen = [(m, p) for m, p, _ in state.requests]
    assert ("GET", "/api/v2/parts/slots") in seen
    assert ("PUT", "/api/v2/parts/slots") in seen
    assert ("POST", "/api/v2/commits/c-2/verify-assembly") in seen
    assert ("PATCH", "/api/v2/parts/part-occ-1/binding") in seen
