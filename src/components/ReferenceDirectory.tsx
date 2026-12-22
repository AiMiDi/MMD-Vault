import { useMemo, useState } from 'react';
import {
  Check,
  ChevronDown,
  ChevronRight,
  Folder,
  FolderOpen,
  FolderPlus,
  Image as ImageIcon,
  Images,
  Library,
  Pencil,
  Search,
  Tag,
  UserRound,
  Users,
  X,
} from 'lucide-react';
import type {
  CategoryRecord,
  CreateCategoryRequest,
  ReferenceSetDto,
  UpdateReferenceRequest,
} from '../types/models';
import { getReferenceTypeOptions, type ReferenceTypeLabelMap } from '../utils/format';
import {
  allRefs,
  batchPatch,
  type ReferenceFilter,
  type ReferenceIndex,
  type ReferenceSort,
} from '../utils/references';
import { ModalShell } from './modals/ModalShell';
import './reference-directory.css';

type DirectoryProps = {
  index: ReferenceIndex;
  count: number;
  folders: boolean;
  filters: ReferenceFilter;
  onChange: (filter: ReferenceFilter, folders?: boolean) => void;
  onCreateGroup?: (req: CreateCategoryRequest) => Promise<CategoryRecord | null>;
  onRenameGroup?: (categoryId: string, name: string) => Promise<void> | void;
};

export function ReferenceDirectory({
  index,
  count,
  folders,
  filters,
  onChange,
  onCreateGroup,
  onRenameGroup,
}: DirectoryProps) {
  const [tab, setTab] = useState('角色');
  const [query, setQuery] = useState('');
  const [closed, setClosed] = useState<string[]>([]);
  const [closedChars, setClosedChars] = useState<string[]>([]);
  const [adding, setAdding] = useState(false);
  const [parent, setParent] = useState('');
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [renamingGroup, setRenamingGroup] = useState<{ id: string; name: string } | null>(null);
  const [renameValue, setRenameValue] = useState('');
  const [renamingBusy, setRenamingBusy] = useState(false);
  const match = (s: string) => s.toLowerCase().includes(query.trim().toLowerCase());
  const choose = (changes: Partial<ReferenceFilter>) => onChange({ ...filters, ...changes });
  const all = filters === allRefs;
  const characters = index.characters.filter(
    (c) => c.name && (match(c.name) || c.skins.some((s) => s.name && match(s.name))),
  );
  const groups = index.tree.filter((c) =>
    query.trim() ? match(c.label) : !c.parents.some((p) => closed.includes(p)),
  );
  const tags = index.tagList.filter(([tag]) => match(tag));

  async function createGroup() {
    if (!onCreateGroup || !name.trim() || busy) return;
    setBusy(true);
    try {
      const created = await onCreateGroup({
        name: name.trim(),
        parentId: parent || null,
        kind: 'custom',
        color: '#7caaff',
      });
      if (!created) return;
      setQuery('');
      setAdding(false);
      setClosed([]);
      choose({ category: created.id });
    } finally {
      setBusy(false);
    }
  }

  async function submitRenameGroup() {
    if (!onRenameGroup || !renamingGroup || !renameValue.trim() || renamingBusy) return;
    setRenamingBusy(true);
    try {
      await onRenameGroup(renamingGroup.id, renameValue.trim());
      setRenamingGroup(null);
      setRenameValue('');
    } finally {
      setRenamingBusy(false);
    }
  }

  return (
    <aside className="ref-directory" aria-label="参考图目录">
      <header>
        <Library size={18} />
        参考图库
      </header>
      <button className="ref-row" aria-pressed={folders} onClick={() => onChange(allRefs, true)}>
        <Users />
        角色目录<small>{index.characters.length}</small>
      </button>
      <button className="ref-row" aria-pressed={!folders && all} onClick={() => onChange(allRefs)}>
        <Images />
        全部图集<small>{count}</small>
      </button>
      <nav aria-label="分类方式">
        {['角色', '分组', '标签'].map((t) => (
          <button
            key={t}
            aria-pressed={tab === t}
            onClick={() => {
              setTab(t);
              setQuery('');
            }}
          >
            {t}
          </button>
        ))}
      </nav>
      <div className="ref-dir-tools">
        <label className="ref-query">
          <Search size={14} />
          <input
            value={query}
            aria-label={'查找' + tab}
            placeholder={'查找' + tab}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query && (
            <button aria-label="清除查找" onClick={() => setQuery('')}>
              <X size={14} />
            </button>
          )}
        </label>
        {tab === '分组' && onCreateGroup && (
          <button
            className="ref-action"
            title="新建分组"
            aria-label="新建分组"
            onClick={() => {
              setParent(filters.category || '');
              setName('');
              setAdding(true);
            }}
          >
            <FolderPlus size={16} />
          </button>
        )}
      </div>
      <div className="ref-dir-list">
        {tab === '角色' && (
          <div data-testid="reference-character-filters">
            <button
              className="ref-row"
              onClick={() => choose({ character: null, skin: null })}
              aria-pressed={!folders && filters.character === null && filters.skin === null}
            >
              全部角色
            </button>
            {characters.map((c) => {
              const hasSkins = c.skins.length > 0;
              const charOpen = query.trim().length > 0 || !closedChars.includes(c.name);
              const charActive = filters.character === c.name && filters.skin === null;
              return (
                <div key={c.name}>
                  <div className="ref-branch">
                    {hasSkins ? (
                      <button
                        type="button"
                        aria-label={charOpen ? '折叠皮肤列表' : '展开皮肤列表'}
                        title={`${charOpen ? '折叠' : '展开'} ${c.name} 的皮肤分类`}
                        aria-expanded={charOpen}
                        onClick={() =>
                          setClosedChars((prev) =>
                            charOpen ? [...prev, c.name] : prev.filter((n) => n !== c.name),
                          )
                        }
                      >
                        {charOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                      </button>
                    ) : (
                      <i />
                    )}
                    <button
                      type="button"
                      className="ref-row"
                      title={c.name}
                      aria-pressed={charActive}
                      onClick={() => choose({ character: c.name, skin: null })}
                    >
                      <UserRound />
                      <span>{c.name}</span>
                      <small>{c.sets.length}</small>
                    </button>
                  </div>

                  {hasSkins && charOpen && (
                    <div
                      data-testid={`reference-char-skins-${c.name}`}
                      style={{ paddingLeft: 22 }}
                    >
                      {c.skins
                        .filter((s) => !query.trim() || match(c.name) || match(s.name || '未分皮肤'))
                        .map((s) => {
                          const skinActive =
                            filters.character === c.name && filters.skin === s.name;
                          const label = s.name || '未分皮肤';
                          return (
                            <button
                              key={`${c.name}::${s.name}`}
                              type="button"
                              className="ref-row"
                              title={`${c.name} / ${label}`}
                              aria-pressed={skinActive}
                              onClick={() => choose({ character: c.name, skin: s.name })}
                            >
                              <Tag />
                              <span>{label}</span>
                              <small>{s.count}</small>
                            </button>
                          );
                        })}
                    </div>
                  )}
                </div>
              );
            })}
            {!characters.length && <p>{query ? '没有匹配的角色' : '给图集关联角色后会自动归类'}</p>}
          </div>
        )}
        {tab === '标签' && (
          <>
            <button className="ref-row" onClick={() => choose({ tags: [], untagged: false })}>
              全部标签
            </button>
            <p>多选时匹配所有已选标签</p>
            {tags.map(([tag, n]) => {
              const active = filters.tags.includes(tag);
              return (
                <button
                  className="ref-row"
                  key={tag}
                  title={tag}
                  aria-pressed={active}
                  onClick={() =>
                    choose({
                      tags: active ? filters.tags.filter((t) => t !== tag) : [...filters.tags, tag],
                      untagged: false,
                    })
                  }
                >
                  {active ? <Check /> : <Tag />}
                  <span>{tag}</span>
                  <small>{n}</small>
                </button>
              );
            })}
            {!tags.length && <p>暂无匹配的标签</p>}
          </>
        )}
        {tab === '分组' && (
          <>
            <button className="ref-row" onClick={() => choose({ category: null })}>
              全部分组
            </button>
            {groups.map((cat) => {
              const active = filters.category === cat.id;
              const open = !closed.includes(cat.id);
              return (
                <div
                  className="ref-branch"
                  key={cat.id}
                  style={{ paddingLeft: Math.min(cat.parents.length, 5) * 14 }}
                >
                  {!query.trim() && index.parentIds.has(cat.id) ? (
                    <button
                      aria-label={(open ? '折叠' : '展开') + cat.name}
                      aria-expanded={open}
                      onClick={() =>
                        setClosed(open ? [...closed, cat.id] : closed.filter((id) => id !== cat.id))
                      }
                    >
                      {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                    </button>
                  ) : (
                    <i />
                  )}
                  <button
                    className="ref-row"
                    aria-pressed={active}
                    title={cat.label}
                    onClick={() => choose({ category: cat.id })}
                  >
                    {active ? <FolderOpen /> : <Folder color={cat.color || undefined} />}
                    <span>{query.trim() ? cat.label : cat.name}</span>
                    <small>{index.groups.get(cat.id)?.size}</small>
                  </button>
                  {onRenameGroup && (
                    <button
                      type="button"
                      className="p-1 rounded text-[#7F8CA5] hover:text-white hover:bg-[#222C3B] shrink-0"
                      aria-label={`重命名分组 ${cat.name}`}
                      title={`重命名分组 ${cat.name}`}
                      data-testid={`rename-group-btn-${cat.id}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setRenamingGroup({ id: cat.id, name: cat.name });
                        setRenameValue(cat.name);
                      }}
                    >
                      <Pencil size={12} />
                    </button>
                  )}
                </div>
              );
            })}
            {!groups.length && <p>{query ? '没有匹配的分组' : '可按作品、皮肤或用途新建分组'}</p>}
          </>
        )}
      </div>
      <footer>
        <span>待整理</span>
        <button
          className="ref-row"
          aria-pressed={filters.character === ''}
          onClick={() => onChange({ ...allRefs, character: '' })}
        >
          未关联角色<small>{index.characters.find((c) => !c.name)?.sets.length ?? 0}</small>
        </button>
        <button
          className="ref-row"
          aria-pressed={filters.category === ''}
          onClick={() => onChange({ ...allRefs, category: '' })}
        >
          未分组<small>{index.ungrouped.size}</small>
        </button>
        <button
          className="ref-row"
          aria-pressed={filters.untagged}
          onClick={() => onChange({ ...allRefs, untagged: true })}
        >
          无标签<small>{index.untagged}</small>
        </button>
      </footer>

      <ModalShell
        open={adding}
        onClose={() => !busy && setAdding(false)}
        title="新建分组"
        maxWidthClass="max-w-md"
      >
        <form
          className="ref-form"
          onSubmit={(e) => {
            e.preventDefault();
            void createGroup();
          }}
        >
          <label>
            上级分组
            <select value={parent} onChange={(e) => setParent(e.target.value)}>
              <option value="">顶层</option>
              {index.tree.map((cat) => (
                <option value={cat.id} key={cat.id}>
                  {cat.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            分组名称
            <input
              value={name}
              autoFocus
              placeholder="例如  夏季演出服"
              onChange={(e) => setName(e.target.value)}
            />
          </label>
          <p>分组与资产库共用。同一图集可以加入多个分组。</p>
          <button className="ref-action ref-blue" disabled={!name.trim() || busy}>
            创建分组
          </button>
        </form>
      </ModalShell>

      <ModalShell
        open={Boolean(renamingGroup)}
        onClose={() => !renamingBusy && setRenamingGroup(null)}
        title="重命名分组"
        maxWidthClass="max-w-md"
      >
        <form
          className="ref-form"
          data-testid="rename-group-modal"
          onSubmit={(e) => {
            e.preventDefault();
            void submitRenameGroup();
          }}
        >
          <label>
            分组名称
            <input
              value={renameValue}
              autoFocus
              aria-label="新的分组名称"
              placeholder="输入新的分组名称"
              onChange={(e) => setRenameValue(e.target.value)}
            />
          </label>
          <p>改名仅更新分组显示名称，已有参考图及子分组关联保持不变。</p>
          <button
            className="ref-action ref-blue"
            disabled={
              !renameValue.trim() ||
              renameValue.trim() === renamingGroup?.name ||
              renamingBusy
            }
          >
            {renamingBusy ? '保存中...' : '保存名称'}
          </button>
        </form>
      </ModalShell>
    </aside>
  );
}

export function CharacterFolders({
  index,
  sort,
  onOpen,
}: {
  index: ReferenceIndex;
  sort: ReferenceSort;
  onOpen: (name: string) => void;
}) {
  const characters = [...index.characters];
  if (sort !== 'name')
    characters.sort(
      (a, b) =>
        Number(!a.name) - Number(!b.name) ||
        (sort === 'images' ? b.images - a.images : b.updatedAt.localeCompare(a.updatedAt)),
    );
  return (
    <div className="ref-grid ref-albums">
      {characters.map((c) => {
        const covers = [
          ...new Set(
            c.sets.flatMap((r) => r.coverUrl || r.previewImages[0] || r.images[0]?.url || []),
          ),
        ].slice(0, 3);
        return (
          <button className="ref-album" key={c.name} onClick={() => onOpen(c.name)}>
            <div className="ref-mosaic" data-count={covers.length}>
              {covers.length ? (
                covers.map((url) => <img key={url} loading="lazy" alt="" src={url} />)
              ) : (
                <ImageIcon size={30} />
              )}
            </div>
            <footer>
              <Folder size={17} />
              <strong>{c.name || '未关联角色'}</strong>
              <small>
                {c.sets.length} 组 · {c.images} 张
              </small>
            </footer>
          </button>
        );
      })}
    </div>
  );
}

export function BatchOrganizer({
  selected,
  index,
  refTypeLabels,
  onSave,
  onClose,
  onComplete,
}: {
  selected: ReferenceSetDto[];
  index: ReferenceIndex;
  refTypeLabels?: ReferenceTypeLabelMap;
  onSave: (
    id: string,
    req: UpdateReferenceRequest,
    quiet?: boolean,
  ) => Promise<ReferenceSetDto | null>;
  onClose: () => void;
  onComplete: (failed: string[]) => void;
}) {
  const typeOptions = useMemo(() => getReferenceTypeOptions(refTypeLabels), [refTypeLabels]);
  const [edits, setEdits] = useState({ character: '', skin: '', type: '', tags: '', group: '' });
  const [progress, setProgress] = useState<number | null>(null);
  const changes = useMemo(
    () =>
      selected
        .map((r) => ({ id: r.assetId, req: batchPatch(r, edits) }))
        .filter((change) => Object.keys(change.req).length),
    [selected, edits],
  );
  const busy = progress !== null;
  async function submit() {
    if (busy || !changes.length) return;
    const failed: string[] = [];
    setProgress(0);
    for (const [i, change] of changes.entries()) {
      try {
        if (!(await onSave(change.id, change.req, true))) failed.push(change.id);
      } catch {
        failed.push(change.id);
      }
      setProgress(i + 1);
    }
    onComplete(failed);
  }
  return (
    <ModalShell
      open
      onClose={() => !busy && onClose()}
      title={'整理 ' + selected.length + ' 个图集'}
      maxWidthClass="max-w-md"
    >
      <form
        className="ref-form"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <label>
          设为角色
          <input
            list="ref-character-suggestions"
            placeholder="保留原角色"
            value={edits.character}
            onChange={(e) => setEdits({ ...edits, character: e.target.value })}
          />
        </label>
        <label>
          设为皮肤
          <input
            list="ref-skin-suggestions"
            placeholder="保留原皮肤（如 睡衣 / 赛车服）"
            value={edits.skin}
            onChange={(e) => setEdits({ ...edits, skin: e.target.value })}
          />
        </label>
        <label>
          设为类型
          <select value={edits.type} onChange={(e) => setEdits({ ...edits, type: e.target.value })}>
            <option value="">保留原类型</option>
            {typeOptions.map((o) => (
              <option key={o.key} value={o.key}>
                {o.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          加入分组
          <select
            value={edits.group}
            onChange={(e) => setEdits({ ...edits, group: e.target.value })}
          >
            <option value="">保留原分组</option>
            {index.tree.map((cat) => (
              <option key={cat.id} value={cat.id}>
                {cat.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          追加标签
          <input
            placeholder="多个标签用逗号分隔"
            value={edits.tags}
            onChange={(e) => setEdits({ ...edits, tags: e.target.value })}
          />
        </label>
        <p>角色和类型按填写内容替换，留空保持原样。分组和标签只追加。</p>
        <button className="ref-action ref-blue" disabled={!changes.length || busy}>
          {busy
            ? '保存中 ' + progress + ' / ' + changes.length
            : '应用到 ' + changes.length + ' 个图集'}
        </button>
      </form>
    </ModalShell>
  );
}
