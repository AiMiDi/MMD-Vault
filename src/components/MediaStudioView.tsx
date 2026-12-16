import { lazy, Suspense, useEffect, useMemo, useRef, useState } from 'react';
import { downloadBytes } from '../preview/load';
import { wavInfo } from '../preview/media';
import type { AudioInfoResponse } from '../types/models';
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  Clapperboard,
  Copy,
  Download,
  Film,
  Loader2,
  Music2,
  Pause,
  Play,
  RefreshCw,
  Save,
  Search,
  Sliders,
  Video,
  X,
} from 'lucide-react';
import { buildCommitFileDownloadUrl } from '../api/vaultApi';
import type {
  VariantSummary,
  AssetRecord,
  AudioPairingCandidate,
  MediaTrackItem,
  MediaTracksResponse,
  SaveMediaTracksRequest,
} from '../types/models';
import type { ActorSource } from '../preview/actorFiles';
import { copyTextToClipboard, formatMediaRef } from '../utils/aiRef';
import { assetKindLabel, formatNumber, shortHash } from '../utils/format';

const MotionPlayer = lazy(() =>
  import('./MotionPlayer').then(module => ({ default: module.MotionPlayer })),
);

export type MediaDownloadCategory =
  | 'single_vmd'
  | 'single_wav'
  | 'motion_with_audio'
  | 'full_motion_pack'
  | 'full_performance';

export interface MediaAssetOption extends AssetRecord {
  skinName?: string;
  characterName?: string;
  vmdCount?: number;
}

interface MediaStudioViewProps {
  models?: VariantSummary[];
  localPlayback?: boolean;
  puppetEnabled?: boolean;
  data: MediaTracksResponse | null;
  loading: boolean;
  mediaAssets?: MediaAssetOption[];
  selectedMediaAssetId?: string | null;
  onSelectMediaAsset?: (assetId: string) => void;
  onRefresh: () => void;
  onSaveTracks: (req: SaveMediaTracksRequest) => Promise<void>;
  onDownloadCategory: (category: MediaDownloadCategory) => void;
  onCopiedAiRef?: (refText: string, label: string) => void;
}

const DOWNLOAD_CATEGORIES: Array<{ key: MediaDownloadCategory; label: string }> = [
  { key: 'single_vmd', label: '单 VMD' },
  { key: 'single_wav', label: '单 WAV' },
  { key: 'motion_with_audio', label: '动作+音频' },
  { key: 'full_motion_pack', label: '完整动作包' },
  { key: 'full_performance', label: '完整演出工程' },
];

type MediaKindFilter = 'all' | 'motion' | 'audio';

function formatUs(us: number): string {
  const sign = us < 0 ? '-' : '';
  const absSec = Math.abs(us) / 1_000_000;
  return `${sign}${absSec.toFixed(3)}s`;
}

export function MediaStudioView({
  models = [],
  localPlayback = false,
  puppetEnabled = localPlayback,
  data,
  loading,
  mediaAssets = [],
  selectedMediaAssetId = null,
  onSelectMediaAsset,
  onRefresh,
  onSaveTracks,
  onDownloadCategory,
  onCopiedAiRef,
}: MediaStudioViewProps) {
  const [source, setSource] = useState<ActorSource | null>(null);
  const [physics, setPhysics] = useState(false);
  const [tracks, setTracks] = useState<MediaTrackItem[]>([]);
  const [selectedAudioId, setSelectedAudioId] = useState<string>('');
  const [localAudio, setLocalAudio] = useState<{info:AudioInfoResponse;url:string}|null>(null);
  const [audioError,setAudioError] = useState('');
  const [mix,setMix] = useState(false);
  const [showPacks,setShowPacks] = useState(false);
  const audioTracks = useMemo(() => data?.tracks.filter(t=>t.trackKind==='audio' && t.fileId) ?? [],[data]);
  const hasMotion = Boolean(puppetEnabled && data?.tracks.some(t=>t.fileId && t.trackKind!=='audio'));
  const [message, setMessage] = useState('');
  const [saving, setSaving] = useState(false);
  const [copiedMediaRef, setCopiedMediaRef] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
    },
    [],
  );

  const activeMediaAsset = useMemo(() => {
    const targetId = selectedMediaAssetId ?? data?.assetId ?? null;
    if (!targetId) return null;
    return mediaAssets.find((a) => a.id === targetId) ?? null;
  }, [mediaAssets, selectedMediaAssetId, data?.assetId]);

  const activeMediaRefText = useMemo(() => {
    if (!activeMediaAsset && !data) return '';
    const target = activeMediaAsset
      ? {
          id: activeMediaAsset.legacyVariantId || activeMediaAsset.id,
          name: activeMediaAsset.name,
          characterName: activeMediaAsset.characterName,
          skinName: activeMediaAsset.skinName,
          kind: activeMediaAsset.kind,
        }
      : {
          id: data!.assetId,
          name: data!.assetName,
          kind: 'motion',
        };
    const ver =
      data && (data.commitId || data.versionLabel)
        ? { id: data.commitId, versionLabel: data.versionLabel }
        : null;
    return formatMediaRef(target, ver);
  }, [activeMediaAsset, data]);

  const handleCopyMediaRef = async () => {
    if (!activeMediaRefText) return;
    const ok = await copyTextToClipboard(activeMediaRefText);
    if (ok) {
      setCopiedMediaRef(true);
      if (copyTimerRef.current != null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedMediaRef(false), 1800);
      onCopiedAiRef?.(activeMediaRefText, '动作音频 AI 引用');
    }
  };

  // Left sidebar search / type / subgroup filters (#196)
  const [searchQuery, setSearchQuery] = useState('');
  const [kindFilter, setKindFilter] = useState<MediaKindFilter>('all');
  const [subgroupFilter, setSubgroupFilter] = useState<string>('ALL');

  // Playback / scrub state
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const [playing, setPlaying] = useState(false);
  const [playheadRatio, setPlayheadRatio] = useState(0);

  useEffect(() => {
    if (!data) return;
    setTracks(data.tracks);
    setMix(false);
    setSelectedAudioId(data.audioInfos[0]?.fileId ?? '');
    setMessage('');
    setPlayheadRatio(0);
    setPlaying(false);
  }, [data]);

  useEffect(() => {
    setLocalAudio(null); setAudioError(''); setPlaying(false); setPlayheadRatio(0);
    const track = audioTracks.find(t=>t.fileId===selectedAudioId);
    if (!localPlayback || !data || !track?.fileId || (hasMotion&&!mix)) return;
    const controller = new AbortController();
    const commit = track.targetCommitId || data.commitId;
    let url = '';
    void downloadBytes(buildCommitFileDownloadUrl(commit,track.fileId),256*1024*1024,controller.signal)
      .then(bytes=>{
        if (controller.signal.aborted) return;
        const info = wavInfo(bytes,track,commit);
        url=URL.createObjectURL(new Blob([bytes],{type:'audio/wav'}));
        setLocalAudio({info,url});
      }).catch(e=>{if(!controller.signal.aborted)setAudioError(String(e));});
    return ()=>{controller.abort();if(url)URL.revokeObjectURL(url);};
  },[data,localPlayback,selectedAudioId,audioTracks,mix,hasMotion]);

  const subgroups = useMemo(() => {
    const counts = new Map<string, number>();
    for (const a of mediaAssets) {
      const sub = a.skinName?.trim();
      if (sub) {
        counts.set(sub, (counts.get(sub) ?? 0) + 1);
      }
    }
    return Array.from(counts.entries()).sort((a, b) => b[1] - a[1]);
  }, [mediaAssets]);

  const effectiveSubgroup =
    subgroupFilter !== 'ALL' && !subgroups.some(([s]) => s === subgroupFilter)
      ? 'ALL'
      : subgroupFilter;

  const filteredMediaAssets = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return mediaAssets.filter((asset) => {
      if (kindFilter === 'motion' && asset.kind.toLowerCase() !== 'motion') return false;
      if (kindFilter === 'audio' && asset.kind.toLowerCase() !== 'audio') return false;
      if (effectiveSubgroup !== 'ALL' && (asset.skinName?.trim() || '') !== effectiveSubgroup) {
        return false;
      }
      if (!q) return true;
      return [asset.name, asset.skinName ?? '', asset.characterName ?? '', asset.workDir ?? '']
        .join(' ')
        .toLowerCase()
        .includes(q);
    });
  }, [mediaAssets, kindFilter, effectiveSubgroup, searchQuery]);

  const storedAudio = useMemo(
    () =>
      data?.audioInfos.find((a) => a.fileId === selectedAudioId) ??
      data?.audioInfos[0] ??
      null,
    [data?.audioInfos, selectedAudioId],
  );

  const activeAudio = localPlayback ? localAudio?.info : storedAudio;
  const audioUrl = localPlayback ? localAudio?.url :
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
        const source = prev.find(t => t.trackKind === 'audio' && t.fileId === cand.wavFileId);
        return prev.map((t) =>
          t.trackKind === 'audio' && (!localPlayback || t === source)
            ? {
                ...t,
                targetCommitId: source?.targetCommitId ?? data?.commitId,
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
        audioCommitId: activeAudio?.commitId ?? data.commitId,
        audioFileId: activeAudio?.fileId ?? null,
      });
      setMessage('');
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      data-testid="media-studio-view"
      className="flex-1 min-h-0 flex bg-[#0F1115] overflow-hidden"
    >
      <button type="button" className="mv-pack-switch" aria-expanded={showPacks}
        onClick={() => setShowPacks(!showPacks)}>{showPacks ? '收起动作包' : '选择动作包'}</button>
      {/* Left Searchable Scrollable Sidebar (2-Pane Eagle Studio Layout #196) */}
      <aside
        data-testid="media-asset-selector"
        data-open={showPacks}
        className="w-72 shrink-0 bg-[#12161E] border-r border-[#232936] flex flex-col overflow-hidden select-none"
      >
        <div className="p-3 border-b border-[#1F2532] space-y-2.5 shrink-0">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[12.5px] font-semibold text-[#EFF3FA] flex items-center gap-1.5">
              <Film className="w-3.5 h-3.5 text-pink-400" />
              <span>动作与音频库</span>
            </span>
            <span className="font-mono-num text-[10.5px] px-1.5 py-0.5 rounded bg-[#1A202C] text-[#96A2B8]">
              {filteredMediaAssets.length} / {mediaAssets.length}
            </span>
          </div>

          {/* Instant Search */}
          <div className="relative">
            <Search className="w-3.5 h-3.5 text-[#707A8E] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="搜索动作、姿势、音频..."
              aria-label="搜索动作、姿势、音频"
              className="w-full h-7.5 pl-8 pr-7 rounded-lg bg-[#0D1016] border border-[#262D3B] text-[12px] text-[#ECEEF2] placeholder:text-[#667085] focus:outline-none focus:border-[#4F8CFF]"
            />
            {searchQuery && (
              <button
                type="button"
                onClick={() => setSearchQuery('')}
                aria-label="清除动作搜索"
                className="absolute right-1.5 top-1/2 -translate-y-1/2 p-1 text-[#7D879B] hover:text-white cursor-pointer"
              >
                <X className="w-3 h-3" />
              </button>
            )}
          </div>

          {/* Type Filter Chips: 全部 / 动作 VMD / 音频 WAV */}
          <div className="flex items-center gap-1 bg-[#0D1016] p-0.5 rounded-lg border border-[#222836]">
            {(
              [
                ['all', '全部'],
                ['motion', '动作 VMD'],
                ['audio', '音频 WAV'],
              ] as Array<[MediaKindFilter, string]>
            ).map(([k, label]) => (
              <button
                key={k}
                type="button"
                onClick={() => setKindFilter(k)}
                className={`flex-1 py-1 rounded-md text-[11px] font-medium transition cursor-pointer ${
                  kindFilter === k
                    ? 'bg-[#253046] text-[#9CC0FF]'
                    : 'text-[#8E98AC] hover:text-white'
                }`}
              >
                {label}
              </button>
            ))}
          </div>

          {/* Subgroup Filter Chips (MEI / 武斗 / 走路 / 400个以上姿势 ...) */}
          {subgroups.length > 0 && (
            <div className="flex flex-wrap gap-1 max-h-20 overflow-y-auto pr-0.5">
              <button
                type="button"
                onClick={() => setSubgroupFilter('ALL')}
                className={`px-2 py-0.5 rounded-md border text-[10.5px] font-medium transition cursor-pointer ${
                  effectiveSubgroup === 'ALL'
                    ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#9EC3FF]'
                    : 'bg-[#0F1218] border-[#242B39] text-[#8E98AC] hover:text-white'
                }`}
              >
                全部分类
              </button>
              {subgroups.map(([name, count]) => (
                <button
                  key={name}
                  type="button"
                  onClick={() => setSubgroupFilter(name)}
                  className={`px-2 py-0.5 rounded-md border text-[10.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                    effectiveSubgroup === name
                      ? 'bg-[#212D44] border-[#4F8CFF]/50 text-[#9EC3FF]'
                      : 'bg-[#0F1218] border-[#242B39] text-[#8E98AC] hover:text-white'
                  }`}
                >
                  <span className="truncate max-w-[110px]">{name}</span>
                  <span className="font-mono-num text-[9.5px] opacity-75">{count}</span>
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Scrollable Motion / Audio Project List */}
        <div className="flex-1 overflow-y-auto p-2 space-y-1">
          {filteredMediaAssets.length === 0 ? (
            <div className="py-10 px-3 text-center text-[11.5px] text-[#788296] leading-relaxed">
              {mediaAssets.length === 0
                ? '尚未发现动作或音频资产（扫描或导入 VMD/WAV 目录后将自动显示）'
                : '当前搜索或分类未命中动作/音频项目'}
            </div>
          ) : (
            filteredMediaAssets.map((asset) => {
              const active =
                selectedMediaAssetId === asset.id ||
                (!selectedMediaAssetId && data?.assetId === asset.id);
              const kindLower = asset.kind.toLowerCase();
              const badgeCls =
                kindLower === 'audio'
                  ? 'bg-emerald-500/15 text-emerald-300 border-emerald-500/30'
                  : kindLower === 'scene'
                    ? 'bg-purple-500/15 text-purple-300 border-purple-500/30'
                    : 'bg-pink-500/15 text-pink-300 border-pink-500/30';
              return (
                <button
                  key={asset.id}
                  type="button"
                  onClick={() => { onSelectMediaAsset?.(asset.id); setShowPacks(false); }}
                  title={asset.workDir ? `${asset.name} (${asset.workDir})` : asset.name}
                  className={`w-full text-left px-2.5 py-2 rounded-lg border transition cursor-pointer flex items-start gap-2 ${
                    active
                      ? 'bg-[#1D283E] border-[#4F8CFF]/60 text-[#F3F6FB] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.22)]'
                      : 'bg-[#0F1218]/60 border-transparent hover:bg-[#171C26] hover:border-[#262E3E] text-[#CBD3E1]'
                  }`}
                >
                  <div className="mt-0.5 shrink-0">
                    {kindLower === 'audio' ? (
                      <Music2 className="w-3.5 h-3.5 text-emerald-400" />
                    ) : kindLower === 'scene' ? (
                      <Clapperboard className="w-3.5 h-3.5 text-purple-400" />
                    ) : (
                      <Film className="w-3.5 h-3.5 text-pink-400" />
                    )}
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="text-[12px] font-medium truncate leading-snug">
                      {asset.name}
                    </div>
                    <div className="flex items-center gap-1.5 mt-1">
                      <span
                        className={`px-1 py-0.2 rounded border text-[9.5px] font-semibold shrink-0 ${badgeCls}`}
                      >
                        {assetKindLabel(asset.kind)}
                      </span>
                      {asset.skinName && (
                        <span className="text-[10.5px] text-[#7D879B] truncate">
                          {asset.skinName}
                        </span>
                      )}
                      {asset.vmdCount != null && asset.vmdCount > 0 && (
                        <span className="text-[10px] font-mono-num text-[#7E899E] ml-auto shrink-0">
                          {asset.vmdCount} 项
                        </span>
                      )}
                    </div>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </aside>

      {/* Right Main Workspace: Waveform + Multi-Track Timeline + VMD<->WAV Pairings */}
      <div className="flex-1 min-w-0 overflow-y-auto p-5 space-y-5">
        {loading && !data ? (
          <div className="h-full min-h-[300px] flex flex-col items-center justify-center gap-2 text-[#8892A6]">
            <Loader2 className="w-6 h-6 animate-spin text-[#5E9BFF]" />
            <span className="text-[13px]">正在读取轨道清单…</span>
          </div>
        ) : (
          <>
            {/* Top Bar */}
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="space-y-0.5 min-w-0">
                <h2 className="text-[16px] font-semibold text-[#F2F5FA] flex items-center gap-2 flex-wrap">
                  <Film className="w-4.5 h-4.5 text-pink-400 shrink-0" />
                  <span>{puppetEnabled ? '动作工作台' : '动作、镜头与音频工作台 (M5)'}</span>
                  {data?.versionLabel && (
                    <span className="font-mono-num text-[11.5px] px-2 py-0.5 rounded bg-[#1A2233] text-[#9AC0FF] truncate max-w-[260px]">
                      {data.assetName} · {data.versionLabel}
                    </span>
                  )}
                </h2>
                <p hidden={puppetEnabled} className="text-[12px] text-[#8892A6]">
                  纯净动作/音频视图（3D 舞台场景已归入「资产库 → 场景库」）；支持整数微秒多轨对齐与 BLAKE3 防错配
                </p>
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {activeMediaRefText && (
                  <button
                    type="button"
                    data-testid="media-copy-ai-ref"
                    onClick={() => void handleCopyMediaRef()}
                    title={`复制 AI 引用路径：${activeMediaRefText}`}
                    className={`h-7.5 px-2.5 rounded-lg border text-[11.5px] font-medium flex items-center gap-1 transition cursor-pointer ${
                      copiedMediaRef
                        ? 'bg-emerald-500/20 border-emerald-400/50 text-emerald-200'
                        : 'bg-[#1A2438] hover:bg-[#23324D] border-[#31466E] text-[#A5C6FF] hover:text-white'
                    }`}
                  >
                    {copiedMediaRef ? (
                      <>
                        <Check className="w-3 h-3" />
                        <span>已复制</span>
                      </>
                    ) : (
                      <>
                        <Copy className="w-3 h-3" />
                        <span>复制引用</span>
                      </>
                    )}
                  </button>
                )}
                {hasMotion && <button type="button" className="h-8 px-3 rounded-lg text-xs bg-[#253956] text-[#bad5ff] cursor-pointer" onClick={()=>setMix(!mix)}>{mix?'返回动作预览':'音频与轨道'}</button>}
                {(!hasMotion || mix) && DOWNLOAD_CATEGORIES.map((cat) => (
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
                  <RefreshCw className={`w-3 h-3 text-[#5E9BFF] ${loading ? 'animate-spin' : ''}`} />
                  <span>刷新</span>
                </button>
              </div>
            </div>

            {hasMotion && !mix && data ?
              <Suspense fallback={<span className="text-slate-400">正在加载本机渲染器…</span>}>
                <MotionPlayer
                  key={data.commitId}
                  data={data}
                  models={models}
                  source={source}
                  setSource={setSource}
                  physics={physics}
                  setPhysics={setPhysics}
                />
              </Suspense> : <>
            {localPlayback && audioTracks.length>0 && <div className="space-y-2">
              <select className="rounded-lg text-xs text-slate-200 bg-[#1a2330] p-2 w-full" aria-label="选择音频" value={selectedAudioId} onChange={e=>setSelectedAudioId(e.target.value)}>
                <option value="">选择 WAV，在本机读取波形</option>
                {audioTracks.map(t=><option key={t.id} value={t.fileId!}>{t.relPath || t.trackName}</option>)}
              </select>
              {audioError && <p role="alert" className="text-amber-300 text-xs">{audioError}</p>}
            </div>}
            {(!localPlayback || activeAudio) &&
            /* Audio Waveform & Synchronized Scrubber */
            <div className="rounded-2xl bg-[#141820] border border-[#242B3A] p-4 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2.5">
                  <button
                    type="button"
                    onClick={handleTogglePlay}
                    className="w-8 h-8 rounded-full bg-[#4F8CFF] hover:bg-[#6299FF] text-white flex items-center justify-center cursor-pointer"
                    title={playing ? '暂停试听' : '播放试听'}
                  >
                    {playing ? (
                      <Pause className="w-4 h-4" />
                    ) : (
                      <Play className="w-4 h-4 ml-0.5" />
                    )}
                  </button>
                  <div>
                    <div className="text-[13px] font-semibold text-[#F0F4FA] flex items-center gap-1.5">
                      <Music2 className="w-3.5 h-3.5 text-emerald-400" />
                      <span>{activeAudio ? activeAudio.fileName : '未绑定 WAV 音频'}</span>
                    </div>
                    {activeAudio && (
                      <div className="text-[11px] font-mono-num text-[#8792A7]">
                        {activeAudio.formatTag} · {formatNumber(activeAudio.sampleRate)} Hz ·{' '}
                        {activeAudio.bitsPerSample}bit · {activeAudio.channels}ch · 时长{' '}
                        {(activeAudio.durationUs / 1_000_000).toFixed(2)}s · BLAKE3{' '}
                        {shortHash(activeAudio.blake3Hash, 10)}
                      </div>
                    )}
                  </div>
                </div>

                <div className="text-[11.5px] font-mono-num text-[#9AC0FF] bg-[#10141D] border border-[#242D3E] px-2.5 py-1 rounded-lg">
                  帧 #{currentFrame} · {(playheadRatio * durationSec).toFixed(2)}s /{' '}
                  {durationSec.toFixed(2)}s (30fps)
                </div>
              </div>

              {audioUrl && (
                <audio
                  ref={audioRef}
                  src={audioUrl}
                  onTimeUpdate={(e) => {
                    const el = e.currentTarget;
                    if (el.duration > 0) setPlayheadRatio(el.currentTime / el.duration);
                  }}
                  onEnded={() => setPlaying(false)}
                  className="hidden"
                />
              )}

              {/* SVG Waveform Visualization */}
              <div
                data-testid="audio-waveform"
                onClick={(e) => {
                  const rect = e.currentTarget.getBoundingClientRect();
                  if (rect.width > 0) {
                    handleScrub((e.clientX - rect.left) / rect.width);
                  }
                }}
                className="relative h-20 rounded-xl bg-[#0D1016] border border-[#222938] px-2 py-2 cursor-pointer overflow-hidden"
                title="点击波形任意位置跳转试听与帧预览"
              >
                <svg
                  viewBox="0 0 640 64"
                  preserveAspectRatio="none"
                  className="w-full h-full"
                  aria-label="WAV 音频波形"
                >
                  {(activeAudio?.waveformPeaks ?? Array.from({ length: 64 }, () => 0.25)).map(
                    (peak, idx, arr) => {
                      const barW = 640 / arr.length;
                      const h = Math.max(4, peak * 58);
                      const y = (64 - h) / 2;
                      const passed = idx / arr.length <= playheadRatio;
                      return (
                        <rect
                          key={idx}
                          x={idx * barW + 1}
                          y={y}
                          width={Math.max(1.5, barW - 2)}
                          height={h}
                          rx={1}
                          fill={passed ? '#4F8CFF' : '#2F3B52'}
                        />
                      );
                    },
                  )}
                </svg>
                <div
                  className="absolute top-0 bottom-0 w-0.5 bg-amber-400 pointer-events-none"
                  style={{ left: `${playheadRatio * 100}%` }}
                />
              </div>

              <input
                type="range"
                min={0}
                max={1000}
                value={Math.round(playheadRatio * 1000)}
                onChange={(e) => handleScrub(Number(e.target.value) / 1000)}
                aria-label="音轨时间轴进度"
                className="w-full accent-[#4F8CFF] cursor-pointer"
              />
            </div>

            }
            {/* Multi-Track Timeline with Integer Microsecond Offsets */}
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
                {tracks.length === 0 ? (
                  <div className="px-4 py-6 text-center text-[12px] text-[#7A8499]">
                    当前项目尚未包含已解析的动作/镜头/音频轨道
                  </div>
                ) : (
                  tracks.map((track) => {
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
                            <span
                              className={`px-1.5 py-0.5 rounded border text-[10px] font-semibold ${kindBadge}`}
                            >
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
                  })
                )}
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
                  {saving ? (
                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                  ) : (
                    <Save className="w-3.5 h-3.5" />
                  )}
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
                          BLAKE3 {shortHash(cand.wavBlake3Hash, 12)} · {localPlayback ? '同名候选' : '置信度 ' + Math.round(cand.confidence * 100) + '%'}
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
            </>}
          </>
        )}
      </div>
    </div>
  );
}
