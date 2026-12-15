import { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Clapperboard,
  Download,
  Film,
  FolderOpen,
  Loader2,
  Music2,
  Pause,
  Play,
  RefreshCw,
  Save,
  Sliders,
  Video,
} from 'lucide-react';
import { buildCommitFileDownloadUrl } from '../api/vaultApi';
import type {
  AssetRecord,
  AudioPairingCandidate,
  MediaTrackItem,
  MediaTracksResponse,
  SaveMediaTracksRequest,
} from '../types/models';
import { assetKindLabel, formatNumber, shortHash } from '../utils/format';

export type MediaDownloadCategory =
  | 'single_vmd'
  | 'single_wav'
  | 'motion_with_audio'
  | 'full_motion_pack'
  | 'full_performance';

interface MediaStudioViewProps {
  data: MediaTracksResponse | null;
  loading: boolean;
  mediaAssets?: AssetRecord[];
  selectedMediaAssetId?: string | null;
  onSelectMediaAsset?: (assetId: string) => void;
  onRefresh: () => void;
  onSaveTracks: (req: SaveMediaTracksRequest) => Promise<void>;
  onDownloadCategory: (category: MediaDownloadCategory) => void;
}

const DOWNLOAD_CATEGORIES: Array<{ key: MediaDownloadCategory; label: string }> = [
  { key: 'single_vmd', label: '单 VMD' },
  { key: 'single_wav', label: '单 WAV' },
  { key: 'motion_with_audio', label: '动作+音频' },
  { key: 'full_motion_pack', label: '完整动作包' },
  { key: 'full_performance', label: '完整演出工程' },
];

function formatUs(us: number): string {
  const sign = us < 0 ? '-' : '';
  const absSec = Math.abs(us) / 1_000_000;
  return `${sign}${absSec.toFixed(3)}s`;
}

export function MediaStudioView({
  data,
  loading,
  mediaAssets = [],
  selectedMediaAssetId = null,
  onSelectMediaAsset,
  onRefresh,
  onSaveTracks,
  onDownloadCategory,
}: MediaStudioViewProps) {
  const [tracks, setTracks] = useState<MediaTrackItem[]>([]);
  const [selectedAudioId, setSelectedAudioId] = useState<string>('');
  const [message, setMessage] = useState('');
  const [saving, setSaving] = useState(false);

  // Playback / scrub state
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const [playing, setPlaying] = useState(false);
  const [playheadRatio, setPlayheadRatio] = useState(0);

  useEffect(() => {
    if (!data) return;
    setTracks(data.tracks);
    setSelectedAudioId(data.audioInfos[0]?.fileId ?? '');
    setMessage('');
    setPlayheadRatio(0);
    setPlaying(false);
  }, [data?.commitId, data?.assetId]);

  const activeAudio = useMemo(
    () =>
      data?.audioInfos.find((a) => a.fileId === selectedAudioId) ??
      data?.audioInfos[0] ??
      null,
    [data?.audioInfos, selectedAudioId],
  );

  const audioUrl =
    data && activeAudio
      ? buildCommitFileDownloadUrl(data.commitId, activeAudio.fileId)
      : null;

  const durationSec = activeAudio ? activeAudio.durationUs / 1_000_000 : 8;
  const currentFrame = Math.round(playheadRatio * durationSec * 30);

  const handleTogglePlay = () => {
    const el = audioRef.current;
    if (!el) {
      setPlaying((p) => !p);
      return;
    }
    if (playing) {
      el.pause();
      setPlaying(false);
    } else {
      void el.play().catch(() => {
        // jsdom / offline demo fallback
      });
      setPlaying(true);
    }
  };

  const handleScrub = (ratio: number) => {
    const clamped = Math.min(1, Math.max(0, ratio));
    setPlayheadRatio(clamped);
    if (audioRef.current && durationSec > 0) {
      audioRef.current.currentTime = clamped * durationSec;
    }
  };

  const adjustOffsetUs = (trackId: string, deltaUs: number) => {
    setTracks((prev) =>
      prev.map((t) =>
        t.id === trackId ? { ...t, offsetUs: Math.round(t.offsetUs + deltaUs) } : t,
      ),
    );
  };

  const setExactOffsetUs = (trackId: string, nextUs: number) => {
    setTracks((prev) =>
      prev.map((t) =>
        t.id === trackId ? { ...t, offsetUs: Number.isFinite(nextUs) ? Math.round(nextUs) : 0 } : t,
      ),
    );
  };

  const handleApplyPairing = (cand: AudioPairingCandidate) => {
    setSelectedAudioId(cand.wavFileId);
    setTracks((prev) => {
      const hasAudio = prev.some((t) => t.trackKind === 'audio');
      if (hasAudio) {
        return prev.map((t) =>
          t.trackKind === 'audio'
            ? {
                ...t,
                fileId: cand.wavFileId,
                relPath: cand.wavRelPath,
                blake3Hash: cand.wavBlake3Hash,
                trackName: `配对音频 (${cand.wavRelPath})`,
              }
            : t,
        );
      }
      return [
        ...prev,
        {
          id: `trk-audio-${cand.wavFileId}`,
          trackKind: 'audio',
          trackName: `配对音频 (${cand.wavRelPath})`,
          fileId: cand.wavFileId,
          relPath: cand.wavRelPath,
          blake3Hash: cand.wavBlake3Hash,
          offsetUs: 0,
          fpsNum: 30,
          fpsDen: 1,
          speed: 1,
          loopFlag: false,
        },
      ];
    });
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!data) return;
    setSaving(true);
    try {
      await onSaveTracks({
        baseCommitId: data.commitId,
        branchName: 'main',
        message: message.trim() || '更新动作/镜头轨道同步偏移与音频配对',
        tracks,
        audioCommitId: data.commitId,
        audioFileId: activeAudio?.fileId ?? null,
      });
      setMessage('');
    } finally {
      setSaving(false);
    }
  };

  if (loading && !data) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center gap-2 text-[#8892A6]">
        <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
        <span className="text-[13px]">正在解析 VMD 动作轨道与 WAV 音频波形...</span>
      </div>
    );
  }

  return (
    <div
      data-testid="media-studio-view"
      className="flex-1 min-h-0 overflow-y-auto bg-[#0F1115] p-5 space-y-5"
    >
      {/* Top Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-0.5">
          <h2 className="text-[16px] font-semibold text-[#F2F5FA] flex items-center gap-2">
            <Film className="w-4.5 h-4.5 text-pink-400" />
            <span>动作、镜头与音频工作台 (M5)</span>
            {data?.versionLabel && (
              <span className="font-mono-num text-[11.5px] px-2 py-0.5 rounded bg-[#1A2233] text-[#9AC0FF]">
                {data.assetName} · {data.versionLabel}
              </span>
            )}
          </h2>
          <p className="text-[12px] text-[#8892A6]">
            支持独立 VMD/WAV 建库、整数微秒级多轨同步偏移、BLAKE3 防错配核验与五类下载包
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {DOWNLOAD_CATEGORIES.map((cat) => (
            <button
              key={cat.key}
              type="button"
              onClick={() => onDownloadCategory(cat.key)}
              className="h-7.5 px-2.5 rounded-lg bg-[#171C26] hover:bg-[#222A3A] border border-[#2A3346] text-[11.5px] text-[#CBD3E1] flex items-center gap-1 cursor-pointer"
            >
              <Download className="w-3 h-3 text-emerald-400" />
              <span>{cat.label}</span>
            </button>
          ))}
          <button
            type="button"
            onClick={onRefresh}
            className="h-7.5 px-2.5 rounded-lg bg-[#1A202B] hover:bg-[#232B3A] border border-[#2C3547] text-[11.5px] text-[#DCE2EE] flex items-center gap-1 cursor-pointer"
          >
            <RefreshCw className="w-3 h-3 text-[#5E9BFF]" />
            <span>刷新</span>
          </button>
        </div>
      </div>

      {/* Standalone VMD / WAV / Scene Project Selector (#119) */}
      <div
        data-testid="media-asset-selector"
        className="rounded-xl bg-[#141820] border border-[#242B3A] px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5"
      >
        <div className="flex items-center gap-2 shrink-0">
          <FolderOpen className="w-3.5 h-3.5 text-pink-400" />
          <span className="text-[12px] font-semibold text-[#DDE4F0]">
            动作 / 音频 / 演出工程 ({mediaAssets.length})
          </span>
        </div>

        {mediaAssets.length === 0 ? (
          <span className="text-[11.5px] text-[#7D879B]">
            尚未发现独立动作/音频目录（扫描工作区后将自动归集独立 VMD/WAV 项目）
          </span>
        ) : (
          <div className="flex flex-wrap items-center gap-1.5 flex-1 justify-end">
            {mediaAssets.map((asset) => {
              const active =
                selectedMediaAssetId === asset.id ||
                (!selectedMediaAssetId && data?.assetId === asset.id);
              const kindBadgeCls =
                asset.kind === 'audio'
                  ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30'
                  : asset.kind === 'scene'
                    ? 'bg-purple-500/15 text-purple-300 border-purple-500/30'
                    : asset.kind === 'motion'
                      ? 'bg-pink-500/15 text-pink-300 border-pink-500/30'
                      : 'bg-sky-500/15 text-sky-300 border-sky-500/30';
              return (
                <button
                  key={asset.id}
                  type="button"
                  onClick={() => onSelectMediaAsset?.(asset.id)}
                  title={asset.workDir ? `${asset.name} (${asset.workDir})` : asset.name}
                  className={`px-2.5 py-1 rounded-lg border text-[11.5px] font-medium flex items-center gap-1.5 transition cursor-pointer ${
                    active
                      ? 'bg-[#212D44] border-[#4F8CFF]/60 text-[#9EC3FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.25)]'
                      : 'bg-[#0F1218] border-[#252C3B] text-[#B4BECE] hover:text-white hover:border-[#344058]'
                  }`}
                >
                  {asset.kind === 'audio' ? (
                    <Music2 className="w-3 h-3 text-emerald-400 shrink-0" />
                  ) : asset.kind === 'scene' ? (
                    <Clapperboard className="w-3 h-3 text-purple-400 shrink-0" />
                  ) : (
                    <Film className="w-3 h-3 text-pink-400 shrink-0" />
                  )}
                  <span className={`px-1 py-0.2 rounded border text-[9.5px] font-semibold ${kindBadgeCls}`}>
                    {assetKindLabel(asset.kind)}
                  </span>
                  <span className="truncate max-w-[180px]">{asset.name}</span>
                </button>
              );
            })}
          </div>
        )}
      </div>

      {/* Audio Waveform & Synchronized Scrubber */}
      <div className="rounded-2xl bg-[#141820] border border-[#242B3A] p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2.5">
            <button
              type="button"
              onClick={handleTogglePlay}
              className="w-8 h-8 rounded-full bg-[#4F8CFF] hover:bg-[#6299FF] text-white flex items-center justify-center cursor-pointer"
              title={playing ? '暂停试听' : '播放试听'}
            >
              {playing ? <Pause className="w-4 h-4" /> : <Play className="w-4 h-4 ml-0.5" />}
            </button>
            <div>
              <div className="text-[13px] font-semibold text-[#EFF3FA] flex items-center gap-2">
                <Music2 className="w-3.5 h-3.5 text-emerald-400" />
                <span>{activeAudio?.fileName ?? '未绑定 WAV 音频'}</span>
              </div>
              {activeAudio && (
                <div className="text-[11px] font-mono-num text-[#8792A7]">
                  {activeAudio.formatTag} · {formatNumber(activeAudio.sampleRate)} Hz ·{' '}
                  {activeAudio.bitsPerSample}-bit · {activeAudio.channels}ch · 时长{' '}
                  {formatUs(activeAudio.durationUs)} · BLAKE3 {shortHash(activeAudio.blake3Hash, 10)}
                </div>
              )}
            </div>
          </div>

          <div className="font-mono-num text-[12px] text-[#9EC3FF] bg-[#0F1218] px-3 py-1 rounded-lg border border-[#252D3D]">
            帧 #{currentFrame} · {(playheadRatio * durationSec).toFixed(2)}s / {durationSec.toFixed(2)}s
          </div>
        </div>

        {/* SVG Waveform Canvas */}
        <div
          className="relative h-20 rounded-xl bg-[#0D1016] border border-[#202736] overflow-hidden cursor-pointer select-none"
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect();
            handleScrub((e.clientX - rect.left) / Math.max(1, rect.width));
          }}
        >
          <svg
            viewBox="0 0 128 64"
            preserveAspectRatio="none"
            className="w-full h-full"
            aria-label="音频波形预览"
          >
            {(activeAudio?.waveformPeaks ?? Array(128).fill(0.2)).map((peak, i) => {
              const h = Math.max(3, peak * 54);
              const y = (64 - h) / 2;
              const passed = i / 128 <= playheadRatio;
              return (
                <rect
                  key={i}
                  x={i + 0.15}
                  y={y}
                  width={0.7}
                  height={h}
                  rx={0.25}
                  fill={passed ? '#4F8CFF' : '#334155'}
                />
              );
            })}
          </svg>
          <div
            className="absolute top-0 bottom-0 w-0.5 bg-[#F5B942] shadow-[0_0_8px_#F5B942]"
            style={{ left: `${playheadRatio * 100}%` }}
          />
        </div>

        {audioUrl && (
          <audio
            ref={audioRef}
            src={audioUrl}
            onTimeUpdate={(e) => {
              const cur = e.currentTarget.currentTime;
              if (durationSec > 0) setPlayheadRatio(Math.min(1, cur / durationSec));
            }}
            onEnded={() => setPlaying(false)}
            className="hidden"
          />
        )}
      </div>

      {/* Multi-Track Offset Editor & Save Form */}
      <form
        onSubmit={handleSave}
        className="rounded-2xl bg-[#141820] border border-[#242B3A] overflow-hidden"
      >
        <div className="px-4 py-3 bg-[#171C26] border-b border-[#222938] flex items-center justify-between">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[#EFF3FA]">
            <Sliders className="w-4 h-4 text-[#5E9BFF]" />
            <span>多轨时间轴与微秒偏移配置 ({tracks.length} 轨道)</span>
          </div>
          <span className="text-[11px] text-[#7D879B]">
            正偏移表示该轨道晚开始（1 帧 @ 30fps = 33,333 µs）
          </span>
        </div>

        <div className="divide-y divide-[#1D2330]">
          {tracks.map((track) => {
            const kindBadge =
              track.trackKind === 'camera'
                ? 'bg-sky-500/15 text-sky-300 border-sky-500/30'
                : track.trackKind === 'audio'
                  ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30'
                  : 'bg-pink-500/15 text-pink-300 border-pink-500/30';
            return (
              <div
                key={track.id}
                data-testid={`media-track-${track.id}`}
                className="px-4 py-3 flex flex-wrap items-center justify-between gap-3 hover:bg-[#181D27]"
              >
                <div className="min-w-0 space-y-0.5">
                  <div className="flex items-center gap-2 flex-wrap">
                    <span className={`px-1.5 py-0.5 rounded border text-[10px] font-semibold ${kindBadge}`}>
                      {track.trackKind === 'camera'
                        ? '镜头'
                        : track.trackKind === 'audio'
                          ? '音频'
                          : track.isPose
                            ? '姿势 VPD'
                            : '角色动作'}
                    </span>
                    <span className="text-[12.5px] font-semibold text-[#EEF2F9]">
                      {track.trackName}
                    </span>
                  </div>
                  <div className="text-[11px] font-mono-num text-[#7E899E]">
                    {track.relPath}
                    {track.frameMax != null ? ` · 末帧 ${track.frameMax}` : ''}
                    {track.keyframeCount != null ? ` · ${track.keyframeCount} 关键帧` : ''}
                    {track.blake3Hash ? ` · ${shortHash(track.blake3Hash, 8)}` : ''}
                  </div>
                </div>

                {/* Integer Microsecond Offset Controls */}
                <div className="flex items-center gap-1.5 shrink-0">
                  <button
                    type="button"
                    onClick={() => adjustOffsetUs(track.id, -33_333)}
                    className="px-2 py-1 rounded bg-[#1B212E] hover:bg-[#262E40] text-[11px] font-mono-num text-[#CBD3E1] cursor-pointer"
                  >
                    -1帧
                  </button>
                  <input
                    type="number"
                    aria-label={`${track.trackName} 偏移微秒`}
                    value={track.offsetUs}
                    onChange={(e) => setExactOffsetUs(track.id, Number(e.target.value))}
                    className="w-28 h-7.5 px-2 rounded bg-[#0F1218] border border-[#2B3446] font-mono-num text-[11.5px] text-white text-right"
                  />
                  <span className="text-[11px] font-mono-num text-[#7E899E] w-16">
                    µs ({formatUs(track.offsetUs)})
                  </span>
                  <button
                    type="button"
                    onClick={() => adjustOffsetUs(track.id, 33_333)}
                    className="px-2 py-1 rounded bg-[#1B212E] hover:bg-[#262E40] text-[11px] font-mono-num text-[#CBD3E1] cursor-pointer"
                  >
                    +1帧
                  </button>
                </div>
              </div>
            );
          })}
        </div>

        {/* Save Bar */}
        <div className="p-3.5 bg-[#11141B] border-t border-[#222836] flex flex-wrap items-center gap-2.5">
          <input
            type="text"
            value={message}
            onChange={(e) => setMessage(e.target.value)}
            placeholder="填写新版本备注（仅改偏移或配对时复用共享 WAV 哈希，0 字节重复上传）..."
            className="flex-1 min-w-[220px] h-8.5 px-3 rounded-lg bg-[#0E1117] border border-[#2A3242] text-[12px] text-white placeholder:text-[#636C7E] focus:outline-none focus:border-[#4F8CFF]"
          />
          <button
            type="submit"
            disabled={saving || !data}
            className="h-8.5 px-4 rounded-lg bg-[#4F8CFF] hover:bg-[#6299FF] disabled:opacity-45 text-[12px] font-semibold text-white flex items-center gap-1.5 cursor-pointer"
          >
            {saving ? <Loader2 className="w-3.5 h-3.5 animate-spin" /> : <Save className="w-3.5 h-3.5" />}
            <span>保存配对与偏移为新版本</span>
          </button>
        </div>
      </form>

      {/* VMD <-> WAV Pairing Candidates */}
      <div className="rounded-2xl bg-[#141820] border border-[#242B3A] p-4 space-y-3">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-[13px] font-semibold text-[#EFF3FA]">
            <Video className="w-4 h-4 text-emerald-400" />
            <span>VMD ↔ WAV 智能配对候选 ({data?.pairings.length ?? 0})</span>
          </div>
          <span className="text-[11px] text-[#7D879B]">
            以 BLAKE3 内容哈希区分同名不同内容音频，禁止自动错配
          </span>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3" data-testid="audio-pairing-list">
          {(data?.pairings ?? []).map((cand, idx) => {
            const isSelected = activeAudio?.fileId === cand.wavFileId;
            return (
              <div
                key={`${cand.wavFileId}-${idx}`}
                className={`rounded-xl p-3 border space-y-2 ${
                  cand.sameNameConflict
                    ? 'bg-[#221A14] border-amber-500/40'
                    : isSelected
                      ? 'bg-[#152333] border-[#4F8CFF]/60'
                      : 'bg-[#0F1218] border-[#232A38]'
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-[#EFF3FA] font-mono-num truncate">
                      {cand.wavRelPath}
                    </div>
                    <div className="text-[11px] font-mono-num text-[#8792A7]">
                      BLAKE3 {shortHash(cand.wavBlake3Hash, 12)} · 置信度{' '}
                      {Math.round(cand.confidence * 100)}%
                    </div>
                  </div>
                  {cand.sameNameConflict ? (
                    <span className="shrink-0 inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-amber-500/20 border border-amber-400/40 text-amber-200 text-[10px] font-semibold">
                      <AlertTriangle className="w-3 h-3" />
                      <span>同名异内容</span>
                    </span>
                  ) : (
                    isSelected && (
                      <span className="shrink-0 inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-300 text-[10px] font-semibold">
                        <CheckCircle2 className="w-3 h-3" />
                        <span>当前配对</span>
                      </span>
                    )
                  )}
                </div>

                <div className="text-[11px] text-[#AEB8CA] leading-snug">
                  {cand.reasons.join(' · ')}
                </div>

                <div className="flex justify-end">
                  <button
                    type="button"
                    onClick={() => handleApplyPairing(cand)}
                    className="h-7 px-3 rounded-lg bg-[#1E293D] hover:bg-[#283854] border border-[#354C75] text-[11px] font-medium text-[#A9CAFF] cursor-pointer"
                  >
                    {isSelected ? '已选定此音频' : '采纳此配对'}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
