// src/utils/prefs.ts — 设置项的取值域、默认值与解析工具
//
// 设置以字符串存在 SQLite 的 `settings` 表里（key-value），复杂结构走 JSON。
// 「字符串 → 结构化值」的解析集中在这里，避免每个组件各写一份 JSON.parse
// 并在数据损坏时抛出未捕获异常。

import { isValidAccelerator } from './hotkey';
import type { MarketCompareMode } from '@/types';

/** 自选表可配置的列。顺序即设置页里的展示顺序，也是「全部显示」时的表格列序。 */
export const ALL_COLUMNS = [
  { key: 'code', label: '代码', required: true },
  { key: 'name', label: '名称', required: true },
  { key: 'price', label: '最新价' },
  { key: 'change_pct', label: '涨跌幅' },
  { key: 'signal', label: '策略信号' },
  { key: 'position', label: '持仓盈亏' },
  { key: 'change', label: '涨跌额' },
  { key: 'volume', label: '成交量' },
  { key: 'turnover', label: '成交额' },
  { key: 'turnover_rate', label: '换手率' },
] as const;

export type ColumnKey = (typeof ALL_COLUMNS)[number]['key'];

export const REQUIRED_COLUMNS: ColumnKey[] = ALL_COLUMNS
  .filter((c) => 'required' in c && c.required)
  .map((c) => c.key);

export function columnLabel(key: ColumnKey): string {
  return ALL_COLUMNS.find((c) => c.key === key)?.label ?? key;
}

/** 表格默认排序。「不排序」是合法状态（null），此时按自选自身顺序排列。 */
export interface DefaultSort {
  key: ColumnKey;
  order: 'ascend' | 'descend';
}

/** 市场概览板块榜单条数的合法区间，与后端 `market::SECTOR_TOP_N_MIN/MAX` 一致。 */
export const SECTOR_TOP_N_MIN = 1;
export const SECTOR_TOP_N_MAX = 50;

/** 板块榜单条数的可选档位。设置页原有一个「自定义」输入框，去掉后取值域就收在这两档上。
 *  区间常量留着是因为后端 `clamp_top_n` 仍按 1–50 兜底（IPC 参数不能假设已被校验）。 */
export const SECTOR_TOP_N_PRESETS: readonly number[] = [5, 10];

/**
 * 把任意条数归到最近的预设档。
 *
 * 取值域收窄后，库里可能还留着老版本存的自定义值（8、20 之类）—— 分段控件拿它
 * 一个都匹配不上，会显示成「全都不选中」。设置页打开时用它对齐，见 GeneralSection。
 * 距离相等时取较小的一档（`<` 而不是 `<=`），7 归 5。
 */
export function nearestTopNPreset(n: number): number {
  return SECTOR_TOP_N_PRESETS.reduce((best, p) =>
    Math.abs(p - n) < Math.abs(best - n) ? p : best,
  );
}

/** 分组名长度上限，与后端 `db::GROUP_NAME_MAX_LEN` 一致。 */
export const GROUP_NAME_MAX_LEN = 20;

export const TICKER_ITEMS_MIN = 1;

/** 1、2 保留最小和标准高度的旧设置值。 */
export const TICKER_ITEMS_PRESETS = [1, 2, 8, 12] as const;

/** 自定义列表高度按紧凑自选行数估算。 */
export const TICKER_ITEMS_MAX = 20;

export function clampTopN(n: number): number {
  if (!Number.isFinite(n)) return SECTOR_TOP_N_MIN;
  return Math.min(Math.max(Math.round(n), SECTOR_TOP_N_MIN), SECTOR_TOP_N_MAX);
}

export function clampTickerItems(n: number): number {
  if (!Number.isFinite(n)) return 1;
  return Math.min(Math.max(Math.round(n), TICKER_ITEMS_MIN), TICKER_ITEMS_MAX);
}

/**
 * 行情条迷你分时线开关，默认关。
 *
 * 落库值 `on` / `off`。缺失、空串与坏值都按关处理（首装默认）；早期版本存过的
 * `price` / `limit` / `both` 是「开」的历史写法，继续按开处理，不迁移数据。
 * 键名保持 `ticker_chart_mode`：它已经是 wire format，改键会让老库里的设置失效。
 */
export function parseTickerChartEnabled(raw: string | undefined): boolean {
  return raw === 'on' || raw === 'both' || raw === 'price' || raw === 'limit';
}

/**
 * 行情条迷你分时线的画法。
 *
 * `axis` = 0% 虚线 + 价格曲线 + 一条 x 轴线与三个刻度（起点/午间/终点）；
 * `plain` = 只有 0% 虚线与价格曲线。默认 `axis`：格子很小，没有轴线时「横轴是
 * 一整个交易日」只能靠曲线午间那段断口去猜，第一次看的人不知道左边是几点。
 */
export const TICKER_CHART_STYLES = ['axis', 'plain'] as const;
export type TickerChartStyle = (typeof TICKER_CHART_STYLES)[number];

/** 非法/缺失归为 `axis` —— 与 Rust 侧 `DEFAULT_SETTINGS` 的默认值一致。 */
export function parseTickerChartStyle(raw: string | undefined): TickerChartStyle {
  return (TICKER_CHART_STYLES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerChartStyle)
    : 'axis';
}

/**
 * 行情条底板。
 *
 * `solid` 实心；`translucent` 只淡化底板（圆角和细边还在，文字保持实色）；
 * `clear` 去掉底板、圆角和阴影，只留文字。半透明不是「把全透明淡一点」：
 * 全透明若只改 background、留下阴影，字周围会有一圈脏边。
 */
export const TICKER_PLATE_MODES = ['solid', 'translucent', 'clear'] as const;
export type TickerPlateMode = (typeof TICKER_PLATE_MODES)[number];

/** 半透明档的不透明度。低于 30% 底板帮不上阅读，高于 90% 与实心几乎分不出来。 */
export const TICKER_PLATE_OPACITY_MIN = 30;
export const TICKER_PLATE_OPACITY_MAX = 90;
export const TICKER_PLATE_OPACITY_DEFAULT = 60;

/**
 * 底板模式。新键优先；缺键或坏值时看旧开关 `ticker_transparent`。
 *
 * 缺键不能当成 `solid` 再写回库：老用户开过透明的话，升级后第一次启动若被补上
 * `solid`，这个回退就再也走不到，透明背景会变回实心。
 */
export function parseTickerPlateMode(
  raw: string | undefined,
  legacyTransparent: boolean,
): TickerPlateMode {
  if ((TICKER_PLATE_MODES as readonly string[]).includes(raw ?? '')) {
    return raw as TickerPlateMode;
  }
  return legacyTransparent ? 'clear' : 'solid';
}

/** 非法值退回 60，而不是贴到下限：设置被改坏时停在默认半透明，而不是突然变成一块很淡的底板。 */
export function clampTickerPlateOpacity(n: number): number {
  if (!Number.isFinite(n)) return TICKER_PLATE_OPACITY_DEFAULT;
  return Math.min(
    Math.max(Math.round(n), TICKER_PLATE_OPACITY_MIN),
    TICKER_PLATE_OPACITY_MAX,
  );
}

/**
 * 行情条最近日线均线显示模式：
 * - `off`：关闭（默认，不拉取日 K）
 * - `nearby`：仅当标的距离最近均线进入阈值内时展开警示行
 * - `always`：每只标的下方始终显示最近均线，越靠近警示越强
 */
export const TICKER_NEARBY_MA_MODES = ['off', 'nearby', 'always'] as const;
export type TickerNearbyMaMode = (typeof TICKER_NEARBY_MA_MODES)[number];

export function parseTickerNearbyMaMode(raw: string | undefined): TickerNearbyMaMode {
  return (TICKER_NEARBY_MA_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerNearbyMaMode)
    : 'off';
}

/** 行情条最近均线警示阈值的预设档位（百分比）。其余取值走「自定义」输入框。 */
export const TICKER_NEARBY_MA_THRESHOLD_PRESETS = [1, 2, 3] as const;

/** 行情条最近均线警示阈值（%）的合法区间与默认值。支持一位小数（如 0.5%、1.5%）。 */
export const TICKER_NEARBY_MA_THRESHOLD_MIN = 0.1;
export const TICKER_NEARBY_MA_THRESHOLD_MAX = 20;
export const TICKER_NEARBY_MA_THRESHOLD_DEFAULT = 2;

export function clampTickerNearbyMaThreshold(n: number): number {
  if (!Number.isFinite(n)) return TICKER_NEARBY_MA_THRESHOLD_DEFAULT;
  const clamped = Math.min(Math.max(n, TICKER_NEARBY_MA_THRESHOLD_MIN), TICKER_NEARBY_MA_THRESHOLD_MAX);
  return Math.round(clamped * 10) / 10;
}

export function parseTickerNearbyMaThreshold(raw: string | undefined): number {
  const trimmed = raw?.trim() ?? '';
  if (!trimmed) return TICKER_NEARBY_MA_THRESHOLD_DEFAULT;
  const n = Number(trimmed);
  return Number.isFinite(n)
    ? clampTickerNearbyMaThreshold(n)
    : TICKER_NEARBY_MA_THRESHOLD_DEFAULT;
}

/**
 * 行情条实时买卖点信号显示模式：
 * - `off`：关闭
 * - `active`：仅出现推荐买点 / 临近买点 / 卖点 / 止损时展开信号副行（默认）
 * - `always`：对所有纳入分析的 A 股始终显示当前信号状态（含持仓/观望）
 */
export const TICKER_SIGNAL_MODES = ['off', 'active', 'always'] as const;
export type TickerSignalMode = (typeof TICKER_SIGNAL_MODES)[number];

export function parseTickerSignalMode(raw: string | undefined): TickerSignalMode {
  return (TICKER_SIGNAL_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerSignalMode)
    : 'active';
}

/**
 * 盘中新触发买卖点信号提醒范围：
 * - `off`：关闭盘中提醒条
 * - `strong`：仅强信号（推荐买点 / 卖点 / 破位止损，默认）
 * - `actionable`：含临近买点
 */
export const TICKER_SIGNAL_ALERT_MODES = ['off', 'strong', 'actionable'] as const;
export type TickerSignalAlertMode = (typeof TICKER_SIGNAL_ALERT_MODES)[number];

export function parseTickerSignalAlertMode(raw: string | undefined): TickerSignalAlertMode {
  return (TICKER_SIGNAL_ALERT_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerSignalAlertMode)
    : 'strong';
}

/** 行情条分组视图模式：策略自动分队（默认）/ 手动自选分组。 */
export const TICKER_GROUP_MODES = ['stage', 'group'] as const;
export type TickerGroupMode = (typeof TICKER_GROUP_MODES)[number];

export function parseTickerGroupMode(raw: string | undefined): TickerGroupMode {
  return raw === 'group' ? 'group' : 'stage';
}

/** 行情条宽度档位：`narrow` 248px / `comfort` 324px（默认）。 */
export const TICKER_WIDTH_MODES = ['narrow', 'comfort'] as const;
export type TickerWidthMode = (typeof TICKER_WIDTH_MODES)[number];

export function parseTickerWidthMode(raw: string | undefined): TickerWidthMode {
  return raw === 'narrow' ? 'narrow' : 'comfort';
}

/**
 * 解析设置里的 JSON 数组。任何异常（缺键、非法 JSON、类型不符）都退回 `fallback`
 * 而不是抛出 —— 设置值可能被手工改坏或来自旧版本，一个坏键不该让整个界面白屏。
 */
export function parseJsonArray<T>(raw: string | undefined, fallback: T[]): T[] {
  if (!raw) return fallback;
  try {
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as T[]) : fallback;
  } catch {
    return fallback;
  }
}

/**
 * 列配置：过滤掉未知列、去重，并在必选列被坏配置抹掉时补回队首。
 *
 * 除此之外完全尊重用户顺序 —— 必选列（代码/名称）不可**隐藏**，但可以拖动，
 * 把「名称」排到「代码」前面是合法的。
 */
export function parseColumns(raw: string | undefined): ColumnKey[] {
  const known = new Set<string>(ALL_COLUMNS.map((c) => c.key));
  const parsed = parseJsonArray<string>(raw, [])
    .map((k) => (k === 'strength_radar' ? 'signal' : k))
    .filter((k): k is ColumnKey => known.has(k));
  const deduped = Array.from(new Set(parsed));
  if (deduped.length === 0) return ALL_COLUMNS.map((c) => c.key);
  const missing = REQUIRED_COLUMNS.filter((k) => !deduped.includes(k));
  return [...missing, ...deduped];
}

/** 默认排序配置。空串/非法值/未知列都表示「不排序」。 */
export function parseDefaultSort(raw: string | undefined): DefaultSort | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as Partial<DefaultSort> | null;
    if (!parsed || typeof parsed.key !== 'string') return null;
    const known = ALL_COLUMNS.some((c) => c.key === parsed.key);
    if (!known) return null;
    const order = parsed.order === 'ascend' ? 'ascend' : 'descend';
    return { key: parsed.key as ColumnKey, order };
  } catch {
    return null;
  }
}

/** 布尔型设置：约定 "1" 为开、"0" 为关。缺键时取 `fallback`。 */
export function parseBool(raw: string | undefined, fallback: boolean): boolean {
  if (raw === '1') return true;
  if (raw === '0') return false;
  return fallback;
}

export function parseCount(raw: string | undefined, fallback: number, clamp: (n: number) => number): number {
  const n = Number.parseInt(raw ?? '', 10);
  return Number.isNaN(n) ? clamp(fallback) : clamp(n);
}

/**
 * 主题模式。三态而不是两态：「跟随系统」要表达的**不是一种颜色，而是
 * 「谁来决定」**，而这件事只有原生层能表达（Rust 侧拿到 "system" 会把窗口
 * 交还给系统，见 lib.rs 的 set_app_theme）。所以库里存模式，界面上用的才是
 * 解析出来的实际主题 —— 两态存库时「系统是深色」这个事实没地方待。
 */
export const THEME_MODES = ['system', 'dark', 'light'] as const;
export type ThemeMode = (typeof THEME_MODES)[number];

/**
 * 主题模式解析。缺键与手工改坏的值一律按「跟随系统」——与后端
 * `DEFAULT_SETTINGS` 里 theme 的默认值、以及 Rust 侧 `set_app_theme` 对未知值的
 * 归类（同样交给系统）三处一致。老库里存着的 "light"/"dark" 不受影响。
 */
export function parseThemeMode(raw: string | undefined): ThemeMode {
  return (THEME_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as ThemeMode)
    : 'system';
}

/**
 * 老板键。空串和坏值都归为「未设置」。
 *
 * 与其它解析器不同，这里不能退回某个 fallback 值 —— 退回一个具体的组合键，
 * 等于替用户注册一个他没按过的全局热键，而这个键会被全系统抢走。
 * 判定规则（词表、裸字符键的限制）都在 utils/hotkey 里，与录制端共用一份。
 */
export function parseAccelerator(raw: string | undefined): string {
  return raw && isValidAccelerator(raw) ? raw : '';
}

/** 强弱对比大盘口径：`'weighted'` 走上证加权白线，其余（含缺键/坏值）默认 `'leading'` 上证领先黄线。 */
export function parseMarketCompareMode(raw: string | undefined): MarketCompareMode {
  return raw === 'weighted' ? 'weighted' : 'leading';
}
