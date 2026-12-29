#!/usr/bin/env python3
"""Unit tests for mvault.py Skill Hub, Lesson Hub, Mirror & Placeholder commands.

Uses only Python stdlib (unittest + http.server mock) — zero external dependencies.
"""

from __future__ import annotations

import base64
import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import threading
import unittest
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import mvault  # noqa: E402


class MockVaultState:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.skills: Dict[str, Dict[str, Any]] = {}
        self.lessons: List[Dict[str, Any]] = []
        self.candidates: Dict[str, Dict[str, Any]] = {}
        self.mirror_config: Dict[str, Any] = {
            "nodeId": "node-edge-1",
            "nodeName": "edge-nas",
            "mode": "edge_mirror",
            "enabled": True,
            "remoteUrl": "https://vault.990722337.xyz",
            "remoteToken": "",
            "remoteTokenSet": True,
            "remoteTokenMask": "****abcd",
            "syncIntervalMins": 15,
            "maxCacheBytes": 50 * 1024**3,
            "autoHydrateOnDemand": True,
            "syncSkills": True,
            "syncThumbnails": True,
            "syncGlbPreviews": True,
            "pinnedAssetIds": [],
            "pinnedBranches": [],
            "pinnedCharacters": [],
            "uploadMode": "placeholder_first",
        }
        self.placeholders: Dict[str, Dict[str, Any]] = {
            "ph-commit-1": {
                "commitId": "ph-commit-1",
                "assetId": "asset-1",
                "variantId": "var-1",
                "characterName": "安克雷奇",
                "skinName": "睡衣",
                "variantName": "主工程",
                "branchName": "main",
                "versionLabel": "v2.0",
                "syncState": "uploading",
                "originNodeId": "node-win",
                "originNodeName": "DESKTOP-WIN",
                "uploadedFiles": 3,
                "totalFiles": 10,
                "uploadedBytes": 1024,
                "totalBytes": 4096,
                "syncUpdatedAt": "2026-12-29T00:00:00Z",
                "createdAt": "2026-12-29T00:00:00Z",
            }
        }
        self.requests: List[Tuple[str, str, Any]] = []
        self.force_conflict_slugs: set[str] = set()
        self.stored_blobs: Dict[str, bytes] = {}

    def put_skill(
        self,
        slug: str,
        files: Dict[str, bytes],
        *,
        scope: str = "blender-workspace",
        name: Optional[str] = None,
        description: str = "",
        changelog: str = "",
        rev_no: Optional[int] = None,
    ) -> Dict[str, Any]:
        h = hashlib.sha256()
        for rp in sorted(files.keys()):
            h.update(rp.encode("utf-8") + b"\0" + files[rp] + b"\n")
        content_hash = h.hexdigest()
        existing = self.skills.get(slug)
        new_rev = rev_no if rev_no is not None else ((existing["currentRevisionNo"] + 1) if existing else 1)
        skill_md = files.get("SKILL.md", b"").decode("utf-8", errors="replace")
        fm = mvault._parse_yaml_frontmatter(skill_md)
        entry = {
            "slug": slug,
            "name": name or str(fm.get("name") or slug),
            "description": description or str(fm.get("description") or ""),
            "scope": scope,
            "currentRevisionId": f"rev-{slug}-{new_rev}",
            "currentRevisionNo": new_rev,
            "contentHash": content_hash,
            "fileCount": len(files),
            "totalBytes": sum(len(v) for v in files.values()),
            "tags": fm.get("tags") if isinstance(fm.get("tags"), list) else [],
            "frontmatter": fm,
            "sourceNode": "mock-server",
            "createdAt": "2026-12-29T00:00:00Z",
            "updatedAt": "2026-12-29T01:00:00Z",
            "_files": dict(files),
            "_changelog": changelog,
        }
        self.skills[slug] = entry
        return entry


def _make_handler(state: MockVaultState):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            return

        def _send_json(self, code: int, obj: Any) -> None:
            raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_body(self) -> bytes:
            length = int(self.headers.get("Content-Length") or 0)
            return self.rfile.read(length) if length > 0 else b""

        def do_GET(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            qs = urllib.parse.parse_qs(parsed.query)
            with state.lock:
                state.requests.append(("GET", self.path, None))

                if path == "/api/v2/skills/manifest":
                    scope = (qs.get("scope") or [None])[0]
                    items = []
                    for s in state.skills.values():
                        if scope and s["scope"] != scope:
                            continue
                        items.append(
                            {
                                "slug": s["slug"],
                                "scope": s["scope"],
                                "currentRevisionNo": s["currentRevisionNo"],
                                "contentHash": s["contentHash"],
                                "updatedAt": s["updatedAt"],
                                "files": [
                                    {
                                        "relPath": rp,
                                        "blake3Hash": hashlib.sha256(data).hexdigest(),
                                        "rawSize": len(data),
                                        "mimeType": "text/markdown" if rp.endswith(".md") else "application/octet-stream",
                                        "isText": rp.endswith((".md", ".py", ".txt", ".json")),
                                        "isExecutable": False,
                                    }
                                    for rp, data in sorted(s["_files"].items())
                                ],
                            }
                        )
                    self._send_json(200, {"generatedAt": "2026-12-29T01:00:00Z", "skills": items})
                    return

                if path == "/api/v2/skills":
                    q = ((qs.get("q") or [""])[0]).lower()
                    scope = (qs.get("scope") or [None])[0]
                    out = []
                    for s in state.skills.values():
                        if scope and s["scope"] != scope:
                            continue
                        if q and q not in s["slug"].lower() and q not in s["name"].lower() and q not in s["description"].lower():
                            continue
                        pub = {k: v for k, v in s.items() if not k.startswith("_")}
                        if q:
                            pub["matchType"] = "like"
                            pub["score"] = 6.0
                        out.append(pub)
                    self._send_json(200, {"skills": out, "total": len(out)})
                    return

                if path.startswith("/api/v2/skills/") and path.endswith("/file"):
                    slug = urllib.parse.unquote(path[len("/api/v2/skills/") : -len("/file")])
                    rel = (qs.get("path") or [""])[0]
                    s = state.skills.get(slug)
                    if not s or rel not in s["_files"]:
                        self._send_json(404, {"error": "file not found"})
                        return
                    raw = s["_files"][rel]
                    ctype = "text/markdown; charset=utf-8" if rel.endswith(".md") else "application/octet-stream"
                    self.send_response(200)
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Length", str(len(raw)))
                    self.send_header("ETag", f'"{hashlib.sha256(raw).hexdigest()}"')
                    self.send_header("X-Skill-Revision-No", str(s["currentRevisionNo"]))
                    self.send_header("X-Skill-Hash", s["contentHash"])
                    self.end_headers()
                    self.wfile.write(raw)
                    return

                if path.startswith("/api/v2/skills/"):
                    slug = urllib.parse.unquote(path[len("/api/v2/skills/") :])
                    s = state.skills.get(slug)
                    if not s:
                        self._send_json(404, {"error": "skill not found"})
                        return
                    pub = {k: v for k, v in s.items() if not k.startswith("_")}
                    self._send_json(
                        200,
                        {
                            "skill": pub,
                            "skillMd": s["_files"].get("SKILL.md", b"").decode("utf-8", errors="replace"),
                            "files": [
                                {"relPath": rp, "rawSize": len(data)}
                                for rp, data in sorted(s["_files"].items())
                            ],
                            "revisions": [
                                {
                                    "id": s["currentRevisionId"],
                                    "revisionNo": s["currentRevisionNo"],
                                    "contentHash": s["contentHash"],
                                    "changelog": s["_changelog"],
                                    "createdAt": s["updatedAt"],
                                }
                            ],
                        },
                    )
                    return

                if path == "/api/v2/skill-lessons":
                    q = ((qs.get("q") or [""])[0]).lower()
                    hits = [
                        ls
                        for ls in state.lessons
                        if not q or q in ls["title"].lower() or q in ls["problem"].lower() or q in ls["solution"].lower()
                    ]
                    self._send_json(200, {"lessons": hits, "total": len(hits)})
                    return

                if path == "/api/v2/skill-lessons/candidates":
                    status = (qs.get("status") or ["pending"])[0]
                    cands = [c for c in state.candidates.values() if not status or c["status"] == status]
                    self._send_json(200, {"candidates": cands, "total": len(cands)})
                    return

                if path == "/api/v2/skill-lessons/budget":
                    self._send_json(
                        200,
                        {
                            "scope": (qs.get("scope") or ["global"])[0],
                            "fileByteLimit": 24000,
                            "aggregateTokenLimit": 20000,
                            "warnRatio": 0.8,
                            "totalBytes": 1200,
                            "totalEstimatedTokens": 450,
                            "warn": False,
                            "overBudget": False,
                            "items": [{"kind": "skill", "slug": "demo-skill", "title": "Demo", "bytes": 1200, "estimatedTokens": 450, "overFileLimit": False}],
                        },
                    )
                    return

                if path == "/api/v2/mirror/status":
                    self._send_json(
                        200,
                        {
                            "nodeId": state.mirror_config["nodeId"],
                            "nodeName": state.mirror_config["nodeName"],
                            "mode": state.mirror_config["mode"],
                            "enabled": state.mirror_config["enabled"],
                            "running": False,
                            "remoteUrl": state.mirror_config["remoteUrl"],
                            "syncIntervalMins": state.mirror_config["syncIntervalMins"],
                            "lastSyncAt": "2026-12-29T01:00:00Z",
                            "lastSyncOk": True,
                            "pendingPlaceholders": len(state.placeholders),
                            "remoteStubs": 2,
                            "cachedBlobs": 42,
                            "cacheBytes": 1024 * 1024 * 512,
                            "maxCacheBytes": state.mirror_config["maxCacheBytes"],
                            "pinnedCount": len(state.mirror_config.get("pinnedAssetIds") or []),
                        },
                    )
                    return

                if path == "/api/v2/mirror/config":
                    self._send_json(200, dict(state.mirror_config))
                    return

                if path == "/api/v2/sync/placeholders":
                    self._send_json(200, {"placeholders": list(state.placeholders.values())})
                    return

                self._send_json(404, {"error": f"unhandled GET {path}"})

        def do_POST(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            raw = self._read_body()
            body = json.loads(raw.decode("utf-8")) if raw else {}
            with state.lock:
                state.requests.append(("POST", self.path, body))

                if path == "/api/v2/skills/sync/push":
                    results = []
                    force = bool(body.get("force"))
                    for sk in body.get("skills") or []:
                        slug = sk["slug"]
                        if slug in state.force_conflict_slugs and not force:
                            self._send_json(
                                409,
                                {
                                    "errorCode": "SKILL_CONFLICT",
                                    "error": "revision mismatch",
                                    "slug": slug,
                                    "currentRevisionNo": state.skills[slug]["currentRevisionNo"] if slug in state.skills else 1,
                                    "currentContentHash": state.skills[slug]["contentHash"] if slug in state.skills else "",
                                },
                            )
                            return
                        existing = state.skills.get(slug)
                        exp_rev = sk.get("expectedRevisionNo")
                        if not force and existing and exp_rev is not None and int(exp_rev) != existing["currentRevisionNo"]:
                            self._send_json(
                                409,
                                {
                                    "errorCode": "SKILL_CONFLICT",
                                    "error": "revision mismatch",
                                    "slug": slug,
                                    "currentRevisionNo": existing["currentRevisionNo"],
                                    "currentContentHash": existing["contentHash"],
                                },
                            )
                            return
                        files: Dict[str, bytes] = {}
                        for f in sk.get("files") or []:
                            if "contentText" in f:
                                files[f["relPath"]] = f["contentText"].encode("utf-8")
                            elif "contentBase64" in f:
                                files[f["relPath"]] = base64.b64decode(f["contentBase64"])
                        entry = state.put_skill(
                            slug,
                            files,
                            scope=sk.get("scope") or "blender-workspace",
                            changelog=sk.get("changelog") or "",
                        )
                        results.append(
                            {
                                "slug": slug,
                                "status": "pushed",
                                "revisionId": entry["currentRevisionId"],
                                "revisionNo": entry["currentRevisionNo"],
                                "contentHash": entry["contentHash"],
                                "fileCount": entry["fileCount"],
                                "totalBytes": entry["totalBytes"],
                                "missingBlobs": [],
                            }
                        )
                    self._send_json(200, {"results": results})
                    return

                if path == "/api/v2/skill-lessons":
                    tier = body.get("tier") or "memory"
                    if tier == "memory":
                        ls = {
                            "id": f"ls-{len(state.lessons)+1}",
                            "scope": body.get("scope") or "global",
                            "tier": "memory",
                            "title": body["title"],
                            "problem": body["problem"],
                            "solution": body["solution"],
                            "matchType": "fts",
                            "status": "active",
                        }
                        state.lessons.append(ls)
                        self._send_json(200, {"writtenDirectly": True, "writtenToDisk": False, "lesson": ls, "candidate": None})
                    else:
                        cid = f"cand-{len(state.candidates)+1}"
                        cand = {
                            "id": cid,
                            "scope": body.get("scope") or "global",
                            "recommendedTier": tier,
                            "title": body["title"],
                            "problemSummary": body["problem"],
                            "resolutionSummary": body["solution"],
                            "status": "pending",
                            "occurrenceCount": 1,
                        }
                        state.candidates[cid] = cand
                        self._send_json(200, {"writtenDirectly": False, "writtenToDisk": False, "lesson": None, "candidate": cand})
                    return

                if path.startswith("/api/v2/skill-lessons/candidates/") and path.endswith("/review"):
                    cid = path[len("/api/v2/skill-lessons/candidates/") : -len("/review")]
                    cand = state.candidates.get(cid)
                    if not cand:
                        self._send_json(404, {"error": "candidate not found"})
                        return
                    action = body.get("action")
                    if action == "approve":
                        tier = body.get("targetTier") or cand["recommendedTier"]
                        cand["status"] = f"approved_{tier}"
                        ls = {
                            "id": f"ls-{len(state.lessons)+1}",
                            "scope": cand["scope"],
                            "tier": tier,
                            "title": cand["title"],
                            "problem": cand["problemSummary"],
                            "solution": cand["resolutionSummary"],
                            "status": "active",
                        }
                        state.lessons.append(ls)
                        self._send_json(200, {"candidate": cand, "lesson": ls})
                    else:
                        cand["status"] = "rejected"
                        self._send_json(200, {"candidate": cand})
                    return

                if path == "/api/v2/mirror/sync":
                    self._send_json(200, {"ok": True, "direction": body.get("direction"), "includeSkills": body.get("includeSkills"), "hydratePinned": body.get("hydratePinned")})
                    return

                if path.startswith("/api/v2/mirror/hydrate/"):
                    cid = path[len("/api/v2/mirror/hydrate/") :]
                    self._send_json(
                        200,
                        {
                            "commitId": cid,
                            "hydratedFiles": 5,
                            "downloadedBlobs": 3,
                            "downloadedChunks": 2,
                            "downloadedBytes": 4096,
                            "syncState": "complete",
                        },
                    )
                    return

                if path == "/api/v2/mirror/evict":
                    self._send_json(
                        200,
                        {
                            "dryRun": bool(body.get("dryRun")),
                            "evictedBlobs": 4,
                            "evictedChunks": 1,
                            "demotedCommits": 1,
                            "freedBytes": 2048,
                            "remainingCacheBytes": 1024,
                        },
                    )
                    return

                self._send_json(404, {"error": f"unhandled POST {path}"})

        def do_PUT(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            raw = self._read_body()
            with state.lock:
                if path == "/api/v2/mirror/config":
                    body = json.loads(raw.decode("utf-8")) if raw else {}
                    state.requests.append(("PUT", self.path, body))
                    if body.get("clearRemoteToken"):
                        state.mirror_config["remoteTokenSet"] = False
                        state.mirror_config["remoteTokenMask"] = ""
                    elif body.get("remoteToken"):
                        state.mirror_config["remoteTokenSet"] = True
                        state.mirror_config["remoteTokenMask"] = "****new"
                    for k, v in body.items():
                        if k not in ("remoteToken", "clearRemoteToken"):
                            state.mirror_config[k] = v
                    self._send_json(200, dict(state.mirror_config))
                    return
                if path.startswith("/api/blobs/"):
                    h = path[len("/api/blobs/") :]
                    state.stored_blobs[h] = raw
                    self._send_json(200, {"ok": True, "hash": h})
                    return
                self._send_json(404, {"error": f"unhandled PUT {path}"})

        def do_DELETE(self) -> None:
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            with state.lock:
                state.requests.append(("DELETE", self.path, None))
                if path.startswith("/api/v2/sync/placeholder/"):
                    cid = urllib.parse.unquote(path[len("/api/v2/sync/placeholder/") :])
                    if cid not in state.placeholders:
                        self._send_json(404, {"error": "not found"})
                        return
                    del state.placeholders[cid]
                    self._send_json(200, {"deleted": True, "commitId": cid, "restoredHeadId": "prev-head-0"})
                    return
                self._send_json(404, {"error": f"unhandled DELETE {path}"})

    return Handler


class TestMvaultCollab(unittest.TestCase):
    def setUp(self) -> None:
        self.state = MockVaultState()
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), _make_handler(self.state))
        self.port = self.server.server_address[1]
        self.base_url = f"http://127.0.0.1:{self.port}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.tmpdir = tempfile.TemporaryDirectory()
        self.root = Path(self.tmpdir.name)

    def tearDown(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=3)
        self.tmpdir.cleanup()

    def _run(self, *args: str) -> Tuple[int, str, str]:
        out = io.StringIO()
        err = io.StringIO()
        argv = ["--url", self.base_url, "--json", *args]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = mvault.main(argv)
        return rc, out.getvalue(), err.getvalue()

    def _create_local_skill(self, skills_dir: Path, slug: str, md: str, extra: Optional[Dict[str, bytes]] = None) -> Path:
        sd = skills_dir / slug
        sd.mkdir(parents=True, exist_ok=True)
        (sd / "SKILL.md").write_text(md, encoding="utf-8")
        for rp, data in (extra or {}).items():
            fp = sd / rp
            fp.parent.mkdir(parents=True, exist_ok=True)
            fp.write_bytes(data)
        return sd

    def test_skills_push_filters_junk_and_skips_unchanged(self) -> None:
        src = self.root / ".agents" / "skills"
        sd = self._create_local_skill(
            src,
            "demo-skill",
            "---\nname: demo-skill\ndescription: Demo skill description\ntags: [blender, test]\n---\n\n# Demo\n",
            extra={
                "scripts/helper.py": b"print('ok')\n",
                ".git/config": b"ignored",
                "__pycache__/helper.cpython-313.pyc": b"\x00\x01\x02",
                "scripts/stale.pyc": b"\x00\x02",
                ".DS_Store": b"junk",
                "Thumbs.db": b"junk",
                "bin/icon.bin": b"\x89PNG\r\n\x1a\n\x00\x01\x02",
            },
        )
        # Dry-run should not send POST
        rc, out, _ = self._run("skills", "push", "--dir", str(src), "--scope", "blender-workspace", "--dry-run")
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertTrue(parsed["dryRun"])
        self.assertEqual(parsed["pushed"], 1)
        self.assertFalse((src / ".mv-skill-sync.json").exists())
        self.assertFalse(any(m == "POST" for m, _, _ in self.state.requests))

        # Real push
        rc, out, _ = self._run("skills", "push", "--dir", str(src), "--scope", "blender-workspace", "--changelog", "init")
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertEqual(parsed["pushed"], 1)
        self.assertIn("demo-skill", self.state.skills)
        uploaded_paths = set(self.state.skills["demo-skill"]["_files"].keys())
        self.assertEqual(uploaded_paths, {"SKILL.md", "scripts/helper.py", "bin/icon.bin"})
        self.assertTrue((src / ".mv-skill-sync.json").is_file())
        self.assertTrue(sd.is_dir())

        # Second push skips unchanged skill
        rc, out, _ = self._run("skills", "push", "--dir", str(src), "--scope", "blender-workspace")
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertEqual(parsed["pushed"], 0)
        self.assertEqual(parsed["skipped"], 1)

        # list / search / show
        rc, out, _ = self._run("skills", "list", "--scope", "blender-workspace")
        self.assertEqual(rc, 0)
        self.assertEqual(len(json.loads(out)["skills"]), 1)
        rc, out, _ = self._run("skills", "search", "Demo")
        self.assertEqual(rc, 0)
        self.assertEqual(len(json.loads(out)["skills"]), 1)
        rc, out, _ = self._run("skills", "show", "demo-skill", "--file", "scripts/helper.py")
        self.assertEqual(rc, 0)
        self.assertIn("print('ok')", json.loads(out)["contentText"])

    def test_skills_pull_multi_client_adapters(self) -> None:
        self.state.put_skill(
            "rig-helper",
            {
                "SKILL.md": b"---\nname: rig-helper\ndescription: Rig helper\n---\n\n# Body\n",
                "references/notes.md": b"notes\n",
            },
        )
        proj = self.root / "proj"
        expected = {
            "antigravity": proj / ".agents" / "skills",
            "claude": proj / ".claude" / "skills",
            "codex": proj / ".codex" / "skills",
            "cursor": proj / ".cursor" / "skills",
            "custom": self.root / "custom-skills",
        }
        for target, dest_root in expected.items():
            args = ["skills", "pull", "--target", target, "--dir", str(dest_root if target == "custom" else proj)]
            rc, out, _ = self._run(*args)
            self.assertEqual(rc, 0, msg=f"{target} failed: {out}")
            parsed = json.loads(out)
            self.assertEqual(parsed["pulled"], 1)
            self.assertEqual(Path(parsed["root"]).resolve(), dest_root.resolve())
            self.assertTrue((dest_root / "rig-helper" / "SKILL.md").is_file())
            self.assertTrue((dest_root / "rig-helper" / "references" / "notes.md").is_file())
            self.assertTrue((dest_root / ".mv-skill-sync.json").is_file())

    def test_skills_three_way_conflict_and_force_backup(self) -> None:
        self.state.put_skill(
            "mesh-qa",
            {"SKILL.md": b"---\nname: mesh-qa\ndescription: v1\n---\n\nv1\n"},
            rev_no=1,
        )
        custom_dir = self.root / "client-skills"
        rc, _, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)

        # Modify locally AND remotely -> 3-way conflict
        local_md = custom_dir / "mesh-qa" / "SKILL.md"
        local_md.write_text("---\nname: mesh-qa\ndescription: local\n---\n\nlocal-edit\n", encoding="utf-8")
        self.state.put_skill(
            "mesh-qa",
            {"SKILL.md": b"---\nname: mesh-qa\ndescription: v2\n---\n\nremote-v2\n"},
            rev_no=2,
        )

        # diff reports conflict without modifying disk
        rc, out, _ = self._run("skills", "diff", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)
        d = json.loads(out)
        self.assertEqual(d["counts"].get("conflict"), 1)
        self.assertIn("local-edit", local_md.read_text(encoding="utf-8"))

        # pull without --force refuses conflict
        rc, out, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir))
        self.assertEqual(rc, 1)
        parsed = json.loads(out)
        self.assertEqual(len(parsed["conflicts"]), 1)
        self.assertIn("local-edit", local_md.read_text(encoding="utf-8"))

        # pull with --force backs up local edit before overwriting
        rc, out, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir), "--force")
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertEqual(len(parsed["backupsCreated"]), 1)
        self.assertIn("remote-v2", local_md.read_text(encoding="utf-8"))
        backup_path = Path(parsed["backupsCreated"][0])
        self.assertTrue(backup_path.is_file())
        self.assertIn("local-edit", backup_path.read_text(encoding="utf-8"))

        # After pull, diff is back in_sync
        rc, out, _ = self._run("skills", "diff", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["counts"].get("in_sync"), 1)

    def test_skills_push_server_409_conflict(self) -> None:
        src = self.root / "push-src"
        self._create_local_skill(src, "conflict-skill", "---\nname: conflict-skill\ndescription: v1\n---\n\nbody\n")
        self.state.put_skill("conflict-skill", {"SKILL.md": b"---\nname: conflict-skill\ndescription: r1\n---\n\nr1\n"})
        self.state.force_conflict_slugs.add("conflict-skill")
        rc, out, _ = self._run("skills", "push", "--dir", str(src), "--slug", "conflict-skill")
        self.assertEqual(rc, 1)
        parsed = json.loads(out)
        self.assertEqual(len(parsed["conflicts"]), 1)

    def test_path_traversal_and_reparse_guard(self) -> None:
        target_root = self.root / "safe-root"
        target_root.mkdir(parents=True, exist_ok=True)
        for bad in ("../escape.txt", "a/../../escape.txt", "/etc/passwd", "C:/Windows/win.ini", "sub/./a.txt", "bad\x00name"):
            with self.assertRaises(RuntimeError, msg=f"Should reject {bad!r}"):
                mvault._assert_safe_under_root(target_root, bad)

        # Remote manifest containing traversal path must be refused before writing anything
        self.state.put_skill("evil-skill", {"../pwned.md": b"bad"})
        rc, out, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(target_root), "--slug", "evil-skill")
        self.assertEqual(rc, 1)
        self.assertFalse((self.root / "pwned.md").exists())
        self.assertIn("遍历", json.loads(out)["error"])

        # Junction / symlink escape refusal
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "secret.txt").write_text("do-not-touch", encoding="utf-8")
        link_path = target_root / "link-skill"
        created_link = False
        try:
            os.symlink(outside, link_path, target_is_directory=True)
            created_link = True
        except OSError:
            if os.name == "nt":
                import subprocess

                res = subprocess.run(
                    ["cmd", "/c", "mklink", "/J", str(link_path), str(outside)],
                    capture_output=True,
                )
                created_link = res.returncode == 0
        if created_link:
            with self.assertRaises(RuntimeError):
                mvault._assert_safe_under_root(target_root, "link-skill/secret.txt")
            with self.assertRaises(RuntimeError):
                mvault._scan_local_skills_root(target_root, only_slug="link-skill")

    def test_lessons_commands(self) -> None:
        rc, out, _ = self._run(
            "lessons", "record",
            "--title", "Knee collapse",
            "--problem", "Sharp fold at 120deg",
            "--solution", "Add corrective bone",
            "--tier", "memory",
            "--scope", "blender-workspace",
            "--tags", "rig,knee",
        )
        self.assertEqual(rc, 0)
        self.assertTrue(json.loads(out)["writtenDirectly"])

        rc, out, _ = self._run("lessons", "search", "Knee", "--scope", "blender-workspace", "--limit", "5")
        self.assertEqual(rc, 0)
        self.assertEqual(len(json.loads(out)["lessons"]), 1)

        rc, out, _ = self._run(
            "lessons", "record",
            "--title", "Rule candidate",
            "--problem", "Repeated bug",
            "--solution", "Guard path",
            "--tier", "rule",
        )
        self.assertEqual(rc, 0)
        cand_id = json.loads(out)["candidate"]["id"]

        rc, out, _ = self._run("lessons", "candidates", "--status", "pending")
        self.assertEqual(rc, 0)
        self.assertEqual(len(json.loads(out)["candidates"]), 1)

        rc, out, _ = self._run("lessons", "review", cand_id, "--action", "approve", "--tier", "rule")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["candidate"]["status"], "approved_rule")

        rc, out, _ = self._run("lessons", "budget", "--scope", "blender-workspace")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["aggregateTokenLimit"], 20000)

    def test_mirror_and_placeholders_commands(self) -> None:
        rc, out, _ = self._run("mirror", "status")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["pendingPlaceholders"], 1)

        rc, out, _ = self._run(
            "mirror", "config",
            "--interval-mins", "30",
            "--max-cache-gb", "25",
            "--auto-sync-skills", "false",
            "--upload-mode", "direct",
            "--pin-character", "安克雷奇",
        )
        self.assertEqual(rc, 0)
        cfg = json.loads(out)
        self.assertEqual(cfg["syncIntervalMins"], 30)
        self.assertEqual(cfg["maxCacheBytes"], 25 * 1024**3)
        self.assertFalse(cfg["syncSkills"])
        self.assertEqual(cfg["uploadMode"], "direct")
        self.assertIn("安克雷奇", cfg["pinnedCharacters"])
        # Existing token must be preserved when --remote-token is omitted
        self.assertTrue(cfg["remoteTokenSet"])

        rc, out, _ = self._run("mirror", "config", "--unpin-character", "安克雷奇")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["pinnedCharacters"], [])

        rc, out, _ = self._run("mirror", "sync", "--direction", "pull", "--no-skills", "--no-hydrate-pinned")
        self.assertEqual(rc, 0)
        res = json.loads(out)
        self.assertEqual(res["direction"], "pull")
        self.assertFalse(res["includeSkills"])
        self.assertFalse(res["hydratePinned"])

        rc, out, _ = self._run("mirror", "hydrate", "stub-commit-9")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["syncState"], "complete")

        rc, out, _ = self._run("mirror", "evict", "--target-gb", "10", "--dry-run")
        self.assertEqual(rc, 0)
        self.assertTrue(json.loads(out)["dryRun"])

        rc, out, _ = self._run("placeholders", "list")
        self.assertEqual(rc, 0)
        self.assertEqual(len(json.loads(out)["placeholders"]), 1)

        rc, out, _ = self._run("placeholders", "cancel", "ph-commit-1")
        self.assertEqual(rc, 0)
        self.assertTrue(json.loads(out)["deleted"])
        self.assertEqual(len(self.state.placeholders), 0)

        # --upload-mode accepts both canonical placeholder_first and alias placeholder_then_sync
        rc, out, _ = self._run("mirror", "config", "--upload-mode", "placeholder_first")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["uploadMode"], "placeholder_first")
        rc, out, _ = self._run("mirror", "config", "--upload-mode", "placeholder_then_sync")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["uploadMode"], "placeholder_first")

    def test_skills_pull_deletes_removed_remote_files_and_prunes_dirs(self) -> None:
        self.state.put_skill(
            "prune-skill",
            {
                "SKILL.md": b"---\nname: prune-skill\ndescription: v1\n---\n\nv1\n",
                "scripts/nested/old.py": b"print('old')\n",
            },
            rev_no=1,
        )
        custom_dir = self.root / "prune-client"
        rc, _, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)
        old_file = custom_dir / "prune-skill" / "scripts" / "nested" / "old.py"
        self.assertTrue(old_file.is_file())

        # Remote removes scripts/nested/old.py in r2
        self.state.put_skill(
            "prune-skill",
            {"SKILL.md": b"---\nname: prune-skill\ndescription: v2\n---\n\nv2\n"},
            rev_no=2,
        )
        rc, out, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertEqual(parsed["deleted"], 1)
        self.assertEqual(parsed["results"][0]["deletedFiles"], ["scripts/nested/old.py"])
        self.assertFalse(old_file.exists())
        self.assertFalse((custom_dir / "prune-skill" / "scripts" / "nested").exists())
        self.assertFalse((custom_dir / "prune-skill" / "scripts").exists())
        self.assertTrue(any("scripts" in bp and "old.py" in bp for bp in parsed["backupsCreated"]))

        # diff must now report clean in_sync (no lingering file triggering local_ahead/conflict)
        rc, out, _ = self._run("skills", "diff", "--dir", str(custom_dir))
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["counts"].get("in_sync"), 1)

        # Force pull also removes untracked extra local files after backing them up
        extra_file = custom_dir / "prune-skill" / "extra" / "temp.txt"
        extra_file.parent.mkdir(parents=True, exist_ok=True)
        extra_file.write_text("local-extra", encoding="utf-8")
        rc, out, _ = self._run("skills", "pull", "--target", "custom", "--dir", str(custom_dir), "--force")
        self.assertEqual(rc, 0)
        parsed = json.loads(out)
        self.assertEqual(parsed["deleted"], 1)
        self.assertFalse(extra_file.exists())
        self.assertFalse((custom_dir / "prune-skill" / "extra").exists())

    def test_sync_state_scoped_per_server_url(self) -> None:
        src = self.root / "multi-server-skills"
        self._create_local_skill(
            src,
            "shared-skill",
            "---\nname: shared-skill\ndescription: shared\n---\n\n# Shared\n",
        )
        # Push to Server A (self.base_url)
        rc, out, _ = self._run("skills", "push", "--dir", str(src), "--scope", "blender-workspace")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["pushed"], 1)

        # Start fresh Server B
        state_b = MockVaultState()
        server_b = ThreadingHTTPServer(("127.0.0.1", 0), _make_handler(state_b))
        url_b = f"http://127.0.0.1:{server_b.server_address[1]}"
        thread_b = threading.Thread(target=server_b.serve_forever, daemon=True)
        thread_b.start()
        try:
            out_buf = io.StringIO()
            err_buf = io.StringIO()
            with contextlib.redirect_stdout(out_buf), contextlib.redirect_stderr(err_buf):
                rc_b = mvault.main(["--url", url_b, "--json", "skills", "push", "--dir", str(src), "--scope", "blender-workspace"])
            self.assertEqual(rc_b, 0, msg=out_buf.getvalue() + err_buf.getvalue())
            self.assertEqual(json.loads(out_buf.getvalue())["pushed"], 1)

            # Verify Server B did NOT receive Server A's expectedRevisionNo
            push_bodies = [b for m, p, b in state_b.requests if m == "POST" and p == "/api/v2/skills/sync/push"]
            self.assertEqual(len(push_bodies), 1)
            self.assertNotIn("expectedRevisionNo", push_bodies[0]["skills"][0])

            # Verify .mv-skill-sync.json keeps both servers isolated
            sync_doc = json.loads((src / ".mv-skill-sync.json").read_text(encoding="utf-8"))
            self.assertEqual(sync_doc["version"], 2)
            self.assertIn(mvault._normalize_sync_server_key(self.base_url), sync_doc["servers"])
            self.assertIn(mvault._normalize_sync_server_key(url_b), sync_doc["servers"])

            # Untagged legacy v1 file must not leak expectedRevisionNo to a fresh server
            legacy_src = self.root / "legacy-skills"
            self._create_local_skill(
                legacy_src,
                "legacy-skill",
                "---\nname: legacy-skill\ndescription: legacy\n---\n\n# Legacy\n",
            )
            (legacy_src / ".mv-skill-sync.json").write_text(
                json.dumps({"version": 1, "skills": {"legacy-skill": {"revisionNo": 9, "contentHash": "abc", "fileSha256": {}}}}),
                encoding="utf-8",
            )
            out_buf2 = io.StringIO()
            with contextlib.redirect_stdout(out_buf2), contextlib.redirect_stderr(io.StringIO()):
                rc_leg = mvault.main(["--url", url_b, "--json", "skills", "push", "--dir", str(legacy_src), "--scope", "blender-workspace"])
            self.assertEqual(rc_leg, 0)
            self.assertEqual(json.loads(out_buf2.getvalue())["pushed"], 1)
            last_push = [b for m, p, b in state_b.requests if m == "POST" and p == "/api/v2/skills/sync/push"][-1]
            self.assertNotIn("expectedRevisionNo", last_push["skills"][0])
        finally:
            server_b.shutdown()
            server_b.server_close()
            thread_b.join(timeout=3)


if __name__ == "__main__":
    unittest.main()
