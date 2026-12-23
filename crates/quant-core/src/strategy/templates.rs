use serde::{Deserialize, Deserializer, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::MarketRegime;
use super::strength::StrengthPoint;
use super::universe::{is_cn_etf, limit_rate_for};

/// Unified strategy engine identifier.
///
/// Legacy cached JSON values (`"ma_trend_swing"`, `"volume_breakout"`, `"oversold_rebound"`,
/// or unknown strings) deserialize gracefully into `StrategyId::TrendPullback` so existing
/// SQLite caches and cloud snapshots never fail to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyId {
    /// 趋势分时回调（日周双多头 + 时间×幅度回调分期 + 1分钟分时微观雷达 + N字止损 + MA5/MA10 1h破位退出 + 反T）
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

/// ATR-adaptive first partial take-profit price, clamped to stock/ETF bands.
pub(crate) fn compute_partial_tp1_price(entry_price: f64, atr: f64, is_etf: bool) -> f64 {
    let (min_mult, max_mult) = if is_etf { (1.035, 1.08) } else { (1.05, 1.12) };
    (entry_price + 2.2 * atr).clamp(entry_price * min_mult, entry_price * max_mult)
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
            ExitReason::StopLoss => "破N止损",
            ExitReason::TrailingStop => "破MA10退出",
            ExitReason::TakeProfit => "达标止盈",
            ExitReason::VolumeStall => "放量滞涨",
            ExitReason::TimeStop => "未启动退出",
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
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: u64,
    pub prev_close: Option<f64>,
    pub ma5: Option<f64>,
    pub ma10: Option<f64>,
    pub ma20: Option<f64>,
    pub ma60: Option<f64>,
    pub prev_ma5: Option<f64>,
    pub prev_ma10: Option<f64>,
    pub ma60_prev10: Option<f64>,
    pub weekly_ma5: Option<f64>,
    pub weekly_ma10: Option<f64>,
    pub weekly_ma10_prev: Option<f64>,
    pub atr14: Option<f64>,
    pub atr_pct: Option<f64>,
    pub vol_ma5_prev: Option<f64>,
    pub pullback_days: u16,
    pub pullback_depth_pct: f64,
    pub n_low: Option<f64>,
    pub active_support_ma: Option<(u8, f64)>,
    pub strength: StrengthPoint,
    pub is_etf: bool,
    pub above_vwap: Option<bool>,
}

impl EvalPoint {
    pub(crate) fn from_series(
        bars: &[KLineData],
        ind: &IndicatorSeries,
        i: usize,
        strength: StrengthPoint,
        is_etf: bool,
        above_vwap: Option<bool>,
    ) -> Self {
        let b = &bars[i];
        let prev_idx = i.checked_sub(1);
        let prev_close = prev_idx.map(|p| bars[p].close);
        let prev_ma5 = prev_idx.and_then(|p| ind.ma5[p]);
        let prev_ma10 = prev_idx.and_then(|p| ind.ma10[p]);
        Self {
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
            prev_close,
            ma5: ind.ma5[i],
            ma10: ind.ma10[i],
            ma20: ind.ma20[i],
            ma60: ind.ma60[i],
            prev_ma5,
            prev_ma10,
            ma60_prev10: ind.ma60[i.saturating_sub(10)],
            weekly_ma5: ind.weekly_ma5[i],
            weekly_ma10: ind.weekly_ma10[i],
            weekly_ma10_prev: ind.weekly_ma10_prev[i],
            atr14: ind.atr14[i],
            atr_pct: ind.atr_pct[i],
            vol_ma5_prev: ind.vol_ma5_prev[i],
            pullback_days: ind.pullback_days[i],
            pullback_depth_pct: ind.pullback_depth_pct[i],
            n_low: ind.n_low[i],
            active_support_ma: ind.active_support_ma[i],
            strength,
            is_etf,
            above_vwap,
        }
    }

    #[inline]
    pub(crate) fn vol_ratio5(&self) -> Option<f64> {
        let b = self.vol_ma5_prev?;
        (b > 0.0).then_some(self.volume as f64 / b)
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
    pub(crate) fn day_ret_pct(&self) -> Option<f64> {
        let prev = self.prev_close?;
        if prev > 0.0 && prev.is_finite() && self.close.is_finite() {
            Some(((self.close - prev) / prev) * 100.0)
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

    pub(crate) fn partial_target(&self) -> f64 {
        let floor = if self.is_etf { 0.005 } else { 0.010 };
        let atr = self.atr14.unwrap_or(self.close * 0.025).max(self.close * floor);
        compute_partial_tp1_price(self.close, atr, self.is_etf)
    }

    pub(crate) fn reclaimed_ma5(&self) -> bool {
        self.prev_close.zip(self.prev_ma5).is_some_and(|(c, m)| c < m)
            && self.ma5.is_some_and(|m| self.close > m)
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
            && self.structure_low(deep).is_some_and(|low| low > 0.0 && low < self.close)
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
        .map(|v| format!(" · N字止损{:.2}", v))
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
    is_limit_up_values(code, prev_close, b.close, b.high)
}

#[inline]
pub(crate) fn is_limit_up_values(code: &str, prev_close: f64, close: f64, high: f64) -> bool {
    if prev_close <= 0.0 {
        return false;
    }
    let limit = limit_rate_for(code);
    let pct = (close - prev_close) / prev_close;
    pct >= limit - 0.004 && (close - high).abs() <= prev_close * 0.001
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
    let pct = (b.close - prev_close) / prev_close;
    pct <= -(limit - 0.004) && (b.high - b.low).abs() <= prev_close * 0.001
}

/// Unified daily entry evaluation for backtest (`趋势分时回调`).
///
/// Requires:
/// - `bar_index >= 60`
/// - Daily + Weekly dual-uptrend
/// - Pullback >= 4% within 3% of active support
/// - Not in unconfirmed deep-pullback/knife (`WaitBWave`)
/// - Not overextended vs MA60 (`bias60 > 30%`) and not chasing (`day_ret > 5%`)
/// - Bullish candle (`close > open`)
/// - Not limit-up locked & not daily rally-vol trap (`vr5 >= 1.35 && upper_wick >= 0.42 && bar_pos < 0.48`)
/// - A fresh MA5 reclaim. Intraday VWAP cannot be inferred from daily OHLC.
pub(crate) fn evaluate_entry_point(
    _strategy: StrategyId,
    code: &str,
    pt: &EvalPoint,
    bar_index: usize,
    _regime: MarketRegime,
    deep: DeepPullbackState,
    override_vol_ratio: Option<f64>,
) -> Option<EntryEvaluation> {
    if bar_index < 60 || !pt.close.is_finite() || pt.close <= 0.0 {
        return None;
    }
    if let Some(prev_close) = pt.prev_close {
        if is_limit_up_values(code, prev_close, pt.close, pt.high) {
            return None;
        }
    }
    if !pt.daily_bullish() || !pt.weekly_bullish() {
        return None;
    }
    if pt.bias60_pct().is_some_and(|b| b > 30.0) {
        return None;
    }
    if !pt.in_pullback_zone(deep)
        || !pt.reclaimed_ma5()
        || pt.close <= pt.open
        || pt.day_ret_pct().is_some_and(|r| r > 5.0)
    {
        return None;
    }
    let dd = pt.pullback_depth_pct;
    let vr5 = override_vol_ratio.or_else(|| pt.vol_ratio5()).unwrap_or(1.0);
    let range = (pt.high - pt.low).max(1e-6);
    let upper_wick = ((pt.high - pt.open.max(pt.close)) / range).clamp(0.0, 1.0);
    let bar_pos = ((pt.close - pt.low) / range).clamp(0.0, 1.0);

    // Skip rally-vol distribution trap
    if vr5 >= 1.35 && upper_wick >= 0.42 && bar_pos < 0.48 {
        return None;
    }

    if vr5 > 2.2 {
        return None;
    }

    let stop_loss = pt.structure_low(deep)?;
    let target_price = pt.partial_target();
    let (sup_p, ref_price) = pt
        .resolved_support_ma()
        .unwrap_or((20, pt.ma20.unwrap_or(pt.close)));

    let setup = if deep.b_wave_ready { "B浪二探企稳" } else { "日周双多头" };
    let reason = format!(
        "{}回调{}天(-{:.1}%)，近MA{}收复MA5，N字止损 {:.2}（日线模拟）",
        setup, pt.pullback_days, dd, sup_p, stop_loss
    );
    let score = if deep.b_wave_ready { 90 } else { 84 };

    Some(EntryEvaluation {
        triggered: true,
        score,
        stop_loss,
        target_price,
        reference_price: ref_price,
        reason,
        factors: Vec::new(),
    })
}

/// Public helper for evaluating entry on a daily bar series.
pub fn evaluate_entry(
    strategy: StrategyId,
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    override_vol_ratio: Option<f64>,
) -> Option<EntryEvaluation> {
    if i < 60 || i >= bars.len() || i >= ind.ma5.len() {
        return None;
    }
    let pt = EvalPoint::from_series(
        bars,
        ind,
        i,
        StrengthPoint::default(),
        is_cn_etf(code, "CN"),
        None,
    );
    evaluate_entry_point(
        strategy,
        code,
        &pt,
        i,
        regime,
        super::backtest::replay_deep_pullback_state(&bars[..=i], ind),
        override_vol_ratio,
    )
}

pub(crate) fn arm_ma10(held: usize, cost: f64, peak_close: f64, close: f64, ma10: Option<f64>) -> bool {
    held > 0 && ma10.is_some_and(|m| close >= m * 1.005) && (peak_close >= cost * 1.02 || held >= 3)
}

pub(crate) fn weak_entry_exit(
    held: usize,
    cost: f64,
    peak_close: f64,
    close: f64,
    ma10: Option<f64>,
) -> bool {
    held >= 5 && peak_close < cost * 1.02 && close < cost && ma10.is_some_and(|m| close < m)
}

/// Unified daily exit evaluation for backtest (strict T+1, N-structure stop + MA10 2-day break).
pub(crate) fn evaluate_exit_point(
    _strategy: StrategyId,
    pt: &EvalPoint,
    holding_days: usize,
    trade: &OpenTradeState,
    _override_vol_ratio: Option<f64>,
) -> Option<ExitDecision> {
    if holding_days == 0 {
        return None;
    }
    let gain_pct = ((pt.close - trade.entry_price) / trade.entry_price) * 100.0;

    // Keep the entry structure fixed. A gap can fill below it. The separate
    // post-TP cost guard is a close rule and must not retroactively use today's low.
    if pt.low <= trade.stop_loss {
        let price = if pt.open > 0.0 { pt.open.min(trade.stop_loss) } else { trade.stop_loss };
        return Some(ExitDecision {
            price,
            reason: ExitReason::StopLoss,
            note: format!("触及N字低点 {:.2}，模拟成交 {:.2}", trade.stop_loss, price),
        });
    }
    if trade.partial_tp_done && pt.close < trade.entry_price * 0.985 {
        return Some(ExitDecision {
            price: pt.close,
            reason: ExitReason::StopLoss,
            note: "收盘跌破余仓保护位".to_string(),
        });
    }
    if weak_entry_exit(holding_days, trade.entry_price, trade.peak_close, pt.close, pt.ma10) {
        return Some(ExitDecision {
            price: pt.close,
            reason: ExitReason::TimeStop,
            note: format!("持仓{}日，收盘浮盈未达2%，收于成本和MA10下方（{:+.1}%）", holding_days, gain_pct),
        });
    }

    // 2. Armed MA10 exit: yesterday closed < MA10 AND today fails to reclaim MA10
    if trade.armed_ma10 && trade.ma10_warn {
        if let Some(m10) = pt.ma10 {
            if pt.close < m10 {
                return Some(ExitDecision {
                    price: pt.close,
                    reason: ExitReason::TrailingStop,
                    note: format!("破MA10({:.2})次日未能站回，退出（{:+.1}%）", m10, gain_pct),
                });
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
            open: 95.0,
            high: 96.0,
            low: 94.0,
            close: 95.0,
            volume: 80_000,
            prev_close: Some(94.5),
            ma5: Some(94.2),
            ma10: Some(96.0),
            ma20: Some(95.0),
            ma60: Some(90.0),
            prev_ma5: Some(94.8),
            prev_ma10: Some(96.2),
            ma60_prev10: Some(88.5),
            weekly_ma5: Some(94.0),
            weekly_ma10: Some(91.0),
            weekly_ma10_prev: Some(90.0),
            atr14: Some(2.0),
            atr_pct: Some(2.1),
            vol_ma5_prev: Some(100_000.0),
            pullback_days: 7,
            pullback_depth_pct: 8.5,
            n_low: Some(93.2),
            active_support_ma: Some((20, 95.0)),
            strength: StrengthPoint::default(),
            is_etf: false,
            above_vwap: None,
        };

        let ready = diagnose_stage(&base_pt, DeepPullbackState::default());
        assert_eq!(ready.stage, StockStage::PullbackReady);
        assert!(ready.stage_note.contains("日周双多头"));

        let mut wait_pb_pt = base_pt;
        wait_pb_pt.pullback_days = 2;
        wait_pb_pt.pullback_depth_pct = 1.5;
        wait_pb_pt.close = 99.0;
        wait_pb_pt.low = 98.5;
        assert_eq!(
            diagnose_stage(&wait_pb_pt, DeepPullbackState::default()).stage,
            StockStage::WaitPullback
        );

        let mut wait_b = DeepPullbackState::default();
        wait_b.step(3, 12.0, 88.0, 90.0, 87.0, Some(93.0));
        assert_eq!(diagnose_stage(&base_pt, wait_b).stage, StockStage::WaitBWave);

        let mut broken_pt = base_pt;
        broken_pt.weekly_ma5 = Some(85.0);
        assert_eq!(
            diagnose_stage(&broken_pt, DeepPullbackState::default()).stage,
            StockStage::TrendBroken
        );
    }

    fn ready_entry_pt() -> EvalPoint {
        EvalPoint {
            open: 94.2,
            high: 96.0,
            low: 93.8,
            close: 95.4,
            volume: 80_000,
            prev_close: Some(94.0),
            ma5: Some(94.8),
            ma10: Some(96.0),
            ma20: Some(95.0),
            ma60: Some(90.0),
            prev_ma5: Some(95.1),
            prev_ma10: Some(96.2),
            ma60_prev10: Some(88.5),
            weekly_ma5: Some(94.0),
            weekly_ma10: Some(91.0),
            weekly_ma10_prev: Some(90.0),
            atr14: Some(2.0),
            atr_pct: Some(2.1),
            vol_ma5_prev: Some(100_000.0),
            pullback_days: 7,
            pullback_depth_pct: 8.5,
            n_low: Some(93.2),
            active_support_ma: Some((20, 95.0)),
            strength: StrengthPoint::default(),
            is_etf: false,
            above_vwap: None,
        }
    }

    #[test]
    fn buy_requires_nearby_support_and_a_new_cross_even_when_volume_shrinks() {
        let accepts = |pt: EvalPoint| {
            evaluate_entry_point(
                StrategyId::TrendPullback,
                "sh600519",
                &pt,
                80,
                MarketRegime::Neutral,
                DeepPullbackState::default(),
                Some(0.6),
            )
            .is_some()
        };
        let mut pt = ready_entry_pt();
        assert!(accepts(pt));
        for price in [80.0, 110.0] {
            pt.active_support_ma = Some((20, price));
            assert!(!accepts(pt));
        }
        let mut above = ready_entry_pt();
        above.prev_ma5 = Some(93.0);
        assert!(!accepts(above));
    }

    #[test]
    fn weak_entry_requires_five_sessions_no_launch_and_both_breaks() {
        assert!(!weak_entry_exit(4, 100.0, 101.0, 99.0, Some(100.0)));
        assert!(weak_entry_exit(5, 100.0, 101.0, 99.0, Some(100.0)));
        assert!(!weak_entry_exit(5, 100.0, 102.0, 99.0, Some(100.0)));
        assert!(!weak_entry_exit(5, 100.0, 101.0, 99.0, Some(98.0)));
        assert!(!weak_entry_exit(5, 100.0, 101.0, 100.0, Some(101.0)));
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

    #[test]
    fn evaluate_entry_rejects_red_candle_blowoff_and_chase() {
        let ready = ready_entry_pt();
        assert!(evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &ready,
            80,
            MarketRegime::Neutral,
            DeepPullbackState::default(),
            Some(0.80),
        )
        .is_some());

        let mut red = ready;
        red.open = 96.0;
        red.close = 95.0;
        assert!(evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &red,
            80,
            MarketRegime::Neutral,
            DeepPullbackState::default(),
            Some(0.80),
        )
        .is_none());

        let mut blowoff = ready;
        blowoff.ma60 = Some(70.0);
        blowoff.ma20 = Some(72.0);
        blowoff.ma60_prev10 = Some(68.0);
        assert!(blowoff.bias60_pct().is_some_and(|b| b > 30.0));
        assert!(evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &blowoff,
            80,
            MarketRegime::Neutral,
            DeepPullbackState::default(),
            Some(0.80),
        )
        .is_none());

        let mut chase = ready;
        chase.prev_close = Some(90.0);
        assert!(chase.day_ret_pct().is_some_and(|r| r > 5.0));
        assert!(evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &chase,
            80,
            MarketRegime::Neutral,
            DeepPullbackState::default(),
            Some(0.80),
        )
        .is_none());
    }

    #[test]
    fn partial_tp1_clamps_stock_vs_etf_bands() {
        let stock_low = compute_partial_tp1_price(100.0, 0.5, false);
        assert!((stock_low - 105.0).abs() < 1e-9, "stock floor +5%, got {}", stock_low);
        let stock_mid = compute_partial_tp1_price(100.0, 3.0, false);
        assert!((stock_mid - 106.6).abs() < 1e-9, "stock 2.2*ATR, got {}", stock_mid);
        let stock_high = compute_partial_tp1_price(100.0, 8.0, false);
        assert!((stock_high - 112.0).abs() < 1e-9, "stock cap +12%, got {}", stock_high);

        let etf_low = compute_partial_tp1_price(100.0, 0.4, true);
        assert!((etf_low - 103.5).abs() < 1e-9, "ETF floor +3.5%, got {}", etf_low);
        let etf_mid = compute_partial_tp1_price(100.0, 2.0, true);
        assert!((etf_mid - 104.4).abs() < 1e-9, "ETF 2.2*ATR, got {}", etf_mid);
        let etf_high = compute_partial_tp1_price(100.0, 5.0, true);
        assert!((etf_high - 108.0).abs() < 1e-9, "ETF cap +8%, got {}", etf_high);
    }
}
