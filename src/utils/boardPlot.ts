export interface PlotPoint {
  x: number;
  y: number;
  minute: number;
}

interface PlotLine {
  code: string;
  name: string;
  points: PlotPoint[];
}

// 按到实际线段的像素距离命中，不能只比较同一分钟的纵坐标（急涨急跌时偏差很大）。
export function nearestBoard(lines: PlotLine[], x: number, y: number, radius: number) {
  let best = radius ** 2;
  let code = '';
  for (const line of lines) {
    for (let i = 0; i < line.points.length; i++) {
      const b = line.points[i];
      if (b.x < x - radius) continue;
      const a = line.points[i - 1];
      const start = a && b.minute === a.minute + 1 ? a : b;
      if (start.x > x + radius) break;
      const dx = b.x - start.x, dy = b.y - start.y;
      const px = x - start.x, py = y - start.y;
      const t = Math.max(0, Math.min(1, (px * dx + py * dy) / (dx * dx + dy * dy || 1)));
      const distance = (px - t * dx) ** 2 + (py - t * dy) ** 2;
      if (distance <= best) {
        best = distance;
        code = line.code;
      }
    }
  }
  return code;
}

export const TAG_HEIGHT = 18;
interface Tag {
  code: string;
  name: string;
  x: number;
  y: number;
  width: number;
  anchor: PlotPoint;
}

// 在曲线附近找空白，保留绘图区宽度，不挤占下方分时图的时间坐标。
export function placeBoardTags(lines: PlotLine[], targets: PlotLine[], left: number, right: number, bottom: number) {
  const tags: Tag[] = [];
  const samples = lines.flatMap(line => line.points.filter((_, i) => i % 4 === 0));
  for (const { code, name, points } of targets) {
    const width = Math.min(right - left, 14 + Array.from(name).length * 11);
    if (width < 24) continue;
    let best: Tag | undefined;
    let score = Infinity;
    let lastX = -Infinity;
    for (const anchor of points) {
      if (anchor.x - lastX < 16 && anchor !== points.at(-1)) continue;
      lastX = anchor.x;
      for (const gap of [7, 22, 37]) for (const side of [-1, 1]) {
        const y = anchor.y + (side < 0 ? -gap - TAG_HEIGHT : gap);
        if (y < 2 || y + TAG_HEIGHT > bottom) continue;
        for (const shift of [0, -width - 5, width + 5]) {
          const x = Math.max(left, Math.min(right - width, anchor.x - width / 2 + shift));
          const dx = x + width / 2 - anchor.x;
          let cost = gap + Math.abs(dx) * 0.65;
          if (cost >= score || tags.some(t =>
            (x < t.x + t.width + 4 && x + width + 4 > t.x && Math.abs(y - t.y) < TAG_HEIGHT + 3)
            || (t.anchor.x >= x - 3 && t.anchor.x <= x + width + 3 && t.anchor.y >= y - 3 && t.anchor.y <= y + TAG_HEIGHT + 3)
            || (anchor.x >= t.x - 3 && anchor.x <= t.x + t.width + 3 && anchor.y >= t.y - 3 && anchor.y <= t.y + TAG_HEIGHT + 3)
          )) continue;
          for (const p of samples) {
            if (p.x >= x && p.x <= x + width && p.y >= y - 2 && p.y <= y + TAG_HEIGHT + 2) cost += 3;
            if (cost >= score) break;
          }
          if (cost < score) {
            score = cost;
            best = { code, name, x, y, width, anchor };
          }
        }
      }
    }
    if (best) tags.push(best);
  }
  return tags;
}
