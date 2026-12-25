use super::indicators::IndicatorSeries;
use super::regime::MarketRegime;
use crate::domain::KLineData;
use serde::{Deserialize, Deserializer, Serialize};

use super::universe::{is_cn_etf, limit_rate_for};

/// Unified strategy engine identifier.
///
/// Legacy cached JSON values (`"ma_trend_swing"`, `"volume_breakout"`, `"oversold_rebound"`,
/// or unknown strings) deserialize gracefully into `StrategyId::TrendPullback` so existing
/// SQLite caches and cloud snapshots never fail to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyId {
    /// 沿用统一策略标识，具体买点由 RadarSetup 区分。
    #[default]
    TrendPullback,
}

impl<'de> Deserialize<'de> for StrategyId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let _raw = Option::<String>::deserialize(deserializer)?;
        Ok(StrategyId::TrendPullback)
    }
}

impl StrategyId {
    pub const ALL: [StrategyId; 1] = [StrategyId::TrendPullback];

    pub fn display_name(self) -> &'static str {
        "趋势分时回调"
    }

    pub fn short_tag(self) -> &'static str {
        "趋势"
    }
}

/// Legacy stage enum retained for wire compatibility with serialized profiles and signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockStage {
    PullbackReady,
    WaitPullback,
    WaitBWave,
    #[default]
    TrendBroken,
}

/// Strictly causal deep-pullback low tracker used by `position_days` to freeze entry structure lows.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DeepPullbackState {
    pub active: bool,
    pub a_trough: f64,
    pub a_rebound_done: bool,
    pub a_peak: f64,
    pub second_low: Option<f64>,
    pub retested: bool,
    pub b_wave_ready: bool,
    pub bars_since_trigger: u16,
}

impl DeepPullbackState {
    pub(crate) fn structure_low(&self, ordinary: Option<f64>) -> Option<f64> {
        if self.active {
            self.second_low.filter(|_| self.retested)
        } else {
            ordinary
        }
    }

    #[inline]
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[inline]
    pub fn step(
        &mut self,
        pb_days: u16,
        dd_pct: f64,
        close: f64,
        high: f64,
        low: f64,
        ma5: Option<f64>,
    ) {
        if !close.is_finite() || close <= 0.0 || !low.is_finite() || low <= 0.0 {
            return;
        }
        // New 25-day high resets deep-pullback tracking
        if pb_days == 0 {
            self.reset();
            return;
        }
        let trigger_deep = dd_pct >= 16.0 || (dd_pct >= 10.0 && pb_days <= 4);
        if !self.active {
            if trigger_deep {
                self.active = true;
                self.a_trough = low;
                self.a_rebound_done = false;
                self.a_peak = high.max(close);
                self.b_wave_ready = false;
                self.bars_since_trigger = 0;
            }
            return;
        }

        if low < self.a_trough {
            self.reset();
            self.active = true;
            self.a_trough = low;
            self.a_peak = high.max(close);
            return;
        }

        if !self.a_rebound_done {
            if ma5.is_some_and(|m5| close >= self.a_trough * 1.06 && close > m5) {
                self.a_rebound_done = true;
                self.a_peak = high.max(close);
            }
        } else {
            // A higher rebound peak invalidates an earlier retest. The high and
            // low of one daily candle have no known order, so start on the next bar.
            if high.max(close) > self.a_peak {
                self.a_peak = high.max(close);
                self.second_low = None;
                self.retested = false;
                self.b_wave_ready = false;
            } else {
                let held = self.second_low.is_some_and(|l| low >= l);
                self.second_low = Some(self.second_low.unwrap_or(low).min(low));
                self.b_wave_ready = self.retested && held && ma5.is_some_and(|m| close > m);
                self.retested |= close <= self.a_peak * 0.95;
            }
        }

        self.bars_since_trigger = self.bars_since_trigger.saturating_add(1);
        if self.bars_since_trigger > 35 {
            self.reset();
        }
    }
}

/// Factor score entry (kept for wire compatibility with legacy serialized payloads).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactorScore {
    pub label: String,
    pub score: u8,
    pub max_score: u8,
}

/// Strategy entry evaluation result.
#[derive(Debug, Clone)]
pub struct EntryEvaluation {
    pub triggered: bool,
    pub score: u8,
    pub stop_loss: f64,
    pub target_price: f64,
    pub reference_price: f64,
    pub reason: String,
    pub entry_rules: Vec<String>,
    pub factors: Vec<FactorScore>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    StopLoss,
    TakeProfit,
    TrailingStop,
    VolumeStall,
    TimeStop,
}

impl ExitReason {
    pub fn label(self) -> &'static str {
        match self {
            ExitReason::StopLoss => "触及止损",
            ExitReason::TrailingStop => "移动止盈",
            ExitReason::TakeProfit => "达标止盈",
            ExitReason::VolumeStall => "放量滞涨",
            ExitReason::TimeStop => "到期离场",
        }
    }
}

/// 判断第 `i` 根 K 线是否为涨停封死/一字涨停（无法正常买入）。
pub fn is_limit_up_blocked(code: &str, bars: &[KLineData], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let prev_close = bars[i - 1].close;
    let b = &bars[i];
    b.high <= b.low || b.close >= prev_close * (1.0 + limit_rate_for(code) - 0.006)
}

/// 判断第 `i` 根 K 线是否为一字跌停（无法正常卖出，回测需顺延）。
pub fn is_limit_down_locked(code: &str, bars: &[KLineData], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let prev_close = bars[i - 1].close;
    if prev_close <= 0.0 {
        return false;
    }
    let limit = limit_rate_for(code);
    let b = &bars[i];
    b.high == b.low && b.high <= prev_close * (1.0 - limit + 0.005)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AttentionTier {
    PositionAlert,
    BuyTriggered,
    BuyApproaching,
    #[default]
    Quiet,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadarSetup {
    BreakoutA2,
    PullbackMa20A1,
    DeepReboundB1,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RadarStatus {
    StopLossHit,
    NearStopLoss,
    IntradayFadeTrim,
    TrailingTakeProfit,
    HoldingSafe,
    BuyBreakout,
    BuyPullbackMa20,
    BuyDeepRebound,
    EarlyWatch,
    AfternoonCaution,
    NearMa20,
    NearBreakout,
    DeepWatch,
    #[default]
    WatchQuiet,
    Overheated,
    WeakExcluded,
    DefenseBlocked,
}

// Each week contributes only its last close known at the current bar.
pub(crate) fn weekly_up(bars: &[KLineData]) -> Vec<bool> {
    let mut weeks = Vec::new();
    let mut last = None;
    bars.iter()
        .enumerate()
        .map(|(i, b)| {
            let week = super::indicators::parse_iso_week(&b.date).unwrap_or((0, (i / 5) as u32));
            if last == Some(week) {
                weeks.pop();
            }
            weeks.push(b.close);
            last = Some(week);
            let n = weeks.len();
            n >= 24
                && weeks[n - 20..].iter().sum::<f64>() > weeks[n - 24..n - 4].iter().sum::<f64>()
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SetupFacts {
    pub ma5: f64,
    pub ma20: f64,
    pub ma60: f64,
    pub ma20_up: bool,
    pub ma60_up: bool,
    pub weekly_up: bool,
    pub ret60: f64,
    pub prev: f64,
    pub range10: f64,
    pub breakout: f64,
    pub vma20: f64,
    low2: f64,
    low3: f64,
    low4: f64,
    prev_high: f64,
    high20: f64,
    drawdown: f64,
    max_gain: f64,
    prev_vol: f64,
}

fn change_pct(value: f64, base: f64) -> f64 {
    (value - base) * 100.0 / base
}

impl SetupFacts {
    // prior excludes the trigger candle. trend ends on i for replay and D-1 for live quotes.
    pub fn new(prior: &[KLineData], trend: &[KLineData], weekly_up: bool) -> Option<Self> {
        let n = prior.len();
        let m = trend.len();
        if m < 70 || n < 31 {
            return None;
        }
        let ma = |p: usize, lag: usize| {
            trend[m - lag - p..m - lag]
                .iter()
                .map(|b| b.close)
                .sum::<f64>()
                / p as f64
        };
        let low = |p: usize| {
            prior[n - p..]
                .iter()
                .map(|b| b.low)
                .fold(f64::INFINITY, f64::min)
        };
        let high = |p: usize| prior[n - p..].iter().map(|b| b.high).fold(0.0, f64::max);
        let min_c = |p: usize| {
            prior[n - p..]
                .iter()
                .map(|b| b.close)
                .fold(f64::INFINITY, f64::min)
        };
        let max_c = |p: usize| prior[n - p..].iter().map(|b| b.close).fold(0.0, f64::max);
        let ma20 = ma(20, 0);
        let ma60 = ma(60, 0);
        Some(Self {
            ma5: ma(5, 0),
            ma20,
            ma60,
            ma20_up: ma20 > ma(20, 5),
            ma60_up: ma60 > ma(60, 10),
            weekly_up,
            ret60: change_pct(trend[m - 1].close, trend[m - 61].close),
            prev: prior[n - 1].close,
            range10: change_pct(max_c(10), min_c(10)),
            breakout: max_c(15),
            vma20: trend[m - 20..].iter().map(|b| b.volume as f64).sum::<f64>() / 20.0,
            prev_vol: prior[n - 3..].iter().map(|b| b.volume as f64).sum::<f64>() / 3.0,
            low2: low(2),
            low3: low(3),
            low4: low(4),
            prev_high: prior[n - 1].high,
            high20: high(20),
            drawdown: change_pct(min_c(3), high(15)),
            max_gain: prior[n - 31..]
                .windows(2)
                .map(|w| change_pct(w[1].close, w[0].close))
                .fold(0.0, f64::max),
        })
    }

    pub fn trigger(
        &self,
        b: &KLineData,
        etf: bool,
        vr: f64,
        thresholds: [f64; 3],
    ) -> Option<RadarSetup> {
        use RadarSetup::*;
        let (c, o, h, l) = (b.close, b.open, b.high, b.low);
        if !self.ma60_up || h <= l || c <= 0.0 || self.vma20 <= 0.0 {
            return None;
        }
        let body = (c - l) / (h - l);
        let pct = change_pct(c, self.prev);
        let strong = pct >= if etf { 1.2 } else { 2.5 };
        let active = self.max_gain >= if etf { 2.5 } else { 5.0 };
        if c > self.ma20
            && self.ma20_up
            && c > self.ma60
            && self.ret60 <= 50.0
            && self.range10 <= if etf { 10.0 } else { 16.0 }
            && (0.98..=1.10).contains(&(self.prev / self.ma20))
            && c > self.breakout * 1.002
            && self.prev <= self.breakout
            && vr >= thresholds[0]
            && strong
            && body >= 0.65
        {
            return Some(BreakoutA2);
        }
        if !active || c <= o {
            return None;
        }
        if c >= self.ma20
            && self.ma20_up
            && c > self.ma60
            && self.ret60 <= 35.0
            && (0.97..=1.03).contains(&(self.low3.min(l) / self.ma20))
            && (if etf { -10.0..=-1.5 } else { -18.0..=-3.0 }).contains(&self.drawdown)
            && self.prev_vol / self.vma20 <= 1.05
            && pct >= if etf { 0.6 } else { 1.2 }
            && body >= 0.55
            && c >= self.ma5 * 0.995
            && vr >= thresholds[1]
        {
            return Some(PullbackMa20A1);
        }
        let low = self.low4.min(l);
        if self.weekly_up
            && self.prev < self.ma20 * 0.985
            && c >= self.ma60 * 0.985
            && ((0.945..=1.055).contains(&(low / self.ma60))
                || (low >= self.ma60 * 0.98 && low < self.ma20 * 0.96))
            && (if etf { -18.0..=-5.0 } else { -32.0..=-10.0 })
                .contains(&(change_pct(low, self.high20)))
            && strong
            && body >= 0.60
            && c > self.prev_high * 0.995
            && vr >= thresholds[2]
        {
            return Some(DeepReboundB1);
        }
        None
    }
    fn describe_entry_rules(
        &self,
        b: &KLineData,
        setup: RadarSetup,
        etf: bool,
        vr: f64,
        regime: MarketRegime,
        stop: f64,
    ) -> (String, Vec<String>) {
        use RadarSetup::*;
        let px = |p: f64| {
            if etf {
                format!("{p:.3}")
            } else {
                format!("{p:.2}")
            }
        };
        let pct = change_pct(b.close, self.prev);
        let body = (b.close - b.low) * 100.0 / (b.high - b.low);
        let market = if regime == MarketRegime::Bullish {
            "顺风"
        } else {
            "震荡"
        };
        let risk = format!(
            "初始止损 {}（{:+.1}%）",
            px(stop),
            change_pct(stop, b.close)
        );
        let summary = format!("大盘{market} · 当日量比 {vr:.2}x · {risk}");
        match setup {
            BreakoutA2 => (
                format!("放量{vr:.2}x突破15日高点{}", px(self.breakout)),
                vec![
                    format!(
                        "MA60上行且站稳MA20/MA60（近60日涨{:+.1}% ≤ 50%）",
                        self.ret60
                    ),
                    format!(
                        "近10日平台振幅 {:.1}%（≤ {}%），昨收贴近MA20",
                        self.range10,
                        if etf { 10 } else { 16 }
                    ),
                    format!(
                        "收盘 {} 突破近15日收盘高点 {}",
                        px(b.close),
                        px(self.breakout)
                    ),
                    format!("当日涨{pct:+.2}%，阳线实体占比 {body:.0}%，量比 {vr:.2}x（≥ 1.4x）"),
                    format!("大盘{market} · {risk}"),
                ],
            ),
            PullbackMa20A1 => (
                format!("缩量回踩MA20({})后收阳企稳", px(self.ma20)),
                vec![
                    format!(
                        "MA60/MA20均上行，近30日最大单日涨{:.1}%，60日涨{:+.1}%",
                        self.max_gain, self.ret60
                    ),
                    format!(
                        "3日低点回踩MA20({})附近，阶段回撤 {:.1}%，前3日缩量 {:.2}x",
                        px(self.ma20),
                        self.drawdown,
                        self.prev_vol / self.vma20
                    ),
                    format!(
                        "收阳站回MA5({})与MA20之上，涨幅 {pct:+.2}%，实体占比 {body:.0}%",
                        px(self.ma5)
                    ),
                    summary,
                ],
            ),
            DeepReboundB1 => (
                format!("深调至MA60({})附近强阳反包昨高", px(self.ma60)),
                vec![
                    format!(
                        "周线多头且MA60上行，破MA20后深调 {:.1}% 至MA60({})附近",
                        change_pct(self.low4.min(b.low), self.high20),
                        px(self.ma60)
                    ),
                    format!(
                        "放量强阳反包昨高({})，当日涨{pct:+.2}%，实体占比 {body:.0}%",
                        px(self.prev_high)
                    ),
                    summary,
                ],
            ),
        }
    }
    pub fn stop(&self, b: &KLineData, setup: RadarSetup, etf: bool) -> f64 {
        use RadarSetup::*;
        let stop = match setup {
            BreakoutA2 => (b.open * 0.99).min(self.breakout * 0.97),
            PullbackMa20A1 => (self.low2.min(b.low) * 0.995).min(self.ma20 * 0.985),
            DeepReboundB1 => (self.low4.min(b.low) * 0.99).min(self.ma60 * 0.97),
        };
        if etf && setup == BreakoutA2 {
            stop.clamp(b.close * 0.95, b.close * 0.985)
        } else {
            stop.clamp(b.close * 0.92, b.close * 0.975)
        }
    }
    pub fn level(&self, setup: RadarSetup) -> (f64, &'static str) {
        match setup {
            RadarSetup::BreakoutA2 => (self.breakout, "突破线"),
            RadarSetup::PullbackMa20A1 => (self.ma20, "MA20支撑"),
            RadarSetup::DeepReboundB1 => (self.ma60, "MA60防线"),
        }
    }
}

pub(crate) fn daily_entry(
    code: &str,
    bars: &[KLineData],
    i: usize,
    regime: MarketRegime,
    etf: bool,
    weekly: bool,
    vr: Option<f64>,
) -> Option<(RadarSetup, EntryEvaluation)> {
    if i < 65
        || i >= bars.len()
        || regime == MarketRegime::Bearish
        || is_limit_up_blocked(code, bars, i)
    {
        return None;
    }
    let f = SetupFacts::new(&bars[..i], &bars[..=i], weekly)?;
    let b = &bars[i];
    let vr = vr.unwrap_or(b.volume as f64 / f.vma20);
    let setup = f.trigger(b, etf, vr, [1.4, 0.0, 0.])?;
    let stop_loss = f.stop(b, setup, etf);
    let (reason, entry_rules) = f.describe_entry_rules(b, setup, etf, vr, regime, stop_loss);
    Some((
        setup,
        EntryEvaluation {
            triggered: true,
            score: 0,
            stop_loss,
            target_price: b.close * 1.12,
            reference_price: f.level(setup).0,
            reason,
            entry_rules,
            factors: vec![],
        },
    ))
}
pub fn evaluate_entry(
    _strategy: StrategyId,
    code: &str,
    bars: &[KLineData],
    _ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    override_vol_ratio: Option<f64>,
) -> Option<EntryEvaluation> {
    let weekly = *weekly_up(bars.get(..=i)?).last()?;
    daily_entry(
        code,
        bars,
        i,
        regime,
        is_cn_etf(code, "CN"),
        weekly,
        override_vol_ratio,
    )
    .map(|(_, e)| e)
}

#[cfg(test)]
pub(crate) fn setup_bars(setup: RadarSetup) -> Vec<KLineData> {
    use RadarSetup::*;
    let mut bars = Vec::new();
    for i in 0..=180 {
        let close = match (setup, i) {
            (BreakoutA2, 180) => 101.0,
            (PullbackMa20A1, 168..=175) => 105.0,
            (PullbackMa20A1, 176..=179) => 101.0,
            (PullbackMa20A1, 180) => 103.0,
            (DeepReboundB1, 164..=175) => 111.0,
            (DeepReboundB1, 176..=179) => 98.0,
            (DeepReboundB1, 180) => 102.0,
            _ => 80.0 + i as f64 / 10.0,
        };
        let open = if i == 180 {
            bars.last().map(|b: &KLineData| b.close).unwrap()
        } else {
            close - 0.1
        };
        bars.push(KLineData {
            date: (chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()
                + chrono::Duration::days(i))
            .to_string(),
            open,
            high: close + 0.2,
            low: open - 0.3,
            close,
            volume: if i == 180 { 2500 } else { 1000 },
            turnover: 0.0,
        });
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_volume_and_gain_and_etf_stop() {
        let mut bars = setup_bars(RadarSetup::BreakoutA2);
        bars[179].close = 100.0;
        bars[180].close = 102.5;
        bars[180].high = 102.6;
        let ind = IndicatorSeries::compute(&bars);
        let eval = |code: &str, vr| {
            evaluate_entry(
                StrategyId::TrendPullback,
                code,
                &bars,
                &ind,
                180,
                MarketRegime::Neutral,
                Some(vr),
            )
        };
        assert!(eval("sh600519", 1.399).is_none());
        assert!(eval("sh600519", 1.4).is_some());
        assert_eq!(eval("sh510300", 1.4).unwrap().stop_loss, 102.5 * 0.95);
    }

    #[test]
    fn strategy_id_deserializes_legacy_variants_gracefully() {
        for raw in [
            "\"trend_pullback\"",
            "\"ma_trend_swing\"",
            "\"volume_breakout\"",
            "\"oversold_rebound\"",
            "\"unknown_future\"",
        ] {
            let parsed: StrategyId = serde_json::from_str(raw).expect("must deserialize");
            assert_eq!(parsed, StrategyId::TrendPullback);
        }
        assert_eq!(
            serde_json::to_string(&StrategyId::TrendPullback).unwrap(),
            "\"trend_pullback\""
        );
        assert_eq!(StrategyId::TrendPullback.display_name(), "趋势分时回调");
    }

    #[test]
    fn deep_pullback_state_requires_b_wave_after_sharp_drop() {
        let mut st = DeepPullbackState::default();
        // Sharp 12% drop within 3 bars -> WaitBWave
        st.step(3, 12.0, 88.0, 91.0, 87.0, Some(93.0));
        assert!(st.active);
        assert!(!st.b_wave_ready);

        // A-wave rebound >= 6% above trough (87 * 1.06 = 92.22) and > MA5
        st.step(6, 6.0, 94.0, 95.0, 90.0, Some(92.0));
        assert!(st.active);
        assert!(st.a_rebound_done);
        assert!(!st.b_wave_ready);

        // A retest alone is not a reversal. Confirm on a later MA5 reclaim.
        st.step(9, 10.0, 89.5, 91.5, 88.8, Some(91.0));
        assert!(st.retested && !st.b_wave_ready);
        st.step(10, 8.0, 92.0, 93.0, 89.0, Some(91.0));
        assert!(st.b_wave_ready);
        assert_eq!(st.structure_low(Some(85.0)), Some(88.8));
        st.step(11, 6.0, 94.0, 96.0, 92.0, Some(92.0));
        assert!(!st.retested && !st.b_wave_ready);
        assert_eq!(st.structure_low(Some(85.0)), None);

        // Breaking the first trough restarts the pattern, even with a strong close.
        st.step(12, 13.0, 88.0, 90.0, 86.0, Some(87.0));
        assert!(st.active && !st.a_rebound_done && !st.retested);
        assert_eq!(st.a_trough, 86.0);

        // New 25d high resets state
        st.step(0, 0.0, 102.0, 102.5, 99.0, Some(96.0));
        assert!(!st.active);
        assert!(!st.b_wave_ready);
    }

    #[test]
    fn b_wave_state_expires_after_35_bars() {
        let mut st = DeepPullbackState::default();
        st.step(3, 12.0, 88.0, 91.0, 87.0, Some(93.0));
        assert!(st.active);
        assert_eq!(st.bars_since_trigger, 0);

        for i in 1..=35 {
            st.step(3 + i, 10.0, 88.5, 89.0, 87.4, Some(90.0));
            assert!(st.active, "B-wave state should remain active at bar {}", i);
            assert_eq!(st.bars_since_trigger, i as u16);
        }
        st.step(40, 10.0, 88.5, 89.0, 87.4, Some(90.0));
        assert!(!st.active);
        assert!(!st.b_wave_ready);
        assert_eq!(st.bars_since_trigger, 0);
    }
}
