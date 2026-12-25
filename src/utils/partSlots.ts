import type { PartSlotDefinition, PartSlotRole } from '../types/models';

export const SLOT_KEY_REGEX = /^[a-z0-9][a-z0-9_-]{0,31}$/;

/**
 * Exact 11 built-in slot definitions matching the frozen backend registry spec.
 */
export const DEFAULT_PART_SLOTS: PartSlotDefinition[] = [
  {
    key: 'body',
    label: '素体',
    role: 'base',
    keywords: [
      'body', 'base', 'skin', 'nail', 'hand', 'arm', 'leg', 'foot', '素体', '身体', '体', '肌',
      '爪', '指甲', '乳头', '肩头', '指头', '脚趾', '趾甲', '骨头', '锁骨', '躯干', '乳', '臀',
      '腰', '背', '腹', '局部结构', '体毛',
    ],
    defaultDrawOrder: 10,
    builtin: true,
  },
  {
    key: 'head',
    label: '头/脸',
    role: 'exclusive',
    keywords: [
      'head', 'face', 'eye', 'iris', 'pupil', 'eyelash', 'lash', 'brow', 'mouth',
      'tooth', 'teeth', 'tongue', 'blush', 'cheek', '原头', '头部', '头模', '头皮', '头顶',
      '素头', '裸头', '头骨', '脸', '顔', '目', '眼', '瞳', '睫', '眉', '口', '齿', '歯',
      '舌', '白目', 'ハイライト', '含泪', '泪', '潮红', '浅绯', '红晕', '頬', 'まつげ', 'まゆ',
    ],
    defaultDrawOrder: 20,
    builtin: true,
  },
  {
    key: 'top',
    label: '上装',
    role: 'exclusive',
    keywords: [
      'shirt', 'top', 'blouse', 'coat', 'jacket', 'sweater', 'hoodie', 'cardigan',
      'vest', 'sleeve', 'bra', 'camisole', 'shawl', 'cape', 'cloak', '上衣', '内衣',
      '睡衣', '毛衣', '卫衣', '衬衫', '外套', '外衫', '马甲', '内搭', '吊带', '披肩',
      '斗篷', '袖', '胸衣', '衫', '胸',
    ],
    defaultDrawOrder: 30,
    builtin: true,
  },
  {
    key: 'bottom',
    label: '下装',
    role: 'exclusive',
    keywords: [
      'skirt', 'pant', 'pants', 'short', 'shorts', 'trouser', 'trousers', 'jeans',
      'underwear', 'panty', 'brief', 'sock', 'stocking', 'tight', 'legging', 'garter',
      '下装', '裙', '裤', '安全裤', '内裤', '短裤', '袜', '丝袜', '腿环',
    ],
    defaultDrawOrder: 35,
    builtin: true,
  },
  {
    key: 'outfit',
    label: '整套服装',
    role: 'exclusive',
    keywords: [
      'dress', 'qipao', 'cheongsam', 'outfit', 'costume', 'suit', 'uniform',
      'swimsuit', 'bodysuit', 'pajama', 'sleepwear', 'racing', '旗袍', '连衣裙',
      '衣装', '套装', '礼服', '赛车服', '制服', '衣裙', '服',
    ],
    defaultDrawOrder: 40,
    builtin: true,
  },
  {
    key: 'shoes',
    label: '鞋履',
    role: 'exclusive',
    keywords: ['shoe', 'boot', 'heel', 'sandal', 'slipper', 'footwear', '鞋', '靴', '履', '高跟'],
    defaultDrawOrder: 45,
    builtin: true,
  },
  {
    key: 'hair',
    label: '发型',
    role: 'exclusive',
    keywords: [
      'hair', 'bangs', 'ponytail', 'braid', 'ahoge', 'twin', '髪', '发', '辮', '辫',
      '刘海', '前髪', '後髪', '后发', '鬓', '髻', 'ツイン', 'ポニテ',
    ],
    defaultDrawOrder: 60,
    builtin: true,
  },
  {
    key: 'accessory',
    label: '配饰',
    role: 'multi',
    keywords: [
      'eye_mask', 'eyemask', 'eyepatch', 'mask', 'lace', 'ribbon', 'bow', 'pin', 'clip',
      'hat', 'cap', 'crown', 'tiara', 'glasses', 'glove', 'collar', 'choker', 'ear',
      'earring', 'ring', 'necklace', 'bracelet', 'badge', 'buckle', 'horn', 'wing',
      'tail', 'belt', 'cuff', 'flower', 'petal', 'bell', 'chain', 'acc', '眼罩', '蕾丝',
      '花边', '头饰', '发饰', '饰', '飾', '配饰', '飘带', '丝带', '蝴蝶结', '手套', '颈',
      '项链', '耳环', '挂件', '吊坠', '腰带', '腰封', '帯', '领', '扣', '镶边',
    ],
    defaultDrawOrder: 70,
    builtin: true,
  },
  {
    key: 'material',
    label: '材质方案',
    role: 'multi',
    keywords: ['mat', 'material', 'shader', 'toon', 'spa', 'sph', '材质', '着色'],
    defaultDrawOrder: 80,
    builtin: true,
  },
  {
    key: 'physics',
    label: '物理预设',
    role: 'multi',
    keywords: ['physics', 'rigid', 'joint', 'phys', '物理', '刚体'],
    defaultDrawOrder: 90,
    builtin: true,
  },
  {
    key: 'other',
    label: '其他',
    role: 'multi',
    keywords: [],
    defaultDrawOrder: 100,
    builtin: true,
  },
];

const BUILTIN_SLOT_MAP = new Map<string, PartSlotDefinition>(
  DEFAULT_PART_SLOTS.map((s) => [s.key, s]),
);

export function normalizePartSlotKey(raw: string): string {
  return raw.trim().toLowerCase();
}

export function normalizePartSlotDefinition(raw: Record<string, unknown>): PartSlotDefinition {
  const key = normalizePartSlotKey(String(raw.key ?? 'other')) || 'other';
  const builtinDef = BUILTIN_SLOT_MAP.get(key);
  const roleRaw = String(raw.role ?? builtinDef?.role ?? 'multi').toLowerCase();
  const role: PartSlotRole =
    roleRaw === 'base' || roleRaw === 'exclusive' || roleRaw === 'multi'
      ? roleRaw
      : (builtinDef?.role ?? 'multi');
  const keywords = Array.isArray(raw.keywords)
    ? Array.from(
        new Set(
          raw.keywords
            .map((k) => String(k ?? '').trim().toLowerCase())
            .filter(Boolean),
        ),
      )
    : (builtinDef?.keywords ?? []);
  return {
    key,
    label: String(raw.label ?? builtinDef?.label ?? key).trim() || key,
    role,
    keywords,
    defaultDrawOrder: Number.isFinite(Number(raw.defaultDrawOrder))
      ? Number(raw.defaultDrawOrder)
      : (builtinDef?.defaultDrawOrder ?? 100),
    builtin: Boolean(builtinDef ?? raw.builtin),
  };
}

export function validatePartSlotDraft(
  draft: { key: string; label: string; keywords?: string[] },
  existingKeys: string[] = [],
  allowExistingKey = false,
): string | null {
  const key = normalizePartSlotKey(draft.key);
  if (!key || !SLOT_KEY_REGEX.test(key)) {
    return '槽位键须为 1–32 位小写字母/数字开头，仅允许小写字母、数字、_、-';
  }
  if (!allowExistingKey && existingKeys.includes(key)) {
    return `槽位键「${key}」已存在`;
  }
  const label = draft.label.trim();
  if (!label) {
    return '槽位显示名称不能为空';
  }
  if (label.length > 64) {
    return '槽位显示名称不能超过 64 个字符';
  }
  const kws = (draft.keywords ?? []).map((k) => k.trim().toLowerCase()).filter(Boolean);
  if (kws.length > 64) {
    return '单个槽位关键词最多 64 个';
  }
  if (kws.some((k) => k.length > 48)) {
    return '单个关键词不能超过 48 个字符';
  }
  return null;
}

export function sortPartSlots(slots: PartSlotDefinition[]): PartSlotDefinition[] {
  return [...slots].sort((a, b) => {
    if (a.defaultDrawOrder !== b.defaultDrawOrder) {
      return a.defaultDrawOrder - b.defaultDrawOrder;
    }
    return a.key.localeCompare(b.key);
  });
}

export function ensurePartSlotRegistry(
  incoming?: PartSlotDefinition[] | null,
): PartSlotDefinition[] {
  if (!incoming || incoming.length === 0) {
    return DEFAULT_PART_SLOTS.map((s) => ({ ...s, keywords: [...s.keywords] }));
  }
  const byKey = new Map<string, PartSlotDefinition>();
  for (const raw of incoming) {
    const key = normalizePartSlotKey(raw.key);
    if (!key) continue;
    const builtinDef = BUILTIN_SLOT_MAP.get(key);
    byKey.set(key, {
      ...raw,
      key,
      label: raw.label.trim() || builtinDef?.label || key,
      keywords: Array.from(
        new Set(raw.keywords.map((k) => k.trim().toLowerCase()).filter(Boolean)),
      ),
      builtin: Boolean(builtinDef),
    });
  }
  for (const def of DEFAULT_PART_SLOTS) {
    if (!byKey.has(def.key)) {
      byKey.set(def.key, { ...def, keywords: [...def.keywords] });
    }
  }
  return sortPartSlots(Array.from(byKey.values()));
}

export function getSlotLabel(
  slot: string,
  registry?: PartSlotDefinition[] | null,
): string {
  const key = normalizePartSlotKey(slot);
  if (!key) return '其他';
  if (registry && registry.length > 0) {
    const found = registry.find((s) => normalizePartSlotKey(s.key) === key);
    if (found?.label?.trim()) return found.label.trim();
  }
  const builtin = BUILTIN_SLOT_MAP.get(key);
  if (builtin) return builtin.label;
  // Never collapse custom slots to '其他' — display the exact slot key cleanly!
  return slot.trim() || '其他';
}

export function getSlotRole(
  slot: string,
  registry?: PartSlotDefinition[] | null,
): PartSlotRole {
  const key = normalizePartSlotKey(slot);
  if (registry && registry.length > 0) {
    const found = registry.find((s) => normalizePartSlotKey(s.key) === key);
    if (found) return found.role;
  }
  const builtin = BUILTIN_SLOT_MAP.get(key);
  if (builtin) return builtin.role;
  return 'multi';
}

export function isSlotMulti(
  slot: string,
  registry?: PartSlotDefinition[] | null,
): boolean {
  return getSlotRole(slot, registry) === 'multi';
}

export function isSlotBase(
  slot: string,
  registry?: PartSlotDefinition[] | null,
): boolean {
  return getSlotRole(slot, registry) === 'base';
}
