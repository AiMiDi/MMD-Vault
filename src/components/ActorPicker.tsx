import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, FileBox, FolderOpen, PersonStanding, Search, X } from 'lucide-react';
import type { VariantSummary } from '../types/models';
import {
  type ActorSource,
  type ActorFile,
  libraryFiles,
  localFiles,
  modelChoices,
} from '../preview/actorFiles';
import { buildRawFileUrl } from '../api/vaultApi';
import { coverPaths } from '../utils/gallery';

export interface ActorSelection {
  models: VariantSummary[];
  source: ActorSource | null;
  setSource: (s: ActorSource | null) => void;
}

function titleFor(v: VariantSummary) {
  return !v.characterName || v.characterName.startsWith('外部收集') ? v.name : v.characterName;
}
function detailsFor(v: VariantSummary) {
  const title = titleFor(v);
  const name = v.name.startsWith(title + '_') ? v.name.slice(title.length + 1) : v.name;
  return name !== title && name.includes(v.skinName)
    ? name.replaceAll('_', ' · ')
    : [...new Set([v.skinName, name].filter((n) => n && n !== title))].join(' · ');
}
const labelFor = (v: VariantSummary) => [titleFor(v), detailsFor(v)].filter(Boolean).join(' · ');

export function ActorPicker({ models, source, setSource }: ActorSelection) {
  const [visible, setVisible] = useState(false);
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const request = useRef<AbortController | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const files = useRef<HTMLInputElement>(null);
  const search = useRef<HTMLInputElement>(null);
  useEffect(() => () => request.current?.abort(), []);
  const results = models.filter((v) =>
    [v.characterName, v.name, v.skinName, ...v.tags]
      .join(' ')
      .toLowerCase()
      .includes(query.trim().toLowerCase()),
  );
  const variants = source ? modelChoices(source.files) : [];
  function close() {
    request.current?.abort();
    setBusy('');
    setError('');
    setVisible(false);
    dialog.current?.close();
  }
  function choose(label: string, list: ActorFile[]) {
    request.current?.abort();
    setBusy('');
    const model = modelChoices(list)[0];
    if (!model) {
      setError('没有找到可读取的 PMX。可以直接选择本机的模型文件夹。');
      return;
    }
    setSource({ label, files: list, model });
    close();
  }
  async function open(v: VariantSummary) {
    request.current?.abort();
    const controller = (request.current = new AbortController());
    setBusy(v.id);
    setError('');
    try {
      const list = await libraryFiles(v, controller.signal);
      if (!controller.signal.aborted) choose(labelFor(v), list);
    } catch {
      if (!controller.signal.aborted) {
        setBusy('');
        setError('无法读取版本清单，请检查连接或选择本机模型。');
      }
    }
  }
  function local(input: HTMLInputElement) {
    if (input.files?.length) choose('本机文件', localFiles(Array.from(input.files)));
    input.value = '';
  }
  return (
    <div className="mv-cast">
      <button type="button" aria-pressed={!source} onClick={() => setSource(null)}>
        <PersonStanding size={16} />
        木偶人
      </button>
      <button
        type="button"
        aria-pressed={!!source}
        aria-haspopup="dialog"
        title={source?.label}
        onClick={() => {
          setVisible(true);
          setQuery('');
          dialog.current?.showModal();
          search.current?.focus();
        }}
      >
        <FileBox size={15} />
        <span>{source?.label || '选择 PMX'}</span>
        <ChevronDown size={13} />
      </button>
      {source && (
        <select
          title={source.model.relPath}
          aria-label="PMX 文件"
          value={variants.indexOf(source.model)}
          onChange={(e) => setSource({ ...source, model: variants[+e.target.value] })}
        >
          {variants.map((m, i) => (
            <option value={i} key={i}>
              {m.relPath}
            </option>
          ))}
        </select>
      )}
      <dialog
        className="mv-picker"
        aria-label="选择播放模型"
        ref={dialog}
        onCancel={close}
        onClick={(e) => {
          if (e.target === dialog.current) close();
        }}
      >
        <div>
          <div className="mv-picker-title">
            <strong>选择播放模型</strong>
            <button type="button" aria-label="关闭模型选择" onClick={close}>
              <X size={17} />
            </button>
          </div>
          <label>
            <Search size={16} />
            <input
              placeholder="搜索角色、服装或标签"
              aria-label="搜索模型"
              ref={search}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <span>{results.length}</span>
          </label>
          {error && (
            <div role="alert" className="text-amber-300">
              {error}
            </div>
          )}
          <div className="mv-candidates">
            {visible &&
              results.map((v) => {
                const cover = buildRawFileUrl(coverPaths(v)[0]);
                return (
                  <button type="button" key={v.id} onClick={() => void open(v)}>
                    <span className="mv-headshot">
                      <PersonStanding size={20} />
                      {cover && (
                        <img
                          loading="lazy"
                          src={cover}
                          alt=""
                          onError={(e) => (e.currentTarget.hidden = true)}
                        />
                      )}
                    </span>
                    <span>
                      <strong>{titleFor(v)}</strong>
                      <small>{detailsFor(v)}</small>
                    </span>
                    {busy === v.id ? (
                      '读取中…'
                    ) : source?.label === labelFor(v) ? (
                      <Check size={16} />
                    ) : (
                      <small>{v.fileCounts.pmx || 1} PMX</small>
                    )}
                  </button>
                );
              })}
            {!results.length && <p>库中没有匹配模型</p>}
          </div>
          <div className="mv-picker-actions">
            <input hidden type="file" ref={folder} onChange={(e) => local(e.target)} />
            <input
              hidden
              type="file"
              multiple
              ref={files}
              onChange={(e) => local(e.target)}
              accept=".pmx,.png,.jpg,.jpeg,.webp,.bmp,.sph,.spa,.dds,.tga,.gif"
            />
            <button
              type="button"
              onClick={() => {
                folder.current!.setAttribute('webkitdirectory', '');
                folder.current!.click();
              }}
            >
              <FolderOpen size={15} />
              本机文件夹
            </button>
            <button type="button" onClick={() => files.current?.click()}>
              <FileBox size={15} />
              选取文件
            </button>
          </div>
          <small>建议选择包含贴图的完整文件夹。本机文件仅在此浏览器读取。</small>
        </div>
      </dialog>
    </div>
  );
}
