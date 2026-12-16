import { previewModels, type ModelSource } from './pmx';

self.onmessage = ({ data }: MessageEvent<ModelSource[]>) => {
  try {
    const result = previewModels(data);
    const transfer: Transferable[] = [];
    for (const mesh of [result.primary, result.compare]) {
      for (const sub of mesh?.submeshes ?? []) {
        for (const array of [sub.positions, sub.normals, sub.uvs, sub.indices]) {
          if (ArrayBuffer.isView(array)) transfer.push(array.buffer as ArrayBuffer);
        }
      }
    }
    self.postMessage({ result }, { transfer });
  } catch (e) {
    self.postMessage({ error: e instanceof Error ? e.message : String(e) });
  }
};
