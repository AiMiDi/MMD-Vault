import type {
  MediaTrackItem,
  MediaTracksResponse,
  AudioPairingCandidate,
  AudioInfoResponse,
} from '../types/models';
import { buildCommitFileDownloadUrl, vaultApi } from '../api/vaultApi';
import { downloadBytes } from './load';

// Old servers analyze every motion in /tracks. Use only the manifest there.
export async function legacyTrackIndex(
  assetId: string,
  signal: AbortSignal,
): Promise<MediaTracksResponse> {
  const graph = await vaultApi.getAssetGraph(assetId);
  const head = graph.refs.find((r) => r.kind === 'branch' && r.name === 'main')?.targetVersionId;
  const commit = graph.commits.find((c) => c.id === head) ?? graph.commits[0];
  if (!commit) throw new Error('该动作包没有可读取的版本');
  signal.throwIfAborted();
  const { files } = await vaultApi.getCommitManifest(commit.id);
  const tracks: MediaTrackItem[] = files
    .filter((f) => /\.(vmd|vpd|wav)$/i.test(f.relPath))
    .map((f) => ({
      id: 'auto-' + f.fileId,
      fileId: f.fileId,
      trackKind: /\.wav$/i.test(f.relPath) ? 'audio' : 'motion',
      isPose: /\.vpd$/i.test(f.relPath),
      trackName: f.relPath
        .split('/')
        .pop()!
        .replace(/\.\w+$/, ''),
      targetAssetId: graph.asset.id,
      targetCommitId: commit.id,
      relPath: f.relPath,
      blake3Hash: f.blake3Hash,
      offsetUs: 0,
      fpsNum: 30,
      fpsDen: 1,
      loopFlag: false,
      speed: 1,
    }));
  const saved = files.find((f) => f.relPath === 'media_tracks.json');
  if (saved) {
    const buf = await downloadBytes(
      buildCommitFileDownloadUrl(commit.id, saved.fileId),
      8 * 1024 * 1024,
      signal,
    );
    const data = JSON.parse(new TextDecoder().decode(buf));
    if (!Array.isArray(data.tracks)) throw new Error('已有轨道清单无效，未加载');
    for (const t of data.tracks as MediaTrackItem[]) {
      if (!t.fileId || !t.id || typeof t.trackName !== 'string') throw new Error('轨道信息不完整');
      if (!t.targetCommitId) t.targetCommitId = data.baseCommitId;
    }
    tracks.splice(0, tracks.length, ...data.tracks);
  }
  return {
    assetId: graph.asset.id,
    assetName: graph.asset.name,
    commitId: commit.id,
    versionLabel: commit.versionLabel,
    tracks,
    audioInfos: [],
    pairings: [],
  };
}

// Decode only the selected file. Reading the RIFF header avoids resampling the waveform.
export function wavInfo(
  buf: ArrayBuffer,
  track: MediaTrackItem,
  commitId: string,
): AudioInfoResponse {
  const d = new DataView(buf),
    read = (at: number) => d.getUint32(at, true);
  const magic = (at: number) => String.fromCharCode(...new Uint8Array(buf, at, 4));
  if (buf.byteLength < 44 || magic(0) !== 'RIFF' || magic(8) !== 'WAVE')
    throw new Error('无法读取 WAV 文件头');
  let fmt = 0,
    data = 0,
    len = 0;
  const riffChunks: string[] = [];
  for (let p = 12; p + 8 <= d.byteLength;) {
    const kind = magic(p),
      size = read(p + 4);
    if (p + 8 + size > d.byteLength) throw new Error('WAV 文件不完整');
    if (kind === 'fmt ' && size >= 16) fmt = p + 8;
    if (kind === 'data') {
      data = p + 8;
      len = size;
    }
    riffChunks.push(kind);
    p += 8 + size + (size & 1);
  }
  if (!fmt || !data || !len) throw new Error('WAV 缺少采样数据');
  const format = d.getUint16(fmt, true),
    channels = d.getUint16(fmt + 2, true),
    sampleRate = read(fmt + 4);
  const stride = d.getUint16(fmt + 12, true),
    bitsPerSample = d.getUint16(fmt + 14, true);
  if (
    !sampleRate ||
    !channels ||
    ![8, 16, 24, 32].includes(bitsPerSample) ||
    stride !== (channels * bitsPerSample) / 8 ||
    !(format === 1 || (format === 3 && bitsPerSample === 32))
  )
    throw new Error('暂不支持此 WAV 编码的波形');
  const sampleCount = Math.floor(len / stride);
  const waveformPeaks = Array<number>(160).fill(0);
  for (let i = 0; i < sampleCount; i += Math.max(1, Math.floor(sampleCount / 180000))) {
    const pos = data + i * stride;
    const x =
      format === 3
        ? d.getFloat32(pos, true)
        : bitsPerSample === 8
          ? (d.getUint8(pos) - 128) / 128
          : bitsPerSample === 16
            ? d.getInt16(pos, true) / 32768
            : bitsPerSample === 24
              ? (d.getUint16(pos, true) + (d.getInt8(pos + 2) << 16)) / 8388608
              : d.getInt32(pos, true) / 2147483648;
    const j = Math.floor((i * waveformPeaks.length) / sampleCount);
    if (Number.isFinite(x)) waveformPeaks[j] = Math.min(1, Math.max(waveformPeaks[j], Math.abs(x)));
  }
  return {
    fileId: track.fileId!,
    commitId,
    fileName: track.relPath?.split('/').pop() || track.trackName,
    blake3Hash: track.blake3Hash ?? '',
    formatTag: format === 3 ? 'Float' : 'PCM',
    channels,
    sampleRate,
    bitsPerSample,
    sampleCount,
    durationUs: Math.round((1e6 * sampleCount) / sampleRate),
    waveformPeaks,
    riffChunks,
    warnings: [],
  };
}

export function localPairings(tracks: MediaTrackItem[]): AudioPairingCandidate[] {
  const wav = tracks.filter((t) => t.fileId && t.trackKind === 'audio');
  const stem = (t: MediaTrackItem) =>
    t.relPath
      ?.split('/')
      .pop()
      ?.replace(/\.\w+$/, '')
      .toLowerCase();
  const list: AudioPairingCandidate[] = [];
  for (const t of tracks) {
    if (!t.fileId || !t.relPath || t.trackKind === 'audio' || t.isPose) continue;
    const matched = wav.filter((a) => stem(a) === stem(t));
    const conflict = new Set(matched.map((a) => a.blake3Hash)).size > 1;
    for (const a of matched) {
      if (list.length >= 100) return list;
      list.push({
        vmdFileId: t.fileId,
        vmdRelPath: t.relPath,
        wavFileId: a.fileId!,
        wavRelPath: a.relPath!,
        wavBlake3Hash: a.blake3Hash ?? '',
        sameNameConflict: conflict,
        confidence: 0,
        reasons: ['本机按文件名匹配，未校验时长'],
      });
    }
  }
  return list;
}
