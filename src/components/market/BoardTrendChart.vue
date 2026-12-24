<script setup lang="ts">
import { computed, inject, onMounted, onUnmounted, ref, watch } from 'vue';
import { Pin } from '@lucide/vue';
import { boardColor, minuteLabel, type Curve } from '@/utils/boardTrends';
import { nearestBoard, placeBoardTags, TAG_HEIGHT } from '@/utils/boardPlot';
import { formatCapitalDelta } from '@/utils/format';
import { sessionTicks } from '@/utils/minuteAxis';
import { boardAxisKey, minuteAt, minuteX } from '@/composables/boardAxis';

const props = defineProps<{ curves: Curve[]; stock: boolean; dual?: boolean; mobile?: boolean }>();
const link = props.stock ? inject(boardAxisKey, null) : null;
const hasRelated = computed(() => props.curves.some(c => c.related));
const root = ref<HTMLElement>();
const legend = ref<HTMLElement>();
const width = ref(560);
const hover = ref('');
const locked = ref('');
const focus = computed(() => locked.value || hover.value);
watch(() => props.curves, curves => {
  if (!curves.some(c => c.board.code === locked.value)) locked.value = '';
  if (!curves.some(c => c.board.code === hover.value)) hover.value = '';
});
watch(focus, code => {
  // 只滚动板块列表，避免移动端将整个详情页带离分时图。
  const list = legend.value;
  const row = list?.querySelector<HTMLElement>('.label.active');
  if (!code || !list || !row) return;
  const bounds = list.getBoundingClientRect();
  const rect = row.getBoundingClientRect();
  if (rect.top < bounds.top + 20) list.scrollTop += rect.top - bounds.top - 20;
  else if (rect.bottom > bounds.bottom) list.scrollTop += rect.bottom - bounds.bottom;
}, { flush: 'post' });
const pointer = ref<number>();
const latest = computed(() => Math.max(0, ...props.curves.map(c => c.points.at(-1)![0])));
const minute = computed(() => link?.cursor.value?.minute ?? pointer.value);
const observer = new ResizeObserver(([entry]) => { width.value = entry.contentRect.width; });
onMounted(() => observer.observe(root.value!));
onUnmounted(() => { observer.disconnect(); link?.clear('board'); });

const split = computed(() => props.dual && width.value >= 860);
const stacked = computed(() => !split.value && (props.stock || width.value < 500));
const height = computed(() => {
  if (props.stock) return stacked.value ? 101 : 181;
  return stacked.value ? 168 : Math.max(228, props.curves.length * 18 + 22);
});
const axis = computed(() => {
  const w = width.value;
  const measured = link?.axis.value;
  if (measured && root.value) {
    const left = (measured.main?.getBoundingClientRect().left ?? measured.left) - root.value.getBoundingClientRect().left;
    if (left >= 0 && left + measured.width <= w + 2) return { ...measured, left };
  }
  const left = (split.value ? w / 2 : 0) + 42;
  const plot = Math.max(1, w - left - (stacked.value || split.value ? 12 : 242));
  return { left, width: plot, bar: plot / 240, step: 1 };
});
const left = computed(() => axis.value.left);
const right = computed(() => left.value + axis.value.width);
const ticks = computed(() => sessionTicks(axis.value.width, axis.value.bar, axis.value.step)
  .filter(t => axis.value.width >= 310 || t.value % 120 === 0));
const range = computed(() => {
  let min = 0, max = 0;
  for (const c of props.curves) for (const [, v] of c.points) {
    min = Math.min(v, min);
    max = Math.max(v, max);
  }
  const step = Math.max(0.25, Math.ceil((max - min) * 4 / 5) / 4);
  const lo = Math.min(-1, Math.floor(min / step));
  const hi = Math.max(1, Math.ceil(max / step));
  return { lo: lo * step, hi: hi * step, ticks: Array.from({ length: hi - lo + 1 }, (_, i) => (lo + i) * step) };
});
const x = (m: number) => minuteX(axis.value, m);
const y = (v: number) => 13 + (height.value - 40) * (range.value.hi - v) / (range.value.hi - range.value.lo);
const rows = computed(() => props.curves.map((c, index) => {
  const [last, pct] = c.points.at(-1)!;
  const plot = {
    code: c.board.code, name: c.board.name,
    points: c.points.map(([minute, v]) => ({ minute, x: x(minute), y: y(v) })),
  };
  return {
    ...c, plot, color: boardColor(c.board.code), end: x(last), value: y(pct),
    label: 20 + (index + 0.5) * (height.value - 20) / props.curves.length,
    path: plot.points.map((p, i, all) =>
      (i && p.minute - all[i - 1].minute === 1 ? 'L' : 'M') + p.x.toFixed(1) + ' ' + p.y.toFixed(1)).join(''),
  };
}));
const painted = computed(() => {
  const priority = (c: Curve) => c.board.code === focus.value ? 2 : Number(c.related);
  return [...rows.value].sort((a, b) => priority(a) - priority(b));
});
const lines = computed(() => rows.value.map(r => r.plot));
function tagsFor(targets: typeof lines.value) {
  return placeBoardTags(lines.value, targets, left.value + 2, right.value - 2, height.value - 24);
}
const relatedTags = computed(() => tagsFor(rows.value.filter(r => r.related).map(r => r.plot)));
const tags = computed(() => {
  if (!focus.value) return relatedTags.value;
  const tag = relatedTags.value.find(t => t.code === focus.value);
  return tag ? [tag] : tagsFor(lines.value.filter(l => l.code === focus.value));
});
const pctText = (n?: number) => n === undefined ? '—' : (n >= 0 ? '+' : '') + n.toFixed(2) + '%';
const displayed = computed(() => rows.value.map(row => {
  const point = minute.value === undefined ? row.points.at(-1) : row.points.find(p => p[0] === minute.value);
  return { ...row, change: point?.[1], delta: point?.[2] };
}));
const leader = computed(() => Math.max(...displayed.value.map(r => r.change ?? -Infinity)));
const columns = computed(() => (split.value || stacked.value) && width.value >= 460 ? 2 : 1);
const groups = computed(() => {
  const n = Math.ceil(displayed.value.length / columns.value);
  return [displayed.value.slice(0, n), displayed.value.slice(n)].filter(g => g.length);
});
function clearPointer() {
  hover.value = '';
  pointer.value = undefined;
  link?.clear('board');
}
function hit(event: MouseEvent) {
  const tag = (event.target as Element).closest<SVGGElement>('[data-board]');
  if (tag) return tag.dataset.board!;
  const rect = (event.currentTarget as SVGSVGElement).getBoundingClientRect();
  return nearestBoard(painted.value.map(r => r.plot), event.clientX - rect.left, event.clientY - rect.top,
    props.mobile ? 13 : 7);
}
function toggleLock(code: string) {
  if (!code) return;
  locked.value = locked.value === code ? '' : code;
  hover.value = '';
}
function inspect(event: PointerEvent) {
  const px = event.clientX - root.value!.getBoundingClientRect().left;
  if (px < left.value || px > right.value) return clearPointer();
  if (!locked.value && event.pointerType !== 'touch') hover.value = hit(event);
  const m = Math.min(latest.value, minuteAt(axis.value, px));
  if (link) link.cursor.value = { source: 'board', minute: m };
  else pointer.value = m;
}
</script>

<template>
  <div ref="root" class="board-plot" tabindex="-1" @keydown.esc="locked = hover = ''" :class="{ split, stacked, touch: mobile, compact: stock }">
    <svg width="100%" :height="height" role="img" aria-label="板块当日涨跌幅分时对比"
      @pointerdown="inspect" @pointermove="inspect" @pointerleave="clearPointer" @pointercancel="clearPointer"
      @click="toggleLock(hit($event)); root?.focus({ preventScroll: true })">
      <g v-for="v in range.ticks" :key="v">
        <line :x1="left" :x2="right" :y1="y(v)" :y2="y(v)" :class="{ zero: !v }" />
        <text v-if="height > 120 || !v || v === range.lo || v === range.hi" :x="left >= 40 ? left - 4 : left + 3"
          :y="y(v) + 3" :text-anchor="left >= 40 ? 'end' : 'start'">{{ v }}%</text>
      </g>
      <g v-for="t in ticks" :key="t.value">
        <line :x1="left + t.coord" :x2="left + t.coord" y1="13" :y2="height - 27" stroke-dasharray="2 4" />
        <text v-if="minute === undefined || Math.abs(x(minute) - left - t.coord) > 57"
          :x="left + t.coord" :y="height - 6" text-anchor="middle">{{ t.text }}</text>
      </g>
      <g v-for="r in painted" :key="r.board.code" :stroke="r.color"
        :opacity="focus ? (focus === r.board.code ? 1 : 0.13) : stock && hasRelated && !r.related ? 0.34 : 1">
        <path :d="r.path" fill="none" stroke-linejoin="round" :stroke-width="focus === r.board.code ? 2.8 : r.related ? 2.2 : 1.35" />
        <path v-if="!split && !stacked" :d="`M${r.end} ${r.value} H${right + 4} L${right + 19} ${r.label}`" fill="none" stroke-width=".8" stroke-dasharray="3 4" opacity=".4" />
        <circle :cx="r.end" :cy="r.value" r="2.3" :fill="r.color" />
      </g>
      <g v-if="minute !== undefined">
        <template v-for="r in displayed" :key="r.board.code">
          <circle v-if="r.change !== undefined && r.change === leader" :cx="x(minute)" :cy="y(r.change)"
            r="3.5" :fill="r.color" stroke="var(--color-surface-1)" />
        </template>
        <line :x1="x(minute)" :x2="x(minute)" y1="8" :y2="height - 24" class="zero" />
        <rect :x="Math.max(0, Math.min(width - 42, x(minute) - 21))" :y="height - 21" width="42" height="20" rx="3" fill="var(--color-accent)" />
        <text :x="Math.max(21, Math.min(width - 21, x(minute)))" :y="height - 7" text-anchor="middle" style="fill: var(--color-surface-0)">{{ minuteLabel(minute) }}</text>
      </g>
      <g v-for="t in tags" :key="t.code" class="curve-tag" :data-board="t.code" :style="{ color: boardColor(t.code) }">
        <path :d="`M${t.anchor.x} ${t.anchor.y} L${t.x + t.width / 2} ${t.y + TAG_HEIGHT / 2}`" stroke="currentColor" />
        <circle :cx="t.anchor.x" :cy="t.anchor.y" r="3" fill="currentColor" stroke="var(--color-surface-1)" />
        <rect :x="t.x" :y="t.y" :width="t.width" :height="TAG_HEIGHT" rx="4" stroke="currentColor" />
        <text :x="t.x + t.width / 2" :y="t.y + TAG_HEIGHT / 2" dominant-baseline="central" text-anchor="middle"
          :textLength="t.width - 12" lengthAdjust="spacingAndGlyphs">{{ t.name }}</text>
      </g>
    </svg>
    <div ref="legend" class="legend" :style="{ '--rows': Math.ceil(rows.length / columns) }">
      <div v-for="(group, i) in groups" :key="i" class="group">
        <div class="head" title="成交额较上一交易日同一时刻的累计增减">
          <span>板块{{ minute === undefined ? '' : ' ' + minuteLabel(minute) }}</span><span>涨跌幅</span><span>较昨增减额</span>
        </div>
        <button v-for="r in group" :key="r.board.code" type="button" class="label"
          :style="{ color: r.color }"
          :class="{ related: r.related, active: focus === r.board.code, muted: focus && focus !== r.board.code }"
          :aria-pressed="locked === r.board.code"
          @pointerenter="$event.pointerType !== 'touch' && (hover = r.board.code)" @pointerleave="hover = ''"
          @focus="hover = r.board.code" @blur="hover = ''" @click="toggleLock(r.board.code)"
          :title="r.board.name + ' · ' + r.board.code + (r.stale ? '（上次行情）' : '') + (locked === r.board.code ? ' · 点击取消锁定' : ' · 点击锁定曲线')">
          <span><Pin v-if="locked === r.board.code" :size="12" />{{ locked === r.board.code ? '' : r.related ? '◆ ' : '━ ' }}{{ r.board.name }}</span>
          <b :class="{ leader: r.change === leader }">{{ pctText(r.change) }}</b>
          <b :class="r.delta ? (r.delta > 0 ? 'up' : 'down') : 'flat'">{{ formatCapitalDelta(r.delta, { compact: true, fallback: '—' }) }}</b>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.board-plot { position: relative; min-width: 0; display: flex; flex-direction: column; --line-light: 65%; }
.board-plot:focus-visible { outline: none; }
:global([data-theme="light"] .board-plot) { --line-light: 41%; }
svg { display: block; flex: none; touch-action: pan-y; cursor: crosshair; }
.curve-tag { cursor: pointer; }
.curve-tag rect { fill: var(--color-surface-1); }
.curve-tag text { font: 600 11px var(--font-sans); fill: var(--color-text-primary); }
line { stroke: var(--color-border-0); }
.zero { stroke: var(--color-text-tertiary); stroke-dasharray: 4 3; }
text { font: 10px var(--font-mono); fill: var(--color-text-secondary); }
.compact { height: 100%; }
.legend { position: absolute; right: 0; top: 0; bottom: 0; width: 222px; display: flex; gap: 12px; overflow-y: auto; }
.split .legend { left: 0; width: calc(50% - 12px); }
.stacked .legend { position: static; width: 100%; min-height: 0; }
.group { min-width: 0; flex: 1; display: grid; grid-template-rows: 20px repeat(var(--rows), minmax(18px, 1fr)); }
.touch .group { grid-template-rows: 20px repeat(var(--rows), 28px); }
.label, .head {
  display: grid; grid-template-columns: minmax(0, 1fr) 52px 64px; align-items: center; text-align: right;
  border: 1px solid transparent; background: none; border-radius: 4px; padding: 0 3px;
  width: 100%; font: 12px var(--font-sans); cursor: pointer; box-sizing: border-box;
}
.head { position: sticky; top: 0; background: var(--color-surface-1); color: var(--color-text-secondary); font-size: 11px; z-index: 1; }
.label span, .head span:first-child { text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.label b { font: 600 11px var(--font-mono); white-space: nowrap; }
.leader { text-decoration: underline 2px; text-underline-offset: 2px; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
.label.related, .label:hover, .label:focus-visible { border-color: currentColor; background: color-mix(in srgb, currentColor 9%, transparent); font-weight: 600; }
.label.active { border-color: currentColor; background: color-mix(in srgb, currentColor 18%, transparent); font-weight: 600; }
.label svg { display: inline-block; vertical-align: -2px; margin-right: 2px; cursor: pointer; }
.muted { opacity: .55; }
</style>
