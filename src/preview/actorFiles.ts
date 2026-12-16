import {
  buildBlobUrl,
  buildCommitFileDownloadUrl,
  buildRawFileUrl,
  vaultApi,
} from '../api/vaultApi';
import type { VariantSummary } from '../types/models';
import { downloadBytes } from './load';

export interface ActorFile {
  relPath: string;
  size: number;
  read: (signal: AbortSignal) => Promise<ArrayBuffer>;
}

export interface ActorSource {
  label: string;
  model: ActorFile;
  files: ActorFile[];
}

const relevant = /\.(pmx|png|jpg|jpeg|webp|bmp|tga|sph|spa|dds|gif)$/i;
export const isModel = (f: ActorFile) => /\.pmx$/i.test(f.relPath);
export function modelChoices(files: ActorFile[]) {
  return files
    .filter(isModel)
    .sort(
      (a, b) =>
        Number(/lite/i.test(a.relPath)) - Number(/lite/i.test(b.relPath)) || b.size - a.size,
    );
}
function limit(path: string) {
  return (/\.pmx$/i.test(path) ? 256 : 64) * 1024 * 1024;
}

function remote(relPath: string, size: number, url: string): ActorFile {
  return {
    relPath,
    size,
    read: (signal) => {
      if (size > limit(relPath)) throw new Error(relPath + ' 超出本机预览大小上限');
      return downloadBytes(url, limit(relPath), signal);
    },
  };
}

export async function libraryFiles(v: VariantSummary, signal: AbortSignal): Promise<ActorFile[]> {
  let commit = v.activeVersionId;
  if (!commit && v.versionCount > 0) {
    const graph = await vaultApi.getAssetGraph(v.assetId ?? v.id);
    signal.throwIfAborted();
    commit =
      graph.refs.find((r) => r.kind === 'branch' && r.name === 'main')?.targetVersionId ??
      graph.commits[0]?.id;
  }
  if (commit) {
    const id = commit;
    const { files } = await vaultApi.getCommitManifest(id);
    signal.throwIfAborted();
    return files
      .filter((f) => f.availableInVault && relevant.test(f.relPath))
      .map((f) =>
        remote(
          f.relPath,
          f.rawSize,
          !/\.pmx$/i.test(f.relPath) && /^[\da-f]{64}$/i.test(f.blake3Hash)
            ? buildBlobUrl(f.blake3Hash)!
            : buildCommitFileDownloadUrl(id, f.fileId),
        ),
      );
  }
  // Unversioned assets can only use paths returned by the vault for this variant.
  const { workingFiles } = await vaultApi.getVariantDetail(v.id, v);
  signal.throwIfAborted();
  return workingFiles.flatMap((f) => {
    if (
      !relevant.test(f.relPath) ||
      !f.absSourcePath ||
      !/^(?:[a-z]:[\\/]|\/(?!\/|api\/)|\\\\)/i.test(f.absSourcePath)
    )
      return [];
    const url = buildRawFileUrl(f.absSourcePath);
    return url ? [remote(f.relPath, f.rawSize, url)] : [];
  });
}

export function localFiles(files: File[]): ActorFile[] {
  return files
    .filter((f) => relevant.test(f.name))
    .map((f) => ({
      relPath: f.webkitRelativePath || f.name,
      size: f.size,
      read: async (signal) => {
        signal.throwIfAborted();
        if (f.size > limit(f.name)) throw new Error(f.name + ' 超出本机预览大小上限');
        const bytes = await f.arrayBuffer();
        signal.throwIfAborted();
        return bytes;
      },
    }));
}
