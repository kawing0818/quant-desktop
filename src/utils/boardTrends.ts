export interface Board { code: string; name: string; industry: boolean }
export interface Curve {
  board: Board;
  points: [number, number, (number | null)?][];
  related: boolean;
  stale: boolean;
}
export interface Snapshot {
  day: number;
  curves: Curve[];
  catalog: Board[];
  pins: Board[];
  missing: number;
  partial: boolean;
  active: boolean;
}

export function stockForBoards(target: { kind: string; market: string; code: string } | null) {
  return target?.kind === 'stock' && target.market.toUpperCase() === 'CN'
    && /^(sh6[08]|sz[03]0|bj(?:43|83|87|88|92))\d{4}$/.test(target.code) ? target.code : '';
}

export function boardColor(code: string) {
  let hash = 0;
  for (const letter of code) hash = Math.imul(31, hash) + letter.charCodeAt(0);
  return `hsl(${Math.round(hash * 137.508) % 360} 68% var(--line-light))`;
}

export function minuteLabel(minute: number) {
  const total = minute + (minute <= 120 ? 570 : 660);
  return [Math.floor(total / 60), total % 60].map(n => String(n).padStart(2, '0')).join(':');
}

export function rankedCurves(curves: Curve[], only: boolean) {
  return curves.filter(c => c.points.length && (!only || c.related))
    .sort((a, b) => b.points.at(-1)![1] - a.points.at(-1)![1]);
}
