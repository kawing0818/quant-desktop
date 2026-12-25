// @vitest-environment happy-dom
//
// settings store 的派生配置与跨窗口同步契约。
//
// 两件在界面上看不出来的事：
// 1. 配置值全部是「字符串设置表」上的 computed，坏数据必须退回可用默认值而不是
//    抛错 —— 一个被手工改坏的键不该让整个界面白屏；
// 2. `applyRemoteSetting` **只能**改本地 state。它若是回写库或回广播，主窗口与
//    行情条之间就会无限往返（两边互相通知对方"设置变了"）。
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';

const { invokeMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  emitMock: vi.fn(async () => undefined),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ emit: emitMock }));

import { useSettingsStore } from './settings';

/** 让 fetchSettings 走完一轮（它会依次拉 6 个命令）。 */
function mockBackend(settings: Record<string, string>) {
  invokeMock.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'get_settings':
        return settings;
      case 'list_datasources':
        return [['tencent', '主数据源']];
      case 'list_index_pool':
        return [['s_sh000001', '上证指数'], ['s_sz399001', '深证成指']];
      case 'get_autostart':
        return false;
      case 'get_portable_mode':
        return false;
      case 'is_store_build':
        return false;
      // 主题模式落定后 store 会把模式同步给原生层（见 settings.ts 的模式 watch）。
      // 它属于启动流程的一部分，不算「只读用例里冒出来的写操作」。
      case 'set_window_theme':
        return undefined;
      default:
        // 任何写操作都不该在只读用例里发生 —— 让它显式失败而不是静默通过
        throw new Error(`unexpected command: ${cmd}`);
    }
  });
}

type Listener = (e: { matches: boolean }) => void;

/**
 * 假的 matchMedia。happy-dom 的实现只按宽度判定媒体查询，深浅要自己造；
 * 而主题解析正是靠它取「系统现在是不是深色」。
 */
function stubSystemTheme(initialDark: boolean) {
  const listeners = new Set<Listener>();
  const mql = {
    matches: initialDark,
    media: '(prefers-color-scheme: dark)',
    addEventListener: (_type: string, cb: Listener) => { listeners.add(cb); },
    removeEventListener: (_type: string, cb: Listener) => { listeners.delete(cb); },
  };
  window.matchMedia = (() => mql) as unknown as typeof window.matchMedia;
  return {
    mql,
    /** 系统换了深浅：改值并通知订阅者（Rust 侧解 pin 之后是走这条）。 */
    change(dark: boolean) {
      mql.matches = dark;
      for (const cb of listeners) cb({ matches: dark });
    },
  };
}

/**
 * 加载一份设置。
 *
 * 每次都重建 pinia：多个用例会在同一个 it 里连续 load 多次来对比不同配置，
 * 若复用同一个 pinia，`useSettingsStore()` 返回的是同一个实例，先取到的 store
 * 会被后一次 load 覆盖 —— 断言读到的全是最后一次的值，测试看着通过实际没验。
 */
async function load(settings: Record<string, string> = {}) {
  setActivePinia(createPinia());
  mockBackend(settings);
  const store = useSettingsStore();
  await store.fetchSettings();
  return store;
}

beforeEach(() => {
  invokeMock.mockReset();
  emitMock.mockClear();
  // 每个用例都从「系统浅色 + 干净的 <html>」开始：主题解析要读 matchMedia，
  // 而 data-theme 是上一个用例留在 DOM 上的
  stubSystemTheme(false);
  document.documentElement.removeAttribute('data-theme');
});

describe('派生配置的解析与兜底', () => {
  it('index_codes 缺失或损坏时退回默认的 7 个', async () => {
    const a = await load({});
    expect(a.indexCodes).toHaveLength(7);
    expect(a.indexCodes[0]).toBe('s_sh000001');

    const b = await load({ index_codes: 'not json' });
    expect(b.indexCodes).toHaveLength(7);

    // JSON 合法但不是数组 —— 直接返回它会让 IndexBar 在 `.map` 上崩
    const c = await load({ index_codes: '{"a":1}' });
    expect(c.indexCodes).toHaveLength(7);
  });

  it('index_codes 合法时按原样与顺序使用', async () => {
    const store = await load({ index_codes: '["s_sh000300","s_sh000001"]' });
    expect(store.indexCodes).toEqual(['s_sh000300', 's_sh000001']);
  });

  it('sector_top_n 越界夹到 1–50，非法值退回 5', async () => {
    expect((await load({ sector_top_n: '0' })).sectorTopN).toBe(1);
    expect((await load({ sector_top_n: '999' })).sectorTopN).toBe(50);
    expect((await load({ sector_top_n: '12' })).sectorTopN).toBe(12);
    expect((await load({ sector_top_n: 'abc' })).sectorTopN).toBe(5);
    expect((await load({})).sectorTopN).toBe(5);
  });

  it('ticker_items_per_page 越界夹到 1–20，非法值退回 2', async () => {
    expect((await load({ ticker_items_per_page: '0' })).tickerItemsPerPage).toBe(1);
    expect((await load({ ticker_items_per_page: '99' })).tickerItemsPerPage).toBe(20);
    // 预设档（1–4）之外的取值就是「自定义」，必须原样读回来 —— 夹成 4 等于把自定义吞掉
    expect((await load({ ticker_items_per_page: '15' })).tickerItemsPerPage).toBe(15);
    expect((await load({ ticker_items_per_page: '3' })).tickerItemsPerPage).toBe(3);
    expect((await load({ ticker_items_per_page: 'x' })).tickerItemsPerPage).toBe(2);
    expect((await load({})).tickerItemsPerPage).toBe(2);
  });

  it('ticker_chart_mode 默认关；on 与旧版 price/limit/both 算开，坏值按关', async () => {
    expect((await load({ ticker_chart_mode: 'off' })).tickerChartEnabled).toBe(false);
    expect((await load({ ticker_chart_mode: 'on' })).tickerChartEnabled).toBe(true);
    expect((await load({ ticker_chart_mode: 'both' })).tickerChartEnabled).toBe(true);
    expect((await load({ ticker_chart_mode: 'price' })).tickerChartEnabled).toBe(true);
    expect((await load({ ticker_chart_mode: 'limit' })).tickerChartEnabled).toBe(true);
    expect((await load({ ticker_chart_mode: 'bogus' })).tickerChartEnabled).toBe(false);
    expect((await load({})).tickerChartEnabled).toBe(false);
  });

  it('setTickerChartEnabled 写 off/on 并广播到行情条', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerChartEnabled(false);

    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_chart_mode',
      value: 'off',
    });
    expect(store.tickerChartEnabled).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_chart_mode',
      value: 'off',
    });

    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerChartEnabled(true);
    expect(invokeMock).toHaveBeenLastCalledWith('set_setting', {
      key: 'ticker_chart_mode',
      value: 'on',
    });
    expect(store.tickerChartEnabled).toBe(true);
  });

  it('ticker_chart_style 只认 axis/plain，缺键或坏值退回 axis', async () => {
    expect((await load({ ticker_chart_style: 'axis' })).tickerChartStyle).toBe('axis');
    expect((await load({ ticker_chart_style: 'plain' })).tickerChartStyle).toBe('plain');
    expect((await load({ ticker_chart_style: 'bogus' })).tickerChartStyle).toBe('axis');
    expect((await load({})).tickerChartStyle).toBe('axis');
  });

  it('setTickerChartStyle 写库并广播到行情条', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerChartStyle('plain');

    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_chart_style',
      value: 'plain',
    });
    expect(store.tickerChartStyle).toBe('plain');
    // 行情条是另一个窗口，只能靠这条广播知道画法变了（它不回广播）。
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_chart_style',
      value: 'plain',
    });
  });

  it('silent_start 默认开，只有 "0" 关闭，坏值按默认', async () => {
    expect((await load({})).silentStart).toBe(true);
    expect((await load({ silent_start: '1' })).silentStart).toBe(true);
    expect((await load({ silent_start: '0' })).silentStart).toBe(false);
    expect((await load({ silent_start: 'bogus' })).silentStart).toBe(true);
  });

  it('setSilentStart 写 0/1 并广播 settings-changed', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setSilentStart(false);

    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'silent_start',
      value: '0',
    });
    expect(store.silentStart).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'silent_start',
      value: '0',
    });

    invokeMock.mockResolvedValueOnce(undefined);
    await store.setSilentStart(true);
    expect(invokeMock).toHaveBeenLastCalledWith('set_setting', {
      key: 'silent_start',
      value: '1',
    });
    expect(store.silentStart).toBe(true);
  });

  it('ticker_keep_in_screen 默认开，只有 "0" 关闭，坏值按默认', async () => {
    expect((await load({})).tickerKeepInScreen).toBe(true);
    expect((await load({ ticker_keep_in_screen: '1' })).tickerKeepInScreen).toBe(true);
    expect((await load({ ticker_keep_in_screen: '0' })).tickerKeepInScreen).toBe(false);
    expect((await load({ ticker_keep_in_screen: 'bogus' })).tickerKeepInScreen).toBe(true);
  });

  it('setTickerKeepInScreen 写 0/1 并广播到行情条', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerKeepInScreen(false);

    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_keep_in_screen',
      value: '0',
    });
    expect(store.tickerKeepInScreen).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_keep_in_screen',
      value: '0',
    });
  });

  it('ticker_show_indices / ticker_show_overview / ticker_hover_detail / ticker_hover_detail_dual / ticker_show_turnover_delta / ticker_hotkey 默认值与写入', async () => {
    const def = await load({});
    expect(def.tickerShowIndices).toBe(false);
    expect(def.tickerShowOverview).toBe(false);
    expect(def.tickerHoverDetail).toBe(true);
    expect(def.tickerHoverDetailDual).toBe(true);
    expect(def.tickerShowTurnoverDelta).toBe(false);
    expect(def.tickerHotkey).toBe('');

    expect((await load({ ticker_hover_detail_dual: '0' })).tickerHoverDetailDual).toBe(false);
    expect((await load({ ticker_hover_detail_dual: '1' })).tickerHoverDetailDual).toBe(true);
    expect((await load({ ticker_hover_detail_dual: 'bogus' })).tickerHoverDetailDual).toBe(true);

    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await def.setTickerShowIndices(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_show_indices', value: '1' });
    expect(def.tickerShowIndices).toBe(true);

    await def.setTickerShowOverview(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_show_overview', value: '1' });
    expect(def.tickerShowOverview).toBe(true);

    await def.setTickerHoverDetail(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_hover_detail', value: '0' });
    expect(def.tickerHoverDetail).toBe(false);

    await def.setTickerHoverDetailDual(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_hover_detail_dual', value: '0' });
    expect(def.tickerHoverDetailDual).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', { key: 'ticker_hover_detail_dual', value: '0' });

    await def.setTickerShowTurnoverDelta(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_show_turnover_delta', value: '1' });
    expect(def.tickerShowTurnoverDelta).toBe(true);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', { key: 'ticker_show_turnover_delta', value: '1' });

    await def.setTickerHotkey('Ctrl+Alt+KeyT');
    expect(invokeMock).toHaveBeenCalledWith('set_ticker_hotkey', { accelerator: 'Ctrl+Alt+KeyT' });
    expect(def.tickerHotkey).toBe('Ctrl+Alt+KeyT');
    expect(def.tickerHotkeyError).toBeNull();
  });

  it('setTickerHotkey 注册失败时保留旧键并记录错误', async () => {
    const store = await load({ ticker_hotkey: 'Ctrl+Alt+KeyT' });
    invokeMock.mockRejectedValueOnce('该快捷键已被老板键占用');

    await store.setTickerHotkey('Ctrl+Shift+KeyH');
    expect(store.tickerHotkey).toBe('Ctrl+Alt+KeyT');
    expect(store.tickerHotkeyError).toBe('该快捷键已被老板键占用');
  });

  it('minute_show_nearby_ma 默认关，写入 0/1 并广播 settings-changed', async () => {
    expect((await load({})).minuteShowNearbyMa).toBe(false);
    expect((await load({ minute_show_nearby_ma: '1' })).minuteShowNearbyMa).toBe(true);
    expect((await load({ minute_show_nearby_ma: '0' })).minuteShowNearbyMa).toBe(false);
    expect((await load({ minute_show_nearby_ma: 'bogus' })).minuteShowNearbyMa).toBe(false);

    const store = await load({});
    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await store.setMinuteShowNearbyMa(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'minute_show_nearby_ma',
      value: '1',
    });
    expect(store.minuteShowNearbyMa).toBe(true);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'minute_show_nearby_ma',
      value: '1',
    });

    await store.setMinuteShowNearbyMa(false);
    expect(invokeMock).toHaveBeenLastCalledWith('set_setting', {
      key: 'minute_show_nearby_ma',
      value: '0',
    });
    expect(store.minuteShowNearbyMa).toBe(false);
  });

  it('minute_show_compare_avg5 默认开，写入 0/1 并广播 settings-changed，支持 applyRemoteSetting', async () => {
    expect((await load({})).minuteShowCompareAvg5).toBe(true);
    expect((await load({ minute_show_compare_avg5: '1' })).minuteShowCompareAvg5).toBe(true);
    expect((await load({ minute_show_compare_avg5: '0' })).minuteShowCompareAvg5).toBe(false);
    expect((await load({ minute_show_compare_avg5: 'bogus' })).minuteShowCompareAvg5).toBe(true);

    const store = await load({});
    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await store.setMinuteShowCompareAvg5(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'minute_show_compare_avg5',
      value: '0',
    });
    expect(store.minuteShowCompareAvg5).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'minute_show_compare_avg5',
      value: '0',
    });

    await store.setMinuteShowCompareAvg5(true);
    expect(invokeMock).toHaveBeenLastCalledWith('set_setting', {
      key: 'minute_show_compare_avg5',
      value: '1',
    });
    expect(store.minuteShowCompareAvg5).toBe(true);

    invokeMock.mockClear();
    emitMock.mockClear();
    store.applyRemoteSetting('minute_show_compare_avg5', '0');
    expect(store.minuteShowCompareAvg5).toBe(false);
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });

  it('ticker_nearby_ma_mode 与 ticker_nearby_ma_threshold 默认值与写入', async () => {
    const def = await load({});
    expect(def.tickerNearbyMaMode).toBe('off');
    expect(def.tickerNearbyMaThreshold).toBe(2);

    expect((await load({ ticker_nearby_ma_mode: 'nearby', ticker_nearby_ma_threshold: '1' })).tickerNearbyMaMode).toBe('nearby');
    expect((await load({ ticker_nearby_ma_mode: 'always', ticker_nearby_ma_threshold: '3' })).tickerNearbyMaThreshold).toBe(3);
    expect((await load({ ticker_nearby_ma_mode: 'always', ticker_nearby_ma_threshold: '0.5' })).tickerNearbyMaThreshold).toBe(0.5);
    expect((await load({ ticker_nearby_ma_mode: 'always', ticker_nearby_ma_threshold: '9' })).tickerNearbyMaThreshold).toBe(9);
    expect((await load({ ticker_nearby_ma_mode: 'always', ticker_nearby_ma_threshold: '99' })).tickerNearbyMaThreshold).toBe(20);
    expect((await load({ ticker_nearby_ma_mode: 'bogus', ticker_nearby_ma_threshold: 'bogus' })).tickerNearbyMaMode).toBe('off');
    expect((await load({ ticker_nearby_ma_mode: 'bogus', ticker_nearby_ma_threshold: 'bogus' })).tickerNearbyMaThreshold).toBe(2);

    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await def.setTickerNearbyMaMode('nearby');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_nearby_ma_mode', value: 'nearby' });
    expect(def.tickerNearbyMaMode).toBe('nearby');
    expect(emitMock).toHaveBeenCalledWith('settings-changed', { key: 'ticker_nearby_ma_mode', value: 'nearby' });

    await def.setTickerNearbyMaThreshold(1.5);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_nearby_ma_threshold', value: '1.5' });
    expect(def.tickerNearbyMaThreshold).toBe(1.5);

    await def.setTickerNearbyMaThreshold(50);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_nearby_ma_threshold', value: '20' });
    expect(def.tickerNearbyMaThreshold).toBe(20);
  });

  it('布尔型设置只认 "1"/"0"，缺键时取各自默认值', async () => {
    const store = await load({
      market_overview_visible: '0',
      ticker_visible: '0',
      ticker_transparent: '1',
      ticker_click_wakes: '0',
    });
    expect(store.marketOverviewVisible).toBe(false);
    expect(store.tickerVisible).toBe(false);
    expect(store.tickerTransparent).toBe(true);
    expect(store.tickerPlateMode).toBe('clear');
    expect(store.tickerClickWakes).toBe(false);
    // 点击唤醒默认开 —— 这是行情条一直以来的行为
    expect((await load({})).tickerClickWakes).toBe(true);
  });

  it('底板模式缺键按旧透明开关回退，新键优先，写入时同步旧键', async () => {
    expect((await load({})).tickerPlateMode).toBe('solid');
    expect((await load({})).tickerPlateOpacity).toBe(60);
    expect((await load({})).tickerTransparent).toBe(false);

    const legacy = await load({ ticker_transparent: '1' });
    expect(legacy.tickerPlateMode).toBe('clear');
    expect(legacy.tickerTransparent).toBe(true);

    const mixed = await load({
      ticker_transparent: '1',
      ticker_plate_mode: 'translucent',
      ticker_plate_opacity: '45',
    });
    expect(mixed.tickerPlateMode).toBe('translucent');
    expect(mixed.tickerTransparent).toBe(false);
    expect(mixed.tickerPlateOpacity).toBe(45);

    expect((await load({ ticker_plate_mode: 'bogus' })).tickerPlateMode).toBe('solid');
    expect((await load({ ticker_plate_mode: 'bogus', ticker_transparent: '1' })).tickerPlateMode).toBe('clear');
    expect((await load({ ticker_plate_opacity: '10' })).tickerPlateOpacity).toBe(30);
    expect((await load({ ticker_plate_opacity: '99' })).tickerPlateOpacity).toBe(90);
    expect((await load({ ticker_plate_opacity: 'bogus' })).tickerPlateOpacity).toBe(60);

    const store = await load({ ticker_transparent: '0' });
    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await store.setTickerPlateMode('solid');
    expect(store.tickerPlateMode).toBe('solid');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_plate_mode', value: 'solid' });
    expect(invokeMock).not.toHaveBeenCalledWith('set_setting', { key: 'ticker_transparent', value: '0' });

    await store.setTickerPlateMode('clear');
    expect(store.tickerPlateMode).toBe('clear');
    expect(store.tickerTransparent).toBe(true);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_transparent', value: '1' });

    await store.setTickerPlateMode('translucent');
    expect(store.tickerPlateMode).toBe('translucent');
    expect(store.tickerTransparent).toBe(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_transparent', value: '0' });

    await store.setTickerPlateOpacity(44.2);
    expect(store.tickerPlateOpacity).toBe(44);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'ticker_plate_opacity', value: '44' });

    await store.setTickerPlateOpacity(5);
    expect(store.tickerPlateOpacity).toBe(30);
  });

  it('color_scheme 只认 cn/us，其余退回 cn', async () => {
    expect((await load({ color_scheme: 'us' })).colorScheme).toBe('us');
    expect((await load({ color_scheme: 'rainbow' })).colorScheme).toBe('cn');
    expect((await load({})).colorScheme).toBe('cn');
  });

  it('watchlist_columns 过滤未知列并补回必选列', async () => {
    const store = await load({ watchlist_columns: '["price","bogus"]' });
    expect(store.watchlistColumns).toEqual(['code', 'name', 'price']);
  });

  it('watchlist_default_sort 非法时是 null（不排序）', async () => {
    expect((await load({})).watchlistDefaultSort).toBeNull();
    expect((await load({ watchlist_default_sort: '{' })).watchlistDefaultSort).toBeNull();
    const ok = await load({ watchlist_default_sort: '{"key":"change_pct","order":"ascend"}' });
    expect(ok.watchlistDefaultSort).toEqual({ key: 'change_pct', order: 'ascend' });
  });

  it('ticker_signal_mode 默认 active，非法值回落 active，并支持写入同步', async () => {
    expect((await load({})).tickerSignalMode).toBe('active');
    expect((await load({ ticker_signal_mode: 'always' })).tickerSignalMode).toBe('always');
    expect((await load({ ticker_signal_mode: 'off' })).tickerSignalMode).toBe('off');
    expect((await load({ ticker_signal_mode: 'invalid' })).tickerSignalMode).toBe('active');

    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerSignalMode('always');
    expect(store.tickerSignalMode).toBe('always');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_signal_mode',
      value: 'always',
    });
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_signal_mode',
      value: 'always',
    });
  });

  it('ticker_signal_alert_mode 默认 strong，非法值回落 strong，并支持写入同步', async () => {
    expect((await load({})).tickerSignalAlertMode).toBe('strong');
    expect((await load({ ticker_signal_alert_mode: 'actionable' })).tickerSignalAlertMode).toBe('actionable');
    expect((await load({ ticker_signal_alert_mode: 'off' })).tickerSignalAlertMode).toBe('off');
    expect((await load({ ticker_signal_alert_mode: 'invalid' })).tickerSignalAlertMode).toBe('strong');

    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerSignalAlertMode('actionable');
    expect(store.tickerSignalAlertMode).toBe('actionable');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_signal_alert_mode',
      value: 'actionable',
    });
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_signal_alert_mode',
      value: 'actionable',
    });
  });

  it('ticker_sort_mode 默认 default，非法值回落 default，并支持写入与远端同步', async () => {
    expect((await load({})).tickerSortMode).toBe('default');
    expect((await load({ ticker_sort_mode: 'change_desc' })).tickerSortMode).toBe('change_desc');
    expect((await load({ ticker_sort_mode: 'volume_asc' })).tickerSortMode).toBe('volume_asc');
    expect((await load({ ticker_sort_mode: 'ma_desc' })).tickerSortMode).toBe('ma_desc');
    expect((await load({ ticker_sort_mode: 'ma_asc' })).tickerSortMode).toBe('ma_asc');
    expect((await load({ ticker_sort_mode: 'ma' })).tickerSortMode).toBe('ma_desc');
    expect((await load({ ticker_sort_mode: 'bogus' })).tickerSortMode).toBe('default');

    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerSortMode('volume_desc');
    expect(store.tickerSortMode).toBe('volume_desc');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_sort_mode',
      value: 'volume_desc',
    });
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_sort_mode',
      value: 'volume_desc',
    });

    invokeMock.mockClear();
    emitMock.mockClear();
    store.applyRemoteSetting('ticker_sort_mode', 'ma_asc');
    expect(store.tickerSortMode).toBe('ma_asc');
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });

  it('ticker_group_mode 默认 stage，非法值回落 stage，支持写入与远端同步', async () => {
    expect((await load({})).tickerGroupMode).toBe('stage');
    expect((await load({ ticker_group_mode: 'stage' })).tickerGroupMode).toBe('stage');
    expect((await load({ ticker_group_mode: 'group' })).tickerGroupMode).toBe('group');
    expect((await load({ ticker_group_mode: 'bogus' })).tickerGroupMode).toBe('stage');

    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerGroupMode('group');
    expect(store.tickerGroupMode).toBe('group');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_group_mode',
      value: 'group',
    });
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_group_mode',
      value: 'group',
    });

    invokeMock.mockClear();
    emitMock.mockClear();
    store.applyRemoteSetting('ticker_group_mode', 'stage');
    expect(store.tickerGroupMode).toBe('stage');
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });

  it('ticker_width_mode 默认 comfort，非法值回落 comfort，支持写入与远端同步', async () => {
    expect((await load({})).tickerWidthMode).toBe('comfort');
    expect((await load({ ticker_width_mode: 'comfort' })).tickerWidthMode).toBe('comfort');
    expect((await load({ ticker_width_mode: 'narrow' })).tickerWidthMode).toBe('narrow');
    expect((await load({ ticker_width_mode: 'bogus' })).tickerWidthMode).toBe('comfort');

    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    emitMock.mockClear();

    await store.setTickerWidthMode('narrow');
    expect(store.tickerWidthMode).toBe('narrow');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_width_mode',
      value: 'narrow',
    });
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_width_mode',
      value: 'narrow',
    });

    invokeMock.mockClear();
    emitMock.mockClear();
    store.applyRemoteSetting('ticker_width_mode', 'comfort');
    expect(store.tickerWidthMode).toBe('comfort');
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });

  it('indexPool 从后端拉取（名字来自后端常量，前端不另抄一份）', async () => {
    const store = await load({});
    expect(store.indexPool).toEqual([['s_sh000001', '上证指数'], ['s_sz399001', '深证成指']]);
  });

  it('chart_compare_market_mode / chart_overlay_market / ticker_strength_radar 解析、写入与远端同步', async () => {
    const def = await load({});
    expect(def.chartCompareMarketMode).toBe('leading');
    expect(def.chartOverlayMarket).toBe(false);
    expect(def.tickerStrengthRadar).toBe(true);

    const populated = await load({
      chart_compare_market_mode: 'weighted',
      chart_overlay_market: '1',
      ticker_strength_radar: '0',
    });
    expect(populated.chartCompareMarketMode).toBe('weighted');
    expect(populated.chartOverlayMarket).toBe(true);
    expect(populated.tickerStrengthRadar).toBe(false);

    invokeMock.mockResolvedValue(undefined);
    emitMock.mockClear();

    await def.setChartCompareMarketMode('weighted');
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'chart_compare_market_mode',
      value: 'weighted',
    });
    expect(def.chartCompareMarketMode).toBe('weighted');

    await def.setChartOverlayMarket(true);
    expect(def.chartOverlayMarket).toBe(true);

    await def.setTickerStrengthRadar(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_strength_radar',
      value: '0',
    });
    expect(def.tickerStrengthRadar).toBe(false);

    invokeMock.mockClear();
    emitMock.mockClear();
    def.applyRemoteSetting('chart_compare_market_mode', 'leading');
    def.applyRemoteSetting('ticker_strength_radar', '1');
    expect(def.chartCompareMarketMode).toBe('leading');
    expect(def.tickerStrengthRadar).toBe(true);
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });
});

describe('写入与跨窗口同步', () => {
  it('setSectorTopN 写库、更新本地、并广播 settings-changed', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined); // set_setting

    await store.setSectorTopN(20);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'sector_top_n',
      value: '20',
    });
    // 派生值随之更新 —— 说明设置表是唯一真源，不存在"本地与库里不一致"的窗口
    expect(store.sectorTopN).toBe(20);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'sector_top_n',
      value: '20',
    });
  });

  it('setSectorTopN 会夹取后再落库，不会把越界值写进去', async () => {
    const store = await load({});
    invokeMock.mockResolvedValueOnce(undefined);
    await store.setSectorTopN(999);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'sector_top_n',
      value: '50',
    });
  });

  it('applyRemoteSetting 只改本地 —— 不回写、不回广播', async () => {
    const store = await load({});
    invokeMock.mockClear();
    emitMock.mockClear();

    store.applyRemoteSetting('ticker_items_per_page', '4');

    expect(store.tickerItemsPerPage).toBe(4);
    // 回写或回广播会让主窗口与行情条互相通知，形成无限往返
    expect(invokeMock).not.toHaveBeenCalled();
    expect(emitMock).not.toHaveBeenCalled();
  });

  it('setTickerVisible 走 set_ticker_visible 命令（托盘菜单的同一份实现）', async () => {
    const store = await load({ ticker_visible: '1' });
    invokeMock.mockResolvedValueOnce(undefined);

    await store.setTickerVisible(false);
    expect(invokeMock).toHaveBeenCalledWith('set_ticker_visible', { visible: false });
    expect(store.tickerVisible).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_visible',
      value: '0',
    });
  });

  it('setTickerClickWakes 写 "0"/"1" 并广播到行情条', async () => {
    const store = await load({ ticker_click_wakes: '1' });
    expect(store.tickerClickWakes).toBe(true);

    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerClickWakes(false);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_click_wakes',
      value: '0',
    });
    expect(store.tickerClickWakes).toBe(false);
    expect(emitMock).toHaveBeenCalledWith('settings-changed', {
      key: 'ticker_click_wakes',
      value: '0',
    });
  });

  it('tickerActiveGroupId 解析实体分组与盯盘视图，setTickerActiveGroupId 拒写非法值', async () => {
    expect((await load({})).tickerActiveGroupId).toBeNull();
    expect((await load({ ticker_active_group_id: '0' })).tickerActiveGroupId).toBeNull();
    expect((await load({ ticker_active_group_id: 'abc' })).tickerActiveGroupId).toBeNull();
    expect((await load({ ticker_active_group_id: '3' })).tickerActiveGroupId).toBe(3);
    expect((await load({ ticker_active_group_id: '-1' })).tickerActiveGroupId).toBe(-1);
    expect((await load({ ticker_active_group_id: '-2' })).tickerActiveGroupId).toBe(-1);

    const store = await load({});
    invokeMock.mockClear();
    await store.setTickerActiveGroupId(0);
    expect(invokeMock).not.toHaveBeenCalled();

    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerActiveGroupId(5);
    expect(invokeMock).toHaveBeenCalledWith('set_setting', {
      key: 'ticker_active_group_id',
      value: '5',
    });
    expect(store.tickerActiveGroupId).toBe(5);

    invokeMock.mockResolvedValueOnce(undefined);
    await store.setTickerActiveGroupId(-1);
    expect(store.tickerActiveGroupId).toBe(-1);

    invokeMock.mockClear();
    await store.setTickerActiveGroupId(-2);
    expect(invokeMock).not.toHaveBeenCalled();
    expect(store.tickerActiveGroupId).toBe(-1);
  });

  it('applyColorScheme 落到 <html data-color-scheme> 上', async () => {
    const store = await load({});
    store.applyColorScheme('us');
    expect(document.documentElement.getAttribute('data-color-scheme')).toBe('us');
    store.applyColorScheme('cn');
    expect(document.documentElement.getAttribute('data-color-scheme')).toBe('cn');
  });
});

describe('主题：三态与跟随系统', () => {
  it('store 一建立就按解析出的主题落 data-theme（早于首屏渲染）', () => {
    stubSystemTheme(true);
    setActivePinia(createPinia());
    mockBackend({});

    // 还没 fetchSettings，设置表是空的 —— 模式取兜底的「跟随系统」，
    // 于是首帧就按系统深浅渲染。原先要等 fetchSettings 跑完才落属性，
    // 跟随系统下那会先闪一帧相反的底色。
    useSettingsStore();
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
  });

  it('显式模式就是设置值本身，不看系统深浅', async () => {
    stubSystemTheme(true); // 系统是深色
    const store = await load({ theme: 'light' });

    expect(store.themeMode).toBe('light');
    expect(store.theme).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
  });

  it('跟随系统按系统深浅解析；缺键也归「跟随系统」', async () => {
    stubSystemTheme(true);
    expect((await load({ theme: 'system' })).theme).toBe('dark');
    expect((await load({})).themeMode).toBe('system');
    expect((await load({})).theme).toBe('dark');

    stubSystemTheme(false);
    expect((await load({ theme: 'system' })).theme).toBe('light');
  });

  it('系统主题变化：跟随时实时跟随，显式模式下不采纳', async () => {
    const sys = stubSystemTheme(true);

    const following = await load({ theme: 'system' });
    expect(following.theme).toBe('dark');
    sys.change(false);
    await nextTick();
    expect(following.theme).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');

    // 显式模式下窗口主题是被钉住的，这个事件里的值可能只是应用自己 pin 出来的结果
    const explicit = await load({ theme: 'dark' });
    sys.change(true);
    await nextTick();
    expect(explicit.theme).toBe('dark');
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
  });

  it('setThemeMode 写库、把**模式**交给原生层，并广播 settings-changed', async () => {
    const store = await load({ theme: 'light' });
    invokeMock.mockClear();
    emitMock.mockClear();
    invokeMock.mockResolvedValue(undefined);

    await store.setThemeMode('dark');
    await nextTick();

    expect(invokeMock).toHaveBeenCalledWith('set_setting', { key: 'theme', value: 'dark' });
    // 传的必须是模式：传解析好的 light/dark 会把窗口主题钉住，而钉住会连
    // WebView 的 prefers-color-scheme 一起冻住 —— 「跟随系统」就再也不生效了
    expect(invokeMock).toHaveBeenCalledWith('set_window_theme', { theme: 'dark' });
    expect(store.themeMode).toBe('dark');
    expect(store.theme).toBe('dark');
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    // 行情条靠这一条跟着切（写入成功后 setSetting 自己发）
    expect(emitMock).toHaveBeenCalledWith('settings-changed', { key: 'theme', value: 'dark' });
    // 顺手钉住「不再有第二条通道」：theme-changed 是两态时代的产物，留着只会多一份
    // 两边说法不一致的机会（实际主题现在由各窗口自己从 matchMedia 解析）
    expect(emitMock).not.toHaveBeenCalledWith('theme-changed', expect.anything());
  });

  it('切到「跟随系统」时，读的是原生层处理**之后**的系统值', async () => {
    const sys = stubSystemTheme(false); // 此刻被钉成亮色，值不可信
    const store = await load({ theme: 'light' });
    invokeMock.mockClear();

    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'set_window_theme') {
        // 模拟原生层把窗口交还给系统（Windows/macOS 传 None，Linux 按 portal 设回）；
        // 之后 matchMedia 才变成真值。刻意**不通知**监听者 —— 只有这样才分辨得出
        // 读的是处理之后的系统值，还是切模式之前就存下来的旧值（后者会让界面停在亮色）。
        sys.mql.matches = true;
      }
      return undefined;
    });

    await store.setThemeMode('system');
    await nextTick();

    expect(store.theme).toBe('dark');
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
  });

  it('applyRemoteSetting 收到 theme：只作用于本窗口，不回写库、不回广播', async () => {
    const store = await load({ theme: 'dark' });
    invokeMock.mockClear();
    emitMock.mockClear();

    store.applyRemoteSetting('theme', 'light');
    await nextTick();

    expect(store.theme).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    // 本窗口的窗口主题要跟着走（行情条没有标题栏，这一趟对 main 是同值空转）
    expect(invokeMock).toHaveBeenCalledWith('set_window_theme', { theme: 'light' });
    // 回写或回广播会让两个窗口互相通知，形成无限往返
    expect(invokeMock).not.toHaveBeenCalledWith('set_setting', expect.anything());
    expect(emitMock).not.toHaveBeenCalled();
  });
});
