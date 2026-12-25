import { useState } from 'react';
import { ChevronDown, ChevronRight, SlidersHorizontal } from 'lucide-react';
import type {
  ArmatureMergePolicy,
  AssemblyRecipeMode,
  PartSlotDefinition,
  PmxDisplayFramePolicy,
  PmxTexturePolicy,
} from '../types/models';
import type { AssemblyRecipeDraft } from '../utils/assemblyRecipe';
import { DEFAULT_PART_SLOTS } from '../utils/partSlots';

interface AssemblyRecipeEditorProps {
  value: AssemblyRecipeDraft;
  onChange: (next: AssemblyRecipeDraft) => void;
  slotDefinitions?: PartSlotDefinition[];
  defaultExpanded?: boolean;
  compact?: boolean;
  testId?: string;
}

export function AssemblyRecipeEditor({
  value,
  onChange,
  slotDefinitions,
  defaultExpanded = false,
  compact = false,
  testId = 'assembly-recipe-editor',
}: AssemblyRecipeEditorProps) {
  const [expanded, setExpanded] = useState(defaultExpanded);

  const patch = (partial: Partial<AssemblyRecipeDraft>) => {
    onChange({ ...value, enabled: true, ...partial });
  };

  return (
    <div
      data-testid={testId}
      className="rounded-xl bg-[#0F1218] border border-[#252C3B] overflow-hidden"
    >
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
        className="w-full px-3 py-2 flex items-center justify-between gap-2 text-left hover:bg-[#151A24] transition cursor-pointer"
      >
        <div className="flex items-center gap-2 min-w-0">
          {expanded ? (
            <ChevronDown className="w-3.5 h-3.5 text-[#7CA8FF] shrink-0" />
          ) : (
            <ChevronRight className="w-3.5 h-3.5 text-[#7D879B] shrink-0" />
          )}
          <SlidersHorizontal className="w-3.5 h-3.5 text-[#7CA8FF] shrink-0" />
          <span className="text-[12px] font-semibold text-[#E5ECF7]">
            装配配方（高级）
          </span>
          <span className="px-1.5 py-0.2 rounded bg-[#182132] border border-[#2D4063] text-[10px] font-mono-num text-[#9DC1FF] shrink-0">
            {value.mode === 'exact_restore'
              ? 'exact_restore'
              : value.mode === 'file_overlay'
                ? 'file_overlay'
                : 'free_compose'}
          </span>
        </div>
        <span className="text-[10.5px] text-[#7D879B] shrink-0">
          {expanded ? '收起' : '展开配置'}
        </span>
      </button>

      {expanded && (
        <div className={`px-3 pb-3 pt-1.5 border-t border-[#1D2432] space-y-2.5 ${compact ? 'text-[11px]' : 'text-[11.5px]'}`}>
          {/* Mode + Base Slot + Strict Exact Restore */}
          <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
            <label className="space-y-1">
              <span className="block text-[#A9B5CA]">装配模式 (mode)</span>
              <select
                aria-label="装配模式"
                value={value.mode}
                onChange={(e) => patch({ mode: e.target.value as AssemblyRecipeMode })}
                className="w-full h-7.5 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#EEF2F9]"
              >
                <option value="free_compose">自由装配 (free_compose)</option>
                <option value="exact_restore">无损精确还原 (exact_restore)</option>
                <option value="file_overlay">纯文件覆盖 (file_overlay)</option>
              </select>
            </label>

            <label className="space-y-1">
              <span className="block text-[#A9B5CA]">基础素体槽位 (baseSlot)</span>
              <select
                aria-label="基础素体槽位"
                value={value.baseSlot}
                onChange={(e) => patch({ baseSlot: e.target.value })}
                className="w-full h-7.5 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] font-mono-num text-[#EEF2F9]"
              >
                {(slotDefinitions && slotDefinitions.length > 0
                  ? slotDefinitions
                  : DEFAULT_PART_SLOTS
                ).map((s) => (
                  <option key={s.key} value={s.key}>
                    {s.label} ({s.key})
                  </option>
                ))}
              </select>
            </label>
          </div>

          {value.mode === 'exact_restore' && (
            <label className="flex items-center justify-between px-2.5 py-1.5 rounded-lg bg-emerald-500/10 border border-emerald-500/30 text-emerald-100 cursor-pointer">
              <span>严格字节校验（哈希不一致时中止，不回退自由装配）</span>
              <input
                type="checkbox"
                checked={value.strictExactRestore}
                onChange={(e) => patch({ strictExactRestore: e.target.checked })}
                className="accent-emerald-400 cursor-pointer"
              />
            </label>
          )}

          {/* Blender settings */}
          <div className="space-y-2 pt-1 border-t border-[#1D2432]">
            <div className="text-[10.5px] font-semibold text-[#8CA0C2] uppercase tracking-wider">
              Blender 骨架与隐藏规则
            </div>
            <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
              <label className="space-y-1">
                <span className="block text-[#A9B5CA]">骨架合并策略</span>
                <select
                  aria-label="骨架合并策略"
                  value={value.armatureMergePolicy}
                  onChange={(e) =>
                    patch({ armatureMergePolicy: e.target.value as ArmatureMergePolicy })
                  }
                  className="w-full h-7.5 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#EEF2F9]"
                >
                  <option value="merge_incremental_bones">增量合并骨骼 (merge_incremental_bones)</option>
                  <option value="rebind_only">仅重绑顶点组 (rebind_only)</option>
                  <option value="keep_separate">保持独立骨架 (keep_separate)</option>
                </select>
              </label>

              <label className="flex items-center justify-between px-2.5 py-1.5 mt-4 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#DCE3F0] cursor-pointer">
                <span>保留物理辅助刚体/关节</span>
                <input
                  type="checkbox"
                  checked={value.preservePhysicsHelpers}
                  onChange={(e) => patch({ preservePhysicsHelpers: e.target.checked })}
                  className="accent-[#4F8CFF] cursor-pointer"
                />
              </label>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
              <label className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#DCE3F0] cursor-pointer">
                <span>换装时清理原基底未引用多余骨骼</span>
                <input
                  type="checkbox"
                  checked={value.pruneUnusedBones}
                  onChange={(e) => patch({ pruneUnusedBones: e.target.checked })}
                  className="accent-[#4F8CFF] cursor-pointer shrink-0"
                />
              </label>

              <label className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#DCE3F0]">
                <span className="truncate">清理被替换部件的孤立物理刚体/关节</span>
                <select
                  aria-label="清理孤立物理刚体/关节"
                  value={
                    value.pruneOrphanPhysicsHelpers === null
                      ? 'auto'
                      : value.pruneOrphanPhysicsHelpers
                        ? 'on'
                        : 'off'
                  }
                  onChange={(e) => {
                    const nextVal =
                      e.target.value === 'auto'
                        ? null
                        : e.target.value === 'on';
                    patch({ pruneOrphanPhysicsHelpers: nextVal });
                  }}
                  className="h-6 px-1.5 rounded bg-[#0F1218] border border-[#2B3446] text-[11px] text-[#EEF2F9] shrink-0 cursor-pointer"
                >
                  <option value="auto">自动</option>
                  <option value="on">开启</option>
                  <option value="off">关闭</option>
                </select>
              </label>
            </div>

            <label className="block space-y-1">
              <span className="block text-[#A9B5CA]">隐藏基础对象 (hideBaseObjects，逗号或换行分隔)</span>
              <input
                type="text"
                aria-label="隐藏基础对象"
                value={value.hideBaseObjectsText}
                onChange={(e) => patch({ hideBaseObjectsText: e.target.value })}
                placeholder="例如：Base_InnerShirt, Base_Underwear"
                className="w-full h-7.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2B3446] font-mono-num text-[#E4E9F2] placeholder:text-[#636C7E]"
              />
            </label>
          </div>

          {/* PMX settings */}
          <div className="space-y-2 pt-1 border-t border-[#1D2432]">
            <div className="text-[10.5px] font-semibold text-[#8CA0C2] uppercase tracking-wider">
              PMX 材质顺序、贴图与表情框
            </div>

            <label className="block space-y-1">
              <span className="block text-[#A9B5CA]">材质绘制顺序 (materialDrawOrder，支持 slot:&lt;key&gt;，逗号或换行分隔)</span>
              <textarea
                aria-label="材质绘制顺序"
                rows={2}
                value={value.materialDrawOrderText}
                onChange={(e) => patch({ materialDrawOrderText: e.target.value })}
                placeholder="例如：slot:body, slot:head, Hair_Back, slot:hair"
                className="w-full p-2 rounded-lg bg-[#161B24] border border-[#2B3446] font-mono-num text-[#E4E9F2] placeholder:text-[#636C7E] resize-y"
              />
            </label>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
              <label className="space-y-1">
                <span className="block text-[#A9B5CA]">贴图策略 (texturePolicy)</span>
                <select
                  aria-label="贴图策略"
                  value={value.texturePolicy}
                  onChange={(e) => patch({ texturePolicy: e.target.value as PmxTexturePolicy })}
                  className="w-full h-7.5 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#EEF2F9]"
                >
                  <option value="rewrite_on_collision">冲突时重命名 (rewrite_on_collision)</option>
                  <option value="preserve_aliases">保留别名表 (preserve_aliases)</option>
                  <option value="dedup">严格去重 (dedup)</option>
                </select>
              </label>

              <label className="space-y-1">
                <span className="block text-[#A9B5CA]">显示框架策略 (displayFramePolicy)</span>
                <select
                  aria-label="显示框架策略"
                  value={value.displayFramePolicy}
                  onChange={(e) =>
                    patch({ displayFramePolicy: e.target.value as PmxDisplayFramePolicy })
                  }
                  className="w-full h-7.5 px-2 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#EEF2F9]"
                >
                  <option value="merge_by_name">按名合并 (merge_by_name)</option>
                  <option value="prefix">加部件前缀 (prefix)</option>
                </select>
              </label>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-2 items-center">
              <label className="flex items-center justify-between px-2.5 py-1.5 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#DCE3F0] cursor-pointer">
                <span>保留基础模型信息 (modelInfo)</span>
                <input
                  type="checkbox"
                  checked={value.preserveModelInfoFromBase}
                  onChange={(e) => patch({ preserveModelInfoFromBase: e.target.checked })}
                  className="accent-[#4F8CFF] cursor-pointer"
                />
              </label>
              <label className="flex items-center justify-between px-2.5 py-1.5 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#DCE3F0] cursor-pointer">
                <span>自动打包作者说明与使用规则</span>
                <input
                  type="checkbox"
                  checked={value.includeDocFiles}
                  onChange={(e) => patch({ includeDocFiles: e.target.checked })}
                  className="accent-[#4F8CFF] cursor-pointer"
                />
              </label>
            </div>

            <input
              type="text"
              aria-label="覆盖日文模型名"
              value={value.modelNameJp}
              onChange={(e) => patch({ modelNameJp: e.target.value })}
              placeholder="可选：覆盖日文模型名 (nameJp)"
              className="w-full h-7.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2B3446] text-[#E4E9F2] placeholder:text-[#636C7E]"
            />

            <input
              type="text"
              aria-label="额外保留资源路径"
              value={value.extraAssetPathsText}
              onChange={(e) => patch({ extraAssetPathsText: e.target.value })}
              placeholder="可选：额外保留未引用贴图路径 (如 hair_flow.png)"
              className="w-full h-7.5 px-2.5 rounded-lg bg-[#161B24] border border-[#2B3446] font-mono-num text-[#E4E9F2] placeholder:text-[#636C7E]"
            />
          </div>
        </div>
      )}
    </div>
  );
}
