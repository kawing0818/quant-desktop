use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::sma;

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

impl MarketRegime {
    pub fn label(self) -> &'static str {
        match self {
            MarketRegime::Bullish => "多头",
            MarketRegime::Neutral => "震荡",
            MarketRegime::Bearish => "弱势",
        }
    }
}

/// 根据基准指数历史日 K，逐日计算大盘环境状态映射（`YYYY-MM-DD` → `MarketRegime`）。
///
/// 严格只读 `0..=i`，无未来函数。
pub fn compute_benchmark_regimes(bench_bars: &[KLineData]) -> HashMap<String, MarketRegime> {
    let n = bench_bars.len();
    let closes: Vec<f64> = bench_bars.iter().map(|b| b.close).collect();
    let ma20 = sma(&closes, 20);
    let ma60 = sma(&closes, 60);

    let mut map = HashMap::with_capacity(n);
    for i in 0..n {
        let day = day_key(&bench_bars[i].date);
        let regime = classify_index_bar(i, &closes, &ma20, &ma60);
        map.insert(day.to_string(), regime);
    }
    map
}

/// 计算基准指数最新一期的日线环境状态（可用于组合总览卡片）。
pub fn latest_benchmark_regime(bench_bars: &[KLineData]) -> MarketRegime {
    if bench_bars.is_empty() {
        return MarketRegime::Neutral;
    }
    let closes: Vec<f64> = bench_bars.iter().map(|b| b.close).collect();
    let ma20 = sma(&closes, 20);
    let ma60 = sma(&closes, 60);
    classify_index_bar(bench_bars.len() - 1, &closes, &ma20, &ma60)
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
    /// 是否触发普跌冰点逆风压制（上涨家数占比 < 25%）
    pub headwind_downgrade: bool,
    pub breadth_ratio: Option<f64>,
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
            breadth_ratio: None,
        };
    }
    let ratio = up as f64 / total as f64;
    if ratio < 0.25 {
        IntradayMarketAdjustment {
            regime: MarketRegime::Bearish,
            headwind_downgrade: true,
            breadth_ratio: Some(ratio),
        }
    } else {
        IntradayMarketAdjustment {
            regime: daily_regime,
            headwind_downgrade: false,
            breadth_ratio: Some(ratio),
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
    fn classifies_bullish_and_bearish_trends() {
        let up_bars: Vec<KLineData> = (0..70).map(|i| mk_bar(i, 3000.0 + i as f64 * 8.0)).collect();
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
}
