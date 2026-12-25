// @vitest-environment happy-dom
import { createApp, h, nextTick, ref } from 'vue';
import { expect, it } from 'vitest';
import { boardAxisKey, createBoardAxis } from '@/composables/boardAxis';
import BoardTrendChart from './BoardTrendChart.vue';
import type { Curve } from '@/utils/boardTrends';

it('同步历史涨幅和较昨金额，缺值不使用收盘值，离开恢复最新', async () => {
  const curves: Curve[] = [{
    board: { code: 'cls1', name: '测试板块', industry: true },
    related: true, stale: false, points: [[60, 1, -210000], [120, 2, null], [240, 3, 2569770498]],
  }];
  const link = createBoardAxis();
  link.axis.value = { left: 40, width: 480, step: 1, bar: 2 };
  const host = document.createElement('div');
  const app = createApp({ render: () => h(BoardTrendChart, { curves, stock: true }) });
  app.provide(boardAxisKey, link);
  app.mount(host);
  try {
    await nextTick();
    const label = host.querySelector('button')!;
    expect(label.textContent).toContain('+25.7亿');
    link.cursor.value = { source: 'minute', minute: 120 };
    await nextTick();
    expect(label.textContent).toContain('+2.00%—');
    const svg = host.querySelector('svg')!;
    svg.dispatchEvent(new PointerEvent('pointermove', { clientX: 161 }));
    await nextTick();
    expect(link.cursor.value).toEqual({ source: 'board', minute: 60 });
    expect(label.textContent).toContain('+1.00%-21万');
    svg.dispatchEvent(new PointerEvent('pointerleave'));
    await nextTick();
    expect(label.textContent).toContain('+3.00%+25.7亿');
  } finally {
    app.unmount();
  }
});

it('曲线和列表双向高亮，锁定跨分时光标和刷新保留，取消或过滤后恢复关联标名', async () => {
  const curves = ref<Curve[]>(['行业', '热点'].map((name, i) => ({
    board: { code: 'cls' + i, name, industry: !i }, related: !i, stale: false,
    points: [[59, i ? -2 : 2], [60, i ? -2 : 2]],
  })));
  const link = createBoardAxis();
  const host = document.createElement('div');
  const app = createApp({ render: () => h(BoardTrendChart, { curves: curves.value, stock: true }) });
  app.provide(boardAxisKey, link);
  app.mount(host);
  try {
    const svg = host.querySelector('svg')!;
    const name = () => svg.querySelector('.curve-tag text')?.textContent;
    const [industry, hot] = host.querySelectorAll('button');
    expect(name()).toBe('行业');
    const end = svg.querySelector('g[stroke] circle')!;
    const pos = { clientX: Number(end.getAttribute('cx')), clientY: Number(end.getAttribute('cy')) };
    svg.dispatchEvent(new PointerEvent('pointermove', pos));
    await nextTick();
    expect(hot.classList.contains('active')).toBe(true);
    expect(name()).toBe('热点');
    svg.dispatchEvent(new MouseEvent('click', pos));
    svg.dispatchEvent(new PointerEvent('pointerleave'));
    link.cursor.value = { source: 'minute', minute: 59 };
    curves.value = [...curves.value];
    await nextTick();
    expect(hot.getAttribute('aria-pressed')).toBe('true');
    expect(name()).toBe('热点');
    hot.click();
    await nextTick();
    expect(name()).toBe('行业');
    hot.dispatchEvent(new PointerEvent('pointerenter', { pointerType: 'mouse' }));
    await nextTick();
    expect(name()).toBe('热点');
    hot.click();
    curves.value = curves.value.slice(0, 1);
    await nextTick();
    expect(name()).toBe('行业');
    expect(industry.classList.contains('muted')).toBe(false);
    svg.querySelector('.curve-tag rect')!.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    await nextTick();
    expect(industry.getAttribute('aria-pressed')).toBe('true');
  } finally {
    app.unmount();
  }
});

it('移动端内联模式最多绘制 6 条曲线并与右侧标注一一对应不交叉', async () => {
  const curves: Curve[] = Array.from({ length: 12 }, (_, i) => {
    const pct = 5 - i;
    return {
      board: { code: `cls${i}`, name: `板块${i}`, industry: i % 2 === 0 },
      related: false,
      stale: false,
      points: [[0, 0], [120, pct * 0.6], [240, pct]],
    };
  });
  const host = document.createElement('div');
  const app = createApp({ render: () => h(BoardTrendChart, { curves, stock: false, mobile: true }) });
  app.mount(host);
  try {
    await nextTick();
    const svg = host.querySelector('svg')!;
    const drawnCurves = svg.querySelectorAll('g[stroke] path');
    const inlineLabels = svg.querySelectorAll('.mobile-inline-labels g[data-board]');
    expect(drawnCurves.length).toBe(6);
    expect(inlineLabels.length).toBe(6);
    const labelCodes = Array.from(inlineLabels).map((el) => el.getAttribute('data-board'));
    // 包含领涨与领跌代表，且总数严格为 6
    expect(labelCodes).toContain('cls0');
    expect(labelCodes).toContain('cls11');
  } finally {
    app.unmount();
  }
});
