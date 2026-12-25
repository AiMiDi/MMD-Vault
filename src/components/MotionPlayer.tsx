import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Box,
  Plus,
  Minus,
  RotateCcw,
  Maximize2,
  Minimize2,
  Bone,
  Play,
  Pause,
  Search,
  Footprints,
  PersonStanding,
  Rotate3D,
  ChevronLeft,
  ChevronRight,
} from 'lucide-react';
import './motion-player.css';
import { ActorPicker, type ActorSelection } from './ActorPicker';
import type { Actor, Binding } from '../preview/actor';
import type { Clip } from '../preview/rig';
import { buildCommitFileDownloadUrl } from '../api/vaultApi';
import type { MediaTracksResponse } from '../types/models';
import { downloadBytes } from '../preview/load';
import type { Motion } from '../preview/motion';
import { playbackStamp } from '../preview/clock';
import { createPuppet } from '../preview/puppet';

const btn =
  'rounded-lg px-3 py-1.5 bg-[#222c40] text-slate-200 aria-pressed:bg-[#335f9d] hover:bg-[#354865] cursor-pointer disabled:opacity-40';
type Selection = ActorSelection & { physics: boolean; setPhysics: (v: boolean) => void };
type Playback = {
  id: string;
  frame: number;
  playing: boolean;
  angle: number;
  speed: number;
  zoom: number;
  pan: number;
  pmx: boolean;
};
const MAX_TRACK_CACHE = 4;

type Loaded = { id: string; motion?: Motion; clip: Clip; error?: string };

function Viewer({
  bookmark,
  loaded,
  cycle,
  source,
  physics,
  setPhysics,
  loadError,
}: {
  bookmark: { current: Playback | null };
  loaded: Loaded | null;
  cycle: boolean;
  loadError: string;
} & Pick<Selection, 'source' | 'physics' | 'setPhysics'>) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [previous] = useState(() => bookmark.current);
  const [angle, setAngle] = useState(previous?.pmx && source ? previous.angle : source ? 0 : 55);
  const [speed, setSpeed] = useState(previous?.speed ?? 1);
  const [bones, setBones] = useState(false);
  const [pan, setPan] = useState(previous?.pan ?? 0);
  const [zoom, setZoom] = useState(previous?.zoom ?? 1);
  const [failed, setFailed] = useState('');
  const [progress, setProgress] = useState('正在本机加载 PMX…');
  const [actor, setActor] = useState<Actor | null>(null);
  const [bound, setBound] = useState<{ loaded: Loaded; binding?: Binding } | null>(null);
  const [frame, setFrame] = useState(0);
  const [playing, setPlaying] = useState(false);
  const frameRef = useRef(0);
  const sliderRef = useRef<HTMLInputElement>(null);
  const frameTextRef = useRef<HTMLSpanElement>(null);
  const prevBtnRef = useRef<HTMLButtonElement>(null);
  const nextBtnRef = useRef<HTMLButtonElement>(null);
  const active = useRef<((wrapped?: boolean) => void) | null>(null);
  const [fast, setFast] = useState(true);
  const [fps, setFps] = useState(0);
  const drag = useRef<{ x: number; y: number; angle: number; pan: number } | null>(null);
  const display = useRef({ angle, bones, physics, zoom, pan });
  const motion = loaded?.motion;
  const error = loadError || failed || (!source && loaded?.error);
  const binding = bound?.binding;
  const end = source ? binding?.end : motion?.end;
  const ready = !!loaded && bound?.loaded === loaded && end != null && !error;
  const physical = !!actor?.dynamic && physics;

  const syncFrameDom = (f: number, total?: number) => {
    if (sliderRef.current) sliderRef.current.value = String(f);
    if (frameTextRef.current) frameTextRef.current.textContent = String(f);
    if (prevBtnRef.current) prevBtnRef.current.disabled = f <= 0;
    if (nextBtnRef.current && total != null) nextBtnRef.current.disabled = f >= total;
  };

  useEffect(() => {
    if (ready)
      bookmark.current = {
        id: loaded.id,
        playing,
        frame: frameRef.current,
        angle,
        zoom,
        pan,
        speed,
        pmx: !!source,
      };
  }, [ready, loaded, playing, frame, angle, zoom, pan, speed, source, bookmark]);

  useEffect(() => {
    if (!source) return;
    const abort = new AbortController();
    const signal = abort.signal;
    let current: Actor | undefined;
    void import('../preview/actor')
      .then(async ({ createActor }) => {
        signal.throwIfAborted();
        current = await createActor(ref.current!, source, signal, setProgress);
        if (signal.aborted) current.dispose();
        else setActor(current);
      })
      .catch((e) => {
        if (!signal.aborted) setFailed('模型加载失败 · ' + String(e));
      });
    return () => {
      abort.abort();
      current?.dispose();
    };
  }, [source]);
  useEffect(() => {
    const canvas = ref.current!;
    const abort = new AbortController();
    const signal = abort.signal;
    let puppet: ReturnType<typeof createPuppet> | undefined;
    let observer: ResizeObserver | undefined;
    frameRef.current = 0;
    setFrame(0);
    setPlaying(false);
    setBound(null);
    if (source && !actor) return;
    setFailed('');
    if (!loaded) return;
    const fail = (e: unknown) => {
      if (!signal.aborted) {
        setFailed(e instanceof Error ? e.message : String(e));
        setPlaying(false);
      }
    };
    async function bind() {
      let last = 0;
      if (actor && loaded) {
        const stats = await actor.loadClip(loaded.clip, display.current.physics, signal, cycle);
        if (signal.aborted) return;
        setBound({ loaded, binding: stats });
        last = stats.end;
      } else if (motion && loaded) {
        puppet = createPuppet(canvas);
        setBound({ loaded });
        last = motion.end;
      } else return;
      const draw = (wrapped = false) => {
        if (signal.aborted) return;
        const d = display.current;
        try {
          if (actor) actor.draw(frameRef.current, d.angle, d.zoom, d.physics, d.pan, wrapped);
          else if (motion) puppet?.draw(motion, frameRef.current, d.angle, d.bones, cycle);
        } catch (e) {
          fail(e);
        }
      };
      active.current = draw;
      observer = new ResizeObserver(() => draw());
      observer.observe(canvas);
      // Allow comparing two models at the same paused frame.
      const resume = bookmark.current?.id === loaded.id ? bookmark.current : null;
      frameRef.current = Math.min(resume?.frame ?? 0, last);
      syncFrameDom(frameRef.current, last);
      setFrame(frameRef.current);
      setPlaying(
        last > 0 &&
          (resume?.playing ?? !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches),
      );
      draw();
    }
    void bind().catch(fail);
    return () => {
      abort.abort();
      observer?.disconnect();
      active.current = null;
      puppet?.dispose();
    };
  }, [actor, source, loaded, motion, cycle, bookmark]);
  useEffect(() => {
    display.current = { angle, bones, zoom, physics, pan };
    active.current?.();
  }, [angle, bones, zoom, physics, pan]);
  useEffect(() => {
    if (!ready || !actor?.detail) return;
    actor.detail(fast && playing);
    active.current?.();
  }, [fast, playing, ready, actor]);

  useEffect(() => {
    if (!playing || !ready || !end) return;
    let raf = 0,
      start = -1,
      count = 0,
      measuredAt = 0;
    let initial = frameRef.current,
      previousLoop = 0;
    setFps(0);
    const tick = (now: number) => {
      if (start < 0) {
        start = measuredAt = now;
        initial = frameRef.current;
        previousLoop = 0;
        count = 0;
      }
      const { frame: f, lap } = playbackStamp(now - start, initial, end, speed, cycle);
      const wrapped = lap !== previousLoop;
      previousLoop = lap;
      if (f !== frameRef.current || wrapped) {
        frameRef.current = f;
        syncFrameDom(f, end);
        active.current?.(wrapped);
        count++;
      }
      if (now - measuredAt >= 1000) {
        setFps(Math.round((count * 1000) / (now - measuredAt)));
        measuredAt = now;
        count = 0;
      }
      raf = requestAnimationFrame(tick);
    };
    const restart = () => {
      start = -1;
    };
    document.addEventListener('visibilitychange', restart);
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      document.removeEventListener('visibilitychange', restart);
      // Keep React state and bookmark synchronized when playback pauses or stops.
      setFrame(frameRef.current);
      if (bookmark.current) bookmark.current.frame = frameRef.current;
    };
  }, [playing, ready, speed, end, cycle, loaded]);
  function seek(value: number) {
    setPlaying(false);
    frameRef.current = Math.min(end ?? 0, Math.max(0, value));
    syncFrameDom(frameRef.current, end);
    setFrame(frameRef.current);
    active.current?.();
  }
  return (
    <>
      <div className="mv-viewbar">
        <Rotate3D size={16} aria-hidden />
        {[
          [0, '正面'],
          [55, '斜侧'],
          [90, '侧面'],
          [180, '背面'],
        ].map(([a, name]) => (
          <button
            type="button"
            className={btn}
            key={name}
            aria-pressed={angle === a}
            onClick={() => setAngle(+a)}
          >
            {name}
          </button>
        ))}
        {source ? (
          <div className="mv-physics">
            {actor?.detail && !!end && (
              <button
                type="button"
                aria-pressed={fast}
                title="播放时简化网格并关闭描边，暂停恢复原画。物理精度保持不变。"
                onClick={() => setFast(!fast)}
              >
                流畅
              </button>
            )}
            <button
              type="button"
              aria-pressed={physical}
              disabled={!actor?.dynamic}
              onClick={() => setPhysics(!physics)}
              title={
                actor && !actor.dynamic ? '模型没有动态刚体' : '使用本机 Bullet 模拟刚体与关节'
              }
            >
              <i />
              物理演算
            </button>
            <button
              type="button"
              title="重置物理"
              aria-label="重置物理"
              disabled={!physical}
              onClick={() => {
                actor?.reset();
                active.current?.();
              }}
            >
              <RotateCcw size={14} />
            </button>
          </div>
        ) : (
          <button
            type="button"
            className={btn + ' ml-auto inline-flex gap-2 items-center'}
            aria-pressed={bones}
            onClick={() => setBones(!bones)}
          >
            {bones ? <Box size={14} /> : <Bone size={14} />}
            {bones ? '切回木偶' : '查看骨架'}
          </button>
        )}
      </div>
      <div className="mv-studio">
        <canvas
          ref={ref}
          style={{ visibility: ready ? 'visible' : 'hidden' }}
          aria-label="拖动可旋转的本机动作预览"
          title={source ? '左右拖动旋转，上下拖动调整高度' : undefined}
          className="w-full h-[min(40vh,440px)] min-h-[230px] rounded-xl touch-none cursor-grab active:cursor-grabbing bg-[radial-gradient(ellipse_at_center,#313d53,#101620)]"
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = { x: e.clientX, y: e.clientY, angle, pan };
          }}
          onPointerMove={(e) => {
            if (drag.current && source)
              setPan(
                Math.max(
                  -0.85,
                  Math.min(
                    0.85,
                    drag.current.pan +
                      (e.clientY - drag.current.y) / e.currentTarget.clientHeight / zoom,
                  ),
                ),
              );
            if (drag.current)
              setAngle(Math.round(drag.current.angle + (e.clientX - drag.current.x) * 0.7));
          }}
          onLostPointerCapture={() => {
            drag.current = null;
          }}
        />
        {source && ready && (
          <div className="mv-zoom">
            <button
              type="button"
              aria-label="放大"
              disabled={zoom >= 2.5}
              onClick={() => setZoom(Math.min(2.5, zoom + 0.25))}
            >
              <Plus size={15} />
            </button>
            <button
              type="button"
              title="重置缩放与高度"
              onClick={() => {
                setZoom(1);
                setPan(0);
              }}
            >
              {Math.round(zoom * 100)}%
            </button>
            <button
              type="button"
              aria-label="缩小"
              disabled={zoom <= 0.5}
              onClick={() => setZoom(Math.max(0.5, zoom - 0.25))}
            >
              <Minus size={15} />
            </button>
          </div>
        )}
        {!ready && (
          <div className="mv-curtain" role={error ? 'alert' : 'status'}>
            {error ||
              (source && !actor
                ? progress
                : source && loaded
                  ? '正在匹配动作…'
                  : '正在本机读取动作…')}
          </div>
        )}
        <span className="mv-local">
          <i />
          本机预览
        </span>
        <span className="mv-readout">
          {Math.round(((angle % 360) + 360) % 360)}°&ensp; / &ensp;
          {!end ? 'POSE' : !playing ? '暂停' : fps ? fps + ' FPS' : '播放中'}
        </span>
      </div>
      {ready &&
        (end ? (
          <div className="mv-transport">
            <button
              type="button"
              className="mv-play"
              aria-label={playing ? '暂停动作' : '播放动作'}
              onClick={() => setPlaying(!playing)}
            >
              {playing ? (
                <Pause size={16} fill="currentColor" />
              ) : (
                <Play size={16} fill="currentColor" />
              )}
            </button>
            <button
              ref={prevBtnRef}
              type="button"
              className={btn}
              onClick={() => seek(Math.ceil(frameRef.current) - 1)}
              disabled={!frame}
              aria-label="上一帧"
            >
              <ChevronLeft size={15} />
            </button>
            <input
              ref={sliderRef}
              aria-label="动作进度"
              type="range"
              className="flex-1 min-w-20 accent-[#6fa9ff]"
              min={0}
              max={end}
              step={0.5}
              defaultValue={frame}
              onChange={(e) => seek(+e.target.value)}
            />
            <button
              ref={nextBtnRef}
              type="button"
              className={btn}
              onClick={() => seek(Math.floor(frameRef.current) + 1)}
              disabled={frame === end}
              aria-label="下一帧"
            >
              <ChevronRight size={15} />
            </button>
            <span className="tabular-nums">
              <span
                ref={frameTextRef}
                className="inline-block text-right"
                style={{ minWidth: String(end).length + 2 + 'ch' }}
              >
                {frame}
              </span>{' '}
              / {end} 帧 · {(end / 30).toFixed(2)} 秒
            </span>
            <select
              aria-label="动作速度"
              className={btn}
              value={speed}
              onChange={(e) => setSpeed(+e.target.value)}
            >
              {[0.25, 0.5, 1, 1.5, 2].map((s) => (
                <option key={s} value={s}>
                  {s}×
                </option>
              ))}
            </select>
          </div>
        ) : (
          <span className="mv-transport">静态姿势 · 拖动旋转视角</span>
        ))}
      {ready && (
        <footer>
          {actor && binding ? (
            <>
              {binding.matched}/{binding.tracks} 骨骼 · {binding.morphs} 表情 · {actor.bodies} 刚体
              · {actor.joints} 关节
              {physical ? ' · Bullet 60 Hz' : !actor.dynamic ? ' · 无动态刚体' : ''}
              {binding.seamless && ' · 连续循环'}
              {actor.missing > 0 && (
                <span className="text-amber-300"> · 缺 {actor.missing} 张贴图</span>
              )}
            </>
          ) : (
            '拖动旋转视角 · 水平跟随 · 主要骨骼与足部 IK 近似预览'
          )}
        </footer>
      )}
    </>
  );
}

export function MotionPlayer({
  data,
  models,
  source,
  setSource,
  physics,
  setPhysics,
}: { data: MediaTracksResponse } & Selection) {
  const [expanded, setExpanded] = useState(false);
  useEffect(() => {
    if (!expanded) return;
    const escape = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !document.querySelector('dialog[open]')) setExpanded(false);
    };
    window.addEventListener('keydown', escape);
    return () => window.removeEventListener('keydown', escape);
  }, [expanded]);
  const bookmark = useRef<Playback | null>(null);
  const [stage, setStage] = useState(0);
  const files = useMemo(
    () =>
      data.tracks.filter(
        (t) =>
          t.fileId && t.trackKind !== 'audio' && (!t.relPath || /\.(vmd|vpd)$/i.test(t.relPath)),
      ),
    [data],
  );
  const [id, setId] = useState(
    () =>
      files.find((f) => /歩き10L|walk[ _]?cycle|走路循环/i.test(f.trackName))?.id ??
      files[0]?.id ??
      '',
  );
  const [query, setQuery] = useState('');
  const matches = files.filter((f) =>
    (f.relPath || f.trackName).toLowerCase().includes(query.trim().toLowerCase()),
  );
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [error, setError] = useState('');
  const track = files.find((t) => t.id === id);
  const ticket = useRef(0);
  const trackCacheRef = useRef<Map<string, Loaded>>(new Map());
  useEffect(() => {
    setError('');
    if (!track?.fileId) {
      setLoaded(null);
      return;
    }
    const isPose = track.isPose || /\.vpd$/i.test(track.relPath ?? '');
    const commitId = track.targetCommitId || data.commitId;
    const cacheKey = `${commitId}::${track.fileId}::${isPose ? 'vpd' : 'vmd'}`;
    const cached = trackCacheRef.current.get(cacheKey);
    if (cached) {
      // Refresh LRU position
      trackCacheRef.current.delete(cacheKey);
      trackCacheRef.current.set(cacheKey, cached);
      setLoaded(cached.id === track.id ? cached : { ...cached, id: track.id });
      return;
    }
    setLoaded(null);
    const abort = new AbortController();
    const key = ++ticket.current;
    let worker: Worker | undefined;
    const fail = (reason: string) => {
      if (!abort.signal.aborted) setError(reason);
      worker?.terminate();
    };
    const url = buildCommitFileDownloadUrl(commitId, track.fileId);
    void downloadBytes(url, 64 * 1024 * 1024, abort.signal)
      .then((bytes) => {
        if (abort.signal.aborted) return;
        worker = new Worker(new URL('../preview/motion.worker.ts', import.meta.url), {
          type: 'module',
        });
        worker.onerror = () => fail('无法启动本机动作解析线程');
        worker.onmessageerror = () => fail('无法读取本机动作解析结果');
        worker.onmessage = ({ data: message }) => {
          if (!abort.signal.aborted && key === ticket.current) {
            const entry: Loaded = {
              id: track.id,
              motion: message.value,
              error: message.error,
              clip: { bytes: message.bytes, name: track.trackName, pose: message.pose },
            };
            if (!message.error) {
              const cache = trackCacheRef.current;
              cache.delete(cacheKey);
              cache.set(cacheKey, entry);
              while (cache.size > MAX_TRACK_CACHE) {
                const oldest = cache.keys().next().value;
                if (oldest === undefined) break;
                cache.delete(oldest);
              }
            }
            setLoaded(entry);
          }
          worker?.terminate();
        };
        worker.postMessage({ bytes, pose: isPose }, [bytes]);
      })
      .catch((e) => fail(String(e)));
    return () => {
      abort.abort();
      worker?.terminate();
    };
  }, [track, data.commitId]);
  if (!files.length) return <p>此版本没有可播放的 VMD 或 VPD 文件。</p>;
  const poses = files.filter((t) => t.isPose || /\.vpd$/i.test(t.relPath ?? '')).length;
  return (
    <section className="mv-motions">
      <div className="mv-playlist">
        <header>
          <strong>包内片段</strong>
          <span>
            {files.length - poses} VMD · {poses} VPD
          </span>
        </header>
        <label>
          <Search size={15} />
          <input
            aria-label="筛选包内片段"
            placeholder="搜索动作名称或路径"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </label>
        <div className="mv-tracks">
          {matches.map((t) => {
            const path = t.relPath?.split('/').slice(0, -1).join(' / ');
            return (
              <button
                key={t.id}
                type="button"
                aria-pressed={t.id === id}
                title={t.relPath || t.trackName}
                onClick={() => setId(t.id)}
              >
                {t.isPose ? <PersonStanding size={16} /> : <Footprints size={16} />}
                <span>
                  {t.trackName}
                  <small>{path || (t.isPose ? 'VPD · 姿势' : 'VMD · 动作')}</small>
                </span>
              </button>
            );
          })}
          {!matches.length && <p>包内没有匹配片段</p>}
        </div>
      </div>
      <div className={expanded ? 'mv-theater mv-expanded' : 'mv-theater'}>
        <header>
          <span>动作预览</span>
          <strong title={track?.relPath ?? ''}>{track?.trackName}</strong>
          <button
            type="button"
            aria-label={expanded ? '退出大屏' : '大屏预览'}
            title={expanded ? '退出大屏 (Esc)' : '大屏预览'}
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? <Minimize2 size={16} /> : <Maximize2 size={16} />}
          </button>
        </header>
        <ActorPicker
          models={models}
          source={source}
          setSource={(next) => {
            setSource(next);
            setStage((i) => i + 1);
          }}
        />
        {track && (
          <Viewer
            key={stage}
            bookmark={bookmark}
            source={source}
            physics={physics}
            setPhysics={setPhysics}
            loaded={loaded?.id === id ? loaded : null}
            loadError={error}
            cycle={track.loopFlag || /L[_\d]|loop|循环/i.test(track.trackName)}
          />
        )}
      </div>
    </section>
  );
}
