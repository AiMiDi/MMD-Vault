import { parseMotion } from './motion';

self.onmessage = ({ data }: MessageEvent<{ bytes: ArrayBuffer; pose: boolean }>) => {
  try {
    self.postMessage(
      { value: parseMotion(data.bytes, data.pose), ...data },
      { transfer: [data.bytes] },
    );
  } catch (e) {
    self.postMessage(
      { error: e instanceof Error ? e.message : String(e), ...data },
      { transfer: [data.bytes] },
    );
  }
};
