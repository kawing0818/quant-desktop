// @vitest-environment happy-dom
import { createApp, h, nextTick, ref } from 'vue';
import { afterEach, expect, it, vi } from 'vitest';
import TickerItemRow from './TickerItemRow.vue';
import TickerIndices from './TickerIndices.vue';
import TickerWatchSwitch from './TickerWatchSwitch.vue';

const host = document.createElement('div');
let unmount: () => void;
afterEach(() => unmount());

const quote = {
  name: '乔治白', priceText: '7.38', changePctText: '+2.93%', tone: 'up',
  watchMode: true,
  ma: { label: 'MA20', priceText: '7.40', distanceText: '-0.27%', side: 'resistance', level: 2, colorIndex: 2 },
} as const;

it('切换末列不增加副行，持仓可编辑，预警在两种末列下均可见', async () => {
  const delta = ref(false);
  const alert = ref(false);
  const edit = vi.fn();
  const app = createApp(() => [
    h(TickerWatchSwitch, { modelValue: delta.value, 'onUpdate:modelValue': (v: boolean) => { delta.value = v; } }),
    h(TickerItemRow, {
      ...quote, position: { costText: '7.42', pnlText: '-0.5%', tone: 'down' },
      positionAlert: alert.value ? { text: '破位', tone: 'risk' } : null,
      showTurnoverDelta: delta.value, deltaText: '+1436万', onEditPosition: edit,
    }),
  ]);
  app.mount(host);
  unmount = () => app.unmount();
  const row = host.querySelector<HTMLElement>('.ticker-item')!;
  expect(row.textContent).toContain('亏 0.5%');
  expect(host.querySelector('[title]')).toBeNull();
  expect(row.getAttribute('aria-description')).toContain('成本 7.42');
  expect(row.getAttribute('aria-description')).toContain('MA20');
  expect(row.querySelector('.ticker-sub-rows')).toBeNull();
  row.querySelector('button')!.click();
  expect(edit).toHaveBeenCalledOnce();
  alert.value = true;
  await nextTick();
  expect(row.textContent).toContain('破位');
  host.querySelector<HTMLButtonElement>('.column-toggle')!.click();
  await nextTick();
  expect(row.textContent).toContain('破位');
  expect(row.textContent).toContain('+1436万');
  expect(row.querySelector('.watch-value')).toBeNull();
});

it('自选股名和持仓、策略圆点不弹出原生文字提示', () => {
  const app = createApp(() => h(TickerItemRow, {
    ...quote, watchMode: false,
    statusDots: [{ tone: 'position', title: '持仓' }, { tone: 'near', title: '临近突破' }],
  }));
  app.mount(host);
  unmount = () => app.unmount();
  expect(host.querySelectorAll('.status-dot')).toHaveLength(2);
  expect(host.querySelector('[title]')).toBeNull();
  expect(host.querySelector('.ticker-item')?.getAttribute('aria-description')).toContain('临近突破');
});

it('盯盘保留策略短标签和无障碍说明，不弹出文字提示，空增缩量不误报为零', async () => {
  const delta = ref(false);
  const app = createApp(() => h(TickerItemRow, {
    ...quote, showTurnoverDelta: delta.value, nameTitle: '所属分组：自选', deltaText: delta.value ? '' : '+1.3亿',
    watchSignal: { label: '临近突破', shortTag: '近突破', tone: 'near', title: '临近突破 · 失效 7.10', rightText: '失效 7.10' },
  }));
  app.mount(host);
  unmount = () => app.unmount();
  expect(host.querySelector('.focus-badge')?.textContent).toBe('近突破');
  expect(host.querySelector('[title]')).toBeNull();
  expect(host.querySelector('.ticker-item')?.getAttribute('aria-description')).toContain('失效 7.10');
  expect(host.querySelector('.ticker-sub-rows')).toBeNull();
  delta.value = true;
  await nextTick();
  expect(host.querySelector('.compact-delta')?.textContent).toBe('--');
});

it('折叠指数按当前显示顺序分别触发悬停，移出取消，箭头不触发详情', async () => {
  const rows = ref(['科创50', '上证指数', '创业板指'].map(name => ({ name, changePct: 0.1 })));
  const enter = vi.fn((index: number) => rows.value[index].name);
  const leave = vi.fn();
  const app = createApp(() => h(TickerIndices, {
    rows: rows.value, expanded: false,
    onSummaryEnter: enter, onSummaryLeave: leave,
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
    rows, expanded: expanded.value,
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
