// @vitest-environment happy-dom
import { createApp, h, nextTick, ref } from 'vue';
import { afterEach, expect, it, vi } from 'vitest';
import TickerItemRow from './TickerItemRow.vue';
import TickerIndices from './TickerIndices.vue';

const host = document.createElement('div');
let unmount: () => void;
afterEach(() => unmount());

const quote = {
  name: '乔治白',
  priceText: '7.38',
  changePctText: '+2.93%',
  tone: 'up',
  watchMode: true,
  ma: { label: 'MA20', priceText: '7.40', distanceText: '-0.27%', side: 'resistance', level: 2, colorIndex: 2 },
} as const;

it('同屏展示持仓盈亏、最近均线、增缩量与策略微标，持仓可编辑且无原生 title 提示', async () => {
  const edit = vi.fn();
  const app = createApp(() => h(TickerItemRow, {
    ...quote,
    widthMode: 'comfort',
    position: { costText: '7.42', pnlText: '-0.5%', tone: 'down' },
    positionAlert: { text: '破位', tone: 'risk', title: '破位止损 · 跌破止损价' },
    showTurnoverDelta: true,
    deltaText: '+1436万',
    deltaTone: 'up',
    onEditPosition: edit,
  }));
  app.mount(host);
  unmount = () => app.unmount();

  const row = host.querySelector<HTMLElement>('.ticker-item')!;
  expect(row.textContent).toContain('持-0.5%');
  expect(row.textContent).toContain('MA20 -0.27%');
  expect(row.textContent).toContain('+1436万');
  expect(row.querySelector('.focus-badge')?.textContent).toBe('破位');
  expect(row.querySelector('.tk-ma')?.classList.contains('ma-c-2')).toBe(true);
  expect(row.querySelector('.tk-ma')?.classList.contains('is-touch')).toBe(true);
  expect(host.querySelector('[title]')).toBeNull();
  expect(row.getAttribute('aria-description')).toContain('成本 7.42');
  expect(row.getAttribute('aria-description')).toContain('MA20');
  expect(row.getAttribute('aria-description')).toContain('+1436万');

  row.querySelector<HTMLButtonElement>('.tk-pos-btn')!.click();
  expect(edit).toHaveBeenCalledOnce();
});

it('分组行无副行元数据时自动折叠为单行，不渲染 .tk-meta 且不填充代码占位', () => {
  const app = createApp(() => h(TickerItemRow, {
    name: '贵州茅台',
    priceText: '1486.20',
    changePctText: '+1.24%',
    tone: 'up',
    widthMode: 'comfort',
    showChart: true,
    showTurnoverDelta: false,
  }, {
    chart: () => h('canvas', { class: 'mock-spark' }),
  }));
  app.mount(host);
  unmount = () => app.unmount();

  const row = host.querySelector<HTMLElement>('.ticker-item')!;
  expect(row.classList.contains('has-meta')).toBe(false);
  expect(row.querySelector('.tk-meta')).toBeNull();
  expect(row.querySelector('.mock-spark')).not.toBeNull();
  expect(row.textContent).not.toMatch(/\d{6}/);
  expect(host.querySelector('[title]')).toBeNull();
});

it('紧凑模式（248px）在有副行与无副行间正确切换两行与单行折叠布局', async () => {
  const showDelta = ref(true);
  const app = createApp(() => h(TickerItemRow, {
    name: '宁德时代',
    priceText: '268.44',
    changePctText: '+0.31%',
    tone: 'up',
    widthMode: 'narrow',
    showChart: true,
    showTurnoverDelta: showDelta.value,
    deltaText: '-860万',
    deltaTone: 'down',
    focusBadge: showDelta.value ? { text: '回踩', tone: 'buy', title: '回踩MA20' } : null,
  }, {
    chart: () => h('canvas', { class: 'mock-spark' }),
  }));
  app.mount(host);
  unmount = () => app.unmount();

  expect(host.querySelector('.tk-narrow-2line')).not.toBeNull();
  expect(host.querySelector('.tk-narrow-1line')).toBeNull();
  expect(host.querySelector('.tk-meta')?.textContent).toContain('-860万');
  expect(host.querySelector('.focus-badge')?.textContent).toBe('回踩');
  expect(host.querySelector('.mock-spark')).not.toBeNull();
  expect(host.querySelector('[title]')).toBeNull();

  showDelta.value = false;
  await nextTick();
  expect(host.querySelector('.tk-narrow-2line')).toBeNull();
  expect(host.querySelector('.tk-narrow-1line')).not.toBeNull();
  expect(host.querySelector('.tk-meta')).toBeNull();
  expect(host.querySelector('.mock-spark')).not.toBeNull();
});

it('盯盘无持仓时保留策略短标签与无障碍说明，不弹出原生文字提示', () => {
  const app = createApp(() => h(TickerItemRow, {
    ...quote,
    nameTitle: '所属分组：自选',
    showTurnoverDelta: false,
    watchSignal: {
      label: '临近突破',
      shortTag: '近突破',
      tone: 'near',
      title: '临近突破 · 失效 7.10',
      rightText: '失效 7.10',
    },
  }));
  app.mount(host);
  unmount = () => app.unmount();

  expect(host.querySelector('.focus-badge')?.textContent).toBe('近突破');
  expect(host.querySelector('[title]')).toBeNull();
  expect(host.querySelector('.ticker-item')?.getAttribute('aria-description')).toContain('失效 7.10');
});

it('折叠指数按当前显示顺序分别触发悬停，移出取消，箭头不触发详情', async () => {
  const rows = ref(['科创50', '上证指数', '创业板指'].map(name => ({ name, changePct: 0.1 })));
  const enter = vi.fn((index: number) => rows.value[index].name);
  const leave = vi.fn();
  const app = createApp(() => h(TickerIndices, {
    rows: rows.value,
    expanded: false,
    onSummaryEnter: enter,
    onSummaryLeave: leave,
  }));
  app.mount(host);
  unmount = () => app.unmount();

  expect(host.querySelector('[title]')).toBeNull();
  for (const summary of host.querySelectorAll('.summary')) {
    summary.dispatchEvent(new MouseEvent('mouseenter'));
    summary.dispatchEvent(new MouseEvent('mouseleave'));
  }
  host.querySelector('svg')!.dispatchEvent(new MouseEvent('mouseenter'));
  expect(enter.mock.results.map(result => result.value)).toEqual(['科创50', '上证指数', '创业板指']);
  expect(leave).toHaveBeenCalledTimes(3);

  rows.value.reverse();
  await nextTick();
  host.querySelector('.summary')!.dispatchEvent(new MouseEvent('mouseenter'));
  expect(enter).toHaveLastReturnedWith('创业板指');
});

it('折叠指数只显示前三个，展开后可查看完整列表并收起', async () => {
  const expanded = ref(false);
  const rows = ['上证指数', '创业板指', '科创50', '深证成指'].map(name => ({ name, changePct: 0.1 }));
  const app = createApp(() => h(TickerIndices, {
    rows,
    expanded: expanded.value,
    'onUpdate:expanded': (v: boolean) => { expanded.value = v; },
  }, () => rows.map(row => h('div', row.name))));
  app.mount(host);
  unmount = () => app.unmount();

  expect(host.querySelectorAll('.summary')).toHaveLength(3);
  expect(host.textContent).toContain('沪');
  expect(host.textContent).not.toContain('深证成指');
  host.querySelector('button')!.click();
  await nextTick();
  expect(host.textContent).toContain('深证成指');
  host.querySelector('button')!.click();
  await nextTick();
  expect(expanded.value).toBe(false);
});
