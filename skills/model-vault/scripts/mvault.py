#!/usr/bin/env python3
"""Zero-dependency CLI for the 3D Character Model Version Manager (Local & ARM64 NAS).

Defaults to `MODEL_VAULT_API_URL` or the live Z2Pro NAS at `http://192.168.31.77:17420`.
Use `--local` to target the local Windows bridge at `http://127.0.0.1:17420`.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import json
import mimetypes
import os
import re
import shutil
import socket
import stat
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

DEFAULT_NAS_URL = "http://192.168.31.77:17420"
DEFAULT_LOCAL_URL = "http://127.0.0.1:17420"
DEFAULT_NAS_MODELS_ROOT = "/data/models"
DEFAULT_LOCAL_MODELS_ROOT = r"Z:\mmd-vault\models"


def _resolve_local_models_root(args: Optional[argparse.Namespace] = None) -> str:
    cli_val = getattr(args, "local_models_root", None) if args is not None else None
    if cli_val:
        return str(cli_val).rstrip("\\/")
    env_val = os.environ.get("MODEL_VAULT_LOCAL_MODELS_ROOT", "").strip()
    return (env_val or DEFAULT_LOCAL_MODELS_ROOT).rstrip("\\/")


def nas_to_local_path(path: Optional[str], local_root: str = DEFAULT_LOCAL_MODELS_ROOT) -> Optional[str]:
    """Translate NAS container `/data/models/...` path to Windows SMB `Z:\\mmd-vault\\models\\...`."""
    if not path:
        return None
    norm = str(path).replace("\\", "/")
    prefix = DEFAULT_NAS_MODELS_ROOT.rstrip("/")
    if norm == prefix:
        return local_root.rstrip("\\/")
    if norm.startswith(prefix + "/"):
        rel = norm[len(prefix) + 1 :].replace("/", "\\")
        return f"{local_root.rstrip(chr(92) + '/')}\\{rel}"
    return None


def local_to_nas_path(path: Optional[str], local_root: str = DEFAULT_LOCAL_MODELS_ROOT) -> Optional[str]:
    """Translate Windows SMB `Z:\\mmd-vault\\models\\...` path to NAS container `/data/models/...`."""
    if not path:
        return None
    norm = str(path).replace("\\", "/").rstrip("/")
    norm_root = local_root.replace("\\", "/").rstrip("/")
    if norm.lower() == norm_root.lower():
        return DEFAULT_NAS_MODELS_ROOT
    if norm.lower().startswith(norm_root.lower() + "/"):
        rel = norm[len(norm_root) + 1 :]
        return f"{DEFAULT_NAS_MODELS_ROOT}/{rel}"
    return None


def map_path_bidirectional(path: str, local_root: str = DEFAULT_LOCAL_MODELS_ROOT) -> Dict[str, Any]:
    """Convert a path between NAS container `/data/models/...` and Windows `Z:\\mmd-vault\\models\\...`."""
    local_mapped = nas_to_local_path(path, local_root)
    if local_mapped is not None:
        nas_norm = path.replace("\\", "/").rstrip("/") or DEFAULT_NAS_MODELS_ROOT
        return {
            "ok": True,
            "direction": "nas_to_local",
            "input": path,
            "nasPath": nas_norm,
            "localPath": local_mapped,
            "mapped": local_mapped,
        }
    nas_mapped = local_to_nas_path(path, local_root)
    if nas_mapped is not None:
        return {
            "ok": True,
            "direction": "local_to_nas",
            "input": path,
            "nasPath": nas_mapped,
            "localPath": path.replace("/", "\\").rstrip("\\"),
            "mapped": nas_mapped,
        }
    return {
        "ok": False,
        "direction": "unmatched",
        "input": path,
        "nasPath": None,
        "localPath": None,
        "mapped": None,
        "error": f"路径不在映射前缀内（需以 {DEFAULT_NAS_MODELS_ROOT} 或 {local_root} 开头）",
    }


def _configure_utf8_stdio() -> None:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass


def _fmt_bytes(num: Any) -> str:
    try:
        n = float(num or 0)
    except (TypeError, ValueError):
        return "0 B"
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if abs(n) < 1024.0 or unit == "TB":
            return f"{n:.2f} {unit}" if unit != "B" else f"{int(n)} B"
        n /= 1024.0
    return f"{n:.2f} TB"


def _fmt_int(val: Any) -> str:
    try:
        return f"{int(val):,}"
    except (TypeError, ValueError):
        return "-"


def _fmt_delta(delta: Any) -> str:
    try:
        d = int(delta)
    except (TypeError, ValueError):
        return "-"
    if d > 0:
        return f"+{d:,}"
    if d < 0:
        return f"{d:,}"
    return "0"


class ApiHttpError(RuntimeError):
    def __init__(
        self,
        message: str,
        *,
        status_code: int,
        error_code: Optional[str] = None,
        payload: Optional[Dict[str, Any]] = None,
        url: str = "",
    ) -> None:
        super().__init__(message)
        self.status_code = status_code
        self.error_code = error_code
        self.payload = payload
        self.url = url


class ApiClient:
    def __init__(self, base_url: str, token: str = "", timeout: float = 60.0) -> None:
        self.base_url = base_url.rstrip("/")
        self.token = token.strip()
        self.timeout = timeout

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
            "User-Agent": "mvault-cli/0.1.0",
        }
        if self.token:
            headers["X-Vault-Token"] = self.token
            headers["Authorization"] = f"Bearer {self.token}"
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
            err_raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            detail = err_raw
            err_code = None
            parsed_dict: Optional[Dict[str, Any]] = None
            try:
                parsed = json.loads(err_raw)
                if isinstance(parsed, dict):
                    parsed_dict = parsed
                    err_code = parsed.get("errorCode") or parsed.get("code")
                    detail = parsed.get("error") or parsed.get("message") or err_raw
            except Exception:
                pass
            prefix = f"HTTP {exc.code} [{err_code}]" if err_code else f"HTTP {exc.code}"
            raise ApiHttpError(
                f"{prefix} {method.upper()} {url}: {detail or exc.reason}",
                status_code=exc.code,
                error_code=str(err_code) if err_code else None,
                payload=parsed_dict,
                url=url,
            ) from exc
        except urllib.error.URLError as exc:
            raise RuntimeError(
                f"无法连接到 Model Vault 服务 ({self.base_url}): {exc.reason}"
            ) from exc

    def request(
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

    def request_bytes_with_headers(self, method: str, path_or_url: str) -> Tuple[bytes, str, Dict[str, str]]:
        url = (
            path_or_url
            if path_or_url.startswith(("http://", "https://"))
            else f"{self.base_url}{path_or_url}"
        )
        headers = {"Accept": "*/*", "User-Agent": "mvault-cli/0.1.0"}
        if self.token:
            headers["X-Vault-Token"] = self.token
            headers["Authorization"] = f"Bearer {self.token}"
        req = urllib.request.Request(url, headers=headers, method=method.upper())
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read()
                ctype = (resp.headers.get("Content-Type") or "application/octet-stream").split(";", 1)[0].strip().lower()
                resp_headers = {k.lower(): v for k, v in resp.headers.items()}
                return raw, ctype, resp_headers
        except urllib.error.HTTPError as exc:
            err_raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            err_code = None
            parsed_dict: Optional[Dict[str, Any]] = None
            detail = err_raw
            try:
                parsed = json.loads(err_raw)
                if isinstance(parsed, dict):
                    parsed_dict = parsed
                    err_code = parsed.get("errorCode") or parsed.get("code")
                    detail = parsed.get("error") or parsed.get("message") or err_raw
            except Exception:
                pass
            prefix = f"HTTP {exc.code} [{err_code}]" if err_code else f"HTTP {exc.code}"
            raise ApiHttpError(
                f"{prefix} {method.upper()} {url}: {detail or exc.reason}",
                status_code=exc.code,
                error_code=str(err_code) if err_code else None,
                payload=parsed_dict,
                url=url,
            ) from exc
        except urllib.error.URLError as exc:
            raise RuntimeError(f"无法连接到 Model Vault 服务 ({self.base_url}): {exc.reason}") from exc

    def request_bytes(self, method: str, path_or_url: str) -> Tuple[bytes, str]:
        raw, ctype, _ = self.request_bytes_with_headers(method, path_or_url)
        return raw, ctype

    def download_to_file(
        self,
        path_or_url: str,
        output_path: str,
        expected_bytes: Optional[int] = None,
        expected_blake3: Optional[str] = None,
        default_filename: Optional[str] = None,
    ) -> Dict[str, Any]:
        url = (
            path_or_url
            if path_or_url.startswith(("http://", "https://"))
            else f"{self.base_url}{path_or_url}"
        )
        headers = {"Accept": "*/*", "User-Agent": "mvault-cli/0.1.0"}
        if self.token:
            headers["X-Vault-Token"] = self.token
            headers["Authorization"] = f"Bearer {self.token}"

        out_p = Path(output_path)
        if out_p.is_dir() or output_path.endswith(("/", "\\")):
            fname = os.path.basename(default_filename or "download.zip") or "download.zip"
            out_p = out_p / fname
        out_p.parent.mkdir(parents=True, exist_ok=True)
        tmp_p = out_p.with_name(f".{out_p.name}.mvpart.{os.getpid()}")

        req = urllib.request.Request(url, headers=headers, method="GET")
        sha256 = hashlib.sha256()
        written = 0
        resp_etag: Optional[str] = None
        resp_len: Optional[int] = None

        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw_etag = resp.headers.get("ETag")
                if raw_etag:
                    resp_etag = raw_etag.strip().strip('"').removeprefix("W/").strip('"')
                cl = resp.headers.get("Content-Length")
                if cl and cl.isdigit():
                    resp_len = int(cl)
                with open(tmp_p, "wb") as dst:
                    while True:
                        chunk = resp.read(65536)
                        if not chunk:
                            break
                        dst.write(chunk)
                        sha256.update(chunk)
                        written += len(chunk)

            if resp_len is not None and written != resp_len:
                raise RuntimeError(f"下载不完整: 实收 {written} B，预期 Content-Length {resp_len} B")
            if expected_bytes is not None and written != int(expected_bytes):
                raise RuntimeError(f"下载字节数不一致: 实收 {written} B，预期 {expected_bytes} B")

            computed_b3: Optional[str] = None
            hash_method = "sha256_and_length"
            try:
                worker_root = Path(r"f:\blender\model-manager\python")
                if worker_root.is_dir() and str(worker_root) not in sys.path:
                    sys.path.insert(0, str(worker_root))
                from model_vault_worker.blake3_verify import blake3_hex_file

                computed_b3, hash_method = blake3_hex_file(tmp_p)
            except Exception:
                pass

            target_b3 = (expected_blake3 or "").strip().lower() or None
            hash_verified = False
            if target_b3:
                if computed_b3 is not None:
                    if computed_b3.lower() != target_b3:
                        raise RuntimeError(
                            f"下载文件 BLAKE3 校验失败: 预期 {target_b3}，实测 {computed_b3}"
                        )
                    hash_verified = True
                elif resp_etag and resp_etag.lower() == target_b3:
                    hash_method = "etag_and_length"
                    hash_verified = True

            os.replace(tmp_p, out_p)
            return {
                "outputPath": str(out_p.resolve()),
                "bytesWritten": written,
                "expectedBytes": expected_bytes if expected_bytes is not None else resp_len,
                "blake3Hash": target_b3 or computed_b3,
                "computedBlake3": computed_b3,
                "sha256": sha256.hexdigest(),
                "etag": resp_etag,
                "hashVerified": hash_verified,
                "hashMethod": hash_method,
            }
        except urllib.error.HTTPError as exc:
            err_raw = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            raise RuntimeError(f"HTTP {exc.code} GET {url}: {err_raw or exc.reason}") from exc
        except urllib.error.URLError as exc:
            raise RuntimeError(f"下载连接失败 ({url}): {exc.reason}") from exc
        finally:
            if tmp_p.exists():
                try:
                    tmp_p.unlink()
                except OSError:
                    pass


def _resolve_base_url(args: argparse.Namespace) -> str:
    if getattr(args, "url", None):
        return str(args.url).rstrip("/")
    if getattr(args, "local", False):
        return DEFAULT_LOCAL_URL
    env_url = os.environ.get("MODEL_VAULT_API_URL", "").strip()
    return env_url.rstrip("/") if env_url else DEFAULT_NAS_URL


def _resolve_token(args: argparse.Namespace) -> str:
    tok = getattr(args, "token", None)
    if tok is not None:
        return str(tok).strip()
    return os.environ.get("MODEL_VAULT_API_TOKEN", "").strip()


def _print_json(obj: Any) -> None:
    print(json.dumps(obj, ensure_ascii=False, indent=2))


def _filter_library(
    data: Dict[str, Any], character: Optional[str], search: Optional[str]
) -> Dict[str, Any]:
    if not character and not search:
        return data
    ch_q = (character or "").strip().lower()
    sq = (search or "").strip().lower()
    out_chars = []
    for ch in data.get("characters") or []:
        ch_name = str(ch.get("name", ""))
        if ch_q and ch_q not in ch_name.lower():
            continue
        if not sq or sq in ch_name.lower():
            out_chars.append(ch)
            continue
        matched_skins = []
        for skin in ch.get("skins") or []:
            skin_name = str(skin.get("name", ""))
            if sq in skin_name.lower():
                matched_skins.append(skin)
                continue
            m_vars = [
                v
                for v in (skin.get("variants") or [])
                if sq in str(v.get("name", "")).lower()
                or sq in str(v.get("workDir", "")).lower()
                or sq in str(v.get("id", "")).lower()
            ]
            if m_vars:
                sc = dict(skin)
                sc["variants"] = m_vars
                matched_skins.append(sc)
        if matched_skins:
            cc = dict(ch)
            cc["skins"] = matched_skins
            out_chars.append(cc)
    res = dict(data)
    res["characters"] = out_chars
    return res


def _cmd_health(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("GET", "/api/health")
    if args.json:
        _print_json(data)
        return 0
    ok_mark = "OK" if data.get("ok") else "ERR"
    print(f"[{ok_mark}] Model Vault @ {client.base_url}")
    print(
        f"  版本: {data.get('version', '-')} | 模式: {data.get('mode', '-')} | "
        f"平台: {data.get('platform', '-')}/{data.get('arch', '-')}"
    )
    print(
        f"  认证: {'开启' if data.get('authRequired') else '关闭'} | "
        f"桌面启动: {'支持' if data.get('canLaunchDesktopApps') else '仅网页/远程'}"
    )
    local_root = _resolve_local_models_root(args)
    ws = data.get("workspaceRoot", "-")
    ws_local = nas_to_local_path(ws, local_root)
    ws_suffix = f"  (Windows SMB: {ws_local})" if ws_local else ""
    print(f"  仓库路径: {data.get('vaultRoot', '-')}")
    print(f"  工作区:   {ws}{ws_suffix}")
    return 0


def _cmd_library(client: ApiClient, args: argparse.Namespace) -> int:
    raw = client.request("GET", "/api/library")
    data = _filter_library(raw, args.character, args.search) if isinstance(raw, dict) else raw
    if args.json:
        _print_json(data)
        return 0

    stats = (data or {}).get("stats") or {}
    ratio = float(stats.get("dedupRatio") or 0.0) * 100.0
    print(
        f"# 模型库总览 @ {client.base_url}\n"
        f"角色: {stats.get('totalCharacters', len(data.get('characters') or []))} | "
        f"变体: {stats.get('totalVariants', 0)} | "
        f"版本: {stats.get('totalVersions', 0)} | "
        f"CAS块: {stats.get('totalBlobs', 0)} | "
        f"逻辑 {_fmt_bytes(stats.get('totalLogicalBytes'))} -> 实占 {_fmt_bytes(stats.get('totalStoredBytes'))} "
        f"(去重节省 {ratio:.1f}%)"
    )

    chars = (data or {}).get("characters") or []
    if not chars:
        print("\n(当前库中无匹配的模型变体)")
        return 0

    shown = 0
    limit = args.limit
    truncated = 0
    for ch in chars:
        skins = ch.get("skins") or []
        v_total = sum(len(s.get("variants") or []) for s in skins)
        print(f"\n## {ch.get('name', '未命名角色')} ({len(skins)} 皮肤 / {v_total} 变体)")
        for skin in skins:
            variants = skin.get("variants") or []
            print(f"  - [{skin.get('name', '默认')}] ({len(variants)})")
            for v in variants:
                if limit > 0 and shown >= limit:
                    truncated += 1
                    continue
                shown += 1
                vid = v.get("id", "-")
                vname = v.get("name", "-")
                ver = v.get("currentVersionLabel") or f"{v.get('versionCount', 0)}版"
                rel = " ★正式版" if v.get("isRelease") else ""
                fc = v.get("fileCounts") or {}
                badges = []
                for k, lbl in (("blend", "BL"), ("pmx", "PMX"), ("texture", "TEX"), ("md", "MD"), ("vmd", "VMD")):
                    cnt = int(fc.get(k) or 0)
                    if cnt > 0:
                        badges.append(f"{lbl}:{cnt}")
                pmx = v.get("pmxStats") or {}
                pmx_str = ""
                if isinstance(pmx, dict) and pmx.get("vertexCount"):
                    pmx_str = (
                        f" | {pmx['vertexCount']/1000:.1f}k顶/{pmx.get('boneCount',0)}骨/{pmx.get('rigidBodyCount',0)}刚体"
                    )
                badge_str = f" [{' '.join(badges)}]" if badges else ""
                local_dir = nas_to_local_path(v.get("workDir"), _resolve_local_models_root(args))
                dir_str = f" -> {local_dir}" if local_dir else ""
                print(f"    * `{vid}` {vname} ({ver}{rel}){badge_str}{pmx_str}{dir_str}")

    if truncated > 0:
        print(f"\n... 另有 {truncated} 个变体已折叠（用 `--character`/`--search` 筛选或 `--limit 0` 全部显示）")
    return 0


def _cmd_scan(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {}
    if args.workspace_root:
        body["workspaceRoot"] = args.workspace_root
    data = client.request("POST", "/api/scan", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"扫描完成 ({data.get('durationMs', 0)} ms): "
        f"{data.get('charactersFound', 0)} 角色 / {data.get('skinsFound', 0)} 皮肤 / "
        f"{data.get('variantsFound', 0)} 变体 (新增 {data.get('newVariants', 0)}, 更新 {data.get('updatedVariants', 0)}), "
        f"索引 {data.get('filesIndexed', 0)} 文件, SavePoints {data.get('savePointsDetected', 0)}"
    )
    for w in (data.get("warnings") or [])[:10]:
        print(f"  [WARN] {w}")
    return 0


def _cmd_detail(client: ApiClient, args: argparse.Namespace) -> int:
    vid = urllib.parse.quote(args.variant_id, safe="")
    data = client.request("GET", f"/api/variants/{vid}")
    if args.json:
        _print_json(data)
        return 0

    v = data.get("variant") or {}
    local_root = _resolve_local_models_root(args)
    work_dir = v.get("workDir", "-")
    local_dir = nas_to_local_path(work_dir, local_root)
    print(f"# 变体详情: {v.get('name', '-')} (`{v.get('id', args.variant_id)}`)")
    print(f"  目录: {work_dir}")
    if local_dir:
        print(f"  Windows SMB 路径: {local_dir}")
    if v.get("thumbnailPath"):
        print(f"  缩略图: {v['thumbnailPath']}")
    pmx = v.get("pmxStats") or {}
    if isinstance(pmx, dict) and pmx.get("vertexCount"):
        print(
            f"  PMX 指标: {_fmt_int(pmx.get('vertexCount'))} 顶点 | "
            f"{_fmt_int(pmx.get('materialCount'))} 材质 | "
            f"{_fmt_int(pmx.get('boneCount'))} 骨骼 | "
            f"{_fmt_int(pmx.get('morphCount'))} 表情 | "
            f"{_fmt_int(pmx.get('rigidBodyCount'))} 刚体 | "
            f"{_fmt_int(pmx.get('jointCount'))} Joint | "
            f"{_fmt_int(pmx.get('textureCount'))} 贴图"
        )

    versions = data.get("versions") or []
    print(f"\n## 版本历史 ({len(versions)})")
    if not versions:
        print("  (尚无快照版本)")
    else:
        print("| 版本 ID | 标签 | 分支 | 状态 | 文件数 | 实占/逻辑 | 备注 | 时间 |")
        print("| --- | --- | --- | --- | ---: | --- | --- | --- |")
        for ver in versions:
            tags = []
            if ver.get("id") == v.get("activeVersionId"):
                tags.append("当前")
            if ver.get("isRelease"):
                tags.append("正式版")
            if ver.get("sourceType") == "savepoints":
                tags.append("SP")
            st = "/".join(tags) or "-"
            msg = str(ver.get("message") or "").replace("|", "\\|").replace("\n", " ")[:40]
            print(
                f"| `{ver.get('id', '-')}` | {ver.get('versionLabel', '-')} | {ver.get('branchName', 'main')} | "
                f"{st} | {ver.get('fileCount', 0)} | "
                f"{_fmt_bytes(ver.get('totalStoredSize'))}/{_fmt_bytes(ver.get('totalRawSize'))} | "
                f"{msg} | {str(ver.get('createdAt', '-'))[:19]} |"
            )

    files = data.get("currentFiles") or data.get("workingFiles") or []
    role_counts: Dict[str, int] = {}
    for f in files:
        r = str(f.get("role", "other"))
        role_counts[r] = role_counts.get(r, 0) + 1
    if role_counts:
        summary = ", ".join(f"{k}:{cnt}" for k, cnt in sorted(role_counts.items()))
        print(f"\n## 关联文件 ({len(files)}): {summary}")
        if args.files:
            for f in files[:60]:
                h = str(f.get("blake3Hash") or "")[:10]
                h_str = f" #{h}" if h else ""
                f_local = nas_to_local_path(f.get("absSourcePath"), local_root)
                loc_str = f" -> {f_local}" if f_local else ""
                print(f"  - [{f.get('role','other')}] {f.get('relPath','-')} ({_fmt_bytes(f.get('rawSize'))}{h_str}){loc_str}")
            if len(files) > 60:
                print(f"  ... 另有 {len(files) - 60} 个文件未展开")

    sp = data.get("savePoints") or []
    if sp:
        print(f"\n## SavePoints 历史 ({len(sp)} 条可导入)")
    return 0


def _cmd_snapshot(client: ApiClient, args: argparse.Namespace) -> int:
    vid = urllib.parse.quote(args.variant_id, safe="")
    body: Dict[str, Any] = {
        "message": args.message or "",
        "branchName": args.branch,
        "isRelease": bool(args.release),
    }
    if args.label:
        body["versionLabel"] = args.label
    if getattr(args, "mark_shadow_synced", False):
        body["markShadowSynced"] = True
    if getattr(args, "synced_source_commit_id", None):
        body["syncedSourceCommitId"] = str(args.synced_source_commit_id).strip()
    if getattr(args, "generate_glb_preview", False):
        body["generateGlbPreview"] = True

    created = client.request("POST", f"/api/variants/{vid}/versions", payload=body)
    ver_obj = created.get("version") if isinstance(created, dict) and "version" in created else created
    ver_id = ver_obj.get("id") if isinstance(ver_obj, dict) else None

    push_res = None
    if args.push_nas and ver_id:
        push_body: Dict[str, Any] = {"versionId": ver_id}
        nas_url = args.nas_url or (DEFAULT_NAS_URL if args.local else None)
        if nas_url:
            push_body["remoteUrl"] = nas_url
        if client.token:
            push_body["apiToken"] = client.token
        push_res = client.request("POST", "/api/sync/push", payload=push_body)

    if args.json:
        _print_json({"version": ver_obj, "push": push_res} if push_res is not None else ver_obj)
        return 0

    rel_str = " [正式版]" if ver_obj.get("isRelease") else ""
    print(
        f"快照创建成功: `{ver_id}` ({ver_obj.get('versionLabel', '-')}, 分支 {ver_obj.get('branchName', 'main')}{rel_str})\n"
        f"  文件数: {ver_obj.get('fileCount', 0)} | 逻辑 {_fmt_bytes(ver_obj.get('totalRawSize'))} | "
        f"实占 {_fmt_bytes(ver_obj.get('totalStoredSize'))}\n"
        f"  备注: {ver_obj.get('message', '')}"
    )
    if push_res:
        print(
            f"已推送到 NAS: 上传 {push_res.get('uploadedBlobs', 0)} 块 ({_fmt_bytes(push_res.get('uploadedBytes'))}), "
            f"去重跳过 {push_res.get('skippedBlobs', 0)} 块 (节省 {_fmt_bytes(push_res.get('savedBytes'))})"
        )
    return 0


def _cmd_compare(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request(
        "POST",
        "/api/versions/compare",
        payload={"fromVersionId": args.from_id, "toVersionId": args.to_id},
    )
    if args.json:
        _print_json(data)
        return 0

    from_v = data.get("fromVersion") or {}
    to_v = data.get("toVersion") or {}
    a_lbl = from_v.get("versionLabel") or args.from_id
    b_lbl = to_v.get("versionLabel") or args.to_id
    print(f"# 版本对比: {a_lbl} (`{args.from_id}`) → {b_lbl} (`{args.to_id}`)\n")

    pmx = data.get("pmxDiff")
    if isinstance(pmx, dict):
        print("## PMX 结构差异")
        print(f"| 项目 | {a_lbl} | {b_lbl} | 变化 |")
        print("| --- | ---: | ---: | --- |")
        for key, title in (
            ("vertices", "顶点"),
            ("materials", "材质"),
            ("bones", "骨骼"),
            ("rigidBodies", "刚体"),
            ("joints", "Joint"),
        ):
            m = pmx.get(key) or {}
            print(
                f"| {title} | {_fmt_int(m.get('before'))} | {_fmt_int(m.get('after'))} | "
                f"{_fmt_delta(m.get('delta'))} |"
            )

        mw = int(pmx.get("modifiedWeightVertices") or 0)
        w_change = f"{mw:,} 个顶点修改" if mw > 0 else "无变化"
        print(f"| 权重 | - | - | {w_change} |")

        tex_m = pmx.get("textures") or {}
        t_add = len(pmx.get("addedTextures") or [])
        t_rem = len(pmx.get("removedTextures") or [])
        t_mod = len(pmx.get("modifiedTextures") or [])
        t_parts = []
        if t_add:
            t_parts.append(f"+{t_add} 新增")
        if t_rem:
            t_parts.append(f"-{t_rem} 移除")
        if t_mod:
            t_parts.append(f"{t_mod} 张修改")
        t_change = " / ".join(t_parts) if t_parts else _fmt_delta(tex_m.get("delta", 0))
        print(
            f"| 贴图 | {_fmt_int(tex_m.get('before'))} | {_fmt_int(tex_m.get('after'))} | {t_change} |"
        )

        morph_m = pmx.get("morphs")
        if isinstance(morph_m, dict):
            print(
                f"| 表情 (Morph) | {_fmt_int(morph_m.get('before'))} | {_fmt_int(morph_m.get('after'))} | "
                f"{_fmt_delta(morph_m.get('delta'))} |"
            )

        # Compact highlights
        for label, field in (
            ("新增骨骼", "addedBones"),
            ("移除骨骼", "removedBones"),
            ("新增刚体", "addedRigidBodies"),
            ("移除刚体", "removedRigidBodies"),
            ("修改贴图", "modifiedTextures"),
        ):
            items = pmx.get(field) or []
            if items:
                preview = ", ".join(str(x) for x in items[:10])
                more = f" 等共 {len(items)} 项" if len(items) > 10 else ""
                print(f"- **{label} ({len(items)})**: {preview}{more}")

        rb_params = pmx.get("modifiedRigidBodyParams") or []
        if rb_params:
            print(f"- **刚体物理参数变更 ({len(rb_params)} 个刚体)**:")
            for entry in rb_params[:12]:
                name = entry.get("name", "-")
                changes = entry.get("changes") or []
                desc = []
                for c in changes:
                    if isinstance(c, dict):
                        desc.append(f"{c.get('field')}: {c.get('before')}→{c.get('after')}")
                    else:
                        desc.append(str(c))
                print(f"  * {name}: {'; '.join(desc)}")
            if len(rb_params) > 12:
                print(f"  * ... 另有 {len(rb_params) - 12} 个刚体参数变更")
    else:
        print("(所选版本不含可对比的 PMX 文件)")

    fsum = data.get("summary") or {}
    fdiffs = data.get("fileDiffs") or []
    print(
        f"\n## 文件与贴图变更 (BLAKE3)\n"
        f"新增: {fsum.get('added', 0)} | 修改: {fsum.get('modified', 0)} | "
        f"移除: {fsum.get('removed', 0)} | 未变: {fsum.get('unchanged', 0)}"
    )
    changed = [f for f in fdiffs if f.get("status") != "unchanged"]
    for f in changed[:20]:
        print(
            f"  - [{f.get('status')}] ({f.get('role')}) {f.get('relPath')} "
            f"({_fmt_bytes(f.get('beforeSize'))} → {_fmt_bytes(f.get('afterSize'))})"
        )
    if len(changed) > 20:
        print(f"  ... 另有 {len(changed) - 20} 个文件变更未展开")
    return 0


def _cmd_push(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {"versionId": args.version_id}
    nas_url = args.nas_url or (DEFAULT_NAS_URL if args.local else None)
    if nas_url:
        body["remoteUrl"] = nas_url
    if args.nas_token:
        body["apiToken"] = args.nas_token
    data = client.request("POST", "/api/sync/push", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"推送完成: 版本 `{data.get('versionId', args.version_id)}` "
        f"(总文件 {data.get('totalFiles', 0)} | 上传 {data.get('uploadedBlobs', 0)} 块 / "
        f"{_fmt_bytes(data.get('uploadedBytes'))} | 去重跳过 {data.get('skippedBlobs', 0)} 块 / "
        f"节省 {_fmt_bytes(data.get('savedBytes'))})"
    )
    return 0


def _cmd_pull(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "remoteVersionId": args.version_id,
        "createSafetyBackup": not args.no_safety_backup,
    }
    nas_url = args.nas_url or (DEFAULT_NAS_URL if args.local else None)
    if nas_url:
        body["remoteUrl"] = nas_url
    if args.nas_token:
        body["apiToken"] = args.nas_token
    if args.target_dir:
        body["targetDir"] = args.target_dir

    data = client.request("POST", "/api/sync/pull", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"拉取完成: 版本 `{data.get('versionId', args.version_id)}` (变体 `{data.get('variantId', '-')}`)\n"
        f"  下载块: {data.get('downloadedBlobs', 0)} | 本地已有跳过: {data.get('skippedBlobs', 0)} | "
        f"恢复文件: {data.get('restoredFiles', 0)}"
    )
    if data.get("targetDir"):
        print(f"  恢复目录: {data['targetDir']}")
    if data.get("safetyBackupVersionId"):
        print(f"  自动安全备份版本: `{data['safetyBackupVersionId']}`")
    return 0


def _cmd_export(client: ApiClient, args: argparse.Namespace) -> int:
    vid = urllib.parse.quote(args.version_id, safe="")
    body: Dict[str, Any] = {
        "includeReadme": not args.no_readme,
        "asZip": bool(args.zip),
        "includeBlend": bool(args.include_blend),
    }
    if args.out:
        body["outputDir"] = args.out
    data = client.request("POST", f"/api/versions/{vid}/export", payload=body)
    if args.json:
        _print_json(data)
        return 0
    kind = "ZIP 压缩包" if data.get("isZip") else "文件夹"
    print(
        f"发布包导出完成 ({kind}): {data.get('outputPath', '-')}\n"
        f"  包含文件: {data.get('fileCount', 0)} | 总大小: {_fmt_bytes(data.get('totalBytes'))}"
    )
    return 0


def _cmd_thumbs(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "mode": args.mode,
        "force": bool(args.force),
    }
    if args.variant:
        body["variantId"] = args.variant
    data = client.request("POST", "/api/thumbnails/generate", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"缩略图处理完成: 新生成 {data.get('generated', 0)} | 跳过 {data.get('skipped', 0)} | "
        f"失败 {data.get('failed', 0)}"
    )
    return 0


def _cmd_verify(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("POST", "/api/vault/verify", payload={})
    if args.json:
        _print_json(data)
        return 0
    ok_mark = "PASS" if data.get("ok") else "FAIL"
    print(
        f"[{ok_mark}] 仓库完整性校验 @ {client.base_url}\n"
        f"  已检块: {data.get('checkedBlobs', 0)} | 损坏: {len(data.get('corruptedBlobs') or [])} | "
        f"缺失: {len(data.get('missingBlobs') or [])} | 未引用: {data.get('unreferencedBlobs', 0)}"
    )
    return 0 if data.get("ok") else 1


def _compare_commit_verify_reports(
    remote: Dict[str, Any], local: Dict[str, Any]
) -> Dict[str, Any]:
    remote_files = {
        str(f.get("relPath", "")).replace("\\", "/"): f
        for f in (remote.get("files") or [])
        if isinstance(f, dict)
    }
    local_files = {
        str(f.get("relPath", "")).replace("\\", "/"): f
        for f in (local.get("files") or [])
        if isinstance(f, dict)
    }

    missing_on_remote = sorted(p for p in local_files if p not in remote_files)
    extra_on_remote = sorted(p for p in remote_files if p not in local_files)
    hash_mismatches: List[Dict[str, Any]] = []
    size_mismatches: List[Dict[str, Any]] = []

    for path in sorted(set(local_files) & set(remote_files)):
        lf = local_files[path]
        rf = remote_files[path]
        l_size = int(lf.get("rawSize") or 0)
        r_size = int(rf.get("rawSize") or 0)
        if l_size != r_size:
            size_mismatches.append({"relPath": path, "localSize": l_size, "remoteSize": r_size})
        l_hash = (lf.get("actualBlake3") or "").strip().lower()
        r_hash = (rf.get("actualBlake3") or "").strip().lower()
        if l_hash != r_hash or not l_hash or not r_hash:
            hash_mismatches.append(
                {
                    "relPath": path,
                    "localActualBlake3": l_hash or None,
                    "remoteActualBlake3": r_hash or None,
                }
            )

    local_digest = local.get("manifestDigest")
    remote_digest = remote.get("manifestDigest")
    digest_matched = bool(local_digest and remote_digest and local_digest == remote_digest)
    matched = (
        bool(remote.get("ok"))
        and bool(local.get("ok"))
        and bool(remote.get("hashVerified"))
        and bool(local.get("hashVerified"))
        and digest_matched
        and not missing_on_remote
        and not extra_on_remote
        and not hash_mismatches
        and not size_mismatches
    )
    return {
        "matched": matched,
        "digestMatched": digest_matched,
        "localManifestDigest": local_digest,
        "remoteManifestDigest": remote_digest,
        "localFileCount": len(local_files),
        "remoteFileCount": len(remote_files),
        "missingOnRemote": missing_on_remote,
        "extraOnRemote": extra_on_remote,
        "sizeMismatches": size_mismatches,
        "hashMismatches": hash_mismatches,
    }


def _cmd_verify_commit(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    body: Dict[str, Any] = {"mode": args.mode}
    if args.concurrency is not None:
        body["concurrency"] = int(args.concurrency)
    if args.only_paths:
        body["onlyPaths"] = list(args.only_paths)

    remote = client.request("POST", f"/api/v2/commits/{cid}/verify", payload=body)

    comparison: Optional[Dict[str, Any]] = None
    local_report: Optional[Dict[str, Any]] = None
    if args.compare_local:
        local_client = ApiClient(
            base_url=(args.local_url or DEFAULT_LOCAL_URL).rstrip("/"),
            token=(args.local_token or "").strip(),
            timeout=client.timeout,
        )
        local_cid = urllib.parse.quote(args.compare_local.strip(), safe="")
        local_report = local_client.request(
            "POST", f"/api/v2/commits/{local_cid}/verify", payload=body
        )
        comparison = _compare_commit_verify_reports(remote, local_report)

    passed = bool(remote.get("ok")) and (comparison["matched"] if comparison is not None else True)

    if args.json:
        if comparison is not None:
            _print_json(
                {
                    "ok": passed,
                    "remote": remote,
                    "local": local_report,
                    "comparison": comparison,
                }
            )
        else:
            _print_json(remote)
        return 0 if passed else 1

    ok_mark = "PASS" if passed else "FAIL"
    print(
        f"[{ok_mark}] 提交服务端校验 @ {client.base_url} | `{remote.get('commitId', args.commit_id)}` "
        f"({remote.get('versionLabel', '-')}, branch={remote.get('branchName', '-')}, mode={remote.get('mode', args.mode)})\n"
        f"  hashVerified: {remote.get('hashVerified')} | 文件: {remote.get('verifiedFiles', 0)}/{remote.get('totalFiles', 0)} "
        f"(缺失 {remote.get('missingFiles', 0)} / 损坏 {remote.get('corruptedFiles', 0)})\n"
        f"  实读唯一对象: {remote.get('uniqueObjectsChecked', 0)} (跳过重复读 {remote.get('deduplicatedReadsSkipped', 0)}) | "
        f"校验量: {_fmt_bytes(remote.get('totalBytesVerified'))} | 并发: {remote.get('concurrency', 1)} | "
        f"耗时: {remote.get('elapsedMs', 0)} ms\n"
        f"  manifestDigest: {remote.get('manifestDigest') or '-'}"
    )
    for f in remote.get("files") or []:
        if isinstance(f, dict) and f.get("status") != "ok":
            print(f"  [{str(f.get('status', 'ERR')).upper()}] {f.get('relPath')} — {f.get('error') or '-'}")

    if comparison is not None:
        cmp_mark = "MATCH" if comparison["matched"] else "MISMATCH"
        print(
            f"\n## 本机 vs 远端哈希核对 [{cmp_mark}]\n"
            f"  manifestDigest 一致: {comparison['digestMatched']} | "
            f"文件数: local={comparison['localFileCount']} vs remote={comparison['remoteFileCount']}\n"
            f"  远端缺失路径: {len(comparison['missingOnRemote'])} | "
            f"远端多余路径: {len(comparison['extraOnRemote'])} | "
            f"大小不符: {len(comparison['sizeMismatches'])} | 哈希不符: {len(comparison['hashMismatches'])}"
        )
        for p in comparison["missingOnRemote"][:10]:
            print(f"  [MISSING_REMOTE] {p}")
        for m in comparison["hashMismatches"][:10]:
            print(
                f"  [HASH_MISMATCH] {m['relPath']} "
                f"(local={m['localActualBlake3']} vs remote={m['remoteActualBlake3']})"
            )
    return 0 if passed else 1


VALID_REF_TYPES = ("turnaround", "concept", "outfit", "hair", "face", "prop", "other")
REF_TYPE_LABELS = {
    "turnaround": "三视图",
    "concept": "角色设定",
    "outfit": "服装细节",
    "hair": "发型参考",
    "face": "五官表情",
    "prop": "道具配饰",
    "other": "其他",
}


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
    expected = "PNG/JPEG/WebP/BMP" if allow_bmp else "PNG/JPEG/WebP"
    raise RuntimeError(f"不支持的图片格式（仅支持 {expected}）: {image_path}")


def _read_local_image(image_path: str, *, allow_bmp: bool = False) -> tuple[bytes, str, str]:
    if not os.path.isfile(image_path):
        raise RuntimeError(f"图片文件不存在: {image_path}")
    with open(image_path, "rb") as f:
        raw = f.read()
    if not raw:
        raise RuntimeError(f"图片文件为空: {image_path}")
    ctype = _detect_image_content_type(image_path, raw, allow_bmp=allow_bmp)
    return raw, ctype, os.path.basename(image_path)


def _cmd_organize(client: ApiClient, args: argparse.Namespace) -> int:
    vid = urllib.parse.quote(args.variant_id, safe="")
    body: Dict[str, Any] = {}
    if args.name is not None:
        body["name"] = args.name
    if args.character is not None:
        body["characterName"] = args.character
    if args.skin is not None:
        body["skinName"] = args.skin
    if args.work_dir is not None:
        body["workDir"] = args.work_dir
    if args.tags is not None:
        body["tags"] = [t.strip() for t in args.tags.split(",") if t.strip()]
    if not body:
        raise RuntimeError("请至少指定一个更新项（--name / --character / --skin / --work-dir / --tags）")
    data = client.request("PATCH", f"/api/variants/{vid}", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"变体整理完成: `{data.get('id', args.variant_id)}` -> "
        f"{data.get('characterName', '-')} / {data.get('skinName', '-')} / {data.get('name', '-')}"
    )
    if data.get("tags"):
        print(f"  标签: {', '.join(str(t) for t in data['tags'])}")
    return 0


def _cmd_set_thumb(client: ApiClient, args: argparse.Namespace) -> int:
    img_path = args.image_path
    if not os.path.isfile(img_path):
        raise RuntimeError(f"图片文件不存在: {img_path}")
    with open(img_path, "rb") as f:
        raw = f.read()
    if not raw:
        raise RuntimeError(f"图片文件为空: {img_path}")
    ctype = _detect_image_content_type(img_path, raw)
    vid = urllib.parse.quote(args.variant_id, safe="")
    data = client.request_raw("PUT", f"/api/variants/{vid}/thumbnail", data=raw, content_type=ctype)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"封面更新成功: `{data.get('variantId', args.variant_id)}` -> "
        f"{data.get('thumbnailPath', '-')} ({_fmt_bytes(data.get('sizeBytes', len(raw)))})"
    )
    return 0


def _cmd_prune_empty(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("POST", "/api/variants/prune-empty", payload={})
    if args.json:
        _print_json(data)
        return 0
    print(
        f"空变体清理完成: 删除 {data.get('prunedVariants', 0)} 个空变体 / "
        f"{data.get('prunedSkins', 0)} 个空皮肤 / {data.get('prunedCharacters', 0)} 个空角色"
    )
    return 0


def _cmd_graph(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id, safe="")
    data = client.request("GET", f"/api/v2/assets/{aid}/graph")
    if args.json:
        _print_json(data)
        return 0

    asset = data.get("asset") or {}
    refs = data.get("refs") or []
    commits = data.get("commits") or []
    print(f"# 资产分支图: {asset.get('name', args.asset_id)} (`{asset.get('id', args.asset_id)}`)")
    if refs:
        print("\n## 分支与标签 (Refs)")
        for r in refs:
            kind = "分支" if r.get("kind") == "branch" else "标签"
            prot = " [受保护]" if r.get("isProtected") else ""
            print(f"  - [{kind}] `{r.get('name', '-')}` -> `{r.get('targetVersionId', '-')}`{prot}")
    else:
        print("\n## 分支与标签: (无)")

    print(f"\n## 提交 DAG ({len(commits)})")
    if not commits:
        print("  (尚无提交)")
        return 0
    print("| Commit ID | 标签 | 父节点 | Refs | 文件 | 大小 | 可用性 | 备注 |")
    print("| --- | --- | --- | --- | ---: | ---: | --- | --- |")
    for c in commits[:50]:
        cid = c.get("id") or c.get("versionId") or "-"
        lbl = c.get("versionLabel") or "-"
        parents = c.get("parents") or ([c["parentVersionId"]] if c.get("parentVersionId") else [])
        p_str = ", ".join(str(p)[:8] for p in parents) or "(root)"
        pin_parts: List[str] = []
        for b in c.get("branchPins") or []:
            pin_parts.append(f"branch:{b}")
        for t in c.get("tagPins") or []:
            pin_parts.append(f"tag:{t}")
        for r in c.get("refs") or []:
            pin_parts.append(
                f"{r.get('kind', '')}:{r.get('name', '')}" if isinstance(r, dict) else str(r)
            )
        r_str = ", ".join(pin_parts) or ("★正式版" if c.get("isRelease") else "-")
        avail = c.get("availability") or "-"
        msg = str(c.get("message") or "").replace("|", "\\|").replace("\n", " ")[:36]
        print(
            f"| `{cid}` | {lbl} | {p_str} | {r_str} | {c.get('fileCount', 0)} | "
            f"{_fmt_bytes(c.get('totalRawSize'))} | {avail} | {msg} |"
        )
    if len(commits) > 50:
        print(f"... 另有 {len(commits) - 50} 条提交未展开（加 `--json` 查看全部）")
    return 0


def _cmd_create_ref(client: ApiClient, args: argparse.Namespace, kind: str) -> int:
    aid = urllib.parse.quote(args.asset_id, safe="")
    body = {
        "kind": kind,
        "name": args.name,
        "fromCommitId": args.from_commit,
        "isProtected": bool(args.protected),
    }
    data = client.request("POST", f"/api/v2/assets/{aid}/refs", payload=body)
    if args.json:
        _print_json(data)
        return 0
    label = "分支" if kind == "branch" else "标签"
    prot = " (受保护)" if data.get("isProtected") else ""
    print(
        f"{label}创建成功（0 字节新增载荷，不改动工作目录）: "
        f"`{data.get('name', args.name)}` -> `{data.get('targetVersionId', args.from_commit)}`{prot}"
    )
    return 0


def _build_download_plan_body(args: argparse.Namespace) -> Dict[str, Any]:
    item: Dict[str, Any] = {"assetId": args.asset_id, "commitId": args.commit_id}
    if getattr(args, "file_ids", None):
        item["fileIds"] = list(args.file_ids)
    body: Dict[str, Any] = {
        "items": [item],
        "scope": args.scope,
        "format": args.format,
        "includeManifest": not args.no_manifest,
    }
    if getattr(args, "compare_with", None):
        body["compareWithCommitId"] = args.compare_with
    return body


def _cmd_download_plan(client: ApiClient, args: argparse.Namespace) -> int:
    body = _build_download_plan_body(args)
    data = client.request("POST", "/api/v2/downloads/plan", payload=body)
    if args.json:
        _print_json(data)
        return 0

    missing = data.get("missingDependencies") or []
    collisions = data.get("collisions") or []
    warnings = data.get("warnings") or []
    print(
        f"# 下载计划预览: `{data.get('planId', '-')}`\n"
        f"  文件数: {data.get('totalFiles', 0)} | 总大小: {_fmt_bytes(data.get('totalBytes'))} | "
        f"过期时间: {data.get('expiresAt', '-')}\n"
        f"  缺失依赖: {len(missing)} | 路径冲突: {len(collisions)} | 警告: {len(warnings)}"
    )
    for m in missing[:10]:
        print(f"  [MISSING] {m}")
    for c in collisions[:10]:
        print(f"  [COLLISION] {c}")
    for w in warnings[:10]:
        print(f"  [WARN] {w}")
    entries = data.get("entries") or []
    if entries:
        print(f"\n## 文件清单预览 (前 {min(len(entries), 20)}/{len(entries)})")
        for e in entries[:20]:
            if isinstance(e, dict):
                p = e.get("archivePath") or e.get("relPath") or "-"
                print(f"  - {p} ({_fmt_bytes(e.get('rawSize') or e.get('sizeBytes'))})")
            else:
                print(f"  - {e}")
    return 0


def _cmd_download(client: ApiClient, args: argparse.Namespace) -> int:
    plan_id = args.plan
    if not plan_id:
        if not args.asset_id or not args.commit_id:
            raise RuntimeError("请提供 `--plan <plan_id>`，或提供 `<asset_id> <commit_id>`")
        plan = client.request("POST", "/api/v2/downloads/plan", payload=_build_download_plan_body(args))
        collisions = plan.get("collisions") or []
        if collisions:
            raise RuntimeError(f"下载计划存在 {len(collisions)} 处路径冲突 (PATH_COLLISION): {collisions[:3]}")
        missing = plan.get("missingDependencies") or []
        if missing and not args.allow_incomplete:
            raise RuntimeError(
                f"下载计划存在 {len(missing)} 项缺失依赖 (MISSING_DEPENDENCY)，加 `--allow-incomplete` 仍可下载原件"
            )
        plan_id = plan.get("planId")
        if not plan_id:
            raise RuntimeError("下载计划未返回 planId")

    dl_meta = client.request("POST", "/api/v2/downloads", payload={"planId": plan_id})
    dl_id = dl_meta.get("downloadId")
    if not dl_id:
        raise RuntimeError("下载任务未返回 downloadId")
    encoded_dl = urllib.parse.quote(str(dl_id), safe="")
    content_url = dl_meta.get("downloadUrl") or f"/api/v2/downloads/{encoded_dl}/content"

    file_res = client.download_to_file(
        content_url,
        output_path=args.out,
        expected_bytes=dl_meta.get("totalBytes"),
        expected_blake3=dl_meta.get("blake3Hash"),
        default_filename=dl_meta.get("fileName"),
    )
    out_obj = {
        "ok": True,
        "planId": plan_id,
        "downloadId": dl_id,
        "fileName": dl_meta.get("fileName"),
        **file_res,
    }
    if args.json:
        _print_json(out_obj)
        return 0
    v_str = f"已校验 ({file_res['hashMethod']})" if file_res.get("hashVerified") else f"长度已核对 ({file_res['hashMethod']})"
    print(
        f"下载完成: {file_res['outputPath']}\n"
        f"  大小: {_fmt_bytes(file_res['bytesWritten'])} ({file_res['bytesWritten']} B) | 校验: {v_str}\n"
        f"  BLAKE3: {file_res.get('blake3Hash') or '-'}\n"
        f"  SHA256: {file_res['sha256']}"
    )
    return 0


def _cmd_ws_status(client: ApiClient, args: argparse.Namespace) -> int:
    wid = urllib.parse.quote(args.workspace_id, safe="")
    data = client.request("GET", f"/api/v2/workspaces/{wid}/status")
    if args.json:
        _print_json(data)
        return 0

    ws = data.get("workspace") or {}
    copies = data.get("copies") or data.get("workingCopies") or []
    outbox = data.get("outbox") or []
    shelves = data.get("shelves") or []
    nas_lbl = "在线" if data.get("nasReachable") else "离线/未配置"
    print(
        f"# 个人工作区状态: {ws.get('name', args.workspace_id)} (`{ws.get('id', args.workspace_id)}`)\n"
        f"  本地根目录: {ws.get('localRoot', '-')} | NAS: {nas_lbl} | "
        f"工作副本: {len(copies)} | 暂存: {len(shelves)} | 待推队列: {len(outbox)}"
    )
    if copies:
        print("\n## 工作副本")
        for cp in copies[:30]:
            managed_lbl = "托管(可释放)" if cp.get("managed") else "绑定只读"
            status_lbl = cp.get("visibleStatus") or cp.get("status", "-")
            all_files = cp.get("files") or cp.get("changes") or cp.get("pendingChanges") or []
            changes = [
                f for f in all_files
                if isinstance(f, dict) and f.get("status") not in ("synced", "unchanged", "not_fetched", "released")
            ]
            rel_b = cp.get("releasableBytes")
            rel_str = f" | 可释放 {_fmt_bytes(rel_b)}" if rel_b else ""
            print(
                f"  - `{cp.get('id', '-')}` 资产 `{cp.get('assetName') or cp.get('assetId', '-')}` "
                f"[{status_lbl}] ({managed_lbl}) 分支 `{cp.get('branchName', 'main')}` "
                f"基线 `{str(cp.get('baseCommitId') or '-')[:10]}` | 改动 {len(changes)} 项{rel_str} | {cp.get('localDir', '-')}"
            )
            for ch in changes[:10]:
                print(f"      * [{ch.get('status', '-')}] {ch.get('relPath', '-')}")
    if outbox:
        print(f"\n## 待推送队列 Outbox ({len(outbox)})")
        for item in outbox[:15]:
            print(
                f"  - `{item.get('id', '-')}` [{item.get('status', '-')}] "
                f"分支 `{item.get('branchName', '-')}` commit `{str(item.get('commitId', '-'))[:10]}` "
                f"{item.get('errorCode') or ''}"
            )
    return 0


def _cmd_ws_submit(client: ApiClient, args: argparse.Namespace) -> int:
    wid = urllib.parse.quote(args.workspace_id, safe="")
    body: Dict[str, Any] = {
        "message": args.message,
        "isRelease": bool(args.release),
        "pushToNas": not args.no_push,
    }
    if args.copy_id:
        body["copyId"] = args.copy_id
    if args.asset_id:
        body["assetId"] = args.asset_id
    if args.branch:
        body["branchName"] = args.branch
    if args.label:
        body["versionLabel"] = args.label
    if args.paths:
        body["selectedPaths"] = list(args.paths)
    if args.deletes:
        body["deletedPaths"] = list(args.deletes)
    if args.expected_head:
        body["expectedHeadId"] = args.expected_head
    if args.idempotency_key:
        body["idempotencyKey"] = args.idempotency_key

    data = client.request("POST", f"/api/v2/workspaces/{wid}/submit", payload=body)
    if args.json:
        _print_json(data)
        return 0
    commit = data.get("commit") if isinstance(data.get("commit"), dict) else data
    outbox = data.get("outbox") or data.get("outboxItem") or {}
    outbox_status = data.get("outboxStatus") or outbox.get("status") or data.get("syncStatus", "queued")
    total_files = data.get("totalFiles", commit.get("fileCount", "-"))
    extra = ""
    if data.get("baselineReusedCount") is not None:
        extra = (
            f" (沿用基线 {data.get('baselineReusedCount', 0)}, "
            f"本次提交改动 {data.get('modifiedCommittedCount', 0)}, "
            f"保留本地未选改动 {data.get('remainingModifiedCount', 0)})"
        )
    print(
        f"工作区提交完成: `{data.get('commitId') or commit.get('id', '-')}` "
        f"({data.get('versionLabel') or commit.get('versionLabel', '-')}, "
        f"分支 {data.get('branchName') or commit.get('branchName', args.branch or 'main')})\n"
        f"  同步状态: {outbox_status} | 文件数: {total_files}{extra}"
    )
    return 0


def _cmd_storage_stats(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("GET", "/api/v2/storage/stats")
    if args.json:
        _print_json(data)
        return 0
    print(f"# M3G 全局存储与跨角色去重统计 @ {client.base_url}")
    db_cache = None
    if data.get("dbAndIndexBytes") is not None or data.get("cacheBytes") is not None:
        db_cache = int(data.get("dbAndIndexBytes") or 0) + int(data.get("cacheBytes") or 0)
    elif data.get("metadataAndCacheBytes") is not None:
        db_cache = int(data.get("metadataAndCacheBytes") or 0)
    rows = [
        ("原始逻辑总量", data.get("totalLogicalBytes") or data.get("logicalBytes")),
        ("各角色内部去重合计", data.get("perCharacterUniqueSumBytes") or data.get("perCharacterUniqueBytes")),
        ("全库唯一文件量", data.get("globalUniqueFileBytes")),
        ("跨角色额外节省", data.get("crossCharacterSavedBytes") or data.get("crossCharacterExtraSavedBytes")),
        ("分块后唯一块原量", data.get("globalUniqueChunkBytes") or data.get("globalUniqueChunkRawBytes")),
        ("压缩后实际载荷", data.get("compressedPayloadBytes") or data.get("totalStoredBytes")),
        ("数据库与缓存占用", db_cache),
        ("仓库磁盘总实占", data.get("totalVaultDiskBytes")),
    ]
    print("| 指标 | 容量 |")
    print("| --- | ---: |")
    for label, val in rows:
        if val is not None:
            print(f"| {label} | {_fmt_bytes(val)} |")
    if data.get("uniqueChunks") is not None or data.get("totalChunks") is not None or data.get("totalBlobs") is not None:
        print(
            f"\n对象统计: 整文件 {data.get('wholeBlobFiles', data.get('totalBlobs', 0))} | "
            f"分块文件 {data.get('chunkedFiles', 0)} | "
            f"唯一块 {data.get('uniqueChunks', data.get('totalChunks', 0))} | "
            f"总去重率 {float(data.get('dedupRatio') or 0.0) * 100:.1f}%"
        )
    return 0


def _cmd_compat(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "pmxCommitId": args.pmx_commit,
        "vmdCommitId": args.vmd_commit,
    }
    if args.pmx_file:
        body["pmxFileId"] = args.pmx_file
    if args.vmd_file:
        body["vmdFileId"] = args.vmd_file
    data = client.request("POST", "/api/v2/compatibility/preview", payload=body)
    if args.json:
        _print_json(data)
        return 0

    if data.get("notApplicable"):
        reason = data.get("notApplicableReason") or "纯镜头动作（不适用模型骨骼/表情匹配）"
        print(f"# PMX + VMD 兼容性检查: {reason}")
        return 0

    if data.get("boneCoveragePct") is not None:
        b_pct = float(data["boneCoveragePct"])
    else:
        b_cov = float(data.get("boneCoverage") or data.get("boneCoverageRatio") or 0.0)
        b_pct = b_cov * 100.0 if b_cov <= 1.0 else b_cov

    if data.get("morphCoveragePct") is not None:
        m_pct = float(data["morphCoveragePct"])
    else:
        m_cov = float(data.get("morphCoverage") or data.get("morphCoverageRatio") or 0.0)
        m_pct = m_cov * 100.0 if m_cov <= 1.0 else m_cov

    missing_bones = data.get("missingBones") or []
    missing_morphs = data.get("missingMorphs") or []
    warnings = data.get("warnings") or []
    discrepancies = data.get("discrepancyNotes") or []

    print(
        f"# PMX + VMD 名称覆盖兼容性检查 ({data.get('analyzerEngine', 'rust-native')})\n"
        f"  骨骼覆盖率: {b_pct:.1f}% ({data.get('matchedBonesCount', '-')}/{data.get('totalVmdBones', '-')}, 缺失 {len(missing_bones)}) | "
        f"表情覆盖率: {m_pct:.1f}% ({data.get('matchedMorphsCount', '-')}/{data.get('totalVmdMorphs', '-')}, 缺失 {len(missing_morphs)})\n"
        f"  关键帧: 骨骼 {data.get('totalBoneKeyframes', '-')} / 表情 {data.get('totalMorphKeyframes', '-')} | 最大帧 {data.get('maxFrame', '-')}\n"
        f"  说明: {data.get('disclaimer') or '仅名称覆盖检查 · 物理与穿模需独立验收'}"
    )
    if missing_bones:
        print(f"  - 缺失骨骼 ({len(missing_bones)}): {', '.join(str(x) for x in missing_bones[:15])}")
    if missing_morphs:
        print(f"  - 缺失表情 ({len(missing_morphs)}): {', '.join(str(x) for x in missing_morphs[:15])}")
    if warnings:
        print(f"  - 告警 ({len(warnings)}):")
        for w in warnings[:10]:
            if isinstance(w, dict):
                print(f"      * [{w.get('kind', 'warn')}/{w.get('track', '-')}] {w.get('name', '')}: {w.get('detail', '')}")
            else:
                print(f"      * {w}")
    if discrepancies:
        print(f"  - Rust/libMMD 交叉核对差异 ({len(discrepancies)}): {discrepancies[:5]}")
    return 0


def _cmd_parts_index(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "commitId": args.commit,
        "includeBlend": not args.no_blend,
    }
    if args.file:
        body["fileId"] = args.file
    data = client.request("POST", "/api/v2/parts/index", payload=body)
    if args.json:
        _print_json(data)
        return 0
    parts = data.get("parts") or []
    print(
        f"部件索引完成 (`{data.get('commitId', args.commit)}`): 共索引 {data.get('indexedCount', len(parts))} 项 "
        f"(保留人工绑定: {data.get('preservedBindings', 0)}, 需重绑: {data.get('needsRebindCount', 0)})"
    )
    for p in parts[:20]:
        print(
            f"  - `{p.get('id', '-')}` [{p.get('slot', 'other')}/{p.get('sourceFormat', '-')}] "
            f"{p.get('displayName') or p.get('name', '-')} "
            f"({_fmt_int(p.get('vertexCount'))}顶)"
        )
    if len(parts) > 20:
        print(f"  ... 另有 {len(parts) - 20} 个部件未展开")
    return 0


def _cmd_parts_search(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {}
    for attr, key in (
        ("query", "q"),
        ("slot", "slot"),
        ("character", "character"),
        ("format", "format"),
        ("level", "level"),
    ):
        val = getattr(args, attr, None)
        if val:
            params[key] = str(val)
    if args.include_excluded:
        params["includeExcluded"] = "true"
    qs = urllib.parse.urlencode(params)
    path = f"/api/v2/parts?{qs}" if qs else "/api/v2/parts"
    data = client.request("GET", path)
    if args.json:
        _print_json(data)
        return 0
    items = data.get("parts") if isinstance(data, dict) else (data if isinstance(data, list) else [])
    print(f"# 部件衣柜检索结果 ({len(items)})")
    for p in items[:40]:
        rev = " [需复核]" if p.get("needsReview") else ""
        print(
            f"  - `{p.get('id', '-')}` [{p.get('level', 'L1')}/{p.get('slot', 'other')}/{p.get('sourceFormat', '-')}] "
            f"{p.get('displayName') or p.get('name', '-')} "
            f"| {_fmt_int(p.get('vertexCount'))}顶 | 来源 `{p.get('assetName') or p.get('assetId', '-')}`{rev}"
        )
    if len(items) > 40:
        print(f"  ... 另有 {len(items) - 40} 个部件（可加 `--slot`/`--query` 筛选或 `--json` 查看全部）")
    return 0


def _cmd_part_extract(client: ApiClient, args: argparse.Namespace) -> int:
    pid = urllib.parse.quote(args.part_id, safe="")
    body: Dict[str, Any] = {
        "includeBlend": bool(args.include_blend),
    }
    if args.name:
        body["partName"] = args.name
    if args.branch:
        body["branchName"] = args.branch
    data = client.request("POST", f"/api/v2/parts/{pid}/extract", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"L2 独立部件提取完成: 部件资产 `{data.get('partAssetId', '-')}` "
        f"({data.get('partName', args.name or '-')}, {data.get('versionLabel', '-')}) "
        f"| 提交 `{data.get('commitId', '-')}` | 文件数 {data.get('fileCount', 0)} ({_fmt_bytes(data.get('totalBytes'))})"
    )
    return 0


def _cmd_audio_pairings(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "commitId": args.commit,
        "extraAudioCommitIds": list(args.extra_audio_commits or []),
    }
    data = client.request("POST", "/api/v2/media/pairings/preview", payload=body)
    if args.json:
        _print_json(data)
        return 0
    pairings = data if isinstance(data, list) else (data.get("pairings") or data.get("candidates") or [])
    print(f"# M5 动作与音频配对预览 ({len(pairings)} 组候选)")
    for item in pairings[:20]:
        score = item.get("confidence", "-")
        diff_ms = item.get("durationDiffMs")
        diff_str = f", 时长差 {diff_ms}ms" if diff_ms is not None else ""
        conflict = " [同名异内容]" if item.get("sameNameConflict") else ""
        print(
            f"  - 动作 `{item.get('vmdRelPath') or item.get('motionName', '-')}` ↔ "
            f"音频 `{item.get('wavRelPath') or item.get('audioName', '-')}` "
            f"(置信度 {score}{diff_str}){conflict}"
        )
    return 0


def _parse_slot_specs(specs: Sequence[str]) -> List[Dict[str, Any]]:
    slots: List[Dict[str, Any]] = []
    for raw in specs:
        parts = [p.strip() for p in raw.split(":")]
        if len(parts) < 3 or not all(parts[:3]):
            raise RuntimeError(f"无效的 --slot 格式（应为 slot:assetId:commitId）: {raw}")
        slots.append({"slot": parts[0], "assetId": parts[1], "commitId": parts[2]})
    return slots


def _cmd_outfit_resolve(client: ApiClient, args: argparse.Namespace) -> int:
    slots = _parse_slot_specs(args.slot_specs or [])
    if not slots:
        raise RuntimeError("请至少提供一个 `--slot slot:assetId:commitId`")
    body: Dict[str, Any] = {
        "name": args.name or "Untitled Outfit",
        "slots": slots,
        "requestedOutputs": list(args.outputs or ["sources", "pmx", "blend"]),
    }
    data = client.request("POST", "/api/v2/assemblies/resolve", payload=body)
    if args.json:
        _print_json(data)
        return 0
    compat = data.get("compatibility") or {}
    overall = compat.get("overall", "unverified")
    issues = compat.get("issues") or []
    allowed = ", ".join(data.get("allowedOutputs") or []) or "-"
    print(
        f"# 搭配依赖与冲突解析 [{overall}]\n"
        f"  名称: {data.get('name', '-')} | 允许输出: {allowed} | 依赖总计: {_fmt_bytes(data.get('totalBytes'))}\n"
        f"  4D 兼容: 骨架={compat.get('rig', '-')} 贴图={compat.get('textures', '-')} "
        f"几何={compat.get('geometry', '-')} 动作={compat.get('motion', '-')} | 问题数: {len(issues)}"
    )
    for iss in issues[:12]:
        if isinstance(iss, dict):
            print(f"  [{iss.get('severity', 'info').upper()}/{iss.get('code', '-')}] {iss.get('message', '')}")
        else:
            print(f"  [ISSUE] {iss}")
    return 0


def _cmd_outfit_build(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "targetFormat": args.format,
        "allowTextureRewrite": bool(args.allow_texture_rewrite),
    }
    if args.outfit_commit:
        body["outfitCommitId"] = args.outfit_commit
    if args.slot_specs:
        body["resolveRequest"] = {
            "name": args.name or "Untitled Outfit",
            "slots": _parse_slot_specs(args.slot_specs),
            "requestedOutputs": [args.format],
        }
    if not body.get("outfitCommitId") and not body.get("resolveRequest"):
        raise RuntimeError("请提供 `--outfit-commit <id>` 或至少一个 `--slot slot:assetId:commitId`")
    if args.vmd_commit:
        body["runTestMotionCommitId"] = args.vmd_commit
    if args.save_as_asset:
        body["saveAsAssetName"] = args.save_as_asset
    recipe = _load_recipe_arg(
        getattr(args, "recipe_json", None),
        getattr(args, "assembly_mode", None),
    )
    if recipe is not None:
        body["recipe"] = recipe
    data = client.request("POST", "/api/v2/assemblies/build", payload=body)
    if args.json:
        _print_json(data)
        return 0
    ver = data.get("verificationReport") or {}
    ver_str = f" | 校验={ver.get('ok')} ({ver.get('engine', '-')}, physicsVerified={ver.get('physicsVerified')})" if ver else ""
    print(
        f"L3 搭配装配任务完成: job `{data.get('jobId', '-')}` | 格式 `{data.get('targetFormat', args.format)}` "
        f"| 状态: {data.get('status', 'ok')}{ver_str}"
    )
    if data.get("outputAssetId"):
        print(f"  已归档资产: `{data['outputAssetId']}` (提交 `{data.get('outputCommitId', '-')}`)")
    if data.get("downloadUrl"):
        print(f"  下载地址: {data['downloadUrl']}")
    return 0


DRIFT_STATUS_LABELS = {
    "up_to_date": "已同步",
    "base_updated": "素体已更新",
    "part_updated": "部件已更新",
    "both_updated": "素体与部件已更新",
    "conflict": "存在冲突",
    "needs_desktop_rebuild": "需桌面Blender重建",
    "upstream_missing": "上游缺失",
}

VALID_COMPOSE_MODES = ("auto", "file_overlay", "pmx_assemble", "blend_assemble")
VALID_PART_SLOT_ROLES = ("base", "exclusive", "multi")
VALID_ASSEMBLY_MODES = ("free_compose", "exact_restore", "file_overlay")
_SLOT_KEY_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")


def _load_json_arg(raw_value: str, label: str = "JSON") -> Any:
    text = str(raw_value or "").strip()
    if not text:
        raise RuntimeError(f"{label} 不能为空")
    candidate = Path(text)
    if candidate.is_file():
        try:
            content = candidate.read_text(encoding="utf-8-sig")
        except OSError as exc:
            raise RuntimeError(f"无法读取 {label} 文件 ({text}): {exc}") from exc
        try:
            return json.loads(content)
        except json.JSONDecodeError as exc:
            raise RuntimeError(f"{label} 文件不是合法 JSON ({text}): {exc}") from exc
    try:
        return json.loads(text)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"{label} 不是合法 JSON 字符串或存在的文件路径: {exc}") from exc


def _load_recipe_arg(
    recipe_json: Optional[str],
    assembly_mode: Optional[str],
) -> Optional[Dict[str, Any]]:
    if not recipe_json and not assembly_mode:
        return None
    recipe: Dict[str, Any] = {}
    if recipe_json:
        parsed = _load_json_arg(recipe_json, "--recipe-json")
        if not isinstance(parsed, dict):
            raise RuntimeError("--recipe-json 必须是 JSON 对象 (AssemblyRecipeV1)")
        recipe = dict(parsed)
    if assembly_mode:
        mode = str(assembly_mode).strip().lower()
        if mode not in VALID_ASSEMBLY_MODES:
            raise RuntimeError(f"无效的 --assembly-mode: {mode}（仅支持 {'/'.join(VALID_ASSEMBLY_MODES)}）")
        recipe["mode"] = mode
    elif recipe.get("mode") is not None:
        mode = str(recipe["mode"]).strip().lower()
        if mode not in VALID_ASSEMBLY_MODES:
            raise RuntimeError(f"recipe.mode 无效: {mode}（仅支持 {'/'.join(VALID_ASSEMBLY_MODES)}）")
        recipe["mode"] = mode
    return recipe


def _validate_slot_key(raw_key: str) -> str:
    key = str(raw_key or "").strip().lower()
    if not _SLOT_KEY_RE.match(key):
        raise RuntimeError(
            f"无效的槽位键 '{raw_key}'（需匹配 ^[a-z0-9][a-z0-9_-]{{0,31}}$，如 head、ears、tail）"
        )
    return key


def _cmd_part_slots(client: ApiClient, args: argparse.Namespace) -> int:
    action = getattr(args, "slot_action", "list") or "list"
    if action == "list":
        data = client.request("GET", "/api/v2/parts/slots")
        if args.json:
            _print_json(data)
            return 0
        slots = data.get("slots") or [] if isinstance(data, dict) else []
        print(f"# 部件槽位注册表 ({len(slots)})")
        for s in slots:
            kind_lbl = "内置" if s.get("builtin") else "自定义"
            kws = ", ".join(str(k) for k in (s.get("keywords") or [])[:8])
            if len(s.get("keywords") or []) > 8:
                kws += f" 等{len(s['keywords'])}个"
            print(
                f"  - `{s.get('key', '-')}` ({s.get('label', '-')}) "
                f"[role={s.get('role', '-')}, order={s.get('defaultDrawOrder', 0)}, {kind_lbl}]"
                + (f" | 关键词: {kws}" if kws else "")
            )
        return 0

    if action == "add":
        if not args.key or not args.label or not args.role:
            raise RuntimeError("part-slots add 需要提供 --key、--label 与 --role")
        key = _validate_slot_key(args.key)
        label = str(args.label).strip()
        if not label or len(label) > 64:
            raise RuntimeError("--label 需非空且不超过 64 字符")
        role = str(args.role).strip().lower()
        if role not in VALID_PART_SLOT_ROLES:
            raise RuntimeError(f"无效的 --role: {role}（仅支持 {'/'.join(VALID_PART_SLOT_ROLES)}）")
        keywords: List[str] = []
        if args.keywords:
            seen_kw: set[str] = set()
            for raw_kw in str(args.keywords).split(","):
                k = raw_kw.strip().lower()
                if k and k not in seen_kw:
                    seen_kw.add(k)
                    keywords.append(k)
        current = client.request("GET", "/api/v2/parts/slots")
        existing = list(current.get("slots") or []) if isinstance(current, dict) else []
        new_entry: Dict[str, Any] = {
            "key": key,
            "label": label,
            "role": role,
            "keywords": keywords,
        }
        if args.draw_order is not None:
            new_entry["defaultDrawOrder"] = int(args.draw_order)
        else:
            new_entry["defaultDrawOrder"] = 65
        replaced = False
        updated: List[Dict[str, Any]] = []
        for item in existing:
            if isinstance(item, dict) and str(item.get("key", "")).strip().lower() == key:
                merged = dict(item)
                merged.update(new_entry)
                if args.keywords is None:
                    merged["keywords"] = list(item.get("keywords") or [])
                if args.draw_order is None and item.get("defaultDrawOrder") is not None:
                    merged["defaultDrawOrder"] = item["defaultDrawOrder"]
                updated.append(merged)
                replaced = True
            else:
                updated.append(item)
        if not replaced:
            updated.append(new_entry)
        res = client.request("PUT", "/api/v2/parts/slots", payload={"slots": updated})
        if args.json:
            _print_json(res)
            return 0
        op_lbl = "已更新" if replaced else "已新增"
        print(f"部件槽位{op_lbl}: `{key}` ({label}, role={role}) | 当前共 {len(res.get('slots') or updated)} 个槽位")
        return 0

    if action == "set-json":
        if not args.slots_json:
            raise RuntimeError("part-slots set-json 需要提供 JSON 字符串或文件路径")
        parsed = _load_json_arg(args.slots_json, "set-json")
        if isinstance(parsed, dict) and isinstance(parsed.get("slots"), list):
            slots_list = parsed["slots"]
        elif isinstance(parsed, list):
            slots_list = parsed
        else:
            raise RuntimeError("set-json 必须是槽位数组 [...] 或 {\"slots\": [...]} 对象")
        res = client.request("PUT", "/api/v2/parts/slots", payload={"slots": slots_list})
        if args.json:
            _print_json(res)
            return 0
        print(f"部件槽位注册表已保存: 共 {len(res.get('slots') or slots_list)} 个槽位")
        return 0

    raise RuntimeError(f"未知的 part-slots 操作: {action}")


def _cmd_part_bind(client: ApiClient, args: argparse.Namespace) -> int:
    pid = urllib.parse.quote(args.part_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.part_asset_id is not None:
        body["partAssetId"] = args.part_asset_id.strip()
    if args.display_name is not None:
        body["displayName"] = args.display_name.strip()
    if args.slot is not None:
        body["slot"] = args.slot.strip().lower()
    if args.group_key is not None:
        body["groupKey"] = args.group_key.strip()
    if args.review_state is not None:
        body["reviewState"] = args.review_state
    if args.notes is not None:
        body["notes"] = args.notes
    if args.excluded:
        body["excluded"] = True
    elif args.include:
        body["excluded"] = False
    if args.compatible_chars is not None:
        body["compatibleChars"] = [c.strip() for c in args.compatible_chars.split(",") if c.strip()]
    if args.tags is not None:
        body["tags"] = [t.strip() for t in args.tags.split(",") if t.strip()]
    if not body:
        raise RuntimeError("请至少指定一个更新字段（如 --slot / --display-name / --review-state / --tags / --notes）")
    data = client.request("PATCH", f"/api/v2/parts/{pid}/binding", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"部件绑定已更新: `{data.get('id', args.part_id)}` "
        f"[slot={data.get('slot', '-')}, review={data.get('reviewState', '-')}] "
        f"{data.get('displayName') or data.get('name', '-')}"
    )
    return 0


def _cmd_verify_assembly(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    body: Dict[str, Any] = {
        "checkDrivers": not bool(args.no_check_drivers),
        "checkShapeKeys": not bool(args.no_check_shape_keys),
    }
    if args.file_id:
        body["fileId"] = args.file_id.strip()
    if args.expect_objects:
        body["expectObjects"] = list(args.expect_objects)
    if args.reference_commit:
        body["referenceCommitId"] = args.reference_commit.strip()
    if args.reference_file:
        body["referenceFileId"] = args.reference_file.strip()
    if args.reference_blend:
        body["referenceBlendPath"] = args.reference_blend.strip()
    pose_bones: List[str] = []
    if args.pose_bones:
        pose_bones.extend(b.strip() for b in str(args.pose_bones).split(",") if b.strip())
    for b in args.pose_bone_list or []:
        if b and b.strip() and b.strip() not in pose_bones:
            pose_bones.append(b.strip())
    if pose_bones:
        body["poseTestBones"] = pose_bones
    if args.max_vertex_delta is not None:
        if float(args.max_vertex_delta) < 0.0:
            raise RuntimeError("--max-vertex-delta 必须 >= 0")
        body["maxVertexDelta"] = float(args.max_vertex_delta)

    data = client.request("POST", f"/api/v2/commits/{cid}/verify-assembly", payload=body)
    if args.json:
        _print_json(data)
        return 0 if data.get("passed", data.get("ok", False)) else 1

    passed = bool(data.get("passed", data.get("ok", False)))
    ok_mark = "PASS" if passed else "FAIL"
    summary = data.get("summary") or {}
    broken_drivers = data.get("brokenDrivers") or []
    sk_errors = data.get("shapeKeyErrors") or []
    pose_checks = data.get("poseChecks") or []
    print(
        f"[{ok_mark}] 装配一致性验收 @ {client.base_url} | `{args.commit_id}` "
        f"({data.get('engine', '-')}, blender={data.get('blenderVersion', '-')})\n"
        f"  网格: {summary.get('meshCount', '-')} | 骨架: {summary.get('armatureCount', '-')} | "
        f"顶点: {_fmt_int(summary.get('totalVertices'))} | 骨骼: {_fmt_int(summary.get('totalBones'))} | "
        f"形态键: {_fmt_int(summary.get('totalShapeKeys'))}\n"
        f"  驱动检查: {data.get('driversChecked', 0)} (损坏 {len(broken_drivers)}) | "
        f"形态键错误: {len(sk_errors)} | 姿态测试: {len(pose_checks)}"
    )
    parity = data.get("referenceParity")
    if isinstance(parity, dict):
        print(
            f"  参考比对: vertexMatch={parity.get('vertexCountMatch')} topologyMatch={parity.get('topologyMatch')} "
            f"uvMatch={parity.get('uvMatch')} weightMatch={parity.get('weightMatch')} "
            f"maxVertexDelta={parity.get('maxVertexDelta')} (tol={parity.get('tolerance')})"
        )
    for err in (data.get("errors") or [])[:10]:
        print(f"  [ERROR] {err}")
    for w in (data.get("warnings") or [])[:10]:
        print(f"  [WARN] {w}")
    return 0 if passed else 1


def _parse_branch_slot_specs(
    specs: Sequence[str], strip_materials: Optional[List[str]] = None
) -> List[Dict[str, Any]]:
    slots: List[Dict[str, Any]] = []
    for idx, raw in enumerate(specs):
        text = raw.strip()
        if not text:
            continue
        parts = text.split(":", 2)
        if len(parts) < 2 or not parts[0].strip() or not parts[1].strip():
            raise RuntimeError(
                f"无效的 --slot 格式: {raw}（支持 slot:assetId[@branch|#commitId]、"
                "slot:assetId:commitId、slot:l1:occurrenceId 或 slot:overlay:path1,path2）"
            )
        slot_name = parts[0].strip()
        second = parts[1].strip()
        third = parts[2].strip() if len(parts) > 2 else ""

        entry: Dict[str, Any] = {
            "slot": slot_name,
            "ordinal": idx,
            "enabled": True,
        }
        sec_low = second.lower()
        if sec_low in ("l1", "part_occurrence"):
            if not third:
                raise RuntimeError(f"L1 部件槽位缺少 occurrenceId: {raw}")
            entry["sourceKind"] = "part_occurrence"
            entry["partOccurrenceId"] = third
        elif sec_low in ("overlay", "branch_overlay"):
            entry["sourceKind"] = "branch_overlay"
            entry["overlayPaths"] = [p.strip() for p in third.split(",") if p.strip()]
        elif sec_low == "part_asset":
            if not third:
                raise RuntimeError(f"L2 部件槽位缺少 targetAssetId: {raw}")
            entry["sourceKind"] = "part_asset"
            if "#" in third:
                aid, cid = third.split("#", 1)
                entry["targetAssetId"] = aid.strip()
                entry["trackingMode"] = "pinned_commit"
                entry["pinnedCommitId"] = cid.strip()
            elif "@" in third:
                aid, br = third.split("@", 1)
                entry["targetAssetId"] = aid.strip()
                entry["trackingMode"] = "follow_branch"
                entry["targetBranchName"] = br.strip() or "main"
            else:
                entry["targetAssetId"] = third
                entry["trackingMode"] = "follow_branch"
                entry["targetBranchName"] = "main"
        elif third:
            # Compatibility shorthand: slot:assetId:commitId -> pinned L2 part
            entry["sourceKind"] = "part_asset"
            entry["targetAssetId"] = second
            entry["trackingMode"] = "pinned_commit"
            entry["pinnedCommitId"] = third
        elif "#" in second:
            aid, cid = second.split("#", 1)
            entry["sourceKind"] = "part_asset"
            entry["targetAssetId"] = aid.strip()
            entry["trackingMode"] = "pinned_commit"
            entry["pinnedCommitId"] = cid.strip()
        elif "@" in second:
            aid, br = second.split("@", 1)
            entry["sourceKind"] = "part_asset"
            entry["targetAssetId"] = aid.strip()
            entry["trackingMode"] = "follow_branch"
            entry["targetBranchName"] = br.strip() or "main"
        else:
            entry["sourceKind"] = "part_asset"
            entry["targetAssetId"] = second
            entry["trackingMode"] = "follow_branch"
            entry["targetBranchName"] = "main"

        if strip_materials:
            entry["stripBaseMaterials"] = list(strip_materials)
        slots.append(entry)
    return slots


def _cmd_branch_parts(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    data = client.request("GET", f"/api/v2/assets/{aid}/branch-compositions")
    if args.json:
        _print_json(data)
        return 0
    comps = data.get("compositions") or [] if isinstance(data, dict) else []
    deps = data.get("dependents") or [] if isinstance(data, dict) else []
    print(f"# 分支部件与派生状态: `{args.asset_id}` ({len(comps)} 个派生配置 / {len(deps)} 个下游依赖)")
    if comps:
        print("\n## 本资产的派生分支配置")
        for c in comps:
            cid = c.get("id") or "-"
            drift = str(c.get("driftStatus") or "up_to_date")
            drift_lbl = DRIFT_STATUS_LABELS.get(drift, drift)
            auto_str = "自动同步" if c.get("autoSync") else "手动同步"
            base_lbl = (
                c.get("baseHeadLabel")
                or c.get("currentBaseVersionLabel")
                or c.get("baseVersionLabel")
                or c.get("lastSyncedBaseLabel")
                or ""
            )
            base_disp = f"{c.get('baseBranchName', 'main')}" + (f"@{base_lbl}" if base_lbl else "")
            if c.get("baseAssetId") and c.get("baseAssetId") != c.get("assetId"):
                base_disp = f"{c['baseAssetId']}:{base_disp}"
            slots = c.get("slots") or []
            outdated = c.get("outdatedSlots") or []
            role_tag = " [PMX影子]" if c.get("branchRole") == "export_shadow" else ""
            print(
                f"  - `{cid}` 分支 `{c.get('branchName', '-')}`{role_tag} ← `{base_disp}` "
                f"[{drift_lbl}/{drift}] 模式={c.get('composeMode', 'auto')} ({auto_str}) | 槽位 {len(slots)}"
                + (f" (待更新 {len(outdated)})" if outdated else "")
            )
            for s in slots[:8]:
                s_name = s.get("slot", "-")
                s_kind = s.get("sourceKind", "part_asset")
                s_target = s.get("targetAssetName") or s.get("targetAssetId") or s.get("partOccurrenceId") or "local"
                s_out = " [已更新]" if (s.get("outdated") or s.get("isOutdated")) else ""
                print(f"      * [{s_name}/{s_kind}] {s_target}{s_out}")
    else:
        print("\n## 本资产的派生分支配置: (无)")
    if deps:
        print("\n## 依赖本资产的下游派生分支")
        for d in deps:
            drift = str(d.get("driftStatus") or "up_to_date")
            drift_lbl = DRIFT_STATUS_LABELS.get(drift, drift)
            auto_str = "自动" if d.get("autoSync") else "手动"
            role_tag = " [PMX影子]" if d.get("branchRole") == "export_shadow" else ""
            print(
                f"  - `{d.get('compositionId') or d.get('id', '-')}` "
                f"{d.get('assetName') or d.get('assetId', '-')} / `{d.get('branchName', '-')}`{role_tag} "
                f"← `{d.get('baseBranchName', 'main')}` [{drift_lbl}] ({auto_str})"
            )
    return 0


def _cmd_branch_bind(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    if args.unbind:
        comp_id = urllib.parse.quote(args.unbind.strip(), safe="")
        data = client.request("DELETE", f"/api/v2/assets/{aid}/branch-compositions/{comp_id}")
        if args.json:
            _print_json(data)
            return 0
        print(f"已解绑分支部件配置: `{args.unbind}`（原分支引用与历史提交已完整保留）")
        return 0

    if not args.branch_name:
        raise RuntimeError("请提供 <branch_name>（或使用 --unbind <composition_id> 解绑）")

    strip_mats = (
        [m.strip() for m in args.strip_materials.split(",") if m.strip()]
        if args.strip_materials
        else None
    )
    body: Dict[str, Any] = {
        "branchName": args.branch_name.strip(),
        "baseBranchName": (args.base_branch or "main").strip(),
        "composeMode": args.mode,
        "autoSync": bool(args.auto_sync),
        "preserveLocalOverlays": not args.no_preserve_overlays,
    }
    if args.base_asset:
        body["baseAssetId"] = args.base_asset.strip()
    if args.slot_specs:
        body["slots"] = _parse_branch_slot_specs(args.slot_specs, strip_materials=strip_mats)
    if args.create_branch:
        body["createBranchFromBase"] = True
    if args.from_commit:
        body["fromCommitId"] = args.from_commit.strip()
    if args.auto_extract_l1:
        body["autoExtractL1"] = True
    if args.run_initial_sync:
        body["runInitialSync"] = True
    if getattr(args, "branch_role", None):
        body["branchRole"] = args.branch_role
        if args.branch_role == "export_shadow":
            body["autoSync"] = False
    if getattr(args, "source_commit_id", None):
        body["sourceCommitId"] = args.source_commit_id.strip()
    recipe = _load_recipe_arg(
        getattr(args, "recipe_json", None),
        getattr(args, "assembly_mode", None),
    )
    if recipe is not None:
        body["recipe"] = recipe

    data = client.request("PUT", f"/api/v2/assets/{aid}/branch-compositions", payload=body)
    if args.json:
        _print_json(data)
        return 0
    comp = data.get("composition") if isinstance(data, dict) and isinstance(data.get("composition"), dict) else data
    drift = str(comp.get("driftStatus") or "up_to_date")
    drift_lbl = DRIFT_STATUS_LABELS.get(drift, drift)
    role_tag = " [PMX影子]" if comp.get("branchRole") == "export_shadow" else ""
    print(
        f"分支部件配置已保存: `{comp.get('id', '-')}` | 分支 `{comp.get('branchName', args.branch_name)}`{role_tag} "
        f"← `{comp.get('baseBranchName', body['baseBranchName'])}` "
        f"[模式={comp.get('composeMode', args.mode)}, {drift_lbl}, 槽位={len(comp.get('slots') or [])}]"
    )
    return 0


def _cmd_mark_shadow_synced(client: ApiClient, args: argparse.Namespace) -> int:
    comp_id = urllib.parse.quote(args.composition_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.source_commit_id:
        body["sourceCommitId"] = args.source_commit_id.strip()
    if args.shadow_commit_id:
        body["shadowCommitId"] = args.shadow_commit_id.strip()
    if args.message is not None:
        body["message"] = args.message
    data = client.request("POST", f"/api/v2/branch-compositions/{comp_id}/mark-synced", payload=body)
    if args.json:
        _print_json(data)
        return 0
    comp = data.get("composition") if isinstance(data, dict) and isinstance(data.get("composition"), dict) else data
    print(
        f"PMX 导出影子对齐完成: `{comp.get('id', args.composition_id)}` "
        f"| 分支 `{comp.get('branchName', '-')}` "
        f"| 上游基线 `{str(comp.get('lastSyncedBaseCommitId') or '-')[:10]}` "
        f"↔ 影子提交 `{str(comp.get('lastSyncedBranchCommitId') or '-')[:10]}` "
        f"[{DRIFT_STATUS_LABELS.get(str(comp.get('driftStatus') or 'up_to_date'), comp.get('driftStatus') or 'up_to_date')}]"
    )
    return 0


def _cmd_preview_sources(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    data = client.request("GET", f"/api/v2/commits/{cid}/preview-sources")
    if args.json:
        _print_json(data)
        return 0
    can_gen = "支持" if data.get("canGenerateGlbOnServer") else "无头只读"
    print(
        f"# 3D 预览源: `{data.get('commitId', args.commit_id)}` "
        f"({data.get('branchName', '-')}@{data.get('versionLabel', '-')}) | 服务端生成 GLB: {can_gen}"
    )
    blend_files = data.get("blendFiles") or []
    print(f"\n## Blender 文件 ({len(blend_files)})")
    for bf in blend_files:
        glb = bf.get("glbPreview")
        if isinstance(glb, dict):
            glb_str = (
                f"GLB={glb.get('glbUrl', '-')} "
                f"({_fmt_int(glb.get('vertexCount'))}顶/{_fmt_int(glb.get('faceCount'))}面, "
                f"{_fmt_bytes(glb.get('fileSize'))}, {glb.get('generator', '-')})"
            )
        else:
            glb_str = "无 GLB 侧车"
        print(f"  - `{bf.get('fileId', '-')}` {bf.get('relPath', bf.get('fileName', '-'))} | {glb_str}")
    pmx_files = data.get("pmxFiles") or []
    print(f"\n## PMX 文件 ({len(pmx_files)})")
    for pf in pmx_files:
        pri = " [主]" if pf.get("isPrimary") else ""
        print(
            f"  - `{pf.get('fileId', '-')}` {pf.get('relPath', pf.get('fileName', '-'))}{pri} "
            f"({_fmt_bytes(pf.get('rawSize'))})"
        )
    shadows = data.get("linkedShadows") or []
    if shadows:
        print(f"\n## 关联 PMX 导出影子 ({len(shadows)})")
        for sh in shadows:
            drift = str(sh.get("driftStatus") or "up_to_date")
            synced = "已对齐当前提交" if sh.get("isSyncedToThisCommit") else "待重导/未对齐"
            print(
                f"  - `{sh.get('compositionId', '-')}` {sh.get('assetName') or sh.get('assetId', '-')}"
                f" / `{sh.get('branchName', '-')}` ({sh.get('shadowVersionLabel', '-')}) "
                f"[{DRIFT_STATUS_LABELS.get(drift, drift)} · {synced}]"
            )
    upstream = data.get("upstreamSource")
    if isinstance(upstream, dict):
        glb_flag = "有 GLB" if upstream.get("hasCachedGlb") else "无 GLB"
        print(
            f"\n## 上游 BL/MD 源: {upstream.get('assetName') or upstream.get('assetId', '-')} "
            f"/ `{upstream.get('branchName', '-')}`@{upstream.get('sourceVersionLabel', '-')} "
            f"(`{str(upstream.get('sourceCommitId') or '-')[:10]}`, {glb_flag})"
        )
    return 0


def _cmd_generate_preview_glb(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.file_id:
        body["fileId"] = args.file_id.strip()
    if args.force:
        body["force"] = True
    if args.max_texture_size is not None:
        body["maxTextureSize"] = int(args.max_texture_size)
    if args.image_format:
        body["imageFormat"] = args.image_format
    data = client.request("POST", f"/api/v2/commits/{cid}/preview-glb", payload=body)
    if args.json:
        _print_json(data)
        return 0
    prev = data.get("preview") or {}
    tag = "命中缓存" if data.get("cached") else ("新生成" if data.get("generated") else "完成")
    print(
        f"GLB 预览侧车{tag}: `{data.get('fileName', '-')}` (commit `{data.get('commitId', args.commit_id)}`)\n"
        f"  URL: {prev.get('glbUrl', '-')} | "
        f"{_fmt_int(prev.get('vertexCount'))}顶 / {_fmt_int(prev.get('faceCount'))}面 | "
        f"{_fmt_bytes(prev.get('fileSize'))} | {prev.get('generator', '-')}"
    )
    return 0


def _cmd_branch_sync_preview(client: ApiClient, args: argparse.Namespace) -> int:
    comp_id = urllib.parse.quote(args.composition_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.mode:
        body["overrideComposeMode"] = args.mode
    if args.allow_texture_rewrite:
        body["allowTextureRewrite"] = True
    data = client.request("POST", f"/api/v2/branch-compositions/{comp_id}/preview-sync", payload=body)
    if args.json:
        _print_json(data)
        return 0
    changes = data.get("fileChanges") or []
    conflicts = data.get("conflicts") or []
    slot_updates = data.get("slotUpdates") or []
    warnings = data.get("warnings") or []
    desktop_warn = " [需桌面Blender重建 .blend]" if data.get("requiresDesktopRebuild") else ""
    print(
        f"# 分支同步预览: `{args.composition_id}`{desktop_warn}\n"
        f"  基线变更: `{str(data.get('oldBaseCommitId') or '-')[:10]}` → `{str(data.get('newBaseCommitId') or '-')[:10]}` "
        f"| 生效模式: {data.get('effectiveComposeMode', '-')}\n"
        f"  文件变更: {len(changes)} | 冲突: {len(conflicts)} | 槽位更新: {len(slot_updates)} | 警告: {len(warnings)}"
    )
    for ch in changes[:15]:
        print(f"  - [{ch.get('action') or ch.get('status', '-')}] {ch.get('relPath', '-')}")
    if len(changes) > 15:
        print(f"  ... 另有 {len(changes) - 15} 项文件变更")
    for cf in conflicts[:10]:
        print(f"  [CONFLICT] {cf.get('relPath', '-')} — {cf.get('reason') or 'base 与分支同时修改'}")
    for w in warnings[:10]:
        print(f"  [WARN] {w}")
    return 0


def _cmd_branch_sync(client: ApiClient, args: argparse.Namespace) -> int:
    comp_id = urllib.parse.quote(args.composition_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.mode:
        body["overrideComposeMode"] = args.mode
    if args.message is not None:
        body["message"] = args.message
    if args.allow_texture_rewrite:
        body["allowTextureRewrite"] = True
    if args.no_cascade:
        body["cascadeAutoSync"] = False
    if args.resolutions:
        res_map: Dict[str, str] = {}
        for item in args.resolutions:
            if "=" not in item:
                raise RuntimeError(f"无效的 --resolve 格式（应为 relPath=base|branch）: {item}")
            k, v = item.rsplit("=", 1)
            choice = v.strip().lower()
            if choice not in ("base", "branch"):
                raise RuntimeError(f"无效的冲突解决选项 '{v}'（仅支持 base 或 branch）")
            res_map[k.strip()] = choice
        body["resolutions"] = res_map
    recipe = _load_recipe_arg(
        getattr(args, "recipe_json", None),
        getattr(args, "assembly_mode", None),
    )
    if recipe is not None:
        body["overrideRecipe"] = recipe

    data = client.request("POST", f"/api/v2/branch-compositions/{comp_id}/sync", payload=body)
    if args.json:
        _print_json(data)
        return 0
    status = str(data.get("status") or "-")
    commit_obj = data.get("commit") if isinstance(data.get("commit"), dict) else {}
    new_cid = commit_obj.get("id") or data.get("newCommitId") or data.get("commitId") or "-"
    new_lbl = commit_obj.get("versionLabel") or data.get("newVersionLabel") or data.get("versionLabel") or ""
    lbl_str = f" ({new_lbl})" if new_lbl else ""
    print(
        f"分支同步完成 [{status}]: `{args.composition_id}` -> 提交 `{new_cid}`{lbl_str} "
        f"| 模式: {data.get('effectiveComposeMode', '-')}"
    )
    if data.get("requiresDesktopRebuild"):
        print("  [WARN] 含 .blend 组合修改，请在 Windows 桌面端打开 Blender 完成重建。")
    for w in (data.get("warnings") or [])[:10]:
        print(f"  [WARN] {w}")
    cascaded = data.get("cascadedOutcomes") or []
    if cascaded:
        print(f"  级联同步 ({len(cascaded)}):")
        for co in cascaded[:10]:
            print(f"    * `{co.get('branchName', '-')}` -> {co.get('status', '-')}")
    return 0


def _cmd_branch_propagate(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    body: Dict[str, Any] = {
        "baseBranchName": (args.base_branch or "main").strip(),
    }
    if args.comp_ids:
        body["compositionIds"] = list(args.comp_ids)
    if args.only_auto:
        body["onlyAutoSync"] = True
    if args.message is not None:
        body["message"] = args.message
    data = client.request("POST", f"/api/v2/assets/{aid}/propagate-sync", payload=body)
    if args.json:
        _print_json(data)
        return 0
    outcomes = data.get("outcomes") or data.get("items") or []
    print(
        f"批量传播同步完成 (`{args.asset_id}` / `{data.get('baseBranchName', body['baseBranchName'])}`)\n"
        f"  已同步: {data.get('syncedCount', 0)} | 跳过: {data.get('skippedCount', 0)} | "
        f"冲突: {data.get('conflictCount', 0)} | 需桌面重建: {data.get('needsDesktopCount', 0)} | "
        f"错误: {data.get('errorCount', 0)}"
    )
    for item in outcomes[:20]:
        msg = f" — {item['message']}" if item.get("message") else ""
        print(f"  - [{item.get('status', '-')}] `{item.get('branchName', '-')}`{msg}")
    return 0


def _cmd_outfits(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("GET", "/api/v2/assemblies")
    items = data if isinstance(data, list) else (data.get("assemblies") or [] if isinstance(data, dict) else [])
    if args.kind:
        kf = args.kind.strip().lower()
        items = [a for a in items if str(a.get("kind") or a.get("assetKind") or "").lower() == kf]
        if isinstance(data, dict):
            out_data = dict(data)
            out_data["assemblies"] = items
        else:
            out_data = items
    else:
        out_data = data
    if args.json:
        _print_json(out_data)
        return 0
    print(f"# 已保存搭配与演出工程 ({len(items)})")
    if not items:
        print("  (尚无已保存的搭配组合)")
        return 0
    for a in items[:30]:
        slots = a.get("slots") or []
        slot_str = ", ".join(str(s.get("slot", "-")) for s in slots[:6]) or "-"
        ver_lbl = a.get("latestVersionLabel") or a.get("versionLabel") or "-"
        cid = a.get("latestCommitId") or a.get("commitId") or "-"
        print(
            f"  - `{a.get('assetId') or a.get('id', '-')}` [{a.get('kind') or a.get('assetKind') or 'outfit'}] "
            f"{a.get('name', '-')} ({ver_lbl}, commit `{str(cid)[:10]}`) | 槽位({len(slots)}): {slot_str}"
        )
    if len(items) > 30:
        print(f"  ... 另有 {len(items) - 30} 项未展开（加 `--json` 查看全部）")
    return 0


def _cmd_categories(client: ApiClient, args: argparse.Namespace) -> int:
    if args.create:
        body: Dict[str, Any] = {"name": args.create.strip()}
        if args.parent:
            body["parentId"] = args.parent
        if args.kind:
            body["kind"] = args.kind
        if args.color:
            body["color"] = args.color
        if args.icon:
            body["icon"] = args.icon
        if args.sort_order is not None:
            body["sortOrder"] = int(args.sort_order)
        created = client.request("POST", "/api/v2/categories", payload=body)
        if args.json:
            _print_json(created)
            return 0
        print(
            f"自定义分组创建成功: `{created.get('id', '-')}` {created.get('name', args.create)} "
            f"(类型={created.get('kind', 'custom')}, 颜色={created.get('color', '#38bdf8')})"
        )
        return 0

    data = client.request("GET", "/api/v2/categories")
    cats = data.get("categories") or [] if isinstance(data, dict) else []
    if args.kind:
        kl = args.kind.strip().lower()
        cats = [c for c in cats if str(c.get("kind", "")).lower() == kl]
        if isinstance(data, dict):
            data = dict(data)
            data["categories"] = cats
    if args.json:
        _print_json(data)
        return 0
    print(f"# 自定义分组与类型 ({len(cats)})")
    if not cats:
        print("  (尚无自定义分组；可用 `categories --create <分组名>` 新建)")
        return 0
    for c in cats:
        parent = f" (父组 `{c['parentId']}`)" if c.get("parentId") else ""
        print(
            f"  - `{c.get('id', '-')}` {c.get('name', '-')} [{c.get('kind', 'custom')}] "
            f"color={c.get('color', '#38bdf8')} | 资产数 {c.get('assetCount', 0)}{parent}"
        )
    return 0


def _cmd_assign_group(client: ApiClient, args: argparse.Namespace) -> int:
    cat_ids: List[str] = []
    if args.category_ids_csv:
        cat_ids.extend(s.strip() for s in args.category_ids_csv.split(",") if s.strip())
    for cid in args.category_id or []:
        if cid and cid.strip() and cid.strip() not in cat_ids:
            cat_ids.append(cid.strip())
    body: Dict[str, Any] = {"categoryIds": cat_ids}
    if args.kind:
        body["assetKind"] = args.kind.strip()
    aid = urllib.parse.quote(args.asset_id, safe="")
    data = client.request("PUT", f"/api/v2/assets/{aid}/categories", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(
        f"资产分组/类型更新完成: `{args.asset_id}` -> 分组 {cat_ids}"
        + (f" | 类型 `{args.kind}`" if args.kind else "")
    )
    return 0


def _collect_category_ids(args: argparse.Namespace) -> Optional[List[str]]:
    has_csv = getattr(args, "category_ids_csv", None) is not None
    has_list = getattr(args, "category_id", None) is not None
    if not has_csv and not has_list:
        return None
    cat_ids: List[str] = []
    if has_csv and args.category_ids_csv:
        cat_ids.extend(s.strip() for s in args.category_ids_csv.split(",") if s.strip())
    for cid in args.category_id or []:
        if cid and cid.strip() and cid.strip() not in cat_ids:
            cat_ids.append(cid.strip())
    return cat_ids


def _format_ref_summary(ref: Dict[str, Any]) -> str:
    aid = ref.get("assetId") or ref.get("id") or "-"
    rt = str(ref.get("refType") or "concept")
    rt_lbl = REF_TYPE_LABELS.get(rt, rt)
    ch = ref.get("characterName") or "未指定角色"
    skin = str(ref.get("skinName") or "").strip()
    ch_disp = f"{ch} · {skin}" if skin else ch
    cnt = int(ref.get("imageCount") or len(ref.get("images") or []))
    ver_lbl = ref.get("activeVersionLabel") or ref.get("versionLabel")
    ver_cnt = ref.get("versionCount")
    ver_str = ""
    if ver_lbl and ver_cnt:
        ver_str = f" | {ver_lbl} ({ver_cnt}版)"
    elif ver_lbl:
        ver_str = f" | {ver_lbl}"
    tags = ref.get("tags") or []
    tags_str = f" | 标签: {', '.join(str(t) for t in tags)}" if tags else ""
    return (
        f"  - `{aid}` [{rt_lbl}/{rt}] {ref.get('title', '-')} "
        f"| 角色: {ch_disp}{ver_str} | {cnt} 张 ({_fmt_bytes(ref.get('totalBytes'))}){tags_str}"
    )


def _cmd_refs(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {}
    if args.query:
        params["q"] = args.query.strip()
    if args.character:
        params["character"] = args.character.strip()
    if args.skin:
        params["skin"] = args.skin.strip()
    if args.ref_type:
        params["refType"] = args.ref_type.strip()
    if args.tag:
        params["tag"] = args.tag.strip()
    if args.category_id:
        params["categoryId"] = args.category_id.strip()
    qs = urllib.parse.urlencode(params)
    path = f"/api/v2/references?{qs}" if qs else "/api/v2/references"
    data = client.request("GET", path)
    if args.json:
        _print_json(data)
        return 0
    refs = data.get("references") or [] if isinstance(data, dict) else []
    total = data.get("total", len(refs)) if isinstance(data, dict) else len(refs)
    chars = data.get("characters") or [] if isinstance(data, dict) else []
    skins = data.get("skins") or [] if isinstance(data, dict) else []
    print(f"# 参考图库 ({total} 组参考图)")
    if chars:
        print(f"  涉及角色: {', '.join(str(c) for c in chars[:20])}")
    if skins:
        print(f"  涉及皮肤: {', '.join(str(s) for s in skins[:20])}")
    if not refs:
        print("  (无匹配参考图集；可用 `ref-create --title ... --images ...` 新建并上传)")
        return 0
    for r in refs[:40]:
        print(_format_ref_summary(r))
    if len(refs) > 40:
        print(f"  ... 另有 {len(refs) - 40} 组未展开（可用 `--character`/`--skin`/`--type`/`--q` 筛选或 `--json` 查看全部）")
    return 0


def _cmd_ref_create(client: ApiClient, args: argparse.Namespace) -> int:
    staged: List[tuple[bytes, str, str]] = []
    for img_path in args.images or []:
        staged.append(_read_local_image(img_path, allow_bmp=True))

    body: Dict[str, Any] = {
        "title": args.title.strip(),
        "refType": args.ref_type,
    }
    if args.character is not None:
        body["characterName"] = args.character.strip()
    if args.skin is not None:
        body["skinName"] = args.skin.strip()
    if args.tags is not None:
        body["tags"] = [t.strip() for t in args.tags.split(",") if t.strip()]
    if args.notes is not None:
        body["notes"] = args.notes
    cat_ids = _collect_category_ids(args)
    if cat_ids is not None:
        body["categoryIds"] = cat_ids
    if args.message:
        body["message"] = args.message.strip()

    created = client.request("POST", "/api/v2/references", payload=body)
    latest = created
    if staged:
        asset_id = created.get("assetId") or created.get("id") if isinstance(created, dict) else None
        if not asset_id:
            raise RuntimeError("创建参考图集响应缺少 assetId")
        enc_id = urllib.parse.quote(str(asset_id), safe="")
        for raw, ctype, fname in staged:
            q_params: Dict[str, str] = {"fileName": fname}
            if args.message:
                q_params["message"] = args.message.strip()
            qs = urllib.parse.urlencode(q_params)
            latest = client.request_raw(
                "POST", f"/api/v2/references/{enc_id}/images?{qs}", data=raw, content_type=ctype
            )

    if args.json:
        _print_json(latest)
        return 0
    print("参考图集创建成功:")
    print(_format_ref_summary(latest if isinstance(latest, dict) else {}))
    return 0


def _cmd_ref_upload(client: ApiClient, args: argparse.Namespace) -> int:
    raw, ctype, default_name = _read_local_image(args.file, allow_bmp=True)
    fname = args.file_name.strip() if args.file_name else default_name
    q_params: Dict[str, str] = {"fileName": fname}
    if args.message:
        q_params["message"] = args.message.strip()
    if args.version_label:
        q_params["versionLabel"] = args.version_label.strip()
    if args.replace:
        q_params["replaceExisting"] = "true"
    enc_id = urllib.parse.quote(args.asset_id.strip(), safe="")
    qs = urllib.parse.urlencode(q_params)
    data = client.request_raw(
        "POST", f"/api/v2/references/{enc_id}/images?{qs}", data=raw, content_type=ctype
    )
    if args.json:
        _print_json(data)
        return 0
    mode_str = " [同名覆盖为新版本]" if args.replace else ""
    print(f"参考图上传成功 (`{fname}`, {_fmt_bytes(len(raw))}){mode_str}:")
    print(_format_ref_summary(data if isinstance(data, dict) else {}))
    return 0


def _cmd_ref_update(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {}
    if args.title is not None:
        if not args.title.strip():
            raise RuntimeError("--title 不能为空")
        body["title"] = args.title.strip()
    if args.character is not None:
        body["characterName"] = args.character.strip()
    if args.skin is not None:
        body["skinName"] = args.skin.strip()
    if args.ref_type is not None:
        body["refType"] = args.ref_type
    if args.tags is not None:
        body["tags"] = [t.strip() for t in args.tags.split(",") if t.strip()]
    if args.notes is not None:
        body["notes"] = args.notes
    cat_ids = _collect_category_ids(args)
    if cat_ids is not None:
        body["categoryIds"] = cat_ids
    if not body:
        raise RuntimeError("请至少指定一个更新项（--title / --character / --skin / --type / --tags / --notes / --category-id）")
    enc_id = urllib.parse.quote(args.asset_id.strip(), safe="")
    data = client.request("PATCH", f"/api/v2/references/{enc_id}", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print("参考图集信息更新成功:")
    print(_format_ref_summary(data if isinstance(data, dict) else {}))
    return 0


def _cmd_ref_versions(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    data = client.request("GET", f"/api/v2/references/{aid}/versions")
    if args.json:
        _print_json(data)
        return 0
    versions = data.get("versions") or [] if isinstance(data, dict) else []
    ch = data.get("characterName") or "未指定角色"
    skin = str(data.get("skinName") or "").strip()
    ch_disp = f"{ch} · {skin}" if skin else ch
    print(f"# 参考图版本历史: {data.get('title', args.asset_id)} (`{data.get('assetId', args.asset_id)}`) | {ch_disp}")
    if not versions:
        print("  (尚无历史版本)")
        return 0
    print("| Version ID | 标签 | 状态 | 图数 | 大小 | 文件 | 备注 | 时间 |")
    print("| --- | --- | --- | ---: | ---: | --- | --- | --- |")
    for v in versions:
        st_parts = []
        if v.get("isCurrent"):
            st_parts.append("当前")
        if v.get("isRelease"):
            st_parts.append("★正式版")
        st = "/".join(st_parts) or "-"
        fnames = ", ".join(str(x) for x in (v.get("fileNames") or [])[:4])
        if len(v.get("fileNames") or []) > 4:
            fnames += f" 等{len(v['fileNames'])}张"
        msg = str(v.get("message") or "").replace("|", "\\|").replace("\n", " ")[:36]
        print(
            f"| `{v.get('versionId', '-')}` | {v.get('versionLabel', '-')} | {st} | "
            f"{v.get('imageCount', 0)} | {_fmt_bytes(v.get('totalBytes'))} | {fnames} | "
            f"{msg} | {str(v.get('createdAt', '-'))[:19]} |"
        )
    return 0


def _cmd_ref_version(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    vid = urllib.parse.quote(args.version_id.strip(), safe="")
    data = client.request("GET", f"/api/v2/references/{aid}/versions/{vid}")
    if args.json:
        _print_json(data)
        return 0
    ch = data.get("characterName") or "未指定角色"
    skin = str(data.get("skinName") or "").strip()
    ch_disp = f"{ch} · {skin}" if skin else ch
    st = ("当前" if data.get("isCurrent") else "历史只读") + (" / ★正式版" if data.get("isRelease") else "")
    print(
        f"# 参考图版本详情: {data.get('title', args.asset_id)} @ {data.get('versionLabel', args.version_id)} "
        f"(`{data.get('versionId', args.version_id)}`) [{st}]\n"
        f"  角色: {ch_disp} | 图片数: {data.get('imageCount', 0)} | 总大小: {_fmt_bytes(data.get('totalBytes'))}\n"
        f"  备注: {data.get('message') or '-'} | 时间: {str(data.get('createdAt', '-'))[:19]}"
    )
    for idx, im in enumerate(data.get("images") or []):
        dims = f"{im['width']}x{im['height']}" if im.get("width") and im.get("height") else "-"
        print(
            f"  [{idx}] `{im.get('fileId', '-')}` {im.get('fileName', '-')} "
            f"({dims}, {im.get('format', '-')}, {_fmt_bytes(im.get('rawSize'))}) #{str(im.get('blake3Hash') or '')[:10]}"
        )
    return 0


def _cmd_ref_snapshot(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.version_label:
        body["versionLabel"] = args.version_label.strip()
    if args.message is not None:
        body["message"] = args.message
    if args.release:
        body["isRelease"] = True
    data = client.request("POST", f"/api/v2/references/{aid}/versions", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print("参考图版本快照创建成功:")
    print(_format_ref_summary(data if isinstance(data, dict) else {}))
    return 0


def _cmd_ref_restore(client: ApiClient, args: argparse.Namespace) -> int:
    aid = urllib.parse.quote(args.asset_id.strip(), safe="")
    vid = urllib.parse.quote(args.version_id.strip(), safe="")
    body: Dict[str, Any] = {}
    if args.version_label:
        body["versionLabel"] = args.version_label.strip()
    if args.message:
        body["message"] = args.message.strip()
    data = client.request("POST", f"/api/v2/references/{aid}/versions/{vid}/restore", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(f"参考图已无损恢复自版本 `{args.version_id}`（生成新当前版本，保留全部历史）:")
    print(_format_ref_summary(data if isinstance(data, dict) else {}))
    return 0


def _cmd_ref_fetch(client: ApiClient, args: argparse.Namespace) -> int:
    aid = args.asset_id.strip()
    version_id = args.version_id.strip() if getattr(args, "version_id", None) else None
    if version_id:
        enc_aid = urllib.parse.quote(aid, safe="")
        enc_vid = urllib.parse.quote(version_id, safe="")
        target_ref = client.request("GET", f"/api/v2/references/{enc_aid}/versions/{enc_vid}")
        if not isinstance(target_ref, dict):
            raise RuntimeError(f"未找到参考图版本: {aid}@{version_id}")
        resolved_ver_id = target_ref.get("versionId", version_id)
        resolved_ver_lbl = target_ref.get("versionLabel")
    else:
        listing = client.request("GET", "/api/v2/references")
        refs = listing.get("references") or [] if isinstance(listing, dict) else []
        target_ref = next(
            (
                r
                for r in refs
                if isinstance(r, dict) and (str(r.get("assetId", "")) == aid or str(r.get("variantId", "")) == aid)
            ),
            None,
        )
        if target_ref is None:
            raise RuntimeError(f"未找到参考图集: {aid}")
        resolved_ver_id = target_ref.get("activeVersionId")
        resolved_ver_lbl = target_ref.get("activeVersionLabel")
    images = target_ref.get("images") or []
    if not images:
        raise RuntimeError(f"参考图集 `{aid}` 当前没有任何图片")

    selected_idx = -1
    if args.file_id:
        for idx, im in enumerate(images):
            if str(im.get("fileId", "")) == args.file_id.strip():
                selected_idx = idx
                break
        if selected_idx < 0:
            raise RuntimeError(f"未找到 fileId `{args.file_id}`")
    elif args.file_name:
        fn = args.file_name.strip()
        for idx, im in enumerate(images):
            if str(im.get("fileName", "")) == fn or str(im.get("relPath", "")) == fn:
                selected_idx = idx
                break
        if selected_idx < 0:
            fn_l = fn.lower()
            for idx, im in enumerate(images):
                if str(im.get("fileName", "")).lower() == fn_l or str(im.get("relPath", "")).lower() == fn_l:
                    selected_idx = idx
                    break
        if selected_idx < 0:
            raise RuntimeError(f"未找到文件名 `{fn}`")
    else:
        if args.index < 0 or args.index >= len(images):
            raise RuntimeError(f"--index {args.index} 越界（共 {len(images)} 张图片）")
        selected_idx = args.index

    target_img = images[selected_idx]
    img_url = target_img.get("url") or (
        f"/api/blobs/{urllib.parse.quote(str(target_img['blake3Hash']), safe='')}"
        if target_img.get("blake3Hash")
        else None
    )
    if not img_url:
        raise RuntimeError("该参考图记录缺少 url 与 blake3Hash")

    raw_bytes, http_ctype = client.request_bytes("GET", str(img_url))
    if not raw_bytes:
        raise RuntimeError("下载参考图为空")

    src_fname = str(target_img.get("fileName") or target_img.get("relPath") or "reference.png")
    max_w = max(128, min(4096, int(args.max_width)))
    qual = max(50, min(95, int(args.quality)))
    out_fmt = args.format
    out_bytes = raw_bytes
    out_mime = http_ctype
    orig_w = target_img.get("width")
    orig_h = target_img.get("height")
    out_w = orig_w
    out_h = orig_h
    returned_original = bool(args.original)

    if not args.original:
        try:
            from PIL import Image, ImageOps, PngImagePlugin

            with Image.open(io.BytesIO(raw_bytes)) as src:
                im = ImageOps.exif_transpose(src)
                orig_w, orig_h = im.size
                if max(orig_w, orig_h) > max_w:
                    resample = getattr(Image, "Resampling", Image).LANCZOS
                    im.thumbnail((max_w, max_w), resample=resample)
                out_w, out_h = im.size
                buf = io.BytesIO()
                if out_fmt == "jpeg":
                    has_alpha = im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info)
                    if has_alpha:
                        rgba = im.convert("RGBA")
                        rgb = Image.new("RGB", rgba.size, (255, 255, 255))
                        rgb.paste(rgba, mask=rgba.getchannel("A"))
                    else:
                        rgb = im.convert("RGB")
                    rgb.save(buf, format="JPEG", quality=qual, optimize=True, progressive=False, subsampling=2)
                    out_bytes = buf.getvalue()
                    out_mime = "image/jpeg"
                else:
                    clean_mode = "RGBA" if (im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info)) else "RGB"
                    conv = im.convert(clean_mode)
                    clean_im = Image.frombytes(clean_mode, conv.size, conv.tobytes())
                    clean_im.save(buf, format="PNG", optimize=True, compress_level=6, pnginfo=PngImagePlugin.PngInfo())
                    out_bytes = buf.getvalue()
                    out_mime = "image/png"
                returned_original = False
        except ImportError:
            returned_original = True
    else:
        try:
            out_mime = _detect_image_content_type(src_fname, raw_bytes, allow_bmp=True)
        except Exception:
            pass

    ext_map = {"image/jpeg": ".jpg", "image/png": ".png", "image/webp": ".webp", "image/bmp": ".bmp"}
    out_ext = ext_map.get(out_mime, os.path.splitext(src_fname)[1] or ".jpg")
    default_out_name = f"{Path(src_fname).stem}{out_ext}"
    out_raw = args.out or default_out_name
    out_p = Path(out_raw)
    if out_p.is_dir() or out_raw.endswith(("/", "\\")):
        out_p = out_p / default_out_name
    out_p.parent.mkdir(parents=True, exist_ok=True)
    tmp_p = out_p.with_name(f".{out_p.name}.mvpart.{os.getpid()}")
    try:
        tmp_p.write_bytes(out_bytes)
        os.replace(tmp_p, out_p)
    finally:
        if tmp_p.exists():
            try:
                tmp_p.unlink()
            except OSError:
                pass

    res = {
        "ok": True,
        "assetId": target_ref.get("assetId", aid),
        "title": target_ref.get("title"),
        "characterName": target_ref.get("characterName"),
        "skinName": target_ref.get("skinName") or "",
        "versionId": resolved_ver_id,
        "versionLabel": resolved_ver_lbl,
        "fileId": target_img.get("fileId"),
        "fileName": src_fname,
        "imageIndex": selected_idx,
        "outputPath": str(out_p.resolve()),
        "mimeType": out_mime,
        "width": out_w,
        "height": out_h,
        "originalWidth": orig_w,
        "originalHeight": orig_h,
        "bytesWritten": len(out_bytes),
        "originalReturned": returned_original,
    }
    if args.json:
        _print_json(res)
        return 0
    dim_str = f"{out_w}x{out_h}" if out_w and out_h else "-"
    print(
        f"参考图已保存: {res['outputPath']}\n"
        f"  来源: {res['title']} / {src_fname} (#{selected_idx}) | {dim_str} | {out_mime} ({_fmt_bytes(len(out_bytes))})"
    )
    return 0


def _cmd_map_path(_client: ApiClient, args: argparse.Namespace) -> int:
    res = map_path_bidirectional(args.path, _resolve_local_models_root(args))
    if args.json:
        _print_json(res)
        return 0 if res.get("ok") else 1
    if not res.get("ok"):
        print(f"[ERROR] {res.get('error')}", file=sys.stderr)
        return 1
    print(res["mapped"])
    return 0


# ---------------------------------------------------------------------------
# Skill Hub, Lesson Hub, Edge Mirror & Placeholder Commits
# ---------------------------------------------------------------------------

SKILL_SLUG_RE = re.compile(r"^[a-z0-9][a-z0-9-]{1,62}$")
SKILL_SYNC_STATE_FILE = ".mv-skill-sync.json"
SKILL_BACKUP_DIR = ".mv-skill-backups"
SKILL_CLIENT_TARGETS: Dict[str, Optional[str]] = {
    "antigravity": os.path.join(".agents", "skills"),
    "claude": os.path.join(".claude", "skills"),
    "codex": os.path.join(".codex", "skills"),
    "cursor": os.path.join(".cursor", "skills"),
    "custom": None,
}
SKILL_SKIP_DIRS = {
    ".git",
    "__pycache__",
    SKILL_BACKUP_DIR,
    ".pytest_cache",
    "node_modules",
}
SKILL_SKIP_FILES = {
    ".DS_Store",
    "Thumbs.db",
    SKILL_SYNC_STATE_FILE,
    "desktop.ini",
}
SKILL_TEXT_EXTENSIONS = {
    ".md", ".markdown", ".txt", ".py", ".ps1", ".psm1", ".psd1", ".sh", ".bash",
    ".zsh", ".bat", ".cmd", ".json", ".yaml", ".yml", ".toml", ".ini", ".cfg",
    ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".css", ".html", ".htm",
    ".xml", ".svg", ".csv", ".tsv", ".sql", ".rs", ".go", ".c", ".h", ".cpp",
}
_WIN_REPARSE_ATTR = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x0400)


def _utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _parse_bool_arg(value: Optional[str]) -> Optional[bool]:
    if value is None:
        return None
    low = str(value).strip().lower()
    if low in ("true", "1", "yes", "on"):
        return True
    if low in ("false", "0", "no", "off"):
        return False
    raise RuntimeError(f"无效的布尔值: {value!r}（请使用 true/false 或 on/off）")


def _is_reparse_or_symlink(path: Path) -> bool:
    try:
        if os.path.islink(path):
            return True
    except OSError:
        return True
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return False
    except OSError:
        return True
    if stat.S_ISLNK(st.st_mode):
        return True
    if os.name == "nt":
        attrs = getattr(st, "st_file_attributes", 0)
        if attrs & _WIN_REPARSE_ATTR:
            return True
    return False


def _validate_skill_slug(slug: str) -> str:
    cleaned = str(slug or "").strip()
    if not SKILL_SLUG_RE.match(cleaned):
        raise RuntimeError(
            f"无效的 skill slug: {slug!r}（需匹配 ^[a-z0-9][a-z0-9-]{{1,62}}$）"
        )
    return cleaned


def _validate_skill_rel_path(rel_path: str) -> str:
    if not isinstance(rel_path, str):
        raise RuntimeError(f"无效的相对路径: {rel_path!r}")
    if "\x00" in rel_path:
        raise RuntimeError(f"路径包含非法空字符: {rel_path!r}")
    norm = rel_path.replace("\\", "/")
    if not norm or norm.startswith("/"):
        raise RuntimeError(f"禁止绝对路径: {rel_path!r}")
    if len(norm) >= 2 and norm[1] == ":" and norm[0].isalpha():
        raise RuntimeError(f"禁止带盘符的路径: {rel_path!r}")
    parts = norm.split("/")
    clean_parts: List[str] = []
    for seg in parts:
        if seg in ("", ".", ".."):
            raise RuntimeError(f"路径包含非法遍历段 ({seg!r}): {rel_path!r}")
        if ":" in seg:
            raise RuntimeError(f"路径段包含非法冒号: {rel_path!r}")
        clean_parts.append(seg)
    return "/".join(clean_parts)


def _assert_safe_under_root(root: Path, rel_path: str) -> Path:
    """Reject symlinks, Windows junctions/reparse points, and path traversal outside root."""
    norm_rel = _validate_skill_rel_path(rel_path)
    if os.path.lexists(root) and _is_reparse_or_symlink(root):
        raise RuntimeError(f"拒绝操作指向符号链接/联接点的根目录: {root}")
    cur = root
    for seg in norm_rel.split("/"):
        cur = cur / seg
        if os.path.lexists(cur) and _is_reparse_or_symlink(cur):
            raise RuntimeError(f"拒绝访问符号链接或 Windows 目录联接 (junction): {cur}")
    root_real = os.path.normcase(os.path.realpath(str(root)))
    cur_real = os.path.normcase(os.path.realpath(str(cur)))
    try:
        common = os.path.commonpath([root_real, cur_real])
    except ValueError as exc:
        raise RuntimeError(f"路径越界（跨盘符）: {rel_path!r}") from exc
    if common != root_real or cur_real == root_real:
        raise RuntimeError(f"路径越界逃逸目标根目录: {rel_path!r}")
    return cur


def _atomic_write_bytes(dest: Path, data: bytes, *, is_executable: bool = False) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp_p = dest.with_name(f".{dest.name}.mvtmp.{os.getpid()}.{time.time_ns()}")
    try:
        with open(tmp_p, "wb") as f:
            f.write(data)
            f.flush()
            os.fsync(f.fileno())
        if is_executable and os.name != "nt":
            try:
                os.chmod(tmp_p, 0o755)
            except OSError:
                pass
        os.replace(tmp_p, dest)
    finally:
        if os.path.lexists(tmp_p):
            try:
                tmp_p.unlink()
            except OSError:
                pass


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _try_blake3_bytes(data: bytes) -> Optional[str]:
    try:
        import blake3  # type: ignore

        return blake3.blake3(data).hexdigest()
    except Exception:
        return None


def _compute_skill_content_hash_b3(file_b3_entries: Sequence[Tuple[str, str, int]]) -> Optional[str]:
    try:
        import blake3  # type: ignore
    except Exception:
        return None
    h = blake3.blake3()
    for rel_path, b3_hex, raw_size in sorted(file_b3_entries, key=lambda x: x[0]):
        h.update(f"{rel_path}\0{b3_hex}\0{raw_size}\n".encode("utf-8"))
    return h.hexdigest()


def _should_skip_skill_rel_path(rel_path: str) -> bool:
    norm = rel_path.replace("\\", "/")
    parts = norm.split("/")
    for seg in parts[:-1]:
        if seg in SKILL_SKIP_DIRS:
            return True
    fname = parts[-1]
    if fname in SKILL_SKIP_FILES:
        return True
    if fname.startswith(".tmp-") or ".mvtmp." in fname:
        return True
    low = fname.lower()
    if low.endswith((".pyc", ".pyo")):
        return True
    return False


def _guess_mime_and_text(rel_path: str, data: bytes) -> Tuple[str, bool]:
    ext = os.path.splitext(rel_path)[1].lower()
    if ext in SKILL_TEXT_EXTENSIONS and b"\x00" not in data:
        try:
            data.decode("utf-8")
            mime = {
                ".md": "text/markdown; charset=utf-8",
                ".markdown": "text/markdown; charset=utf-8",
                ".json": "application/json; charset=utf-8",
                ".yaml": "text/yaml; charset=utf-8",
                ".yml": "text/yaml; charset=utf-8",
                ".py": "text/x-python; charset=utf-8",
                ".ps1": "text/plain; charset=utf-8",
                ".sh": "text/x-shellscript; charset=utf-8",
                ".toml": "application/toml; charset=utf-8",
                ".html": "text/html; charset=utf-8",
                ".htm": "text/html; charset=utf-8",
                ".css": "text/css; charset=utf-8",
                ".js": "text/javascript; charset=utf-8",
                ".ts": "text/typescript; charset=utf-8",
                ".xml": "application/xml; charset=utf-8",
                ".svg": "image/svg+xml",
            }.get(ext, "text/plain; charset=utf-8")
            return mime, True
        except UnicodeDecodeError:
            pass
    guessed, _ = mimetypes.guess_type(rel_path)
    return (guessed or "application/octet-stream"), False


def _parse_yaml_frontmatter(md_text: str) -> Dict[str, Any]:
    """Minimal zero-dependency YAML frontmatter parser for SKILL.md."""
    text = md_text.lstrip("\ufeff")
    if not text.startswith("---"):
        return {}
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return {}
    end_idx = None
    for idx in range(1, len(lines)):
        if lines[idx].strip() in ("---", "..."):
            end_idx = idx
            break
    if end_idx is None:
        return {}

    fm: Dict[str, Any] = {}
    i = 1
    while i < end_idx:
        raw = lines[i]
        stripped = raw.strip()
        i += 1
        if not stripped or stripped.startswith("#") or ":" not in raw:
            continue
        if raw.startswith((" ", "\t")):
            continue
        key, val = raw.split(":", 1)
        key = key.strip()
        val = val.strip()
        if not key:
            continue
        if val in ("|", "|-", "|+", ">", ">-", ">+"):
            block: List[str] = []
            while i < end_idx and (lines[i].startswith((" ", "\t")) or not lines[i].strip()):
                block.append(lines[i].strip())
                i += 1
            joiner = "\n" if val.startswith("|") else " "
            fm[key] = joiner.join(b for b in block if b).strip()
        elif val == "":
            items: List[str] = []
            while i < end_idx and lines[i].strip().startswith("- "):
                items.append(lines[i].strip()[2:].strip().strip("\"'"))
                i += 1
            fm[key] = items if items else ""
        elif val.startswith("[") and val.endswith("]"):
            inner = val[1:-1].strip()
            fm[key] = [p.strip().strip("\"'") for p in inner.split(",") if p.strip()] if inner else []
        else:
            fm[key] = val.strip("\"'")
    return fm


def _resolve_skill_target_dir(
    target: Optional[str],
    dir_arg: Optional[str],
    *,
    default_target: Optional[str] = None,
    prefer_blender_default: bool = False,
) -> Path:
    eff_target = (target or "").strip().lower() or None
    if eff_target == "custom":
        if not dir_arg:
            raise RuntimeError("`--target custom` 需要同时指定 `--dir <路径>`")
        return Path(dir_arg).expanduser().resolve() if not _is_reparse_or_symlink(Path(dir_arg).expanduser()) else Path(dir_arg).expanduser()
    if eff_target in SKILL_CLIENT_TARGETS and SKILL_CLIENT_TARGETS[eff_target]:
        subdir = Path(SKILL_CLIENT_TARGETS[eff_target] or "")
        if dir_arg:
            base = Path(dir_arg).expanduser()
            if len(base.parts) >= 2 and tuple(p.lower() for p in base.parts[-2:]) == tuple(
                p.lower() for p in subdir.parts[-2:]
            ):
                return base
            return base / subdir
        return Path.cwd() / subdir
    if dir_arg:
        return Path(dir_arg).expanduser()
    if default_target and default_target in SKILL_CLIENT_TARGETS and SKILL_CLIENT_TARGETS[default_target]:
        return Path.cwd() / Path(SKILL_CLIENT_TARGETS[default_target] or "")
    if prefer_blender_default:
        cwd_skills = Path.cwd() / ".agents" / "skills"
        if cwd_skills.is_dir():
            return cwd_skills
        ws_skills = Path(r"f:\blender\.agents\skills")
        if ws_skills.is_dir():
            return ws_skills
        return cwd_skills
    return Path.cwd() / ".agents" / "skills"


def _normalize_sync_server_key(server_url: Optional[str]) -> str:
    raw = str(server_url or "").strip()
    if not raw:
        return "default"
    parts = urllib.parse.urlsplit(raw)
    if not parts.scheme or not parts.hostname:
        return raw.rstrip("/").lower()
    scheme = parts.scheme.lower()
    host = parts.hostname.lower()
    port = parts.port
    default_port = 80 if scheme == "http" else (443 if scheme == "https" else None)
    if ":" in host:
        host = f"[{host}]"
    netloc = host if (port is None or port == default_port) else f"{host}:{port}"
    path = parts.path.rstrip("/")
    return f"{scheme}://{netloc}{path}"


def _load_sync_state(root: Path, server_url: Optional[str] = None) -> Dict[str, Any]:
    server_key = _normalize_sync_server_key(server_url)
    state_path = root / SKILL_SYNC_STATE_FILE
    if not os.path.lexists(state_path):
        return {"version": 2, "skills": {}, "_serverKey": server_key, "_servers": {}}
    if _is_reparse_or_symlink(state_path):
        raise RuntimeError(f"拒绝读取符号链接同步状态文件: {state_path}")
    try:
        data = json.loads(state_path.read_text(encoding="utf-8"))
    except Exception:
        return {"version": 2, "skills": {}, "_serverKey": server_key, "_servers": {}}
    if not isinstance(data, dict):
        return {"version": 2, "skills": {}, "_serverKey": server_key, "_servers": {}}

    servers_raw = data.get("servers")
    if isinstance(servers_raw, dict):
        servers: Dict[str, Any] = {}
        for k, v in servers_raw.items():
            if isinstance(v, dict) and isinstance(v.get("skills"), dict):
                servers[_normalize_sync_server_key(str(k))] = {
                    "updatedAt": v.get("updatedAt"),
                    "skills": dict(v.get("skills") or {}),
                }
        cur_skills = dict((servers.get(server_key) or {}).get("skills") or {})
        return {"version": 2, "skills": cur_skills, "_serverKey": server_key, "_servers": servers}

    # Legacy v1 format (top-level "skills" without "servers"): only migrate/read when baseUrl matches.
    servers = {}
    legacy_skills = data.get("skills")
    legacy_url = data.get("baseUrl") or data.get("serverUrl")
    if isinstance(legacy_skills, dict) and legacy_url:
        legacy_key = _normalize_sync_server_key(str(legacy_url))
        servers[legacy_key] = {
            "updatedAt": data.get("updatedAt"),
            "skills": dict(legacy_skills),
        }
        if server_url and legacy_key == server_key:
            return {
                "version": 2,
                "skills": dict(legacy_skills),
                "_serverKey": server_key,
                "_servers": servers,
            }
    return {"version": 2, "skills": {}, "_serverKey": server_key, "_servers": servers}


def _save_sync_state(root: Path, state: Dict[str, Any], server_url: Optional[str] = None) -> None:
    if os.path.lexists(root) and _is_reparse_or_symlink(root):
        raise RuntimeError(f"拒绝写入符号链接/联接点根目录: {root}")
    state_path = _assert_safe_under_root(root, SKILL_SYNC_STATE_FILE)
    now = _utc_now_iso()
    server_key = _normalize_sync_server_key(server_url) if server_url else str(state.get("_serverKey") or "default")
    existing_servers = state.get("_servers")
    servers: Dict[str, Any] = dict(existing_servers) if isinstance(existing_servers, dict) else {}
    # Refresh from disk to avoid clobbering concurrent entries written for other servers
    if os.path.lexists(state_path) and not _is_reparse_or_symlink(state_path):
        try:
            disk = json.loads(state_path.read_text(encoding="utf-8"))
            if isinstance(disk, dict) and isinstance(disk.get("servers"), dict):
                for k, v in disk["servers"].items():
                    nk = _normalize_sync_server_key(str(k))
                    if nk != server_key and nk not in servers and isinstance(v, dict) and isinstance(v.get("skills"), dict):
                        servers[nk] = v
        except Exception:
            pass
    servers[server_key] = {
        "updatedAt": now,
        "skills": dict(state.get("skills") or {}),
    }
    doc = {
        "version": 2,
        "updatedAt": now,
        "servers": servers,
    }
    payload = (json.dumps(doc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    _atomic_write_bytes(state_path, payload)


def _scan_local_skill_dir(skill_dir: Path, slug: str) -> Dict[str, Any]:
    """Scan a single local skill directory safely (skipping VCS/cache/junk, refusing symlinks)."""
    if os.path.lexists(skill_dir) and _is_reparse_or_symlink(skill_dir):
        raise RuntimeError(f"拒绝扫描符号链接/目录联接 skill 目录: {skill_dir}")
    files: List[Dict[str, Any]] = []
    file_sha256: Dict[str, str] = {}
    b3_entries: List[Tuple[str, str, int]] = []
    all_b3_ok = True
    skill_md_text = ""

    def _walk(cur: Path, rel_prefix: str) -> None:
        nonlocal all_b3_ok, skill_md_text
        try:
            entries = sorted(os.scandir(cur), key=lambda e: e.name)
        except OSError as exc:
            raise RuntimeError(f"无法读取 skill 目录 {cur}: {exc}") from exc
        for entry in entries:
            rel = f"{rel_prefix}/{entry.name}" if rel_prefix else entry.name
            ep = Path(entry.path)
            is_dir_entry = False
            try:
                is_link = _is_reparse_or_symlink(ep)
                is_dir_entry = entry.is_dir(follow_symlinks=False)
            except OSError:
                continue
            if is_dir_entry and entry.name in SKILL_SKIP_DIRS:
                continue
            if not is_dir_entry and _should_skip_skill_rel_path(rel):
                continue
            if is_link:
                raise RuntimeError(f"拒绝访问 skill 内符号链接或目录联接 (junction): {ep}")
            if is_dir_entry:
                _walk(ep, rel)
                continue
            if not entry.is_file(follow_symlinks=False):
                continue
            norm_rel = _validate_skill_rel_path(rel)
            _assert_safe_under_root(skill_dir, norm_rel)
            raw = ep.read_bytes()
            sha = _sha256_bytes(raw)
            b3 = _try_blake3_bytes(raw)
            if b3 is not None:
                b3_entries.append((norm_rel, b3, len(raw)))
            else:
                all_b3_ok = False
            mime, is_text = _guess_mime_and_text(norm_rel, raw)
            is_exec = False
            if os.name != "nt":
                try:
                    is_exec = bool(os.lstat(ep).st_mode & 0o111)
                except OSError:
                    pass
            elif norm_rel.lower().endswith(".sh"):
                is_exec = True
            file_sha256[norm_rel] = sha
            rec: Dict[str, Any] = {
                "relPath": norm_rel,
                "rawSize": len(raw),
                "sha256": sha,
                "mimeType": mime,
                "isText": is_text,
                "isExecutable": is_exec,
                "_rawBytes": raw,
            }
            if b3 is not None:
                rec["blake3Hash"] = b3
            if is_text:
                txt = raw.decode("utf-8")
                rec["contentText"] = txt
                if norm_rel == "SKILL.md":
                    skill_md_text = txt
            else:
                rec["contentBase64"] = base64.b64encode(raw).decode("ascii")
            files.append(rec)

    _walk(skill_dir, "")
    frontmatter = _parse_yaml_frontmatter(skill_md_text) if skill_md_text else {}
    content_hash = _compute_skill_content_hash_b3(b3_entries) if (all_b3_ok and files) else None
    return {
        "slug": slug,
        "path": str(skill_dir),
        "files": files,
        "fileSha256": file_sha256,
        "contentHash": content_hash,
        "totalBytes": sum(f["rawSize"] for f in files),
        "frontmatter": frontmatter,
        "skillMd": skill_md_text,
    }


def _scan_local_skills_root(
    root: Path,
    *,
    only_slug: Optional[str] = None,
    include_agents_md: bool = False,
) -> Dict[str, Dict[str, Any]]:
    result: Dict[str, Dict[str, Any]] = {}
    if not os.path.lexists(root):
        return result
    if _is_reparse_or_symlink(root):
        raise RuntimeError(f"拒绝扫描符号链接/目录联接 skill 根目录: {root}")
    for entry in sorted(os.scandir(root), key=lambda e: e.name):
        if entry.name in SKILL_SKIP_DIRS or entry.name.startswith("."):
            continue
        ep = Path(entry.path)
        if _is_reparse_or_symlink(ep):
            if only_slug and entry.name == only_slug:
                raise RuntimeError(f"拒绝访问符号链接/目录联接 skill 目录: {ep}")
            continue
        if not entry.is_dir(follow_symlinks=False):
            continue
        slug = entry.name
        if not SKILL_SLUG_RE.match(slug):
            continue
        if only_slug and slug != only_slug:
            continue
        if not (ep / "SKILL.md").is_file() and not _is_reparse_or_symlink(ep / "SKILL.md"):
            continue
        result[slug] = _scan_local_skill_dir(ep, slug)

    if include_agents_md and (only_slug is None or only_slug == "workspace-agents-md"):
        candidates = [root.parent.parent / "AGENTS.md", Path.cwd() / "AGENTS.md"]
        for cand in candidates:
            if cand.is_file() and not _is_reparse_or_symlink(cand):
                raw = cand.read_bytes()
                txt = raw.decode("utf-8", errors="replace")
                if not txt.lstrip("\ufeff").startswith("---"):
                    synth = (
                        "---\n"
                        "name: workspace-agents-md\n"
                        "description: Workspace AGENTS.md instructions synced from local repo\n"
                        "---\n\n"
                        + txt
                    )
                else:
                    synth = txt
                s_bytes = synth.encode("utf-8")
                b3 = _try_blake3_bytes(s_bytes)
                rec: Dict[str, Any] = {
                    "relPath": "SKILL.md",
                    "rawSize": len(s_bytes),
                    "sha256": _sha256_bytes(s_bytes),
                    "mimeType": "text/markdown; charset=utf-8",
                    "isText": True,
                    "isExecutable": False,
                    "contentText": synth,
                    "_rawBytes": s_bytes,
                }
                if b3 is not None:
                    rec["blake3Hash"] = b3
                result["workspace-agents-md"] = {
                    "slug": "workspace-agents-md",
                    "path": str(cand),
                    "files": [rec],
                    "fileSha256": {"SKILL.md": rec["sha256"]},
                    "contentHash": _compute_skill_content_hash_b3([("SKILL.md", b3, len(s_bytes))]) if b3 else None,
                    "totalBytes": len(s_bytes),
                    "frontmatter": _parse_yaml_frontmatter(synth),
                    "skillMd": synth,
                }
                break
    return result


def _classify_skill_sync_state(
    local: Optional[Dict[str, Any]],
    remote: Optional[Dict[str, Any]],
    base: Optional[Dict[str, Any]],
) -> Tuple[str, bool, bool]:
    """Return (status, local_modified, remote_modified)."""
    if local is not None and remote is None:
        return "local_only", True, False
    if remote is not None and local is None:
        return "remote_only", False, True
    if local is None or remote is None:
        return "in_sync", False, False

    rem_hash = str(remote.get("contentHash") or "")
    rem_rev = int(remote.get("currentRevisionNo") or 0)
    loc_b3_hash = local.get("contentHash")
    if loc_b3_hash and rem_hash and loc_b3_hash == rem_hash:
        return "in_sync", False, False

    if isinstance(base, dict) and base.get("fileSha256") is not None:
        base_files = base.get("fileSha256") or {}
        base_hash = str(base.get("contentHash") or "")
        base_rev = int(base.get("revisionNo") or 0)
        local_mod = (local.get("fileSha256") or {}) != base_files
        remote_mod = (rem_hash != base_hash) or (rem_rev != base_rev)
        if not local_mod and not remote_mod:
            return "in_sync", False, False
        if local_mod and not remote_mod:
            return "local_ahead", True, False
        if remote_mod and not local_mod:
            return "remote_ahead", False, True
        return "conflict", True, True

    return "conflict", True, True


def _backup_skill_file(target_root: Path, slug: str, rel_path: str, backup_stamp: str) -> Path:
    src = _assert_safe_under_root(target_root, f"{slug}/{rel_path}")
    backup_rel = f"{SKILL_BACKUP_DIR}/{slug}.{backup_stamp}/{rel_path}"
    dest = _assert_safe_under_root(target_root, backup_rel)
    dest.parent.mkdir(parents=True, exist_ok=True)
    raw = src.read_bytes()
    _atomic_write_bytes(dest, raw)
    return dest


def _cmd_skills_list(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {}
    if getattr(args, "scope", None):
        params["scope"] = args.scope
    if getattr(args, "q", None):
        params["q"] = args.q
    if getattr(args, "include_deleted", False):
        params["includeDeleted"] = "true"
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skills?{qs}" if qs else "/api/v2/skills")
    if args.json:
        _print_json(data)
        return 0
    skills = (data or {}).get("skills") or []
    print(f"# SQL 技能库 ({len(skills)} 项) @ {client.base_url}")
    if not skills:
        print("  (无匹配技能)")
        return 0
    print("| Slug | 名称 | Scope | 修订 | 文件数 | 大小 | 描述 |")
    print("| --- | --- | --- | ---: | ---: | ---: | --- |")
    for s in skills:
        desc = str(s.get("description") or "").replace("|", "\\|").replace("\n", " ")[:48]
        print(
            f"| `{s.get('slug', '-')}` | {s.get('name', '-')} | {s.get('scope', 'global')} | "
            f"r{s.get('currentRevisionNo', 0)} | {s.get('fileCount', 0)} | "
            f"{_fmt_bytes(s.get('totalBytes'))} | {desc} |"
        )
    return 0


def _cmd_skills_search(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {"q": args.query}
    if getattr(args, "scope", None):
        params["scope"] = args.scope
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skills?{qs}")
    if args.json:
        _print_json(data)
        return 0
    skills = (data or {}).get("skills") or []
    print(f"# 技能检索 `{args.query}` ({len(skills)} 命中)")
    for s in skills:
        mt = f" [{s['matchType']}]" if s.get("matchType") else ""
        sc = f" score={s['score']:.2f}" if isinstance(s.get("score"), (int, float)) else ""
        print(
            f"  - `{s.get('slug', '-')}` ({s.get('scope', 'global')}, r{s.get('currentRevisionNo', 0)}){mt}{sc}: "
            f"{s.get('name', '-')} — {str(s.get('description') or '')[:80]}"
        )
    return 0


def _cmd_skills_show(client: ApiClient, args: argparse.Namespace) -> int:
    slug = _validate_skill_slug(args.slug)
    enc_slug = urllib.parse.quote(slug, safe="")
    if getattr(args, "file", None):
        rel = _validate_skill_rel_path(args.file)
        qs = urllib.parse.urlencode({"path": rel})
        raw, ctype, headers = client.request_bytes_with_headers("GET", f"/api/v2/skills/{enc_slug}/file?{qs}")
        is_text = ctype.startswith("text/") or "json" in ctype or "xml" in ctype or "yaml" in ctype or "toml" in ctype
        if not is_text and os.path.splitext(rel)[1].lower() in SKILL_TEXT_EXTENSIONS and b"\x00" not in raw:
            try:
                raw.decode("utf-8")
                is_text = True
            except UnicodeDecodeError:
                is_text = False
        if args.json:
            out: Dict[str, Any] = {
                "slug": slug,
                "path": rel,
                "contentType": ctype,
                "rawSize": len(raw),
                "etag": headers.get("etag"),
                "revisionNo": headers.get("x-skill-revision-no"),
                "contentHash": headers.get("x-skill-hash"),
            }
            if is_text:
                out["contentText"] = raw.decode("utf-8", errors="replace")
            else:
                out["contentBase64"] = base64.b64encode(raw).decode("ascii")
            _print_json(out)
            return 0
        if is_text:
            print(raw.decode("utf-8", errors="replace"), end="")
        else:
            print(f"[Binary file] {slug}/{rel} ({ctype}, {_fmt_bytes(len(raw))})")
        return 0

    data = client.request("GET", f"/api/v2/skills/{enc_slug}")
    if args.json:
        _print_json(data)
        return 0
    sk = data.get("skill") or {}
    files = data.get("files") or []
    revs = data.get("revisions") or []
    print(f"# Skill: {sk.get('name', slug)} (`{sk.get('slug', slug)}`)")
    print(
        f"  Scope: {sk.get('scope', 'global')} | 修订: r{sk.get('currentRevisionNo', 0)} | "
        f"文件: {sk.get('fileCount', len(files))} ({_fmt_bytes(sk.get('totalBytes'))}) | "
        f"Hash: {sk.get('contentHash', '-')}"
    )
    if sk.get("description"):
        print(f"  描述: {sk['description']}")
    if files:
        print("\n## 文件清单")
        for f in files:
            print(f"  - {f.get('relPath', '-')} ({_fmt_bytes(f.get('rawSize'))})")
    if revs:
        print(f"\n## 修订历史 ({len(revs)})")
        for r in revs[:10]:
            print(
                f"  - r{r.get('revisionNo', 0)} `{str(r.get('contentHash') or '')[:10]}` "
                f"{str(r.get('createdAt') or '')[:19]} | {r.get('changelog') or '-'}"
            )
    if data.get("skillMd"):
        print("\n## SKILL.md\n" + str(data["skillMd"]).rstrip())
    return 0


def _fetch_skill_manifest(client: ApiClient, scope: Optional[str] = None) -> Dict[str, Dict[str, Any]]:
    params: Dict[str, str] = {}
    if scope:
        params["scope"] = scope
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skills/manifest?{qs}" if qs else "/api/v2/skills/manifest")
    out: Dict[str, Dict[str, Any]] = {}
    for entry in (data or {}).get("skills") or []:
        if isinstance(entry, dict) and entry.get("slug"):
            out[str(entry["slug"])] = entry
    return out


def _cmd_skills_diff(client: ApiClient, args: argparse.Namespace) -> int:
    root = _resolve_skill_target_dir(
        getattr(args, "target", None),
        getattr(args, "dir", None),
        prefer_blender_default=True,
    )
    only_slug = _validate_skill_slug(args.slug) if getattr(args, "slug", None) else None
    local_map = _scan_local_skills_root(root, only_slug=only_slug)
    remote_map = _fetch_skill_manifest(client, scope=getattr(args, "scope", None))
    if only_slug:
        remote_map = {k: v for k, v in remote_map.items() if k == only_slug}
    sync_state = _load_sync_state(root, client.base_url)
    base_skills = sync_state.get("skills") or {}

    all_slugs = sorted(set(local_map.keys()) | set(remote_map.keys()))
    rows: List[Dict[str, Any]] = []
    counts: Dict[str, int] = {}
    for slug in all_slugs:
        status, loc_mod, rem_mod = _classify_skill_sync_state(
            local_map.get(slug),
            remote_map.get(slug),
            base_skills.get(slug),
        )
        counts[status] = counts.get(status, 0) + 1
        loc = local_map.get(slug)
        rem = remote_map.get(slug)
        base = base_skills.get(slug) or {}
        rows.append(
            {
                "slug": slug,
                "status": status,
                "localModified": loc_mod,
                "remoteModified": rem_mod,
                "localFiles": len(loc["files"]) if loc else 0,
                "localBytes": loc["totalBytes"] if loc else 0,
                "baseRevisionNo": base.get("revisionNo"),
                "remoteRevisionNo": rem.get("currentRevisionNo") if rem else None,
                "remoteHash": rem.get("contentHash") if rem else None,
                "remoteScope": rem.get("scope") if rem else None,
            }
        )

    payload = {
        "root": str(root),
        "counts": counts,
        "skills": rows,
    }
    if args.json:
        _print_json(payload)
        return 0

    print(f"# 技能三方同步差异 ({root}) vs {client.base_url}")
    if not rows:
        print("  (本地与远端均无技能)")
        return 0
    summary = ", ".join(f"{k}={v}" for k, v in sorted(counts.items()))
    print(f"  汇总: {summary}")
    print("| Slug | 状态 | 本地文件 | 基线修订 | 远端修订 | Scope |")
    print("| --- | --- | ---: | ---: | ---: | --- |")
    for r in rows:
        b_rev = f"r{r['baseRevisionNo']}" if r["baseRevisionNo"] is not None else "-"
        rm_rev = f"r{r['remoteRevisionNo']}" if r["remoteRevisionNo"] is not None else "-"
        print(
            f"| `{r['slug']}` | {r['status']} | {r['localFiles']} | {b_rev} | {rm_rev} | {r['remoteScope'] or '-'} |"
        )
    return 0


def _cmd_skills_push(client: ApiClient, args: argparse.Namespace) -> int:
    root = _resolve_skill_target_dir(
        getattr(args, "target", None),
        getattr(args, "dir", None),
        prefer_blender_default=True,
    )
    only_slug = _validate_skill_slug(args.slug) if getattr(args, "slug", None) else None
    local_map = _scan_local_skills_root(
        root,
        only_slug=only_slug,
        include_agents_md=bool(getattr(args, "include_agents_md", False)),
    )
    if only_slug and only_slug not in local_map:
        raise RuntimeError(f"在 {root} 中未找到技能 `{only_slug}`（需含 SKILL.md）")

    remote_map = _fetch_skill_manifest(client, scope=None)
    sync_state = _load_sync_state(root, client.base_url)
    base_skills = sync_state.setdefault("skills", {})
    source_node = getattr(args, "source_node", None) or socket.gethostname() or "cli-node"
    scope = getattr(args, "scope", None) or "blender-workspace"
    changelog = getattr(args, "changelog", None) or ""
    force = bool(getattr(args, "force", False))
    dry_run = bool(getattr(args, "dry_run", False))

    results: List[Dict[str, Any]] = []
    conflicts: List[Dict[str, Any]] = []
    pushed = 0
    skipped = 0

    for slug in sorted(local_map.keys()):
        local = local_map[slug]
        remote = remote_map.get(slug)
        base = base_skills.get(slug)
        status, loc_mod, rem_mod = _classify_skill_sync_state(local, remote, base)

        if status == "in_sync" and not force:
            skipped += 1
            results.append({"slug": slug, "status": "skipped_unchanged", "revisionNo": remote.get("currentRevisionNo") if remote else 0})
            continue
        if status == "conflict" and not force:
            conflicts.append(
                {
                    "slug": slug,
                    "reason": "both_modified" if (base and rem_mod) else "untracked_remote_exists",
                    "baseRevisionNo": base.get("revisionNo") if isinstance(base, dict) else None,
                    "remoteRevisionNo": remote.get("currentRevisionNo") if remote else None,
                    "remoteHash": remote.get("contentHash") if remote else None,
                }
            )
            results.append({"slug": slug, "status": "conflict"})
            continue

        if dry_run:
            results.append(
                {
                    "slug": slug,
                    "status": "would_push",
                    "scope": scope,
                    "fileCount": len(local["files"]),
                    "totalBytes": local["totalBytes"],
                    "previousStatus": status,
                }
            )
            pushed += 1
            continue

        files_payload: List[Dict[str, Any]] = []
        raw_by_b3: Dict[str, bytes] = {}
        for f in local["files"]:
            item: Dict[str, Any] = {
                "relPath": f["relPath"],
                "rawSize": f["rawSize"],
                "mimeType": f["mimeType"],
                "isText": f["isText"],
                "isExecutable": f["isExecutable"],
            }
            if f.get("blake3Hash"):
                item["blake3Hash"] = f["blake3Hash"]
                raw_by_b3[f["blake3Hash"]] = f["_rawBytes"]
            if f["isText"]:
                item["contentText"] = f["contentText"]
            else:
                item["contentBase64"] = f["contentBase64"]
            files_payload.append(item)

        skill_req: Dict[str, Any] = {
            "slug": slug,
            "scope": scope,
            "changelog": changelog,
            "files": files_payload,
        }
        if not force and isinstance(base, dict) and base.get("revisionNo") is not None:
            skill_req["expectedRevisionNo"] = int(base["revisionNo"])
            if base.get("contentHash"):
                skill_req["expectedContentHash"] = str(base["contentHash"])

        push_body: Dict[str, Any] = {
            "sourceNode": source_node,
            "force": force,
            "skills": [skill_req],
        }
        try:
            resp = client.request("POST", "/api/v2/skills/sync/push", payload=push_body)
        except ApiHttpError as exc:
            if exc.status_code == 409 and (exc.error_code == "SKILL_CONFLICT" or not exc.error_code):
                conflicts.append({"slug": slug, "reason": "server_conflict", "detail": exc.payload or str(exc)})
                results.append({"slug": slug, "status": "conflict"})
                continue
            raise

        res_list = (resp or {}).get("results") or []
        r0 = res_list[0] if res_list else {"slug": slug, "status": "pushed"}

        # Two-step fallback if server asks for missing CAS blobs
        if r0.get("status") == "needs_blobs" and r0.get("missingBlobs"):
            for mh in r0["missingBlobs"]:
                blob_bytes = raw_by_b3.get(mh)
                if blob_bytes is None:
                    raise RuntimeError(f"服务端要求缺失的 BLAKE3 对象 `{mh}`，但本地无法计算对应内容")
                client.request_raw("PUT", f"/api/blobs/{urllib.parse.quote(mh, safe='')}", data=blob_bytes, content_type="application/octet-stream")
            resp2 = client.request("POST", "/api/v2/skills/sync/push", payload=push_body)
            res_list2 = (resp2 or {}).get("results") or []
            r0 = res_list2[0] if res_list2 else r0

        st_val = r0.get("status", "pushed")
        if st_val in ("pushed", "unchanged"):
            base_skills[slug] = {
                "revisionNo": int(r0.get("revisionNo") or (remote.get("currentRevisionNo") if remote else 0) or 0),
                "contentHash": str(r0.get("contentHash") or (remote.get("contentHash") if remote else "") or ""),
                "scope": scope,
                "syncedAt": _utc_now_iso(),
                "fileSha256": dict(local["fileSha256"]),
            }
            if st_val == "pushed":
                pushed += 1
            else:
                skipped += 1
        results.append(r0)

    if not dry_run:
        _save_sync_state(root, sync_state, client.base_url)

    out = {
        "ok": len(conflicts) == 0,
        "dryRun": dry_run,
        "root": str(root),
        "scope": scope,
        "pushed": pushed,
        "skipped": skipped,
        "conflicts": conflicts,
        "results": results,
    }
    if args.json:
        _print_json(out)
        return 0 if not conflicts else 1

    tag = "[DRY-RUN] " if dry_run else ""
    print(
        f"{tag}技能推送完成 ({root} -> {client.base_url}): "
        f"推送 {pushed} | 跳过未变 {skipped} | 冲突 {len(conflicts)}"
    )
    for r in results:
        if r.get("status") in ("pushed", "would_push"):
            rev = f" r{r['revisionNo']}" if r.get("revisionNo") is not None else ""
            print(f"  + `{r['slug']}` [{r['status']}{rev}] ({r.get('fileCount', '-')} 文件)")
    for c in conflicts:
        print(f"  [CONFLICT] `{c['slug']}` ({c.get('reason')}) — 加 `--force` 可强制覆盖")
    return 0 if not conflicts else 1


def _cmd_skills_pull(client: ApiClient, args: argparse.Namespace) -> int:
    target = getattr(args, "target", None) or ("custom" if getattr(args, "dir", None) else "antigravity")
    root = _resolve_skill_target_dir(target, getattr(args, "dir", None), default_target="antigravity")
    only_slug = _validate_skill_slug(args.slug) if getattr(args, "slug", None) else None
    dry_run = bool(getattr(args, "dry_run", False))
    force = bool(getattr(args, "force", False))

    if os.path.lexists(root) and _is_reparse_or_symlink(root):
        raise RuntimeError(f"拒绝拉取到符号链接/目录联接根目录: {root}")

    remote_map = _fetch_skill_manifest(client, scope=getattr(args, "scope", None))
    if only_slug:
        if only_slug not in remote_map:
            raise RuntimeError(f"远端技能库中未找到 `{only_slug}`")
        remote_map = {only_slug: remote_map[only_slug]}

    sync_state = _load_sync_state(root, client.base_url)
    base_skills = sync_state.setdefault("skills", {})
    backup_stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")

    pulled = 0
    skipped = 0
    deleted_total = 0
    backups_created: List[str] = []
    conflicts: List[Dict[str, Any]] = []
    results: List[Dict[str, Any]] = []

    for slug in sorted(remote_map.keys()):
        _validate_skill_slug(slug)
        remote = remote_map[slug]
        skill_dir = _assert_safe_under_root(root, slug)
        local = _scan_local_skill_dir(skill_dir, slug) if os.path.lexists(skill_dir) else None
        base = base_skills.get(slug)
        status, loc_mod, rem_mod = _classify_skill_sync_state(local, remote, base)

        if status == "in_sync" and not force:
            skipped += 1
            results.append({"slug": slug, "status": "skipped_in_sync", "revisionNo": remote.get("currentRevisionNo", 0)})
            continue
        if status == "local_ahead" and not force:
            skipped += 1
            conflicts.append({"slug": slug, "reason": "local_modified", "remoteRevisionNo": remote.get("currentRevisionNo", 0)})
            results.append({"slug": slug, "status": "skipped_local_modified"})
            continue
        if status == "conflict" and not force:
            conflicts.append(
                {
                    "slug": slug,
                    "reason": "both_modified" if (base and rem_mod) else "untracked_local_exists",
                    "localModified": loc_mod,
                    "remoteModified": rem_mod,
                    "remoteRevisionNo": remote.get("currentRevisionNo", 0),
                }
            )
            results.append({"slug": slug, "status": "conflict"})
            continue

        rem_files = remote.get("files") or []
        if not rem_files:
            enc_slug = urllib.parse.quote(slug, safe="")
            detail = client.request("GET", f"/api/v2/skills/{enc_slug}")
            rem_files = detail.get("files") or []

        # Validate every target path up-front before touching disk
        validated_files: List[Tuple[str, Dict[str, Any], Path]] = []
        for rf in rem_files:
            rel = _validate_skill_rel_path(str(rf.get("relPath") or ""))
            dest = _assert_safe_under_root(root, f"{slug}/{rel}")
            validated_files.append((rel, rf, dest))

        if dry_run:
            pulled += 1
            results.append(
                {
                    "slug": slug,
                    "status": "would_pull",
                    "targetDir": str(skill_dir),
                    "fileCount": len(validated_files),
                    "revisionNo": remote.get("currentRevisionNo", 0),
                    "previousStatus": status,
                }
            )
            continue

        enc_slug = urllib.parse.quote(slug, safe="")
        new_sha256: Dict[str, str] = {}
        written_count = 0
        deleted_files: List[str] = []
        skill_backed_up = False
        for rel, rf, dest in validated_files:
            qs = urllib.parse.urlencode({"path": rel})
            raw, _, _ = client.request_bytes_with_headers("GET", f"/api/v2/skills/{enc_slug}/file?{qs}")
            new_sha = _sha256_bytes(raw)
            new_sha256[rel] = new_sha
            if os.path.lexists(dest):
                if _is_reparse_or_symlink(dest):
                    raise RuntimeError(f"拒绝覆盖符号链接/联接点文件: {dest}")
                existing_raw = dest.read_bytes()
                if _sha256_bytes(existing_raw) != new_sha:
                    bp = _backup_skill_file(root, slug, rel, backup_stamp)
                    backups_created.append(str(bp))
                    skill_backed_up = True
            _atomic_write_bytes(dest, raw, is_executable=bool(rf.get("isExecutable")))
            written_count += 1

        # Remove stale files that were deleted/renamed remotely (backed up before unlink)
        stale_rels: set[str] = set(((base or {}).get("fileSha256") or {}).keys()) - set(new_sha256.keys())
        if force and local is not None:
            stale_rels |= set((local.get("fileSha256") or {}).keys()) - set(new_sha256.keys())
        skill_dir_real = os.path.normcase(os.path.realpath(str(skill_dir)))
        for old_rel in sorted(stale_rels):
            norm_old = _validate_skill_rel_path(str(old_rel))
            old_path = _assert_safe_under_root(root, f"{slug}/{norm_old}")
            if not os.path.lexists(old_path):
                continue
            if _is_reparse_or_symlink(old_path):
                raise RuntimeError(f"拒绝删除符号链接/联接点文件: {old_path}")
            if old_path.is_file():
                bp = _backup_skill_file(root, slug, norm_old, backup_stamp)
                backups_created.append(str(bp))
                skill_backed_up = True
                old_path.unlink()
                deleted_files.append(norm_old)
                deleted_total += 1
                cur_dir = old_path.parent
                while True:
                    cur_real = os.path.normcase(os.path.realpath(str(cur_dir)))
                    if cur_real == skill_dir_real or not cur_real.startswith(skill_dir_real + os.sep):
                        break
                    if _is_reparse_or_symlink(cur_dir):
                        break
                    try:
                        cur_dir.rmdir()
                    except OSError:
                        break
                    cur_dir = cur_dir.parent

        base_skills[slug] = {
            "revisionNo": int(remote.get("currentRevisionNo") or 0),
            "contentHash": str(remote.get("contentHash") or ""),
            "scope": str(remote.get("scope") or "global"),
            "syncedAt": _utc_now_iso(),
            "fileSha256": new_sha256,
        }
        pulled += 1
        results.append(
            {
                "slug": slug,
                "status": "pulled",
                "targetDir": str(skill_dir),
                "fileCount": written_count,
                "deletedFiles": deleted_files,
                "revisionNo": remote.get("currentRevisionNo", 0),
                "backedUp": skill_backed_up,
            }
        )

    if not dry_run and pulled > 0:
        _save_sync_state(root, sync_state, client.base_url)

    out = {
        "ok": len(conflicts) == 0,
        "dryRun": dry_run,
        "target": target,
        "root": str(root),
        "pulled": pulled,
        "skipped": skipped,
        "deleted": deleted_total,
        "backupsCreated": backups_created,
        "conflicts": conflicts,
        "results": results,
    }
    if args.json:
        _print_json(out)
        return 0 if not conflicts else 1

    tag = "[DRY-RUN] " if dry_run else ""
    print(
        f"{tag}技能拉取完成 ({target} -> {root}): "
        f"拉取 {pulled} | 跳过 {skipped} | 备份 {len(backups_created)} 文件 | 冲突 {len(conflicts)}"
    )
    for r in results:
        if r.get("status") in ("pulled", "would_pull"):
            bk = " (已备份)" if r.get("backedUp") else ""
            print(f"  ↓ `{r['slug']}` r{r.get('revisionNo', 0)} ({r.get('fileCount', 0)} 文件){bk}")
    for c in conflicts:
        print(f"  [CONFLICT] `{c['slug']}` ({c.get('reason')}) — 加 `--force` 可备份后强制覆盖")
    return 0 if not conflicts else 1


def _cmd_lessons_search(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {
        "q": args.query,
        "limit": str(int(args.limit)),
        "includeGlobal": "false" if getattr(args, "no_global", False) else "true",
    }
    if getattr(args, "scope", None):
        params["scope"] = args.scope
    if getattr(args, "tier", None):
        params["tier"] = args.tier
    if getattr(args, "status", None):
        params["status"] = args.status
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skill-lessons?{qs}")
    if args.json:
        _print_json(data)
        return 0
    lessons = (data or {}).get("lessons") or []
    print(f"# 经验检索 `{args.query}` ({len(lessons)} 命中)")
    for ls in lessons:
        mt = f" [{ls['matchType']}]" if ls.get("matchType") else ""
        print(
            f"  - `{ls.get('id', '-')}` [{ls.get('tier', 'memory')}/{ls.get('scope', 'global')}]{mt} "
            f"{ls.get('title', '-')}"
        )
        if ls.get("problem"):
            print(f"      问题: {str(ls['problem'])[:100]}")
        if ls.get("solution"):
            print(f"      方案: {str(ls['solution'])[:120]}")
    return 0


def _cmd_lessons_record(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {
        "title": args.title,
        "problem": args.problem,
        "solution": args.solution,
        "scope": args.scope or "global",
        "tier": args.tier or "memory",
    }
    if args.error_sig:
        body["errorSignature"] = args.error_sig
    if args.tags:
        body["tags"] = [t.strip() for t in args.tags.split(",") if t.strip()]
    if getattr(args, "signal_type", None):
        body["signalType"] = args.signal_type
    if getattr(args, "confidence", None) is not None:
        body["confidence"] = float(args.confidence)
    if getattr(args, "source_node", None):
        body["sourceNode"] = args.source_node
    data = client.request("POST", "/api/v2/skill-lessons", payload=body)
    if args.json:
        _print_json(data)
        return 0
    if data.get("writtenDirectly"):
        ls = data.get("lesson") or {}
        print(f"经验已直接写入 memory: `{ls.get('id', '-')}` {ls.get('title', args.title)}")
    else:
        cand = data.get("candidate") or {}
        print(
            f"经验已进入待审候选队列 ({body['tier']}): `{cand.get('id', '-')}` "
            f"{cand.get('title', args.title)} (出现次数: {cand.get('occurrenceCount', 1)})"
        )
    return 0


def _cmd_lessons_candidates(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {}
    if getattr(args, "scope", None):
        params["scope"] = args.scope
    if getattr(args, "status", None):
        params["status"] = args.status
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skill-lessons/candidates?{qs}" if qs else "/api/v2/skill-lessons/candidates")
    if args.json:
        _print_json(data)
        return 0
    cands = (data or {}).get("candidates") or []
    print(f"# 经验候选队列 ({len(cands)})")
    for c in cands:
        print(
            f"  - `{c.get('id', '-')}` [{c.get('status', 'pending')}/{c.get('recommendedTier', '-')}] "
            f"x{c.get('occurrenceCount', 1)} | {c.get('title', '-')}"
        )
    return 0


def _cmd_lessons_review(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.candidate_id.strip(), safe="")
    body: Dict[str, Any] = {"action": args.action}
    if getattr(args, "target_tier", None):
        body["targetTier"] = args.target_tier
    if getattr(args, "note", None):
        body["note"] = args.note
    if getattr(args, "actor_node", None):
        body["actorNode"] = args.actor_node
    data = client.request("POST", f"/api/v2/skill-lessons/candidates/{cid}/review", payload=body)
    if args.json:
        _print_json(data)
        return 0
    cand = data.get("candidate") or {}
    ls = data.get("lesson") or {}
    extra = f" -> 晋升为 `{ls.get('id')}` ({ls.get('tier')})" if ls.get("id") else ""
    print(f"审核完成: `{cand.get('id', args.candidate_id)}` -> {cand.get('status', args.action)}{extra}")
    return 0


def _cmd_lessons_budget(client: ApiClient, args: argparse.Namespace) -> int:
    params: Dict[str, str] = {}
    if getattr(args, "scope", None):
        params["scope"] = args.scope
    qs = urllib.parse.urlencode(params)
    data = client.request("GET", f"/api/v2/skill-lessons/budget?{qs}" if qs else "/api/v2/skill-lessons/budget")
    if args.json:
        _print_json(data)
        return 0
    lim = int(data.get("aggregateTokenLimit") or 20000)
    used = int(data.get("totalEstimatedTokens") or 0)
    pct = (used / lim * 100.0) if lim > 0 else 0.0
    flag = "OVER_BUDGET" if data.get("overBudget") else ("WARN" if data.get("warn") else "OK")
    print(
        f"[{flag}] 上下文 Token 预算 (scope={data.get('scope', 'all')}): "
        f"{used:,} / {lim:,} tokens ({pct:.1f}%) | {_fmt_bytes(data.get('totalBytes'))}"
    )
    for item in (data.get("items") or [])[:25]:
        over = " [OVER]" if item.get("overFileLimit") else ""
        print(
            f"  - [{item.get('kind', '-')}] `{item.get('slug') or item.get('title', '-')}`: "
            f"{_fmt_bytes(item.get('bytes'))} (~{item.get('estimatedTokens', 0)} tok){over}"
        )
    return 0


def _cmd_mirror_status(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("GET", "/api/v2/mirror/status")
    if args.json:
        _print_json(data)
        return 0
    print(f"# 边缘镜像状态 @ {client.base_url}")
    print(
        f"  节点: {data.get('nodeName', '-')} (`{data.get('nodeId', '-')}`) | "
        f"模式: {data.get('mode', '-')} | 启用: {data.get('enabled', False)} | "
        f"运行中: {data.get('running', False)}"
    )
    print(
        f"  远端: {data.get('remoteUrl') or '(未配置)'} | "
        f"间隔: {data.get('syncIntervalMins', 0)} 分钟 | "
        f"上次同步: {data.get('lastSyncAt') or '-'} (ok={data.get('lastSyncOk', '-')})"
    )
    print(
        f"  占位提交: {data.get('pendingPlaceholders', 0)} | "
        f"远端元数据 Stub: {data.get('remoteStubs', 0)} | "
        f"缓存: {_fmt_bytes(data.get('cacheBytes'))} / {_fmt_bytes(data.get('maxCacheBytes'))} "
        f"({data.get('cachedBlobs', 0)} blobs, pinned={data.get('pinnedCount', 0)})"
    )
    if data.get("lastSyncError"):
        print(f"  [LAST_ERROR] {data['lastSyncError']}")
    return 0


def _cmd_mirror_config(client: ApiClient, args: argparse.Namespace) -> int:
    mut_attrs = (
        "mode",
        "enabled",
        "remote_url",
        "remote_token",
        "clear_remote_token",
        "node_name",
        "interval_mins",
        "upload_mode",
        "max_cache_gb",
        "auto_hydrate",
        "auto_sync_skills",
        "sync_thumbnails",
        "sync_glb_previews",
        "pin_character",
        "unpin_character",
        "pin_asset",
        "unpin_asset",
        "pin_branch",
        "unpin_branch",
    )
    has_mutation = any(
        (getattr(args, a, None) is not None and getattr(args, a, None) is not False and getattr(args, a, None) != [])
        for a in mut_attrs
    )
    current = client.request("GET", "/api/v2/mirror/config")
    if args.show or not has_mutation:
        if args.json:
            _print_json(current)
            return 0
        tok_state = current.get("remoteTokenMask") if current.get("remoteTokenSet") else "(未设置)"
        print(f"# 边缘镜像配置 @ {client.base_url}")
        print(
            f"  节点: {current.get('nodeName', '-')} (`{current.get('nodeId', '-')}`) | "
            f"模式: {current.get('mode', 'standalone')} | 启用: {current.get('enabled', False)}"
        )
        print(f"  远端: {current.get('remoteUrl') or '(未配置)'} | Token: {tok_state}")
        print(
            f"  周期: {current.get('syncIntervalMins', 0)} min | "
            f"缓存上限: {_fmt_bytes(current.get('maxCacheBytes'))} | "
            f"按需拉取: {current.get('autoHydrateOnDemand', False)} | "
            f"技能同步: {current.get('syncSkills', True)}"
        )
        if current.get("pinnedAssetIds"):
            print(f"  置顶资产: {', '.join(str(x) for x in current['pinnedAssetIds'])}")
        if current.get("pinnedBranches"):
            print(f"  置顶分支: {', '.join(str(x) for x in current['pinnedBranches'])}")
        if current.get("pinnedCharacters"):
            print(f"  置顶角色: {', '.join(str(x) for x in current['pinnedCharacters'])}")
        return 0

    body = dict(current) if isinstance(current, dict) else {}
    # Never echo back masked placeholder as literal token unless caller supplied --remote-token
    body.pop("remoteTokenSet", None)
    body.pop("remoteTokenMask", None)
    body["remoteToken"] = ""
    if args.mode is not None:
        body["mode"] = args.mode
    if args.enabled is not None:
        body["enabled"] = _parse_bool_arg(args.enabled)
    if args.remote_url is not None:
        body["remoteUrl"] = args.remote_url
    if args.remote_token is not None:
        body["remoteToken"] = args.remote_token
    if args.clear_remote_token:
        body["clearRemoteToken"] = True
        body["remoteToken"] = ""
    if args.node_name is not None:
        body["nodeName"] = args.node_name
    if args.interval_mins is not None:
        body["syncIntervalMins"] = int(args.interval_mins)
    if args.upload_mode is not None:
        raw_mode = str(args.upload_mode).strip()
        body["uploadMode"] = "placeholder_first" if raw_mode == "placeholder_then_sync" else raw_mode
    if args.max_cache_gb is not None:
        body["maxCacheBytes"] = int(float(args.max_cache_gb) * (1024 ** 3))
    if args.auto_hydrate is not None:
        body["autoHydrateOnDemand"] = _parse_bool_arg(args.auto_hydrate)
    if args.auto_sync_skills is not None:
        body["syncSkills"] = _parse_bool_arg(args.auto_sync_skills)
    if args.sync_thumbnails is not None:
        body["syncThumbnails"] = _parse_bool_arg(args.sync_thumbnails)
    if args.sync_glb_previews is not None:
        body["syncGlbPreviews"] = _parse_bool_arg(args.sync_glb_previews)

    pinned_assets = list(body.get("pinnedAssetIds") or [])
    for a in args.pin_asset or []:
        if a not in pinned_assets:
            pinned_assets.append(a)
    for a in args.unpin_asset or []:
        pinned_assets = [x for x in pinned_assets if x != a]
    body["pinnedAssetIds"] = pinned_assets

    pinned_branches = list(body.get("pinnedBranches") or [])
    for b in args.pin_branch or []:
        if b not in pinned_branches:
            pinned_branches.append(b)
    for b in args.unpin_branch or []:
        pinned_branches = [x for x in pinned_branches if x != b]
    body["pinnedBranches"] = pinned_branches

    if args.pin_character or args.unpin_character:
        pinned_chars = list(body.get("pinnedCharacters") or [])
        for c in args.pin_character or []:
            if c not in pinned_chars:
                pinned_chars.append(c)
        for c in args.unpin_character or []:
            pinned_chars = [x for x in pinned_chars if x != c]
        body["pinnedCharacters"] = pinned_chars

    updated = client.request("PUT", "/api/v2/mirror/config", payload=body)
    if args.json:
        _print_json(updated)
        return 0
    print(
        f"镜像配置已更新: node={updated.get('nodeName', body.get('nodeName', '-'))} | "
        f"mode={updated.get('mode', body.get('mode', '-'))} | "
        f"interval={updated.get('syncIntervalMins', body.get('syncIntervalMins', 0))}m"
    )
    return 0


def _cmd_mirror_sync(client: ApiClient, args: argparse.Namespace) -> int:
    hydrate_pinned = not bool(getattr(args, "no_hydrate_pinned", False))
    if getattr(args, "hydrate_pinned", False):
        hydrate_pinned = True
    body: Dict[str, Any] = {
        "direction": args.direction,
        "includeSkills": not bool(getattr(args, "no_skills", False)),
        "hydratePinned": hydrate_pinned,
    }
    data = client.request("POST", "/api/v2/mirror/sync", payload=body)
    if args.json:
        _print_json(data)
        return 0
    print(f"镜像同步已完成 (direction={body['direction']}): {json.dumps(data, ensure_ascii=False)}")
    return 0


def _cmd_mirror_hydrate(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    data = client.request("POST", f"/api/v2/mirror/hydrate/{cid}", payload={})
    if args.json:
        _print_json(data)
        return 0
    print(
        f"本体拉取完成 (Hydrate): `{data.get('commitId', args.commit_id)}` -> {data.get('syncState', 'complete')} | "
        f"文件 {data.get('hydratedFiles', 0)} | 下载 {data.get('downloadedBlobs', 0)} blobs / "
        f"{data.get('downloadedChunks', 0)} chunks ({_fmt_bytes(data.get('downloadedBytes'))})"
    )
    return 0


def _cmd_mirror_evict(client: ApiClient, args: argparse.Namespace) -> int:
    body: Dict[str, Any] = {"dryRun": bool(args.dry_run)}
    if args.target_gb is not None:
        body["targetBytes"] = int(float(args.target_gb) * (1024 ** 3))
    data = client.request("POST", "/api/v2/mirror/evict", payload=body)
    if args.json:
        _print_json(data)
        return 0
    tag = "[DRY-RUN] " if data.get("dryRun") else ""
    print(
        f"{tag}LRU 缓存回收: 释放 {_fmt_bytes(data.get('freedBytes'))} | "
        f"清理 {data.get('evictedBlobs', 0)} blobs / {data.get('evictedChunks', 0)} chunks | "
        f"降级 Stub 提交 {data.get('demotedCommits', 0)} | "
        f"剩余缓存 {_fmt_bytes(data.get('remainingCacheBytes'))}"
    )
    return 0


def _cmd_placeholders_list(client: ApiClient, args: argparse.Namespace) -> int:
    data = client.request("GET", "/api/v2/sync/placeholders")
    if args.json:
        _print_json(data)
        return 0
    items = (data or {}).get("placeholders") or []
    print(f"# 活动占位提交 ({len(items)}) @ {client.base_url}")
    if not items:
        print("  (当前无待上传/上传中占位提交)")
        return 0
    for p in items:
        print(
            f"  - `{p.get('commitId', '-')}` [{p.get('syncState', '-')}] "
            f"{p.get('characterName', '-')}/{p.get('variantName', '-')} "
            f"({p.get('branchName', 'main')} {p.get('versionLabel', '-')}) | "
            f"文件 {p.get('uploadedFiles', 0)}/{p.get('totalFiles', 0)} | "
            f"{_fmt_bytes(p.get('uploadedBytes'))}/{_fmt_bytes(p.get('totalBytes'))} | "
            f"来源 {p.get('originNodeName') or p.get('originNodeId') or '-'}"
        )
    return 0


def _cmd_placeholders_cancel(client: ApiClient, args: argparse.Namespace) -> int:
    cid = urllib.parse.quote(args.commit_id.strip(), safe="")
    data = client.request("DELETE", f"/api/v2/sync/placeholder/{cid}")
    if args.json:
        _print_json(data)
        return 0
    restored = f" | 恢复头指针 -> `{data['restoredHeadId']}`" if data.get("restoredHeadId") else ""
    print(f"已取消占位提交: `{data.get('commitId', args.commit_id)}`{restored}")
    return 0


def _add_common_flags(p: argparse.ArgumentParser, suppress_defaults: bool = False) -> None:
    d_url = argparse.SUPPRESS if suppress_defaults else None
    d_bool = argparse.SUPPRESS if suppress_defaults else False
    d_timeout = argparse.SUPPRESS if suppress_defaults else 60.0
    p.add_argument(
        "--url",
        default=d_url,
        help=f"Model Vault API 地址（默认 env MODEL_VAULT_API_URL 或 {DEFAULT_NAS_URL}）",
    )
    p.add_argument(
        "--local",
        action="store_true",
        default=d_bool,
        help=f"快捷连接本地 Windows 桥接 ({DEFAULT_LOCAL_URL})",
    )
    p.add_argument(
        "--token",
        default=d_url,
        help="API 访问令牌（默认 env MODEL_VAULT_API_TOKEN）",
    )
    p.add_argument(
        "--json",
        action="store_true",
        default=d_bool,
        help="输出完整 UTF-8 JSON 而非紧凑摘要",
    )
    p.add_argument(
        "--timeout",
        type=float,
        default=d_timeout,
        help="HTTP 超时秒数（默认 60）",
    )
    p.add_argument(
        "--local-models-root",
        dest="local_models_root",
        default=d_url,
        help=f"NAS /data/models 对应的 Windows SMB 根路径（默认 env MODEL_VAULT_LOCAL_MODELS_ROOT 或 {DEFAULT_LOCAL_MODELS_ROOT}）",
    )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="mvault.py",
        description="3D 角色模型版本管理器 CLI（默认连 ARM64 NAS http://192.168.31.77:17420，--local 连本机桥接）",
    )
    _add_common_flags(parser, suppress_defaults=False)

    sub_common = argparse.ArgumentParser(add_help=False)
    _add_common_flags(sub_common, suppress_defaults=True)

    sub = parser.add_subparsers(dest="command", required=True)

    # health
    p_health = sub.add_parser("health", parents=[sub_common], help="检查服务端健康状态与路径")
    p_health.set_defaults(func=_cmd_health)

    # library
    p_lib = sub.add_parser("library", parents=[sub_common], help="查看角色/皮肤/变体库及去重统计")
    p_lib.add_argument("--character", default=None, help="按角色名子串筛选（如 安克雷奇）")
    p_lib.add_argument("--search", default=None, help="按角色/皮肤/变体/路径关键词筛选")
    p_lib.add_argument("--limit", type=int, default=40, help="最多显示变体行数（0 为不限，默认 40）")
    p_lib.set_defaults(func=_cmd_library)

    # scan
    p_scan = sub.add_parser("scan", parents=[sub_common], help="只读扫描工作区发现模型变体")
    p_scan.add_argument("--workspace-root", dest="workspace_root", default=None, help="可选工作区路径覆盖")
    p_scan.set_defaults(func=_cmd_scan)

    # detail
    p_det = sub.add_parser("detail", parents=[sub_common], help="查看变体版本时间线与关联文件")
    p_det.add_argument("variant_id", help="变体 ID")
    p_det.add_argument("--files", action="store_true", help="展开关联文件清单")
    p_det.set_defaults(func=_cmd_detail)

    # snapshot
    p_snap = sub.add_parser("snapshot", parents=[sub_common], help="为变体创建去重历史快照")
    p_snap.add_argument("variant_id", help="变体 ID")
    p_snap.add_argument("-m", "--message", required=True, help="版本变更说明")
    p_snap.add_argument("--branch", default="main", help="分支名（默认 main）")
    p_snap.add_argument("--label", default=None, help="可选版本标签（如 v1.4；省略自动递增）")
    p_snap.add_argument("--release", action="store_true", help="标记为正式版")
    p_snap.add_argument("--push-nas", dest="push_nas", action="store_true", help="创建后立即去重推送至 NAS")
    p_snap.add_argument("--nas-url", dest="nas_url", default=None, help=f"目标 NAS 地址（默认 {DEFAULT_NAS_URL}）")
    p_snap.add_argument(
        "--mark-shadow-synced",
        dest="mark_shadow_synced",
        action="store_true",
        help="若当前为 export_shadow 分支，提交后同步对齐上游 sourceCommitId 并写入 exported_from 依赖",
    )
    p_snap.add_argument(
        "--synced-source-commit-id",
        dest="synced_source_commit_id",
        default=None,
        help="配合 --mark-shadow-synced 指定对齐的上游源提交 ID（省略则取上游当前 HEAD）",
    )
    p_snap.add_argument(
        "--generate-glb-preview",
        dest="generate_glb_preview",
        action="store_true",
        help="在带 Blender 的桌面端为本提交的 .blend 文件非致命生成 CAS GLB 预览侧车",
    )
    p_snap.set_defaults(func=_cmd_snapshot)

    # compare
    p_cmp = sub.add_parser("compare", parents=[sub_common], help="对比两版本的 PMX 结构与文件差异")
    p_cmp.add_argument("from_id", help="基线版本 ID（旧）")
    p_cmp.add_argument("to_id", help="目标版本 ID（新）")
    p_cmp.set_defaults(func=_cmd_compare)

    # push
    p_push = sub.add_parser("push", parents=[sub_common], help="将本地快照增量去重推送至 NAS")
    p_push.add_argument("version_id", help="本地版本 ID")
    p_push.add_argument("--nas-url", dest="nas_url", default=None, help=f"目标 NAS 地址（--local 时默认 {DEFAULT_NAS_URL}）")
    p_push.add_argument("--nas-token", dest="nas_token", default=None, help="目标 NAS 访问令牌（可选）")
    p_push.set_defaults(func=_cmd_push)

    # pull
    p_pull = sub.add_parser("pull", parents=[sub_common], help="从 NAS 拉取版本到本地（可选恢复）")
    p_pull.add_argument("version_id", help="NAS 远端版本 ID")
    p_pull.add_argument("--nas-url", dest="nas_url", default=None, help=f"源 NAS 地址（--local 时默认 {DEFAULT_NAS_URL}）")
    p_pull.add_argument("--nas-token", dest="nas_token", default=None, help="源 NAS 访问令牌（可选）")
    p_pull.add_argument("--target-dir", dest="target_dir", default=None, help="可选恢复目标目录")
    p_pull.add_argument(
        "--no-safety-backup",
        dest="no_safety_backup",
        action="store_true",
        help="跳过恢复前自动安全备份（不推荐）",
    )
    p_pull.set_defaults(func=_cmd_pull)

    # export
    p_exp = sub.add_parser("export", parents=[sub_common], help="导出干净的模型发布包（目录或 ZIP）")
    p_exp.add_argument("version_id", help="版本 ID")
    p_exp.add_argument("--out", default=None, help="导出目录路径（省略使用仓库默认 exports/）")
    p_exp.add_argument("--zip", action="store_true", help="打包为 .zip 压缩包")
    p_exp.add_argument("--include-blend", dest="include_blend", action="store_true", help="同时包含 .blend 源文件")
    p_exp.add_argument("--no-readme", dest="no_readme", action="store_true", help="不生成 README.txt")
    p_exp.set_defaults(func=_cmd_export)

    # thumbs
    p_th = sub.add_parser("thumbs", parents=[sub_common], help="生成或刷新模型缩略图")
    p_th.add_argument("--variant", default=None, help="可选指定变体 ID（省略刷新全库缺失项）")
    p_th.add_argument("--mode", choices=("auto", "fast", "blender"), default="auto", help="缩略图策略")
    p_th.add_argument("--force", action="store_true", help="强制重新生成已有缩略图")
    p_th.set_defaults(func=_cmd_thumbs)

    # verify
    p_ver = sub.add_parser("verify", parents=[sub_common], help="校验全库 CAS 仓库完整性")
    p_ver.set_defaults(func=_cmd_verify)

    # verify-commit (v2 server-side hash verification, zero download bandwidth)
    p_vc = sub.add_parser(
        "verify-commit",
        parents=[sub_common],
        help="在服务端直接流式重算指定提交的 BLAKE3 哈希与 manifestDigest（无需下载回拉；可加 --compare-local 与本机比对）",
    )
    p_vc.add_argument("commit_id", help="待校验的提交 / 版本 ID")
    p_vc.add_argument(
        "--mode",
        choices=("full", "fast"),
        default="full",
        help="校验模式：full=磁盘解压流式重算完整 BLAKE3（默认），fast=仅检存在性与字节长度（不验证哈希）",
    )
    p_vc.add_argument("--concurrency", type=int, default=None, help="服务端校验并发线程数（1..4，默认自适应）")
    p_vc.add_argument("--path", dest="only_paths", action="append", default=None, help="可选仅校验指定相对路径（可重复）")
    p_vc.add_argument(
        "--compare-local",
        dest="compare_local",
        default=None,
        help="可选传入本机提交 ID，自动向本机桥接发起同模式校验并逐文件核对 manifestDigest 与实际 BLAKE3",
    )
    p_vc.add_argument("--local-url", dest="local_url", default=None, help=f"本机桥接地址（默认 {DEFAULT_LOCAL_URL}）")
    p_vc.add_argument("--local-token", dest="local_token", default=None, help="本机桥接令牌（可选）")
    p_vc.set_defaults(func=_cmd_verify_commit)

    # organize
    p_org = sub.add_parser("organize", parents=[sub_common], help="重命名、改标签或移动变体到指定角色/皮肤")
    p_org.add_argument("variant_id", help="变体 ID")
    p_org.add_argument("--name", default=None, help="新的变体显示名称")
    p_org.add_argument("--character", default=None, help="目标角色名（不存在自动创建）")
    p_org.add_argument("--skin", default=None, help="目标皮肤名（不存在自动创建）")
    p_org.add_argument("--work-dir", dest="work_dir", default=None, help="更新工作目录路径")
    p_org.add_argument("--tags", default=None, help="逗号分隔的标签列表（如 睡衣,PMX,Blender）")
    p_org.set_defaults(func=_cmd_organize)

    # set-thumb
    p_st = sub.add_parser("set-thumb", parents=[sub_common], help="上传本地 PNG/JPG/WebP 作为变体封面缩略图")
    p_st.add_argument("variant_id", help="变体 ID")
    p_st.add_argument("image_path", help="本地封面图片路径（只读上传）")
    p_st.set_defaults(func=_cmd_set_thumb)

    # prune-empty
    p_pr = sub.add_parser("prune-empty", parents=[sub_common], help="清理所有 0 版本的空变体及空皮肤/角色")
    p_pr.set_defaults(func=_cmd_prune_empty)

    # graph (v2)
    p_gr = sub.add_parser("graph", parents=[sub_common], help="查看 v2 资产分支、标签与提交 DAG 图")
    p_gr.add_argument("asset_id", help="资产 ID 或旧变体 ID")
    p_gr.set_defaults(func=_cmd_graph)

    # branch (v2)
    p_br = sub.add_parser("branch", parents=[sub_common], help="从任意历史提交创建轻量分支指针（0 字节新增）")
    p_br.add_argument("asset_id", help="资产 ID 或旧变体 ID")
    p_br.add_argument("name", help="分支名（如 实验/发片优化）")
    p_br.add_argument("--from", dest="from_commit", required=True, help="基线历史提交 ID")
    p_br.add_argument("--protected", action="store_true", help="设为受保护分支")
    p_br.set_defaults(func=lambda c, a: _cmd_create_ref(c, a, "branch"))

    # tag (v2)
    p_tg = sub.add_parser("tag", parents=[sub_common], help="为指定历史提交打轻量标签指针")
    p_tg.add_argument("asset_id", help="资产 ID 或旧变体 ID")
    p_tg.add_argument("name", help="标签名（如 release-v2.0）")
    p_tg.add_argument("--from", dest="from_commit", required=True, help="目标提交 ID")
    p_tg.add_argument("--protected", action="store_true", help="设为受保护正式标签")
    p_tg.set_defaults(func=lambda c, a: _cmd_create_ref(c, a, "tag"))

    # download-plan (v2)
    p_dp = sub.add_parser("download-plan", parents=[sub_common], help="预览冻结的 v2 版本下载计划（大小/依赖/冲突）")
    p_dp.add_argument("asset_id", help="资产 ID 或旧变体 ID")
    p_dp.add_argument("commit_id", help="锁定的提交/版本 ID")
    p_dp.add_argument(
        "--scope",
        choices=("single", "with_dependencies", "full_project", "compare_ab", "release_package"),
        default="full_project",
        help="下载范围（默认 full_project）",
    )
    p_dp.add_argument("--compare-with", dest="compare_with", default=None, help="scope=compare_ab 时的对比提交 ID")
    p_dp.add_argument("--file-id", dest="file_ids", action="append", default=None, help="单文件下载时指定 fileId（可重复）")
    p_dp.add_argument("--format", choices=("zip", "raw"), default="zip", help="输出格式（zip 或 raw，默认 zip）")
    p_dp.add_argument("--no-manifest", dest="no_manifest", action="store_true", help="不在压缩包内写入 manifest.json")
    p_dp.set_defaults(func=_cmd_download_plan)

    # download (v2)
    p_dl = sub.add_parser("download", parents=[sub_common], help="按冻结计划或版本直接流式下载离线归档并校验哈希")
    p_dl.add_argument("asset_id", nargs="?", default=None, help="资产 ID 或旧变体 ID（未传 --plan 时必填）")
    p_dl.add_argument("commit_id", nargs="?", default=None, help="锁定的提交/版本 ID（未传 --plan 时必填）")
    p_dl.add_argument("--plan", default=None, help="已预览的冻结 planId")
    p_dl.add_argument("--out", required=True, help="明确的输出文件路径或目标目录")
    p_dl.add_argument(
        "--scope",
        choices=("single", "with_dependencies", "full_project", "compare_ab", "release_package"),
        default="full_project",
        help="自动规划时的下载范围（默认 full_project）",
    )
    p_dl.add_argument("--compare-with", dest="compare_with", default=None, help="scope=compare_ab 时的对比提交 ID")
    p_dl.add_argument("--file-id", dest="file_ids", action="append", default=None, help="单文件下载时指定 fileId")
    p_dl.add_argument("--format", choices=("zip", "raw"), default="zip", help="输出格式（zip 或 raw）")
    p_dl.add_argument("--no-manifest", dest="no_manifest", action="store_true", help="不在压缩包内写入 manifest.json")
    p_dl.add_argument("--allow-incomplete", dest="allow_incomplete", action="store_true", help="缺失依赖时仍继续下载原件")
    p_dl.set_defaults(func=_cmd_download)

    # ws-status (v2 M2W)
    p_wss = sub.add_parser("ws-status", parents=[sub_common], help="查看个人工作区副本状态、待提交改动与 Outbox")
    p_wss.add_argument("workspace_id", help="工作区 ID")
    p_wss.set_defaults(func=_cmd_ws_status)

    # ws-submit (v2 M2W)
    p_wsub = sub.add_parser("ws-submit", parents=[sub_common], help="从工作区基线合成部分/全量提交并入队推送")
    p_wsub.add_argument("workspace_id", help="工作区 ID")
    p_wsub.add_argument("-m", "--message", required=True, help="提交变更说明")
    p_wsub.add_argument("--copy", dest="copy_id", default=None, help="可选工作副本 ID")
    p_wsub.add_argument("--asset", dest="asset_id", default=None, help="可选资产 ID")
    p_wsub.add_argument("--branch", default=None, help="可选目标分支")
    p_wsub.add_argument("--label", default=None, help="可选版本标签")
    p_wsub.add_argument("--path", dest="paths", action="append", default=None, help="仅提交指定相对路径（可重复）")
    p_wsub.add_argument("--delete", dest="deletes", action="append", default=None, help="明确确认删除的相对路径（可重复）")
    p_wsub.add_argument("--expected-head", dest="expected_head", default=None, help="乐观并发基线头提交 ID")
    p_wsub.add_argument("--idempotency-key", dest="idempotency_key", default=None, help="幂等提交键")
    p_wsub.add_argument("--release", action="store_true", help="标记为正式版")
    p_wsub.add_argument("--no-push", dest="no_push", action="store_true", help="仅本地提交，暂不推送到 NAS")
    p_wsub.set_defaults(func=_cmd_ws_submit)

    # storage-stats (v2 M3G)
    p_ss = sub.add_parser("storage-stats", parents=[sub_common], help="查看 M3G 全局分块与跨角色去重存储统计")
    p_ss.set_defaults(func=_cmd_storage_stats)

    # compat (v2 M4L)
    p_cp = sub.add_parser("compat", parents=[sub_common], help="预览归档 PMX 与 VMD 的骨骼/表情名称兼容性")
    p_cp.add_argument("--pmx-commit", dest="pmx_commit", required=True, help="PMX 所属提交 ID")
    p_cp.add_argument("--pmx-file", dest="pmx_file", default=None, help="可选 PMX 文件 ID（省略自动选主 PMX）")
    p_cp.add_argument("--vmd-commit", dest="vmd_commit", required=True, help="VMD 所属提交 ID")
    p_cp.add_argument("--vmd-file", dest="vmd_file", default=None, help="可选 VMD 文件 ID（省略自动选主 VMD）")
    p_cp.set_defaults(func=_cmd_compat)

    # parts-index (v2 M4)
    p_pi = sub.add_parser("parts-index", parents=[sub_common], help="触发 M4 只读部件索引（PMX 与 Blender 部件）")
    p_pi.add_argument("--commit", required=True, help="目标提交 ID")
    p_pi.add_argument("--file", default=None, help="可选文件 ID 或相对路径")
    p_pi.add_argument("--no-blend", dest="no_blend", action="store_true", help="跳过 Blender 后台索引")
    p_pi.set_defaults(func=_cmd_parts_index)

    # parts-search (v2 M4)
    p_ps = sub.add_parser(
        "parts-search",
        aliases=["part-search"],
        parents=[sub_common],
        help="检索 M4 部件衣柜（支持自定义槽位如 head/ears/tail、关键词/格式/角色）",
    )
    p_ps.add_argument("--q", "--query", dest="query", default=None, help="关键词筛选")
    p_ps.add_argument("--slot", default=None, help="槽位键筛选（支持内置与自定义槽位，如 head、body、hair、ears、tail）")
    p_ps.add_argument("--character", default=None, help="按角色名筛选")
    p_ps.add_argument("--format", choices=("pmx", "blend"), default=None, help="来源格式筛选")
    p_ps.add_argument("--level", choices=("L1", "L2", "L3"), default=None, help="提取成熟度筛选")
    p_ps.add_argument("--include-excluded", dest="include_excluded", action="store_true", help="包含已排除项")
    p_ps.set_defaults(func=_cmd_parts_search)

    # part-bind (v2 M4 manual curation / custom slot reassignment)
    p_pbind = sub.add_parser("part-bind", parents=[sub_common], help="更新部件绑定与槽位分类（支持自定义槽位如 head/ears/tail）")
    p_pbind.add_argument("part_id", help="部件 ID")
    p_pbind.add_argument("--slot", default=None, help="目标槽位键（如 head、body、hair、ears、tail）")
    p_pbind.add_argument("--display-name", dest="display_name", default=None, help="显示名称覆盖")
    p_pbind.add_argument("--part-asset-id", dest="part_asset_id", default=None, help="关联的 L2 部件资产 ID")
    p_pbind.add_argument("--group-key", dest="group_key", default=None, help="分组键")
    p_pbind.add_argument("--review-state", dest="review_state", choices=("auto", "confirmed", "excluded", "needs_rebind"), default=None)
    p_pbind.add_argument("--compatible-chars", dest="compatible_chars", default=None, help="逗号分隔兼容角色名")
    p_pbind.add_argument("--tags", default=None, help="逗号分隔标签")
    p_pbind.add_argument("--notes", default=None, help="备注说明")
    p_pbind.add_argument("--excluded", action="store_true", help="标记为已排除")
    p_pbind.add_argument("--include", action="store_true", help="取消排除")
    p_pbind.set_defaults(func=_cmd_part_bind)

    # part-slots (v2 custom part slot registry)
    p_slots = sub.add_parser("part-slots", parents=[sub_common], help="查看或配置可扩展部件槽位注册表（含内置 head 与自定义槽位）")
    p_slots.add_argument("slot_action", nargs="?", default="list", choices=("list", "add", "set-json"), help="操作：list / add / set-json")
    p_slots.add_argument("slots_json", nargs="?", default=None, help="set-json 时的 JSON 字符串或文件路径")
    p_slots.add_argument("--key", default=None, help="add 时的槽位键（如 ears、tail）")
    p_slots.add_argument("--label", default=None, help="add 时的中文显示名（如 兽耳）")
    p_slots.add_argument("--role", choices=VALID_PART_SLOT_ROLES, default=None, help="add 时的槽位角色：base / exclusive / multi")
    p_slots.add_argument("--keywords", default=None, help="add 时逗号分隔的分类关键词")
    p_slots.add_argument("--draw-order", dest="draw_order", type=int, default=None, help="add 时的默认绘制顺序")
    p_slots.set_defaults(func=_cmd_part_slots)

    # part-extract (v2 M7)
    p_pe = sub.add_parser("part-extract", parents=[sub_common], help="将已索引 L1 部件提取为独立 L2 部件资产")
    p_pe.add_argument("part_id", help="部件 ID")
    p_pe.add_argument("--name", default=None, help="独立部件显示名称")
    p_pe.add_argument("--branch", default=None, help="目标分支名（默认 main）")
    p_pe.add_argument("--include-blend", dest="include_blend", action="store_true", help="同时提取独立 .blend 部件")
    p_pe.set_defaults(func=_cmd_part_extract)

    # audio-pairings (v2 M5)
    p_ap = sub.add_parser("audio-pairings", parents=[sub_common], help="预览 M5 VMD 动作与 WAV 音频候选配对及偏移")
    p_ap.add_argument("--commit", required=True, help="动作/媒体提交 ID")
    p_ap.add_argument("--extra-audio-commit", dest="extra_audio_commits", action="append", default=None, help="附加音频提交 ID（可重复）")
    p_ap.set_defaults(func=_cmd_audio_pairings)

    # outfit-resolve (v2 M7/M8)
    p_or = sub.add_parser("outfit-resolve", parents=[sub_common], help="解析搭配依赖闭包、槽位冲突与 4D 兼容报告")
    p_or.add_argument("--name", default="Untitled Outfit", help="搭配名称")
    p_or.add_argument("--slot", dest="slot_specs", action="append", required=True, help="槽位绑定 slot:assetId:commitId（可重复）")
    p_or.add_argument("--output", dest="outputs", action="append", choices=("sources", "pmx", "blend"), default=None, help="期望评估的输出格式（可重复）")
    p_or.set_defaults(func=_cmd_outfit_resolve)

    # outfit-build (v2 M8)
    p_ob = sub.add_parser("outfit-build", parents=[sub_common], help="构建 L2/L3 搭配装配产物（sources/pmx/blend）")
    p_ob.add_argument("--outfit-commit", dest="outfit_commit", default=None, help="已保存的搭配提交 ID")
    p_ob.add_argument("--name", default=None, help="内联搭配名称（与 --slot 同用）")
    p_ob.add_argument("--slot", dest="slot_specs", action="append", default=None, help="内联槽位绑定 slot:assetId:commitId（可重复）")
    p_ob.add_argument("--format", choices=("sources", "pmx", "blend"), default="sources")
    p_ob.add_argument("--vmd-commit", dest="vmd_commit", default=None, help="可选联测 VMD 提交 ID")
    p_ob.add_argument("--save-as-asset", dest="save_as_asset", default=None, help="可选归档新搭配资产名称")
    p_ob.add_argument("--allow-texture-rewrite", dest="allow_texture_rewrite", action="store_true", help="允许自动重命名冲突贴图路径")
    p_ob.add_argument("--recipe-json", dest="recipe_json", default=None, help="AssemblyRecipeV1 JSON 字符串或文件路径")
    p_ob.add_argument("--assembly-mode", dest="assembly_mode", choices=VALID_ASSEMBLY_MODES, default=None, help="覆盖配方模式：free_compose / exact_restore / file_overlay")
    p_ob.set_defaults(func=_cmd_outfit_build)

    # verify-assembly (v2 Pass-2 Blender consistency / PMX integrity verification)
    p_va = sub.add_parser(
        "verify-assembly",
        parents=[sub_common],
        help="执行提交装配一致性二遍验收（驱动/形态键/姿态测试/参考 .blend 对比或 PMX 完整性校验）",
    )
    p_va.add_argument("commit_id", help="待验收的提交 / 版本 ID")
    p_va.add_argument("--file-id", dest="file_id", default=None, help="可选指定文件 ID")
    p_va.add_argument("--expect-object", dest="expect_objects", action="append", default=None, help="期望存在的对象名（可重复）")
    p_va.add_argument("--reference-commit", dest="reference_commit", default=None, help="参考对比提交 ID")
    p_va.add_argument("--reference-file", dest="reference_file", default=None, help="参考对比文件 ID")
    p_va.add_argument("--reference-blend", dest="reference_blend", default=None, help="本地参考 .blend 文件路径")
    p_va.add_argument("--pose-bones", dest="pose_bones", default=None, help="逗号分隔的姿态测试骨骼名")
    p_va.add_argument("--pose-bone", dest="pose_bone_list", action="append", default=None, help="姿态测试骨骼名（可重复）")
    p_va.add_argument("--max-vertex-delta", dest="max_vertex_delta", type=float, default=None, help="参考比对最大顶点 L2 误差容限（默认 1e-4）")
    p_va.add_argument("--no-check-drivers", dest="no_check_drivers", action="store_true", help="跳过驱动器完整性检查")
    p_va.add_argument("--no-check-shape-keys", dest="no_check_shape_keys", action="store_true", help="跳过形态键检查")
    p_va.set_defaults(func=_cmd_verify_assembly)

    # outfits (v2 Saved Assemblies)
    p_out = sub.add_parser("outfits", parents=[sub_common], help="列出已保存的搭配与演出工程及其槽位清单")
    p_out.add_argument("--kind", choices=("outfit", "scene"), default=None, help="按类型筛选（outfit 或 scene）")
    p_out.set_defaults(func=_cmd_outfits)

    # branch-parts (v2 Composable Branches)
    p_bp = sub.add_parser("branch-parts", parents=[sub_common], help="查看资产的派生分支部件配置、漂移状态与下游依赖")
    p_bp.add_argument("asset_id", help="资产 ID 或旧变体 ID")
    p_bp.set_defaults(func=_cmd_branch_parts)

    # branch-bind (v2 Composable Branches)
    p_bb = sub.add_parser("branch-bind", parents=[sub_common], help="绑定或更新非 main 分支的素体上游与部件层（或 --unbind 解绑）")
    p_bb.add_argument("asset_id", help="目标资产 ID")
    p_bb.add_argument("branch_name", nargs="?", default=None, help="派生分支名（如 hair/披发；--unbind 时可省略）")
    p_bb.add_argument("--base-asset", dest="base_asset", default=None, help="上游素体资产 ID（默认同资产）")
    p_bb.add_argument("--base-branch", dest="base_branch", default="main", help="上游素体分支名（默认 main）")
    p_bb.add_argument("--mode", choices=VALID_COMPOSE_MODES, default="auto", help="组合引擎模式（默认 auto）")
    p_bb.add_argument("--auto-sync", dest="auto_sync", action="store_true", help="素体推进时自动同步此分支（仅无冲突且宿主支持时）")
    p_bb.add_argument("--no-preserve-overlays", dest="no_preserve_overlays", action="store_true", help="不保留分支本地 overlay 覆盖文件")
    p_bb.add_argument(
        "--slot",
        dest="slot_specs",
        action="append",
        default=None,
        help="绑定部件槽位（可重复）：slot:assetId[@branch|#commitId] / slot:assetId:commitId / slot:l1:occId / slot:overlay:p1,p2",
    )
    p_bb.add_argument("--strip-materials", dest="strip_materials", default=None, help="逗号分隔需剔除的素体材质名（PMX 装配时）")
    p_bb.add_argument("--create-branch", dest="create_branch", action="store_true", help="若分支尚不存在则先从基线创建")
    p_bb.add_argument("--from", dest="from_commit", default=None, help="创建分支时的起始提交 ID")
    p_bb.add_argument("--auto-extract-l1", dest="auto_extract_l1", action="store_true", help="自动将 L1 部件提取为 L2 可复用部件")
    p_bb.add_argument("--run-initial-sync", dest="run_initial_sync", action="store_true", help="保存配置后立即执行一次初始合成提交")
    p_bb.add_argument(
        "--branch-role",
        dest="branch_role",
        choices=("source", "export_shadow"),
        default=None,
        help="分支角色：source（默认源工程派生）或 export_shadow（PMX 导出影子，强制禁止自动覆盖）",
    )
    p_bb.add_argument(
        "--source-commit-id",
        dest="source_commit_id",
        default=None,
        help="导出影子分支关联的上游 BL/MD 源提交 ID（写入 exported_from 依赖）",
    )
    p_bb.add_argument("--recipe-json", dest="recipe_json", default=None, help="AssemblyRecipeV1 JSON 字符串或文件路径")
    p_bb.add_argument("--assembly-mode", dest="assembly_mode", choices=VALID_ASSEMBLY_MODES, default=None, help="覆盖配方模式：free_compose / exact_restore / file_overlay")
    p_bb.add_argument("--unbind", default=None, help="解绑指定 compositionId（保留分支与提交历史）")
    p_bb.set_defaults(func=_cmd_branch_bind)

    # mark-shadow-synced (v2 PMX Export Shadow Branches)
    p_mss = sub.add_parser(
        "mark-shadow-synced",
        parents=[sub_common],
        help="手动登记 PMX 导出影子分支已按上游源提交重导并对齐",
    )
    p_mss.add_argument("composition_id", help="export_shadow 分支配置 ID（compositionId）")
    p_mss.add_argument("--source-commit-id", dest="source_commit_id", default=None, help="上游 BL/MD 源提交 ID（默认上游 HEAD）")
    p_mss.add_argument("--shadow-commit-id", dest="shadow_commit_id", default=None, help="影子分支提交 ID（默认影子 HEAD）")
    p_mss.add_argument("-m", "--message", default=None, help="可选对齐说明")
    p_mss.set_defaults(func=_cmd_mark_shadow_synced)

    # preview-sources (v2 Headless-safe 3D Preview Sources)
    p_pvs = sub.add_parser(
        "preview-sources",
        parents=[sub_common],
        help="查看提交的 3D 预览源（PMX、.blend+GLB 侧车、关联影子分支与上游源提交，无头安全）",
    )
    p_pvs.add_argument("commit_id", help="目标提交 / 版本 ID")
    p_pvs.set_defaults(func=_cmd_preview_sources)

    # generate-preview-glb (v2 Desktop-only .blend -> CAS .glb sidecar)
    p_gpg = sub.add_parser(
        "generate-preview-glb",
        parents=[sub_common],
        help="桌面端调用 Blender 为提交中的 .blend 生成（或复用）CAS 托管的 .glb 3D 预览侧车",
    )
    p_gpg.add_argument("commit_id", help="包含 .blend 文件的目标提交 ID")
    p_gpg.add_argument("--file-id", dest="file_id", default=None, help="可选指定 .blend fileId")
    p_gpg.add_argument("--force", action="store_true", help="强制重新生成已有 GLB 预览侧车")
    p_gpg.add_argument("--max-texture-size", dest="max_texture_size", type=int, default=None, help="可选最大贴图边长像素（0=不缩放）")
    p_gpg.add_argument("--image-format", dest="image_format", choices=("WEBP", "JPEG", "AUTO"), default=None, help="可选内嵌贴图格式")
    p_gpg.set_defaults(func=_cmd_generate_preview_glb)

    # branch-sync-preview (v2 Composable Branches)
    p_bsp = sub.add_parser("branch-sync-preview", parents=[sub_common], help="预览派生分支与上游素体/部件的同步差异、冲突与兼容性")
    p_bsp.add_argument("composition_id", help="分支配置 ID（compositionId）")
    p_bsp.add_argument("--mode", choices=VALID_COMPOSE_MODES, default=None, help="可选覆盖组合模式")
    p_bsp.add_argument("--allow-texture-rewrite", dest="allow_texture_rewrite", action="store_true", help="允许 PMX 装配时重命名冲突贴图路径")
    p_bsp.set_defaults(func=_cmd_branch_sync_preview)

    # branch-sync (v2 Composable Branches)
    p_bs = sub.add_parser("branch-sync", parents=[sub_common], help="执行派生分支同步，合成新提交（支持逐文件冲突裁决与级联同步）")
    p_bs.add_argument("composition_id", help="分支配置 ID（compositionId）")
    p_bs.add_argument("--mode", choices=VALID_COMPOSE_MODES, default=None, help="可选覆盖组合模式")
    p_bs.add_argument("-m", "--message", default=None, help="可选提交说明")
    p_bs.add_argument("--resolve", dest="resolutions", action="append", default=None, help="冲突裁决 relPath=base|branch（可重复）")
    p_bs.add_argument("--allow-texture-rewrite", dest="allow_texture_rewrite", action="store_true", help="允许 PMX 装配时重命名冲突贴图路径")
    p_bs.add_argument("--no-cascade", dest="no_cascade", action="store_true", help="不级联同步下游 autoSync 子分支")
    p_bs.add_argument("--recipe-json", dest="recipe_json", default=None, help="AssemblyRecipeV1 JSON 字符串或文件路径（作为 overrideRecipe 传递）")
    p_bs.add_argument("--assembly-mode", dest="assembly_mode", choices=VALID_ASSEMBLY_MODES, default=None, help="覆盖配方模式：free_compose / exact_restore / file_overlay")
    p_bs.set_defaults(func=_cmd_branch_sync)

    # branch-propagate (v2 Composable Branches)
    p_bpr = sub.add_parser("branch-propagate", parents=[sub_common], help="从素体分支一键拓扑批量同步所有或选中的派生分支")
    p_bpr.add_argument("asset_id", help="素体资产 ID")
    p_bpr.add_argument("--base-branch", dest="base_branch", default="main", help="上游素体分支名（默认 main）")
    p_bpr.add_argument("--comp-id", dest="comp_ids", action="append", default=None, help="仅同步指定 compositionId（可重复）")
    p_bpr.add_argument("--only-auto", dest="only_auto", action="store_true", help="仅同步开启了 autoSync 的派生分支")
    p_bpr.add_argument("-m", "--message", default=None, help="可选提交说明前缀")
    p_bpr.set_defaults(func=_cmd_branch_propagate)

    # categories (v2 Custom Groups)
    p_cat = sub.add_parser("categories", parents=[sub_common], help="列出或新建库的自定义分组（支持嵌套与颜色标签）")
    p_cat.add_argument("--kind", default=None, help="筛选或新建分组类型（custom/character/part/motion/audio/scene/outfit）")
    p_cat.add_argument("--create", default=None, help="新建自定义分组名称")
    p_cat.add_argument("--parent", default=None, help="可选父分组 ID")
    p_cat.add_argument("--color", default=None, help="可选颜色值（如 #38bdf8）")
    p_cat.add_argument("--icon", default=None, help="可选图标名（默认 folder）")
    p_cat.add_argument("--sort-order", dest="sort_order", type=int, default=None, help="可选排序权重")
    p_cat.set_defaults(func=_cmd_categories)

    # assign-group (v2 Custom Groups)
    p_ag = sub.add_parser("assign-group", parents=[sub_common], help="将资产归入一个或多个自定义分组并可选修改自定义类型")
    p_ag.add_argument("asset_id", help="资产 ID")
    p_ag.add_argument("--category-id", dest="category_id", action="append", default=None, help="目标分组 ID（可重复）")
    p_ag.add_argument("--category-ids", dest="category_ids_csv", default=None, help="逗号分隔的分组 ID 列表")
    p_ag.add_argument("--kind", default=None, help="可选自定义资产类型（如 model/part/motion/audio/scene/outfit）")
    p_ag.set_defaults(func=_cmd_assign_group)

    # refs (v2 Reference Image Library)
    p_refs = sub.add_parser("refs", parents=[sub_common], help="检索参考图库（三视图/角色设定/服装/发型/五官/道具）")
    p_refs.add_argument("--q", "--query", dest="query", default=None, help="关键词筛选（标题/角色/皮肤/标签/备注）")
    p_refs.add_argument("--character", default=None, help="按角色名筛选（如 安克雷奇）")
    p_refs.add_argument("--skin", default=None, help="按皮肤子分类筛选（如 睡衣；传 __none__ 筛选未分皮肤）")
    p_refs.add_argument("--type", dest="ref_type", choices=VALID_REF_TYPES, default=None, help="按参考图类型筛选")
    p_refs.add_argument("--tag", default=None, help="按标签筛选")
    p_refs.add_argument("--category-id", dest="category_id", default=None, help="按自定义分组 ID 筛选")
    p_refs.set_defaults(func=_cmd_refs)

    # ref-create (v2 Reference Image Library)
    p_rc = sub.add_parser("ref-create", parents=[sub_common], help="新建参考图集并可选只读上传多张本地参考图")
    p_rc.add_argument("--title", required=True, help="参考图集标题（如 安克雷奇·睡衣三视图）")
    p_rc.add_argument("--character", default=None, help="关联角色名")
    p_rc.add_argument("--skin", default=None, help="关联皮肤名（如 睡衣、赛车服）")
    p_rc.add_argument("--type", dest="ref_type", choices=VALID_REF_TYPES, default="concept", help="参考图类型（默认 concept）")
    p_rc.add_argument("--tags", default=None, help="逗号分隔标签列表（如 三视图,睡衣）")
    p_rc.add_argument("--notes", default=None, help="制作说明或比例备注")
    p_rc.add_argument("--category-id", dest="category_id", action="append", default=None, help="绑定自定义分组 ID（可重复）")
    p_rc.add_argument("--category-ids", dest="category_ids_csv", default=None, help="逗号分隔自定义分组 ID")
    p_rc.add_argument("--message", default=None, help="可选初始版本备注")
    p_rc.add_argument(
        "--images",
        dest="images",
        nargs="+",
        action="extend",
        default=None,
        help="可选本地图片路径列表（PNG/JPG/WebP/BMP，只读经 HTTP 上传）",
    )
    p_rc.set_defaults(func=_cmd_ref_create)

    # ref-upload (v2 Reference Image Library)
    p_ru = sub.add_parser("ref-upload", parents=[sub_common], help="向已有参考图集追加或同名覆盖上传一张本地参考图")
    p_ru.add_argument("asset_id", help="参考图集 assetId")
    p_ru.add_argument("--file", required=True, help="本地图片路径（PNG/JPG/WebP/BMP，只读上传）")
    p_ru.add_argument("--file-name", dest="file_name", default=None, help="可选覆盖归档文件名")
    p_ru.add_argument("--message", default=None, help="可选版本备注")
    p_ru.add_argument("--version-label", dest="version_label", default=None, help="可选显式新版本标签（如 v2）")
    p_ru.add_argument("--replace", action="store_true", help="若当前版本存在同名文件则覆盖为新版本（保留旧版本历史）")
    p_ru.set_defaults(func=_cmd_ref_upload)

    # ref-update (v2 Reference Image Library)
    p_rup = sub.add_parser("ref-update", parents=[sub_common], help="更新参考图集标题、角色、皮肤、类型、标签、备注或分组")
    p_rup.add_argument("asset_id", help="参考图集 assetId")
    p_rup.add_argument("--title", default=None, help="新标题")
    p_rup.add_argument("--character", default=None, help="新关联角色名")
    p_rup.add_argument("--skin", default=None, help="新关联皮肤名（传空串清空）")
    p_rup.add_argument("--type", dest="ref_type", choices=VALID_REF_TYPES, default=None, help="新参考图类型")
    p_rup.add_argument("--tags", default=None, help="逗号分隔新标签列表")
    p_rup.add_argument("--notes", default=None, help="新备注")
    p_rup.add_argument("--category-id", dest="category_id", action="append", default=None, help="新分组 ID（可重复）")
    p_rup.add_argument("--category-ids", dest="category_ids_csv", default=None, help="逗号分隔新分组 ID")
    p_rup.set_defaults(func=_cmd_ref_update)

    # ref-fetch / ref-image (v2 Reference Image Library on-demand image export)
    p_rf = sub.add_parser(
        "ref-fetch",
        aliases=["ref-image"],
        parents=[sub_common],
        help="按需拉取参考图集当前或历史版本中的单张图片（支持缩放与 JPEG/PNG 确定性转码）并保存到本地路径",
    )
    p_rf.add_argument("asset_id", help="参考图集 assetId")
    p_rf.add_argument("--version-id", dest="version_id", default=None, help="可选历史版本 ID（用于回看并导出历史版本图片）")
    p_rf.add_argument("--file-id", dest="file_id", default=None, help="按 fileId 指定具体图片")
    p_rf.add_argument("--file-name", dest="file_name", default=None, help="按文件名匹配具体图片")
    p_rf.add_argument("--index", type=int, default=0, help="未指定 fileId/fileName 时的 0-based 图片索引（默认 0）")
    p_rf.add_argument("--max-width", dest="max_width", type=int, default=1024, help="最长边像素上限（128..4096，默认 1024，不放大）")
    p_rf.add_argument("--format", choices=("jpeg", "png"), default="jpeg", help="输出编码格式（默认 jpeg，透明底自动合成白底）")
    p_rf.add_argument("--quality", type=int, default=85, help="JPEG 质量（50..95，默认 85）")
    p_rf.add_argument("--original", action="store_true", help="直接保存原图字节（不重编码）")
    p_rf.add_argument("--out", default=None, help="输出文件路径或目录（省略则保存到当前目录）")
    p_rf.set_defaults(func=_cmd_ref_fetch)

    # ref-versions (v2 Reference Version Management)
    p_rvl = sub.add_parser("ref-versions", parents=[sub_common], help="列出参考图集的全部历史版本（纯元数据）")
    p_rvl.add_argument("asset_id", help="参考图集 assetId")
    p_rvl.set_defaults(func=_cmd_ref_versions)

    # ref-version (v2 Reference Version Management)
    p_rvd = sub.add_parser("ref-version", parents=[sub_common], help="查看参考图集指定历史版本的图片清单与元数据")
    p_rvd.add_argument("asset_id", help="参考图集 assetId")
    p_rvd.add_argument("version_id", help="历史版本 versionId")
    p_rvd.set_defaults(func=_cmd_ref_version)

    # ref-snapshot (v2 Reference Version Management)
    p_rvs = sub.add_parser("ref-snapshot", parents=[sub_common], help="为参考图集当前状态创建命名不可变快照版本")
    p_rvs.add_argument("asset_id", help="参考图集 assetId")
    p_rvs.add_argument("--version-label", dest="version_label", default=None, help="可选显式版本标签（如 v2.0-定稿）")
    p_rvs.add_argument("-m", "--message", default=None, help="可选快照备注")
    p_rvs.add_argument("--release", action="store_true", help="标记为正式定稿版本")
    p_rvs.set_defaults(func=_cmd_ref_snapshot)

    # ref-restore (v2 Reference Version Management)
    p_rvr = sub.add_parser("ref-restore", parents=[sub_common], help="无损恢复参考图集到指定历史版本（生成新版本，保留全部历史）")
    p_rvr.add_argument("asset_id", help="参考图集 assetId")
    p_rvr.add_argument("version_id", help="要恢复的目标历史版本 versionId")
    p_rvr.add_argument("--version-label", dest="version_label", default=None, help="可选新版本标签")
    p_rvr.add_argument("-m", "--message", default=None, help="可选恢复说明")
    p_rvr.set_defaults(func=_cmd_ref_restore)

    # map-path
    p_map = sub.add_parser(
        "map-path",
        parents=[sub_common],
        help="在 NAS 容器路径 /data/models/... 与 Windows SMB 路径 Z:\\mmd-vault\\models\\... 间双向转换",
    )
    p_map.add_argument("path", help="待转换的 NAS 路径或 Windows 路径")
    p_map.set_defaults(func=_cmd_map_path)

    # skills (SQL Skill Hub multi-client sync)
    p_sk = sub.add_parser("skills", parents=[sub_common], help="SQL 技能库与多客户端本地同步（list/search/show/push/pull/diff）")
    sk_sub = p_sk.add_subparsers(dest="skills_action", required=True)

    p_sk_ls = sk_sub.add_parser("list", parents=[sub_common], help="列出服务端技能库")
    p_sk_ls.add_argument("--scope", default=None, help="按 scope 筛选")
    p_sk_ls.add_argument("--q", default=None, help="可选关键词筛选")
    p_sk_ls.add_argument("--include-deleted", "--deleted", dest="include_deleted", action="store_true", help="包含软删除技能")
    p_sk_ls.set_defaults(func=_cmd_skills_list)

    p_sk_sr = sk_sub.add_parser("search", parents=[sub_common], help="混合检索服务端技能库（FTS5 + CJK LIKE）")
    p_sk_sr.add_argument("query", help="检索关键词")
    p_sk_sr.add_argument("--scope", default=None, help="按 scope 筛选")
    p_sk_sr.set_defaults(func=_cmd_skills_search)

    p_sk_sh = sk_sub.add_parser("show", parents=[sub_common], help="查看技能详情、修订历史或读取单个伴随文件")
    p_sk_sh.add_argument("slug", help="技能 slug")
    p_sk_sh.add_argument("--file", default=None, help="读取指定相对路径文件（如 scripts/run.py）")
    p_sk_sh.set_defaults(func=_cmd_skills_show)

    p_sk_diff = sk_sub.add_parser("diff", parents=[sub_common], help="无损查看本地与远端三方同步状态")
    p_sk_diff.add_argument("--target", choices=tuple(SKILL_CLIENT_TARGETS.keys()), default=None, help="客户端适配器目录")
    p_sk_diff.add_argument("--dir", default=None, help="技能目录或项目根目录")
    p_sk_diff.add_argument("--scope", default=None, help="可选按 scope 过滤远端 manifest")
    p_sk_diff.add_argument("--slug", default=None, help="可选仅查看单个技能")
    p_sk_diff.set_defaults(func=_cmd_skills_diff)

    p_sk_push = sk_sub.add_parser("push", parents=[sub_common], help="扫描本地技能并增量推送至 SQL 技能库")
    p_sk_push.add_argument("--target", choices=tuple(SKILL_CLIENT_TARGETS.keys()), default=None, help="源客户端适配器目录")
    p_sk_push.add_argument("--dir", default=None, help="本地技能根目录（默认 ./.agents/skills 或 f:\\blender\\.agents\\skills）")
    p_sk_push.add_argument("--slug", default=None, help="仅推送指定 slug")
    p_sk_push.add_argument("--scope", default="blender-workspace", help="目标 scope（默认 blender-workspace）")
    p_sk_push.add_argument("--changelog", default="", help="本次修订说明")
    p_sk_push.add_argument("--source-node", dest="source_node", default=None, help="来源节点名称")
    p_sk_push.add_argument("--include-agents-md", dest="include_agents_md", action="store_true", help="同时同步上级 AGENTS.md 为 workspace-agents-md")
    p_sk_push.add_argument("--dry-run", dest="dry_run", action="store_true", help="仅预演不实际写入远端")
    p_sk_push.add_argument("--force", action="store_true", help="忽略三方冲突与未变更跳过，强制推送")
    p_sk_push.set_defaults(func=_cmd_skills_push)

    p_sk_pull = sk_sub.add_parser("pull", parents=[sub_common], help="从 SQL 技能库安全拉取至多客户端目录")
    p_sk_pull.add_argument("--target", choices=tuple(SKILL_CLIENT_TARGETS.keys()), default=None, help="目标客户端：antigravity/claude/codex/cursor/custom")
    p_sk_pull.add_argument("--dir", default=None, help="目标项目根目录或 custom 目标目录")
    p_sk_pull.add_argument("--slug", default=None, help="仅拉取指定 slug")
    p_sk_pull.add_argument("--scope", default=None, help="可选按 scope 筛选远端技能")
    p_sk_pull.add_argument("--dry-run", dest="dry_run", action="store_true", help="仅预演不落盘")
    p_sk_pull.add_argument("--force", action="store_true", help="冲突/本地改动时先自动备份再强制覆盖")
    p_sk_pull.set_defaults(func=_cmd_skills_pull)

    # lessons (auto-skill compatible Lesson Hub)
    p_ls = sub.add_parser("lessons", parents=[sub_common], help="跨设备经验库（search/record/candidates/review/budget）")
    ls_sub = p_ls.add_subparsers(dest="lessons_action", required=True)

    p_ls_sr = ls_sub.add_parser("search", parents=[sub_common], help="混合检索历史经验")
    p_ls_sr.add_argument("query", help="检索关键词")
    p_ls_sr.add_argument("--scope", default=None, help="按 scope 筛选")
    p_ls_sr.add_argument("--tier", choices=("memory", "rule", "skill"), default=None, help="按层级筛选")
    p_ls_sr.add_argument("--status", choices=("active", "archived", "superseded"), default=None, help="按状态筛选")
    p_ls_sr.add_argument("--no-global", dest="no_global", action="store_true", help="不包含 global 作用域")
    p_ls_sr.add_argument("--limit", type=int, default=10, help="最多返回条数（默认 10）")
    p_ls_sr.set_defaults(func=_cmd_lessons_search)

    p_ls_rec = ls_sub.add_parser("record", parents=[sub_common], help="记录经验（memory 直写；rule/skill 进候选队列）")
    p_ls_rec.add_argument("--title", required=True, help="经验标题")
    p_ls_rec.add_argument("--problem", required=True, help="问题现象")
    p_ls_rec.add_argument("--solution", required=True, help="解决方案")
    p_ls_rec.add_argument("--tier", choices=("memory", "rule", "skill"), default="memory", help="层级（默认 memory）")
    p_ls_rec.add_argument("--scope", default="global", help="作用域（默认 global）")
    p_ls_rec.add_argument("--tags", default=None, help="逗号分隔标签")
    p_ls_rec.add_argument("--error-sig", "--error-signature", dest="error_sig", default=None, help="报错特征签名")
    p_ls_rec.add_argument("--signal-type", dest="signal_type", default=None, help="可选信号类型")
    p_ls_rec.add_argument("--confidence", type=float, default=None, help="可选置信度 0..1")
    p_ls_rec.add_argument("--source-node", dest="source_node", default=None, help="可选来源节点")
    p_ls_rec.set_defaults(func=_cmd_lessons_record)

    p_ls_cand = ls_sub.add_parser("candidates", parents=[sub_common], help="查看待审核 rule/skill 候选")
    p_ls_cand.add_argument("--scope", default=None, help="按 scope 筛选")
    p_ls_cand.add_argument("--status", default="pending", help="状态筛选（默认 pending）")
    p_ls_cand.set_defaults(func=_cmd_lessons_candidates)

    p_ls_rev = ls_sub.add_parser("review", parents=[sub_common], help="审批或驳回候选经验")
    p_ls_rev.add_argument("candidate_id", help="候选经验 ID")
    p_ls_rev.add_argument("--action", choices=("approve", "reject"), required=True, help="审批动作")
    p_ls_rev.add_argument("--tier", "--target-tier", dest="target_tier", choices=("memory", "rule", "skill"), default=None, help="可选覆盖晋升层级")
    p_ls_rev.add_argument("--note", default=None, help="审核备注")
    p_ls_rev.add_argument("--actor-node", dest="actor_node", default=None, help="操作节点")
    p_ls_rev.set_defaults(func=_cmd_lessons_review)

    p_ls_bud = ls_sub.add_parser("budget", parents=[sub_common], help="检查 CJK 感知上下文 Token 预算")
    p_ls_bud.add_argument("--scope", default=None, help="按 scope 统计")
    p_ls_bud.set_defaults(func=_cmd_lessons_budget)

    # mirror (Edge NAS Mirror Cache)
    p_mr = sub.add_parser("mirror", parents=[sub_common], help="多地边缘镜像与 LRU 缓存管理（status/config/sync/hydrate/evict）")
    mr_sub = p_mr.add_subparsers(dest="mirror_action", required=True)

    p_mr_st = mr_sub.add_parser("status", parents=[sub_common], help="查看边缘镜像同步与缓存状态")
    p_mr_st.set_defaults(func=_cmd_mirror_status)

    p_mr_cf = mr_sub.add_parser("config", parents=[sub_common], help="查看或更新边缘镜像配置")
    p_mr_cf.add_argument("--show", action="store_true", help="仅显示当前配置")
    p_mr_cf.add_argument("--mode", choices=("standalone", "primary", "edge_mirror"), default=None, help="节点模式")
    p_mr_cf.add_argument("--enabled", default=None, help="启用定时同步（true/false）")
    p_mr_cf.add_argument("--remote-url", dest="remote_url", default=None, help="主仓库 URL")
    p_mr_cf.add_argument("--remote-token", dest="remote_token", default=None, help="远端访问令牌（省略则保留现有）")
    p_mr_cf.add_argument("--clear-remote-token", dest="clear_remote_token", action="store_true", help="清空已保存令牌")
    p_mr_cf.add_argument("--node-name", dest="node_name", default=None, help="当前节点名称")
    p_mr_cf.add_argument("--interval-mins", dest="interval_mins", type=int, default=None, help="自动同步间隔分钟（0 禁用）")
    p_mr_cf.add_argument(
        "--upload-mode",
        dest="upload_mode",
        choices=("placeholder_first", "placeholder_then_sync", "direct"),
        default=None,
        help="上传模式（placeholder_first；兼容旧别名 placeholder_then_sync）",
    )
    p_mr_cf.add_argument("--max-cache-gb", dest="max_cache_gb", type=float, default=None, help="最大缓存空间（GB）")
    p_mr_cf.add_argument("--auto-hydrate", dest="auto_hydrate", default=None, help="访问远端 Stub 时按需自动拉取（true/false/on/off）")
    p_mr_cf.add_argument("--auto-sync-skills", dest="auto_sync_skills", default=None, help="随镜像自动同步技能库（true/false）")
    p_mr_cf.add_argument("--sync-thumbnails", dest="sync_thumbnails", default=None, help="同步缩略图（true/false）")
    p_mr_cf.add_argument("--sync-glb-previews", dest="sync_glb_previews", default=None, help="同步 GLB 3D 预览侧车（true/false）")
    p_mr_cf.add_argument("--pin-character", dest="pin_character", action="append", default=None, help="置顶角色（可重复）")
    p_mr_cf.add_argument("--unpin-character", dest="unpin_character", action="append", default=None, help="取消置顶角色（可重复）")
    p_mr_cf.add_argument("--pin-asset", dest="pin_asset", action="append", default=None, help="置顶资产 ID（可重复）")
    p_mr_cf.add_argument("--unpin-asset", dest="unpin_asset", action="append", default=None, help="取消置顶资产 ID（可重复）")
    p_mr_cf.add_argument("--pin-branch", dest="pin_branch", action="append", default=None, help="置顶分支 assetId:branchName（可重复）")
    p_mr_cf.add_argument("--unpin-branch", dest="unpin_branch", action="append", default=None, help="取消置顶分支（可重复）")
    p_mr_cf.set_defaults(func=_cmd_mirror_config)

    p_mr_sy = mr_sub.add_parser("sync", parents=[sub_common], help="立即触发一次镜像增量同步")
    p_mr_sy.add_argument("--direction", choices=("both", "push", "pull"), default="both", help="同步方向（默认 both）")
    p_mr_sy.add_argument("--no-skills", dest="no_skills", action="store_true", help="跳过技能库双向同步")
    p_mr_sy.add_argument("--no-hydrate-pinned", dest="no_hydrate_pinned", action="store_true", help="跳过置顶资产自动拉取")
    p_mr_sy.add_argument("--hydrate-pinned", dest="hydrate_pinned", action="store_true", help="显式开启置顶资产自动拉取")
    p_mr_sy.set_defaults(func=_cmd_mirror_sync)

    p_mr_hy = mr_sub.add_parser("hydrate", parents=[sub_common], help="从主仓库按需拉取 remote_stub 提交本体")
    p_mr_hy.add_argument("commit_id", help="提交 ID")
    p_mr_hy.set_defaults(func=_cmd_mirror_hydrate)

    p_mr_ev = mr_sub.add_parser("evict", parents=[sub_common], help="按 LRU 策略回收未置顶缓存")
    p_mr_ev.add_argument("--target-gb", dest="target_gb", type=float, default=None, help="目标缓存上限（GB）")
    p_mr_ev.add_argument("--dry-run", dest="dry_run", action="store_true", help="仅预览回收计划不实际删除")
    p_mr_ev.set_defaults(func=_cmd_mirror_evict)

    # placeholders (placeholder/uploading commits)
    p_ph = sub.add_parser("placeholders", parents=[sub_common], help="管理待上传/上传中占位提交（list/cancel）")
    ph_sub = p_ph.add_subparsers(dest="placeholders_action", required=True)

    p_ph_ls = ph_sub.add_parser("list", parents=[sub_common], help="列出活动占位提交")
    p_ph_ls.set_defaults(func=_cmd_placeholders_list)

    p_ph_cn = ph_sub.add_parser("cancel", parents=[sub_common], help="取消未完成占位提交并回滚头指针")
    p_ph_cn.add_argument("commit_id", help="占位提交 ID")
    p_ph_cn.set_defaults(func=_cmd_placeholders_cancel)

    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    _configure_utf8_stdio()
    parser = build_parser()
    args = parser.parse_args(argv)
    client = ApiClient(
        base_url=_resolve_base_url(args),
        token=_resolve_token(args),
        timeout=float(args.timeout),
    )
    try:
        return int(args.func(client, args))
    except RuntimeError as exc:
        if getattr(args, "json", False):
            _print_json({"ok": False, "error": str(exc)})
        else:
            print(f"[ERROR] {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
