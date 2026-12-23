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

/// Daily + Weekly trend and Time×Depth pullback staging for a stock/ETF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockStage {
    /// 回调到位（日周双多头 + 处于黄金回调区 / 贴近支撑均线 / 完成B浪二探）
    PullbackReady,
    /// 等回调（日周双多头，仍在拉升或回调幅度/时间不足）
    WaitPullback,
    /// 等B浪（1~4天急杀>=10% 或 回调>=16%，尚未完成A浪反弹与B浪二探）
    WaitBWave,
    /// 趋势破（不满足日K+周K双多头）
    #[default]
    TrendBroken,
}

impl StockStage {
    pub fn label(self) -> &'static str {
        match self {
            StockStage::PullbackReady => "回调到位",
            StockStage::WaitPullback => "等回调",
            StockStage::WaitBWave => "等B浪",
            StockStage::TrendBroken => "趋势破",
        }
    }
}

/// Strictly causal stage diagnosis shared across backtest profiles and live signals.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StageDiagnosis {
    #[serde(default)]
    pub stage: StockStage,
    #[serde(default)]
    pub daily_bullish: bool,
    #[serde(default)]
    pub weekly_bullish: bool,
    #[serde(default)]
    pub pullback_days: u16,
    #[serde(default)]
    pub pullback_depth_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_ma_period: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_ma_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_stop_price: Option<f64>,
    #[serde(default)]
    pub b_wave_ready: bool,
    #[serde(default)]
    pub stage_note: String,
}

/// Strictly causal Time×Depth deep-pullback / B-wave state tracker.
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

#[derive(Debug, Clone)]
pub struct OpenTradeState {
    pub entry_index: usize,
    pub entry_price: f64,
    pub stop_loss: f64,
    pub target_price: f64,
    pub breakout_level: Option<f64>,
    pub peak_high: f64,
    pub peak_close: f64,
    pub entry_atr: f64,
    pub armed_ma10: bool,
    pub ma10_warn: bool,
    pub partial_tp_done: bool,
    pub partial_tp_price: Option<f64>,
    pub partial_tp_ret_pct: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ExitDecision {
    pub price: f64,
    pub reason: ExitReason,
    pub note: String,
}

/// Single-bar stack-allocated snapshot of every scalar needed for unified strategy evaluation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EvalPoint {
    pub close: f64,
    pub ma10: Option<f64>,
    pub ma20: Option<f64>,
    pub ma60: Option<f64>,
    pub ma60_prev10: Option<f64>,
    pub weekly_ma5: Option<f64>,
    pub weekly_ma10: Option<f64>,
    pub weekly_ma10_prev: Option<f64>,
    pub pullback_days: u16,
    pub pullback_depth_pct: f64,
    pub n_low: Option<f64>,
    pub active_support_ma: Option<(u8, f64)>,
}

impl EvalPoint {
    pub(crate) fn from_series(bars: &[KLineData], ind: &IndicatorSeries, i: usize) -> Self {
        let b = &bars[i];
        Self {
            close: b.close,
            ma10: ind.ma10[i],
            ma20: ind.ma20[i],
            ma60: ind.ma60[i],
            ma60_prev10: ind.ma60[i.saturating_sub(10)],
            weekly_ma5: ind.weekly_ma5[i],
            weekly_ma10: ind.weekly_ma10[i],
            weekly_ma10_prev: ind.weekly_ma10_prev[i],
            pullback_days: ind.pullback_days[i],
            pullback_depth_pct: ind.pullback_depth_pct[i],
            n_low: ind.n_low[i],
            active_support_ma: ind.active_support_ma[i],
        }
    }

    #[inline]
    pub(crate) fn daily_bullish(&self) -> bool {
        let (Some(m20), Some(m60)) = (self.ma20, self.ma60) else {
            return false;
        };
        let slope_ok = self.ma60_prev10.map(|p| m60 >= p * 0.995).unwrap_or(true);
        m20 >= m60 * 0.99 && self.close >= m60 * 0.97 && slope_ok
    }

    #[inline]
    pub(crate) fn weekly_bullish(&self) -> bool {
        let (Some(w5), Some(w10), Some(w10p)) =
            (self.weekly_ma5, self.weekly_ma10, self.weekly_ma10_prev)
        else {
            return false;
        };
        w5 >= w10 * 0.995 && w10 >= w10p * 0.995 && self.close >= w10 * 0.95
    }

    #[inline]
    pub(crate) fn bias60_pct(&self) -> Option<f64> {
        let ma60 = self.ma60?;
        if ma60 > 0.0 && ma60.is_finite() && self.close.is_finite() {
            Some(((self.close - ma60) / ma60) * 100.0)
        } else {
            None
        }
    }

    #[inline]
    pub(crate) fn resolved_support_ma(&self) -> Option<(u8, f64)> {
        self.active_support_ma
            .or_else(|| self.ma20.map(|v| (20, v)))
            .or_else(|| self.ma10.map(|v| (10, v)))
    }

    #[inline]
    pub(crate) fn near_support_ma(&self) -> bool {
        let Some((_, sp)) = self.resolved_support_ma() else {
            return false;
        };
        sp > 0.0 && self.close >= sp * 0.97 && self.close <= sp * 1.03
    }

    pub(crate) fn structure_low(&self, deep: DeepPullbackState) -> Option<f64> {
        deep.structure_low(self.n_low)
    }

    fn in_pullback_zone(&self, deep: DeepPullbackState) -> bool {
        let days = if deep.active {
            deep.b_wave_ready && self.pullback_days <= 25
        } else {
            (4..=20).contains(&self.pullback_days)
        };
        days && self.pullback_depth_pct >= 4.0
            && self.near_support_ma()
            && self
                .structure_low(deep)
                .is_some_and(|low| low > 0.0 && low < self.close)
    }
}

/// Strictly causal stage diagnosis from `EvalPoint` + running `DeepPullbackState`.
pub(crate) fn diagnose_stage(pt: &EvalPoint, deep: DeepPullbackState) -> StageDiagnosis {
    let daily_bullish = pt.daily_bullish();
    let weekly_bullish = pt.weekly_bullish();
    let support = pt.resolved_support_ma();
    let support_ma_period = support.map(|(p, _)| p);
    let support_ma_price = support.map(|(_, v)| round4_local(v));
    let near_sup = pt.near_support_ma();

    let n_stop_price = pt.structure_low(deep).map(round4_local);

    let pb_days = pt.pullback_days;
    let dd = round2_local(pt.pullback_depth_pct);
    let bias60 = pt.bias60_pct();
    let overextended = bias60.is_some_and(|b| b > 30.0);
    let stale_pb = pb_days > 20;

    let stage = if !(daily_bullish && weekly_bullish) {
        StockStage::TrendBroken
    } else if overextended {
        StockStage::WaitPullback
    } else if pt.in_pullback_zone(deep) {
        StockStage::PullbackReady
    } else if deep.active {
        StockStage::WaitBWave
    } else {
        StockStage::WaitPullback
    };

    let stop_text = n_stop_price
        .map(|v| format!(" · 防线{:.2}", v))
        .unwrap_or_default();
    let ma_text = support_ma_period
        .map(|p| format!("近MA{}", p))
        .unwrap_or_default();

    let stage_note = match stage {
        StockStage::PullbackReady if deep.b_wave_ready => {
            format!(
                "日周双多头 · B浪二探回调{}天(-{:.1}%){}{}",
                pb_days, dd, ma_text, stop_text
            )
        }
        StockStage::PullbackReady => {
            format!(
                "日周双多头 · 回调{}天(-{:.1}%){}{}",
                pb_days, dd, ma_text, stop_text
            )
        }
        StockStage::WaitBWave => {
            let status = if !deep.a_rebound_done {
                "等A浪反弹"
            } else if !deep.retested {
                "反弹中，等二探"
            } else if !near_sup && support_ma_price.is_some_and(|price| pt.close > price) {
                "反弹后仍高于支撑区，等回踩"
            } else if !near_sup {
                "二探仍低于支撑区，等收复"
            } else if !deep.b_wave_ready {
                "二探观察，等低点守稳并收复MA5"
            } else {
                "等待新的回调结构"
            };
            format!("等B浪 · {} · 回调{}天(-{:.1}%)", status, pb_days, dd)
        }
        StockStage::WaitPullback if overextended => {
            format!(
                "日周双多头 · 距MA60偏高(+{:.1}%)防高位派发，等充分回调",
                bias60.unwrap_or(0.0)
            )
        }
        StockStage::WaitPullback if stale_pb => {
            format!(
                "日周双多头 · 回调超20天({}天-{:.1}%)转入横盘，等新波段启动",
                pb_days, dd
            )
        }
        StockStage::WaitPullback if pb_days >= 4 && dd >= 4.0 && !near_sup => {
            let status = if support_ma_price.is_some_and(|price| pt.close < price) {
                "跌破支撑区，等止跌"
            } else {
                "高于支撑区，等回踩"
            };
            format!("回调中 · {} · 回调{}天(-{:.1}%)", status, pb_days, dd)
        }
        StockStage::WaitPullback => {
            format!("日周双多头 · 回调{}天(-{:.1}%)，等待支撑企稳", pb_days, dd)
        }
        StockStage::TrendBroken => match (daily_bullish, weekly_bullish) {
            (false, false) => "日K与周K均未形成多头趋势".to_string(),
            (false, true) => "周K多头但日K走弱未满足MA20≥MA60".to_string(),
            (true, false) => "日K多头但周K未共振（周MA5/MA10未走强）".to_string(),
            (true, true) => "趋势未就绪".to_string(),
        },
    };

    StageDiagnosis {
        stage,
        daily_bullish,
        weekly_bullish,
        pullback_days: pb_days,
        pullback_depth_pct: dd,
        support_ma_period,
        support_ma_price,
        n_stop_price,
        b_wave_ready: deep.b_wave_ready,
        stage_note,
    }
}

#[inline]
fn round2_local(v: f64) -> f64 {
    if v.is_finite() {
        (v * 100.0).round() / 100.0
    } else {
        0.0
    }
}

#[inline]
fn round4_local(v: f64) -> f64 {
    if v.is_finite() {
        (v * 10000.0).round() / 10000.0
    } else {
        0.0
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
    fn stage_diagnosis_covers_all_four_stages() {
        let base_pt = EvalPoint {
            close: 95.0,
            ma10: Some(96.0),
            ma20: Some(95.0),
            ma60: Some(90.0),
            ma60_prev10: Some(88.5),
            weekly_ma5: Some(94.0),
            weekly_ma10: Some(91.0),
            weekly_ma10_prev: Some(90.0),
            pullback_days: 7,
            pullback_depth_pct: 8.5,
            n_low: Some(93.2),
            active_support_ma: Some((20, 95.0)),
        };

        let ready = diagnose_stage(&base_pt, DeepPullbackState::default());
        assert_eq!(ready.stage, StockStage::PullbackReady);
        assert!(ready.stage_note.contains("日周双多头"));

        let mut wait_pb_pt = base_pt;
        wait_pb_pt.pullback_days = 2;
        wait_pb_pt.pullback_depth_pct = 1.5;
        wait_pb_pt.close = 99.0;

        assert_eq!(
            diagnose_stage(&wait_pb_pt, DeepPullbackState::default()).stage,
            StockStage::WaitPullback
        );

        let mut wait_b = DeepPullbackState::default();
        wait_b.step(3, 12.0, 88.0, 90.0, 87.0, Some(93.0));
        assert_eq!(
            diagnose_stage(&base_pt, wait_b).stage,
            StockStage::WaitBWave
        );

        let mut broken_pt = base_pt;
        broken_pt.weekly_ma5 = Some(85.0);
        assert_eq!(
            diagnose_stage(&broken_pt, DeepPullbackState::default()).stage,
            StockStage::TrendBroken
        );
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
