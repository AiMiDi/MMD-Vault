import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Box,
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
import { buildCommitFileDownloadUrl } from '../api/vaultApi';
import type { MediaTracksResponse } from '../types/models';
import { downloadBytes } from '../preview/load';
import type { Motion } from '../preview/motion';
import { createPuppet } from '../preview/puppet';

const btn =
  'rounded-lg px-3 py-1.5 bg-[#222c40] text-slate-200 aria-pressed:bg-[#335f9d] hover:bg-[#354865] cursor-pointer disabled:opacity-40';
function usePlaybackOptions() {
  const [angle, setAngle] = useState(55);
  const [speed, setSpeed] = useState(1);
  const [bones, setBones] = useState(false);
  return { angle, setAngle, speed, setSpeed, bones, setBones };
}

function Viewer({
  motion,
  cycle,
  options,
}: {
  motion: Motion;
  cycle: boolean;
  options: ReturnType<typeof usePlaybackOptions>;
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [failed, setFailed] = useState(false);
  const [frame, setFrame] = useState(0);
  const [playing, setPlaying] = useState(
    motion.end > 0 && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches,
  );
  const { angle, setAngle, speed, setSpeed, bones, setBones } = options;
  const frameRef = useRef(0);
  const active = useRef<{ draw: () => void } | null>(null);
  const drag = useRef<{ x: number; angle: number } | null>(null);
  const display = useRef({ angle, bones });
  useEffect(() => {
    const canvas = ref.current!;
    let puppet: ReturnType<typeof createPuppet>;
    try {
      puppet = createPuppet(canvas);
    } catch {
      setFailed(true);
      return;
    }
    const draw = () =>
      puppet.draw(motion, frameRef.current, display.current.angle, display.current.bones, cycle);
    active.current = { draw };
    const observer = new ResizeObserver(draw);
    observer.observe(canvas);
    draw();
    return () => {
      observer.disconnect();
      active.current = null;
      puppet.dispose();
    };
  }, [motion, cycle]);
  useEffect(() => {
    display.current = { angle, bones };
    active.current?.draw();
  }, [angle, bones]);
  useEffect(() => {
    if (!playing || failed || motion.end === 0) return;
    let raf = 0;
    const start = performance.now(),
      initial = frameRef.current;
    const period = cycle ? motion.end : motion.end + 1;
    const tick = (now: number) => {
      const f = (initial + Math.floor(Math.max(0, now - start) * 0.03 * speed)) % period;
      if (f !== frameRef.current) {
        frameRef.current = f;
        setFrame(f);
        active.current?.draw();
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, failed, speed, motion, cycle]);
  function seek(value: number) {
    setPlaying(false);
    frameRef.current = Math.min(motion.end, Math.max(0, value));
    setFrame(frameRef.current);
    active.current?.draw();
  }
  if (failed) return <p role="alert">本机无法启动 WebGL 2，未向服务器提交渲染任务。</p>;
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
        <button
          type="button"
          className={btn + ' ml-auto inline-flex gap-2 items-center'}
          aria-pressed={bones}
          onClick={() => setBones(!bones)}
        >
          {bones ? <Box size={14} /> : <Bone size={14} />}
          {bones ? '切回木偶' : '查看骨架'}
        </button>
      </div>
      <div className="mv-studio">
        <canvas
          ref={ref}
          aria-label="拖动可旋转的本机动作预览"
          className="w-full h-[min(40vh,440px)] min-h-[230px] rounded-xl touch-none cursor-grab active:cursor-grabbing bg-[radial-gradient(ellipse_at_center,#313d53,#101620)]"
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = { x: e.clientX, angle };
          }}
          onPointerMove={(e) => {
            if (drag.current)
              setAngle(Math.round(drag.current.angle + (e.clientX - drag.current.x) * 0.7));
          }}
          onLostPointerCapture={() => {
            drag.current = null;
          }}
        />
        <span className="mv-local">
          <i />
          本机预览
        </span>
        <span className="mv-readout">
          {Math.round(((angle % 360) + 360) % 360)}°&ensp; / &ensp;{motion.end ? '30 FPS' : 'POSE'}
        </span>
      </div>
      {motion.end > 0 ? (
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
            type="button"
            className={btn}
            onClick={() => seek(frame - 1)}
            disabled={!frame}
            aria-label="上一帧"
          >
            <ChevronLeft size={15} />
          </button>
          <input
            aria-label="动作进度"
            type="range"
            className="flex-1 min-w-20 accent-[#6fa9ff]"
            min={0}
            max={motion.end}
            value={frame}
            onChange={(e) => seek(+e.target.value)}
          />
          <button
            type="button"
            className={btn}
            onClick={() => seek(frame + 1)}
            disabled={frame === motion.end}
            aria-label="下一帧"
          >
            <ChevronRight size={15} />
          </button>
          <span className="tabular-nums">
            {frame} / {motion.end} 帧 · {(motion.end / 30).toFixed(2)} 秒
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
        <span className="mv-transport">静态姿势 · 拖动木偶旋转视角</span>
      )}
    </>
  );
}

export function MotionPlayer({ data }: { data: MediaTracksResponse }) {
  const options = usePlaybackOptions();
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
  const [loaded, setLoaded] = useState<{ id: string; motion: Motion } | null>(null);
  const motion = loaded?.id === id ? loaded.motion : null;
  const [error, setError] = useState('');
  const track = files.find((t) => t.id === id);
  const ticket = useRef(0);
  useEffect(() => {
    setLoaded(null);
    setError('');
    if (!track?.fileId) return;
    const abort = new AbortController();
    const key = ++ticket.current;
    let worker: Worker | undefined;
    const fail = (reason: string) => {
      if (!abort.signal.aborted) setError(reason);
      worker?.terminate();
    };
    const url = buildCommitFileDownloadUrl(track.targetCommitId || data.commitId, track.fileId);
    void downloadBytes(url, 64 * 1024 * 1024, abort.signal)
      .then((bytes) => {
        if (abort.signal.aborted) return;
        worker = new Worker(new URL('../preview/motion.worker.ts', import.meta.url), {
          type: 'module',
        });
        worker.onerror = () => fail('无法启动本机动作解析线程');
        worker.onmessageerror = () => fail('无法读取本机动作解析结果');
        worker.onmessage = ({ data: message }) => {
          if (message.error) fail(message.error);
          else if (!abort.signal.aborted && key === ticket.current)
            setLoaded({ id: track.id, motion: message.value });
          worker?.terminate();
        };
        worker.postMessage({ bytes, pose: track.isPose || /\.vpd$/i.test(track.relPath ?? '') }, [
          bytes,
        ]);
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
      <div className="mv-theater">
        <header>
          <span>木偶动作预览</span>
          <strong title={track?.relPath ?? ''}>{track?.trackName}</strong>
        </header>
        {error ? (
          <p role="alert" className="text-amber-300">
            {error}
          </p>
        ) : (
          track &&
          (!motion ? (
            <p>正在本机读取动作…</p>
          ) : (
            <Viewer
              options={options}
              key={id}
              motion={motion}
              cycle={/L[_\d]|loop|循环/i.test(track.trackName)}
            />
          ))
        )}
        <footer>拖动旋转视角 · 水平跟随 · 主要骨骼与足部 IK 近似预览</footer>
      </div>
    </section>
  );
}
