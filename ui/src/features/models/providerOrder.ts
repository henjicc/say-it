import { create } from "zustand";

/** 「本地模型」在模型来源列表与 ModelPicker 筛选栏中共同使用的键。 */
export const LOCAL_SOURCE_KEY = "local";

const STORAGE_KEY = "sayItModelSourceOrder";

const pinyinCollator = new Intl.Collator("zh-CN-u-co-pinyin", { sensitivity: "base" });

/** ICU zh-CN 拼音序下每个首字母分段的最小基准汉字（不含 I/U/V）。 */
const PINYIN_INITIAL_BOUNDARIES: ReadonlyArray<readonly [string, string]> = [
  ["A", "阿"],
  ["B", "八"],
  ["C", "擦"],
  ["D", "哒"],
  ["E", "妸"],
  ["F", "发"],
  ["G", "旮"],
  ["H", "哈"],
  ["J", "击"],
  ["K", "咔"],
  ["L", "拉"],
  ["M", "妈"],
  ["N", "拿"],
  ["O", "哦"],
  ["P", "趴"],
  ["Q", "七"],
  ["R", "然"],
  ["S", "仨"],
  ["T", "他"],
  ["W", "挖"],
  ["X", "夕"],
  ["Y", "丫"],
  ["Z", "匝"],
];

/** 归一化来源显示名用于排序：剥离「专用翻译模型 · 」这类用途前缀，确保按真实服务商名称排序。 */
function normalizeLabelForSort(label: string): string {
  return label.replace(/^(?:专用翻译模型|Dedicated Translation)\s*·\s*/iu, "").trim();
}

/** 提取中英文统一的 A–Z 首字母，用于中英文服务商按同一套字母表混排。 */
export function sourceSortInitial(label: string): string {
  const first = normalizeLabelForSort(label).charAt(0);
  if (!first) return "~";
  if (/^[A-Za-z]/.test(first)) return first.toUpperCase();
  if (/[\u4e00-\u9fff]/.test(first)) {
    for (let i = PINYIN_INITIAL_BOUNDARIES.length - 1; i >= 0; i -= 1) {
      if (pinyinCollator.compare(first, PINYIN_INITIAL_BOUNDARIES[i][1]) >= 0) {
        return PINYIN_INITIAL_BOUNDARIES[i][0];
      }
    }
    return "A";
  }
  if (/^[0-9]/.test(first)) return `0${first}`;
  return `~${first}`;
}

/** 比较两个非本地服务商的默认展示顺序：先按统一 A–Z 首字母混排，再按拼音/字母自然序与 key 兜底。 */
export function compareSourceDefault(
  left: { key: string; label: string },
  right: { key: string; label: string },
): number {
  if (left.key === right.key) return 0;
  if (left.key === LOCAL_SOURCE_KEY) return -1;
  if (right.key === LOCAL_SOURCE_KEY) return 1;

  const initialDiff = sourceSortInitial(left.label).localeCompare(sourceSortInitial(right.label), "en");
  if (initialDiff !== 0) return initialDiff;

  const labelDiff = pinyinCollator.compare(
    normalizeLabelForSort(left.label),
    normalizeLabelForSort(right.label),
  );
  if (labelDiff !== 0) return labelDiff;

  return left.key.localeCompare(right.key, "en");
}

/**
 * 按「用户自定义顺序优先，未记录项按默认规则落位」对模型来源或模型分组排序：
 * - 未自定义过顺序时：「本地模型」默认排第 1，其余按中英文首字母 A–Z 混排；
 * - 已自定义过顺序时：完全遵循保存的顺序（包括「本地模型」被拖到其他位置），新增未记录的服务商按默认字母序追加到末尾。
 */
export function orderModelSources<T>(
  items: readonly T[],
  savedOrder: readonly string[],
  getKey: (item: T) => string,
  getLabel: (item: T) => string,
): T[] {
  if (items.length <= 1) return [...items];

  const compareDefault = (a: T, b: T) =>
    compareSourceDefault(
      { key: getKey(a), label: getLabel(a) },
      { key: getKey(b), label: getLabel(b) },
    );

  if (savedOrder.length === 0) {
    return [...items].sort(compareDefault);
  }

  const rank = new Map<string, number>();
  savedOrder.forEach((key, index) => {
    if (!rank.has(key)) rank.set(key, index);
  });

  const saved: T[] = [];
  const unsaved: T[] = [];
  for (const item of items) {
    if (rank.has(getKey(item))) saved.push(item);
    else unsaved.push(item);
  }

  saved.sort((a, b) => (rank.get(getKey(a)) ?? 0) - (rank.get(getKey(b)) ?? 0));
  unsaved.sort(compareDefault);

  // 若旧的自定义顺序里尚未记录 local（兼容首次引入），本地仍默认放首位，其余未记录项追加到末尾。
  const unsavedLocal = unsaved.filter((item) => getKey(item) === LOCAL_SOURCE_KEY);
  const unsavedCloud = unsaved.filter((item) => getKey(item) !== LOCAL_SOURCE_KEY);
  return [...unsavedLocal, ...saved, ...unsavedCloud];
}

function readSavedOrder(): string[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is string => typeof item === "string" && item.trim().length > 0);
  } catch {
    return [];
  }
}

function persistSavedOrder(order: readonly string[]) {
  try {
    if (order.length === 0) localStorage.removeItem(STORAGE_KEY);
    else localStorage.setItem(STORAGE_KEY, JSON.stringify(order));
  } catch {
    /* noop */
  }
}

interface ProviderOrderState {
  /** 用户拖动后保存的模型来源顺序（含 `"local"` 与各 `provider.id`）；空数组表示采用默认排序。 */
  order: string[];
  setOrder: (nextOrder: string[]) => void;
  resetOrder: () => void;
}

export const useProviderOrderStore = create<ProviderOrderState>((set) => ({
  order: readSavedOrder(),
  setOrder: (nextOrder) => {
    const unique = Array.from(new Set(nextOrder.filter((key) => key.trim().length > 0)));
    persistSavedOrder(unique);
    set({ order: unique });
  },
  resetOrder: () => {
    persistSavedOrder([]);
    set({ order: [] });
  },
}));
