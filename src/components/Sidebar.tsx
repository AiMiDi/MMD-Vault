import { useMemo, useState } from 'react';
import {
  ChevronDown,
  ChevronRight,
  FolderKanban,
  HardDrive,
  Layers,
  Settings,
  UserRound,
} from 'lucide-react';
import type { CharacterNode, VaultStats } from '../types/models';
import { formatBytes, formatDedupPercent } from '../utils/format';

export type NavSelection =
  | { type: 'all' }
  | { type: 'character'; characterId: string }
  | { type: 'skin'; characterId: string; skinId: string };

interface SidebarProps {
  characters: CharacterNode[];
  stats: VaultStats;
  selection: NavSelection;
  onSelect: (sel: NavSelection) => void;
  onOpenSettings: () => void;
}

export function Sidebar({
  characters,
  stats,
  selection,
  onSelect,
  onOpenSettings,
}: SidebarProps) {
  const [collapsedChars, setCollapsedChars] = useState<Record<string, boolean>>({});

  const totalVariantCount = useMemo(
    () =>
      characters.reduce(
        (sum, ch) => sum + ch.skins.reduce((s, sk) => s + sk.variants.length, 0),
        0,
      ),
    [characters],
  );

  const toggleCharacter = (id: string) => {
    setCollapsedChars((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const storedPercent =
    stats.totalLogicalBytes > 0
      ? Math.min(100, Math.max(4, Math.round((stats.totalStoredBytes / stats.totalLogicalBytes) * 100)))
      : 0;

  return (
    <aside className="w-[244px] shrink-0 bg-[#14171D] border-r border-[#242934] flex flex-col select-none">
      {/* Top All Models Node */}
      <div className="p-2.5 border-b border-[#1E232D]">
        <button
          type="button"
          onClick={() => onSelect({ type: 'all' })}
          className={`w-full flex items-center justify-between px-2.5 py-2 rounded-lg text-[12.5px] font-medium transition cursor-pointer ${
            selection.type === 'all'
              ? 'bg-[#212C40] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
              : 'text-[#D6DCE8] hover:bg-[#1B2029]'
          }`}
        >
          <span className="flex items-center gap-2 min-w-0">
            <Layers className="w-4 h-4 shrink-0 text-[#5E9BFF]" />
            <span className="truncate">全部模型</span>
          </span>
          <span className="font-mono-num text-[11px] px-1.5 py-0.5 rounded bg-[#0F1115]/80 text-[#96A0B4]">
            {totalVariantCount}
          </span>
        </button>
      </div>

      {/* Character -> Skin Tree */}
      <div className="flex-1 overflow-y-auto px-2 py-2.5 space-y-1">
        <div className="px-2 pb-1 text-[10.5px] font-semibold uppercase tracking-wider text-[#666F82] flex items-center justify-between">
          <span>角色与皮肤目录</span>
          <span className="font-mono-num text-[#7B8498]">{characters.length} 角色</span>
        </div>

        {characters.length === 0 ? (
          <div className="px-3 py-6 text-center text-[12px] text-[#6B7487]">
            暂无角色目录，点击上方「扫描工作区」自动导入模型结构
          </div>
        ) : (
          characters.map((ch) => {
            const isCollapsed = Boolean(collapsedChars[ch.id]);
            const charCount = ch.skins.reduce((acc, sk) => acc + sk.variants.length, 0);
            const isCharActive =
              selection.type === 'character' && selection.characterId === ch.id;

            return (
              <div key={ch.id} className="space-y-0.5">
                <div
                  className={`group flex items-center rounded-lg transition ${
                    isCharActive
                      ? 'bg-[#212C40] text-[#9CC0FF] shadow-[inset_0_0_0_1px_rgba(79,140,255,0.35)]'
                      : 'text-[#DCE2EE] hover:bg-[#1A1F28]'
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => toggleCharacter(ch.id)}
                    aria-label={isCollapsed ? `展开 ${ch.name}` : `折叠 ${ch.name}`}
                    className="p-1.5 text-[#788296] hover:text-white transition cursor-pointer"
                  >
                    {isCollapsed ? (
                      <ChevronRight className="w-3.5 h-3.5" />
                    ) : (
                      <ChevronDown className="w-3.5 h-3.5" />
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => onSelect({ type: 'character', characterId: ch.id })}
                    className="flex-1 flex items-center justify-between py-1.5 pr-2.5 text-left min-w-0 cursor-pointer"
                  >
                    <span className="flex items-center gap-1.5 min-w-0">
                      <UserRound
                        className={`w-3.5 h-3.5 shrink-0 ${
                          isCharActive ? 'text-[#5E9BFF]' : 'text-[#8792A6]'
                        }`}
                      />
                      <span className="truncate font-medium text-[12.5px]">{ch.name}</span>
                    </span>
                    <span className="font-mono-num text-[11px] text-[#7D879A] ml-2">
                      {charCount}
                    </span>
                  </button>
                </div>

                {!isCollapsed && (
                  <div className="ml-3.5 pl-2.5 border-l border-[#242A36] space-y-0.5 py-0.5">
                    {ch.skins.map((skin) => {
                      const isSkinActive =
                        selection.type === 'skin' &&
                        selection.characterId === ch.id &&
                        selection.skinId === skin.id;
                      return (
                        <button
                          key={skin.id}
                          type="button"
                          onClick={() =>
                            onSelect({
                              type: 'skin',
                              characterId: ch.id,
                              skinId: skin.id,
                            })
                          }
                          className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-[12px] transition cursor-pointer ${
                            isSkinActive
                              ? 'bg-[#212C40] text-[#9CC0FF] font-medium shadow-[inset_0_0_0_1px_rgba(79,140,255,0.32)]'
                              : 'text-[#A2ACB9] hover:text-[#ECEEF2] hover:bg-[#1B2029]'
                          }`}
                        >
                          <span className="flex items-center gap-2 min-w-0">
                            <FolderKanban
                              className={`w-3.5 h-3.5 shrink-0 ${
                                isSkinActive ? 'text-[#5E9BFF]' : 'text-[#677185]'
                              }`}
                            />
                            <span className="truncate">{skin.name}</span>
                          </span>
                          <span className="font-mono-num text-[11px] text-[#737D91]">
                            {skin.variants.length}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>

      {/* Bottom Vault Stats & Settings */}
      <div className="p-3 border-t border-[#222733] bg-[#11141A] space-y-2.5">
        <div className="space-y-1.5">
          <div className="flex items-center justify-between text-[11px] text-[#8A94A6]">
            <span className="flex items-center gap-1.5">
              <HardDrive className="w-3.5 h-3.5 text-[#5E9BFF]" />
              <span>去重仓库占用</span>
            </span>
            <span className="font-mono-num text-emerald-400">
              省 {formatDedupPercent(stats.dedupRatio)}
            </span>
          </div>
          <div className="h-1.5 rounded-full bg-[#1F2430] overflow-hidden">
            <div
              className="h-full rounded-full bg-gradient-to-r from-[#4F8CFF] to-emerald-400 transition-all duration-300"
              style={{ width: `${storedPercent}%` }}
            />
          </div>
          <div className="flex items-center justify-between text-[10.5px] font-mono-num text-[#747E91]">
            <span>实占 {formatBytes(stats.totalStoredBytes)}</span>
            <span>逻辑 {formatBytes(stats.totalLogicalBytes)}</span>
          </div>
          <div className="grid grid-cols-3 gap-1 pt-1 text-center">
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalVariants}
              </div>
              <div className="text-[10px] text-[#6E7789]">变体</div>
            </div>
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalVersions}
              </div>
              <div className="text-[10px] text-[#6E7789]">版本</div>
            </div>
            <div className="rounded bg-[#171B23] py-1 px-1">
              <div className="font-mono-num text-[12px] font-semibold text-[#E5E9F2]">
                {stats.totalBlobs}
              </div>
              <div className="text-[10px] text-[#6E7789]">对象块</div>
            </div>
          </div>
        </div>

        <button
          type="button"
          onClick={onOpenSettings}
          className="w-full h-8 rounded-lg bg-[#1B202B] hover:bg-[#232A38] border border-[#2C3445] text-[12px] font-medium text-[#D5DCE8] flex items-center justify-center gap-1.5 transition cursor-pointer"
        >
          <Settings className="w-3.5 h-3.5 text-[#8A94A6]" />
          <span>仓库与软件设置</span>
        </button>
      </div>
    </aside>
  );
}
