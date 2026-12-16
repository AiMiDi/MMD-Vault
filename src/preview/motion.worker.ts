import { parseMotion } from './motion';

self.onmessage = ({ data }: MessageEvent<{ bytes: ArrayBuffer; pose: boolean }>) => {
  try {
    self.postMessage({ value: parseMotion(data.bytes, data.pose) });
  } catch (e) {
    self.postMessage({ error: e instanceof Error ? e.message : String(e) });
  }
};
