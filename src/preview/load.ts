import type {
  CommitManifestFile,
  CommitManifestResponse,
  Preview3dResponse,
} from '../types/models';
import type { ModelSource } from './pmx';

export interface PreviewOptions {
  fileId?: string;
  compareCommitId?: string;
  compareFileId?: string;
  signal?: AbortSignal;
}

export function primaryPmx(files: CommitManifestFile[], id?: string) {
  const candidates = files.filter((f) => /\.pmx$/i.test(f.relPath));
  const selected = id
    ? candidates.find((f) => f.fileId === id || f.relPath === id)
    : candidates.sort(
        (a, b) =>
          Number(b.availableInVault) - Number(a.availableInVault) ||
          Number(/lite/i.test(a.relPath)) - Number(/lite/i.test(b.relPath)) ||
          b.rawSize - a.rawSize,
      )[0];
  if (!selected)
    throw new Error('本机 3D 预览需要 PMX。请在桌面端打开 Blend，服务器不会转换模型。');
  if (!selected.availableInVault) throw new Error('此版本的 PMX 原文件不可用。');
  return selected;
}

export async function downloadBytes(url: string, limit: number, signal?: AbortSignal) {
  const response = await fetch(url, { signal });
  if (!response.ok) throw new Error('读取原始文件失败，HTTP ' + response.status);
  if (Number(response.headers.get('content-length')) > limit) {
    await response.body?.cancel();
    throw new Error('超出本机预览大小上限');
  }
  if (!response.body) throw new Error('原文件为空');
  // A chunked response can omit Content-Length. Enforce the same cap during transfer.
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) {
        await reader.cancel();
        throw new Error('超出本机预览大小上限');
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const result = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    result.set(chunk, at);
    at += chunk.byteLength;
  }
  return result.buffer;
}

export async function loadModel(
  manifest: (id: string) => Promise<CommitManifestResponse>,
  contentUrl: (commit: string, file: string) => string,
  textureUrl: (path: string) => string | null,
  commitId: string,
  options: PreviewOptions,
): Promise<Preview3dResponse> {
  const { signal, fileId, compareCommitId, compareFileId } = options;
  if (typeof Worker === 'undefined')
    throw new Error('本浏览器无法启动本机预览线程，请使用桌面浏览器。');
  async function source(id: string, fileId?: string): Promise<ModelSource> {
    const { files } = await manifest(id);
    signal?.throwIfAborted();
    const file = primaryPmx(files, fileId);
    const limit = 256 * 1024 * 1024;
    if (file.rawSize > limit) throw new Error('PMX 超过 256 MiB，请使用轻量版或本机桌面端。');
    const bytes = await downloadBytes(contentUrl(id, file.fileId), limit, signal);
    if (file.rawSize > 0 && file.rawSize !== bytes.byteLength)
      throw new Error('PMX 文件长度与版本清单不符');
    return { commitId: id, file, files, bytes };
  }
  const sources = [await source(commitId, fileId)];
  if (compareCommitId) sources.push(await source(compareCommitId, compareFileId));
  signal?.throwIfAborted();
  const worker = new Worker(new URL('./model.worker.ts', import.meta.url), { type: 'module' });
  let abort: (() => void) | undefined;
  try {
    const value = await new Promise<Preview3dResponse>((resolve, reject) => {
      abort = () => reject(new DOMException('预览已关闭', 'AbortError'));
      signal?.addEventListener('abort', abort, { once: true });
      worker.onmessage = ({ data }) =>
        data.error ? reject(new Error(data.error)) : resolve(data.result);
      worker.onerror = (e) => reject(new Error(e.message || '本机预览线程异常，未转交服务器'));
      worker.onmessageerror = () => reject(new Error('无法读取本机预览结果'));
      worker.postMessage(
        sources,
        sources.map((s) => s.bytes),
      );
    });
    for (const model of [value.primary, value.compare]) {
      for (const s of model?.submeshes ?? []) {
        for (const key of ['textureUrl', 'toonTextureUrl', 'sphereTextureUrl'] as const) {
          if (s[key]) s[key] = textureUrl(s[key]);
        }
      }
    }
    return value;
  } finally {
    if (abort) signal?.removeEventListener('abort', abort);
    worker.terminate();
  }
}
