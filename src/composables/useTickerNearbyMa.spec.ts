// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ref } from 'vue';
import type { TickerEntry } from '@/utils/tickerItems';
import type { TickerNearbyMaMode } from '@/utils/prefs';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ isVisible: vi.fn(async () => true) }),
}));

import { clearTickerNearbyMaCache, useTickerNearbyMa } from './useTickerNearbyMa';

function makeItem(price: number, prevClose = 10.0, code = 'sh600000'): TickerEntry {
  return {
    key: `stock:CN:${code}`,
    kind: 'stock',
    code,
    market: 'CN',
    name: '浦发银行',
    price,
    change: price - prevClose,
    changePct: ((price - prevClose) / prevClose) * 100,
    prevClose,
  };
}

function makeDailyBars(closeVal: number) {
  // 生成早于当天的 125 根日 K（固定价格便于精确断言 MA）
  const start = new Date(Date.UTC(2025, 0, 1));
  return Array.from({ length: 125 }, (_, i) => {
    const d = new Date(start.getTime() + i * 86_400_000);
    const yyyy = d.getUTCFullYear();
    const mm = String(d.getUTCMonth() + 1).padStart(2, '0');
    const dd = String(d.getUTCDate()).padStart(2, '0');
    return { date: `${yyyy}-${mm}-${dd}`, open: closeVal, high: closeVal, low: closeVal, close: closeVal, volume: 1000 };
  });
}

async function flush() {
  for (let i = 0; i < 6; i++) await Promise.resolve();
}

describe('useTickerNearbyMa', () => {
  beforeEach(() => {
    clearTickerNearbyMaCache();
    vi.clearAllMocks();
  });

  it('mode=off 时不请求日 K，getNearbyMa 返回 null', async () => {
    const mode = ref<TickerNearbyMaMode>('off');
    const threshold = ref(2);
    const datasource = ref('tencent');
    const visibleItems = ref([makeItem(10.0)]);

    const { getNearbyMa } = useTickerNearbyMa({ mode, threshold, datasource, visibleItems });
    await flush();

    expect(invokeMock).not.toHaveBeenCalled();
    expect(getNearbyMa(visibleItems.value[0])).toBeNull();
  });

  it('mode=nearby 只在距离 <= 阈值（withinThreshold）时返回；mode=always 始终返回且只分 L1/L2 两档', async () => {
    invokeMock.mockResolvedValue(makeDailyBars(10.0));

    const mode = ref<TickerNearbyMaMode>('nearby');
    const threshold = ref(2);
    const datasource = ref('tencent');
    // 历史均价 10.0；现价 9.50 时 MA5 = (40+9.5)/5 = 9.90，乖离 -4.04%（超出 2% 阈值）
    const visibleItems = ref([makeItem(9.5, 10.0)]);

    const { getNearbyMa } = useTickerNearbyMa({ mode, threshold, datasource, visibleItems });
    await flush();

    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(getNearbyMa(visibleItems.value[0])).toBeNull();

    // 切到 always：超出阈值也返回，且不再有灰字 L0，统一走常规 L1
    mode.value = 'always';
    const farInfo = getNearbyMa(visibleItems.value[0]);
    expect(farInfo).not.toBeNull();
    expect(farInfo!.withinThreshold).toBe(false);
    expect(farInfo!.level).toBe(1);
    expect(farInfo!.side).toBe('resistance');

    // 现价 9.82 时 MA5 = (40+9.82)/5 = 9.964，乖离 -1.45%（2% 档落在 1%~2% 为阈值内常规 L1）
    mode.value = 'nearby';
    const nearInfo = getNearbyMa(makeItem(9.82, 10.0));
    expect(nearInfo).not.toBeNull();
    expect(nearInfo!.withinThreshold).toBe(true);
    expect(nearInfo!.level).toBe(1);
    expect(nearInfo!.distancePct).toBeLessThan(0);

    // 现价逼近到 9.92（MA5 = (40+9.92)/5 = 9.984，乖离 -0.64% -> L2 触线），nearby 模式展示粗边高亮
    const touchInfo = getNearbyMa(makeItem(9.92, 10.0));
    expect(touchInfo).not.toBeNull();
    expect(touchInfo!.withinThreshold).toBe(true);
    expect(touchInfo!.level).toBe(2);
    expect(touchInfo!.side).toBe('resistance');
    expect(touchInfo!.distancePct).toBeLessThan(0);

    // 同一只股票命中缓存，不再重复发 IPC
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it('指数不展示行情条均线警示，且不发起日 K 拉取', async () => {
    invokeMock.mockResolvedValue(makeDailyBars(3600));

    const mode = ref<TickerNearbyMaMode>('always');
    const threshold = ref(2);
    const datasource = ref('tencent');
    const indexItem: TickerEntry = {
      key: 'index:s_sh000001',
      kind: 'index',
      code: 's_sh000001',
      market: 'CN',
      name: '上证指数',
      price: 3595,
      change: -5,
      changePct: -0.14,
      prevClose: 3600,
    };
    const indexInWatchlist: TickerEntry = {
      key: 'stock:CN:sh000001',
      kind: 'stock',
      code: 'sh000001',
      market: 'CN',
      name: '上证指数',
      price: 3595,
      change: -5,
      changePct: -0.14,
      prevClose: 3600,
    };
    const visibleItems = ref([indexItem, indexInWatchlist]);

    const { getNearbyMa } = useTickerNearbyMa({ mode, threshold, datasource, visibleItems });
    await flush();

    expect(invokeMock).not.toHaveBeenCalled();
    expect(getNearbyMa(indexItem)).toBeNull();
    expect(getNearbyMa(indexInWatchlist)).toBeNull();
  });
});
