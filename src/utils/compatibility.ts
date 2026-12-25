import type { CommitManifestFile } from '../types/models';

export interface CompatFileChoice {
  commitId: string;
  versionLabel: string;
  fileId: string;
  relPath: string;
  assetName: string;
}

export function buildChoicesFromManifest(
  assetName: string,
  commitId: string,
  versionLabel: string,
  files: CommitManifestFile[],
): { pmx: CompatFileChoice[]; vmd: CompatFileChoice[] } {
  const pmx: CompatFileChoice[] = [];
  const vmd: CompatFileChoice[] = [];
  for (const f of files) {
    if (f.role === 'pmx') {
      pmx.push({ commitId, versionLabel, fileId: f.fileId, relPath: f.relPath, assetName });
    } else if (f.role === 'vmd') {
      vmd.push({ commitId, versionLabel, fileId: f.fileId, relPath: f.relPath, assetName });
    }
  }
  return { pmx, vmd };
}
