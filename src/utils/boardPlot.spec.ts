import { describe, expect, it } from 'vitest';
import { nearestBoard, placeBoardTags, TAG_HEIGHT } from './boardPlot';

describe('板块曲线拾取与标名', () => {
  const steep = {
    code: 'a', name: '机器人概念',
    points: [{ minute: 0, x: 0, y: 10 }, { minute: 1, x: 4, y: 60 }],
  };
  it('按实际线段命中，重叠时优先最上层，不跨缺失分钟连线', () => {
    const top = { ...steep, code: 'b' };
    expect(nearestBoard([steep, top], 2, 35, 5)).toBe('b');
    expect(nearestBoard([steep], 30, 35, 5)).toBe('');
    const gap = { ...steep, points: [steep.points[0], { ...steep.points[1], minute: 2 }] };
    expect(nearestBoard([gap], 2, 35, 5)).toBe('');
    expect(nearestBoard([gap], 4, 60, 5)).toBe('a');
  });

  it.each([[260, 77], [505, 157]])('宽度 %i 下四条密集曲线都能标名，且不重叠、不越界', (width, bottom) => {
    const lines = ['机器人概念', '半导体', '半导体芯片', 'VR/AR'].map((name, i) => ({
      name, code: String(i),
      points: Array.from({ length: 241 }, (_, minute) => ({
        minute, x: 20 + minute * width / 240, y: bottom / 2 + i,
      })),
    }));
    const tags = placeBoardTags(lines, lines, 20, 20 + width, bottom);
    expect(tags).toHaveLength(4);
    for (const [i, t] of tags.entries()) {
      expect(t.x).toBeGreaterThanOrEqual(20);
      expect(t.x + t.width).toBeLessThanOrEqual(20 + width);
      expect(t.y).toBeGreaterThanOrEqual(0);
      expect(t.y + TAG_HEIGHT).toBeLessThanOrEqual(bottom);
      expect(lines[i].points).toContain(t.anchor);
      for (const other of tags.slice(0, i)) {
        expect(t.x >= other.x + other.width || other.x >= t.x + t.width ||
          Math.abs(other.y - t.y) >= TAG_HEIGHT).toBe(true);
      }
    }
  });
});
