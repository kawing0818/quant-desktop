use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::sma;
use super::universe::benchmark_index_for;

/// 大盘/基准指数环境状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketRegime {
    /// 多头环境：指数站上 MA20 且 MA20 走平/向上
    Bullish,
    /// 震荡环境：均线粘合或结构未明确走弱
    Neutral,
    /// 弱势/逆风环境：跌破 MA20 且均线向下，或盘中市场普跌冰点
    Bearish,
}

/// 根据基准指数历史日 K，一次性算出逐日大盘环境映射与最新一日状态（仅计算一遍 closes/MA20/MA60）。
///
/// 严格只读 `0..=i`，无未来函数。
pub fn compute_benchmark_regimes_with_latest(
    bench_bars: &[KLineData],
) -> (HashMap<String, MarketRegime>, MarketRegime) {
    if bench_bars.is_empty() {
        return (HashMap::new(), MarketRegime::Neutral);
    }
    let n = bench_bars.len();
    let closes: Vec<f64> = bench_bars.iter().map(|b| b.close).collect();
    let ma20 = sma(&closes, 20);
    let ma60 = sma(&closes, 60);

    let mut map = HashMap::with_capacity(n);
    let mut latest = MarketRegime::Neutral;
    for i in 0..n {
        let day = day_key(&bench_bars[i].date);
        let regime = classify_index_bar(i, &closes, &ma20, &ma60);
        if i + 1 == n {
            latest = regime;
        }
        map.insert(day.to_string(), regime);
    }
    (map, latest)
}

/// 根据基准指数历史日 K，逐日计算大盘环境状态映射（`YYYY-MM-DD` → `MarketRegime`）。
///
/// 严格只读 `0..=i`，无未来函数。
pub fn compute_benchmark_regimes(bench_bars: &[KLineData]) -> HashMap<String, MarketRegime> {
    compute_benchmark_regimes_with_latest(bench_bars).0
}

/// 计算基准指数最新一期的日线环境状态（可用于组合总览卡片）。
pub fn latest_benchmark_regime(bench_bars: &[KLineData]) -> MarketRegime {
    compute_benchmark_regimes_with_latest(bench_bars).1
}

pub fn compute_composite_market_regimes(
    sh_bars: &[KLineData],
    zz1000_bars: &[KLineData],
) -> (HashMap<String, MarketRegime>, MarketRegime) {
    if zz1000_bars.is_empty() {
        return compute_benchmark_regimes_with_latest(sh_bars);
    }
    fn trends(bars: &[KLineData]) -> HashMap<&str, (bool, bool, bool)> {
        let closes: Vec<_> = bars.iter().map(|b| b.close).collect();
        let ma = super::indicators::sma(&closes, 20);
        (24..bars.len())
            .map(|i| {
                let m = ma[i].unwrap();
                let old = ma[i - 5].unwrap();
                let below = closes[i] < m;
                (
                    day_key(&bars[i].date),
                    (!below && m > old, below && m < old, below),
                )
            })
            .collect()
    }
    let sh = trends(sh_bars);
    let zz = trends(zz1000_bars);
    let mut latest = MarketRegime::Neutral;
    let mut map = HashMap::new();
    for b in sh_bars {
        let d = day_key(&b.date);
        latest = match (zz.get(d), sh.get(d)) {
            (Some((true, _, _)), Some((_, false, _))) => MarketRegime::Bullish,
            (Some((_, true, _)), Some((_, _, true))) => MarketRegime::Bearish,
            _ => MarketRegime::Neutral,
        };
        map.insert(d.to_string(), latest);
    }
    (map, latest)
}

/// 跨端复用的基准指数大盘环境内存仓库（按指数代码保存逐日映射与最新状态）。
#[derive(Debug, Clone, Default)]
pub struct BenchmarkRegimeStore {
    sh: Vec<KLineData>,
    zz: Vec<KLineData>,
    by_date: HashMap<String, HashMap<String, MarketRegime>>,
    latest: HashMap<String, MarketRegime>,
}

impl BenchmarkRegimeStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 用基准指数日 K 一次性更新逐日与最新大盘状态。
    pub fn update(&mut self, index_code: &str, bars: &[KLineData]) {
        if bars.is_empty() {
            return;
        }
        let (series, latest) = compute_benchmark_regimes_with_latest(bars);
        self.by_date.insert(index_code.to_string(), series);
        self.latest.insert(index_code.to_string(), latest);
        match index_code {
            "sh000001" => self.sh = bars.to_vec(),
            "sh000852" => self.zz = bars.to_vec(),
            _ => return,
        }
        if !self.sh.is_empty() {
            let (map, last) = compute_composite_market_regimes(&self.sh, &self.zz);
            self.by_date.insert("composite".into(), map);
            self.latest.insert("composite".into(), last);
        }
    }
    pub fn composite_regimes(&self) -> Option<&HashMap<String, MarketRegime>> {
        self.by_date.get("composite")
    }
    pub fn latest_composite(&self) -> Option<MarketRegime> {
        self.latest.get("composite").copied()
    }

    /// 按个股代码查询其对应基准指数的逐日大盘状态映射。
    pub fn regimes_for(&self, stock_code: &str) -> Option<&HashMap<String, MarketRegime>> {
        self.by_date.get(benchmark_index_for(stock_code))
    }

    /// 按个股代码查询其对应基准指数的最新大盘状态。
    pub fn latest_for(&self, stock_code: &str) -> Option<MarketRegime> {
        self.latest.get(benchmark_index_for(stock_code)).copied()
    }

    /// 返回该基准指数是否已加载非空的逐日状态。
    pub fn has_index(&self, index_code: &str) -> bool {
        self.by_date
            .get(index_code)
            .map(|m| !m.is_empty())
            .unwrap_or(false)
    }

    /// 返回全部已加载基准指数的最新状态快照。
    pub fn all_latest(&self) -> HashMap<String, MarketRegime> {
        self.latest.clone()
    }
}

fn classify_index_bar(
    i: usize,
    closes: &[f64],
    ma20: &[Option<f64>],
    ma60: &[Option<f64>],
) -> MarketRegime {
    let Some(m20) = ma20[i] else {
        return MarketRegime::Neutral;
    };
    let close = closes[i];
    let slope_up = i
        .checked_sub(5)
        .and_then(|j| ma20[j])
        .map(|prev| m20 >= prev * 0.998)
        .unwrap_or(true);
    let slope_down = i
        .checked_sub(5)
        .and_then(|j| ma20[j])
        .map(|prev| m20 < prev * 0.996)
        .unwrap_or(false);

    if close >= m20 && slope_up {
        MarketRegime::Bullish
    } else if close < m20 * 0.992 && slope_down {
        MarketRegime::Bearish
    } else if let Some(m60) = ma60[i] {
        if close < m20 && close < m60 * 0.99 {
            MarketRegime::Bearish
        } else {
            MarketRegime::Neutral
        }
    } else {
        MarketRegime::Neutral
    }
}

/// 盘中市场情绪宽度修正结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntradayMarketAdjustment {
    pub regime: MarketRegime,
    /// 是否触发普跌冰点逆风压制（上涨家数占比 < 20%）
    pub headwind_downgrade: bool,
}

/// 结合盘中 `MarketSummary` 涨跌家数对日线大盘环境做实时修正。
pub fn adjust_regime_intraday(
    daily_regime: MarketRegime,
    up: u32,
    down: u32,
) -> IntradayMarketAdjustment {
    let total = up.saturating_add(down);
    if total < 500 {
        return IntradayMarketAdjustment {
            regime: daily_regime,
            headwind_downgrade: false,
        };
    }
    let ratio = up as f64 / total as f64;
    if ratio < 0.20 {
        IntradayMarketAdjustment {
            regime: MarketRegime::Bearish,
            headwind_downgrade: true,
        }
    } else {
        IntradayMarketAdjustment {
            regime: daily_regime,
            headwind_downgrade: false,
        }
    }
}

#[inline]
pub fn day_key(date: &str) -> &str {
    if date.len() >= 10 {
        &date[..10]
    } else {
        date
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bar(i: usize, close: f64) -> KLineData {
        KLineData {
            date: format!("2025-{:02}-{:02}", (i / 28) + 1, (i % 28) + 1),
            open: close,
            high: close * 1.01,
            low: close * 0.99,
            close,
            volume: 1_000_000,
            turnover: close * 1_000_000.0,
        }
    }

    #[test]
    fn composite_aligns_dates_and_updates_in_either_order() {
        use MarketRegime::*;
        let up: Vec<_> = (0..70).map(|i| mk_bar(i, 100.0 + i as f64)).collect();
        let down: Vec<_> = (0..70).map(|i| mk_bar(i, 200.0 - i as f64)).collect();
        let mut store = BenchmarkRegimeStore::new();
        store.update("sh000852", &up);
        for (sh, zz, expected) in [
            (&up, &up, Bullish),
            (&down, &up, Neutral),
            (&down, &down, Bearish),
            (&up, &down, Neutral),
        ] {
            store.update("sh000001", sh);
            store.update("sh000852", zz);
            assert_eq!(store.latest_composite(), Some(expected));
            assert_eq!(store.all_latest()["composite"], expected);
            assert_eq!(store.composite_regimes().unwrap()[&sh[23].date], Neutral);
        }
        assert_eq!(
            compute_composite_market_regimes(&up, &[]),
            compute_benchmark_regimes_with_latest(&up)
        );
        assert_eq!(adjust_regime_intraday(Bullish, 100, 400).regime, Bullish);
    }
    #[test]
    fn classifies_bullish_and_bearish_trends() {
        let up_bars: Vec<KLineData> = (0..70)
            .map(|i| mk_bar(i, 3000.0 + i as f64 * 8.0))
            .collect();
        assert_eq!(latest_benchmark_regime(&up_bars), MarketRegime::Bullish);

        let down_bars: Vec<KLineData> = (0..70)
            .map(|i| mk_bar(i, 3600.0 - i as f64 * 10.0))
            .collect();
        assert_eq!(latest_benchmark_regime(&down_bars), MarketRegime::Bearish);
    }

    #[test]
    fn intraday_ice_point_triggers_headwind_downgrade() {
        let adj = adjust_regime_intraday(MarketRegime::Bullish, 800, 4200);
        assert!(adj.headwind_downgrade);
        assert_eq!(adj.regime, MarketRegime::Bearish);

        let ok = adjust_regime_intraday(MarketRegime::Bullish, 2800, 2000);
        assert!(!ok.headwind_downgrade);
        assert_eq!(ok.regime, MarketRegime::Bullish);
    }

    #[test]
    fn benchmark_store_updates_once_and_maps_stock_to_index() {
        let up_bars: Vec<KLineData> = (0..70).map(|i| mk_bar(i, 3000.0 + i as f64 * 8.0)).collect();
        let (map, latest) = compute_benchmark_regimes_with_latest(&up_bars);
        assert_eq!(map.len(), up_bars.len());
        assert_eq!(latest, MarketRegime::Bullish);
        assert_eq!(latest, latest_benchmark_regime(&up_bars));

        let mut store = BenchmarkRegimeStore::new();
        assert!(!store.has_index("sh000001"));
        store.update("sh000001", &up_bars);
        assert!(store.has_index("sh000001"));
        assert_eq!(store.latest_for("sh600519"), Some(MarketRegime::Bullish));
        assert!(store.regimes_for("sh600519").is_some());
        assert_eq!(store.all_latest().get("sh000001").copied(), Some(MarketRegime::Bullish));
    }
}
