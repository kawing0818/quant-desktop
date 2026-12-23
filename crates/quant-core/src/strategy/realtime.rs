use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::{KLineData, Quote, RadarPhase};
use super::StockStrategyProfile;
use super::backtest::{round2, round4, ActiveOpenTradeSnapshot, ConfidenceLevel};
use super::indicators::{
    atr_tail_state, parse_iso_week, prev_sma_next, sma, true_range, ActiveSupportTail,
    IndicatorSeries,
};
use super::intraday::IntradayPatternSnapshot;
use super::regime::{adjust_regime_intraday, day_key, MarketRegime};
use super::strength::{StrengthContext, StrengthLiveTail, StrengthPoint, StrengthTag};
use super::templates::{
    compute_partial_tp1_price, diagnose_stage, DeepPullbackState, EvalPoint, FactorScore,
    StageDiagnosis, StockStage, StrategyId,
};
use super::universe::is_cn_etf;

/// Daily MA periods used for nearby-MA detection across desktop, server, and `PreparedLiveHistory`.
pub const NEARBY_MA_PERIODS: [u32; 6] = [5, 10, 20, 30, 60, 120];

/// 用户手工录入的个股持仓（可选，用于融合真实成本价、N字止损价与自定义止盈止损）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockPosition {
    pub code: String,
    pub market: String,
    pub cost_price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,
    /// 自定义止损百分比（正数，如 `5.0` 表示跌 5% 止损）；未填时走 N 字止损
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_pct: Option<f64>,
    /// 自定义止盈百分比（正数，如 `12.0` 表示涨 12% 止盈）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<f64>,
    /// 显式 N 字结构止损价（优先于 `stop_loss_pct` 与自动 N 低点）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_price: Option<f64>,
    /// User's actual entry date. Updating cost or quantity never restarts the trade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_date: Option<String>,
    /// Intraday entry-time snapshot, before any subsequent lower lows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_stop_price: Option<f64>,
    /// Real holdings only advance to the runner after explicit confirmation.
    #[serde(default)]
    pub partial_tp_done: bool,
    #[serde(default)]
    pub updated_at: String,
}

impl StockPosition {
    /// Construct and validate a user-entered position with unified bounds across desktop & server:
    /// - `cost_price`: finite and `> 0`
    /// - `quantity`: kept only when finite and `> 0`
    /// - `stop_loss_pct`: kept only when finite and in `(0, 50]`
    /// - `take_profit_pct`: kept only when finite and in `(0, 300]`
    /// - `stop_loss_price`: kept only when finite and `> 0`
    #[allow(clippy::too_many_arguments)]
    pub fn validated_new(
        code: String,
        market: String,
        cost_price: f64,
        quantity: Option<f64>,
        stop_loss_pct: Option<f64>,
        take_profit_pct: Option<f64>,
        stop_loss_price: Option<f64>,
        updated_at: String,
    ) -> Result<Self, String> {
        if !cost_price.is_finite() || cost_price <= 0.0 {
            return Err("成本价必须大于 0".to_string());
        }
        Ok(Self {
            code,
            market,
            cost_price,
            quantity: quantity.filter(|&v| v.is_finite() && v > 0.0),
            stop_loss_pct: stop_loss_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 50.0),
            take_profit_pct: take_profit_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 300.0),
            stop_loss_price: stop_loss_price.filter(|&v| v.is_finite() && v > 0.0),
            entry_date: None,
            auto_stop_price: None,
            partial_tp_done: false,
            updated_at,
        })
    }

    /// For historical entries, save the low from the entry bar, even when a
    /// higher-priority manual stop is currently in effect.
    pub fn freeze_entry_low(&mut self, history: &PreparedLiveHistory) {
        if self.auto_stop_price.is_none() {
            self.auto_stop_price =
                HoldingState::from_days(&history.full.position_days, self).and_then(|state| state.entry_low);
        }
    }

    pub fn with_tracking(
        mut self,
        entry_date: Option<String>,
        auto_stop: Option<f64>,
        partial: bool,
    ) -> Result<Self, String> {
        if let Some(date) = entry_date.filter(|s| !s.is_empty()) {
            if date.len() != 10
                || parse_iso_week(&date).is_none()
                || date.as_str() > day_key(&self.updated_at)
            {
                return Err("买入日期无效或晚于今天".to_string());
            }
            self.entry_date = Some(date);
        }
        self.auto_stop_price = auto_stop.filter(|p| p.is_finite() && *p > 0.0);
        self.partial_tp_done = partial;
        Ok(self)
    }
}

#[inline]
pub(crate) fn should_trim_stale_last_close(
    len: usize,
    last_close: f64,
    second_last: f64,
    prev_close: f64,
) -> bool {
    if len < 2 || !prev_close.is_finite() || prev_close <= 0.0 {
        return false;
    }
    let err_last = (last_close - prev_close).abs();
    let err_second = (second_last - prev_close).abs();
    err_second <= prev_close * 0.001 && err_last > err_second
}

/// Remove the trailing historical bar when the second-to-last close matches `prev_close` within 0.1%.
pub fn trim_stale_last_close<T>(
    prior: &mut Vec<T>,
    close_of: impl Fn(&T) -> f64,
    prev_close: f64,
) {
    if prior.len() < 2 {
        return;
    }
    let last_close = close_of(&prior[prior.len() - 1]);
    let second_last = close_of(&prior[prior.len() - 2]);
    if should_trim_stale_last_close(prior.len(), last_close, second_last, prev_close) {
        prior.pop();
    }
}

/// 盘中实时信号分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    Buy,
    WatchBuy,
    Sell,
    StopLoss,
    Hold,
    Neutral,
}

impl SignalKind {
    pub fn is_actionable(self) -> bool {
        matches!(
            self,
            SignalKind::Buy | SignalKind::WatchBuy | SignalKind::Sell | SignalKind::StopLoss
        )
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            SignalKind::StopLoss => 60,
            SignalKind::Buy => 50,
            SignalKind::Sell => 40,
            SignalKind::WatchBuy => 30,
            SignalKind::Hold => 20,
            SignalKind::Neutral => 10,
        }
    }
}

/// 盘中实时上下文（来自 `MarketSummary`、`VolumeCompare`、1分钟分时微观雷达与实时相对强弱行情）。
#[derive(Debug, Clone)]
pub struct IntradayContext {
    pub today_date: String,
    pub benchmark_regime: Option<MarketRegime>,
    pub market_up: u32,
    pub market_down: u32,
    pub volume_ratio: Option<f64>,
    pub vwap: Option<f64>,
    pub intraday: Option<IntradayPatternSnapshot>,
    pub phase: RadarPhase,
    pub allow_sector_lag: bool,
    pub vol_progress: f64,
    pub benchmark_live_pct: Option<f64>,
    pub industry_name: Option<String>,
    pub industry_live_pct: Option<f64>,
    pub industry_d5: Option<f64>,
    pub industry_d20: Option<f64>,
    pub previous_strength_tag: Option<StrengthTag>,
}

impl Default for IntradayContext {
    fn default() -> Self {
        Self {
            today_date: String::new(),
            benchmark_regime: None,
            market_up: 0,
            market_down: 0,
            volume_ratio: None,
            vwap: None,
            intraday: None,
            phase: RadarPhase::Closed,
            allow_sector_lag: true,
            vol_progress: 1.0,
            benchmark_live_pct: None,
            industry_name: None,
            industry_live_pct: None,
            industry_d5: None,
            industry_d20: None,
            previous_strength_tag: None,
        }
    }
}

/// 推送给主界面、行情条与悬停浮窗的实时信号快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSignal {
    pub code: String,
    pub market: String,
    pub name: String,
    pub kind: SignalKind,
    pub strategy: StrategyId,
    pub strategy_name: String,
    pub confidence: ConfidenceLevel,
    pub win_rate: f64,
    #[serde(default)]
    pub shrunk_win_rate: f64,
    pub oos_win_rate: f64,
    #[serde(default)]
    pub is_etf: bool,
    pub score: u8,
    pub current_price: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vwap_diff_pct: Option<f64>,
    pub market_regime: MarketRegime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_pnl_pct: Option<f64>,
    pub has_position: bool,
    pub reason: String,
    pub badge_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength_context: Option<StrengthContext>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub factors: Vec<FactorScore>,
    // ── Unified 「趋势分时回调」 stage & intraday microstructure fields ──
    #[serde(default)]
    pub stage: StockStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intraday_tag: Option<String>,
    #[serde(default)]
    pub pullback_days: u16,
    #[serde(default)]
    pub pullback_depth_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_stop_price: Option<f64>,
    pub updated_at: i64,
}

/// Compact, shareable completed-bar facts. Never borrow a simulated trade's
/// entry date or P&L path for the user's real position.
#[derive(Debug, Clone, Copy)]
struct PositionDay {
    date: [u8; 10],
    close: f64,
    ma10: Option<f64>,
    structure_low: Option<f64>,
    atr: Option<f64>,
}

#[derive(Default, Debug, Clone, Copy)]
struct HoldingState {
    held: usize,
    peak_close: f64,
    armed: bool,
    weak: bool,
    entry_low: Option<f64>,
    entry_atr: Option<f64>,
}

impl HoldingState {
    fn from_days(days: &[PositionDay], pos: &StockPosition) -> Option<Self> {
        let key = pos.entry_date.as_ref()?.as_bytes();
        let first = days.binary_search_by(|b| b.date.as_slice().cmp(key)).ok()?;
        let entry = days[first];
        let mut state = Self {
            entry_low: entry.structure_low,
            entry_atr: entry.atr,
            peak_close: entry.close.max(pos.cost_price),
            ..Self::default()
        };
        for day in &days[first + 1..] {
            state.advance(pos.cost_price, day.close, day.ma10);
        }
        Some(state)
    }

    fn advance(&mut self, cost: f64, close: f64, ma10: Option<f64>) {
        self.held += 1;
        self.peak_close = self.peak_close.max(close);
        self.armed |= super::templates::arm_ma10(self.held, cost, self.peak_close, close, ma10);
        self.weak = super::templates::weak_entry_exit(self.held, cost, self.peak_close, close, ma10);
    }
}

fn position_days(
    bars: &[KLineData],
    ma5: &[Option<f64>],
    ma10: &[Option<f64>],
    days: &[u16],
    depths: &[f64],
    lows: &[Option<f64>],
    atr: &[Option<f64>],
) -> (DeepPullbackState, std::sync::Arc<[PositionDay]>) {
    let mut deep = DeepPullbackState::default();
    let mut history = Vec::with_capacity(bars.len());
    for (i, b) in bars.iter().enumerate() {
        deep.step(days[i], depths[i], b.close, b.high, b.low, ma5[i]);
        history.push(PositionDay {
            date: day_key(&b.date).as_bytes().try_into().unwrap_or_default(),
            close: b.close,
            ma10: ma10[i],
            structure_low: deep.structure_low(lows[i]),
            atr: atr[i],
        });
    }
    (deep, history.into())
}

#[derive(Debug, Clone)]
struct LiveTailState {
    position_days: std::sync::Arc<[PositionDay]>,
    prior_len: usize,
    prev_bar_close: f64,
    // Exact running-sum prefix states for SMA(5, 10, 20, 30, 60): (sum_after_last, evict_val)
    sma5_state: Option<(f64, f64)>,
    sma10_state: Option<(f64, f64)>,
    sma20_state: Option<(f64, f64)>,
    sma30_state: Option<(f64, f64)>,
    sma60_state: Option<(f64, f64)>,
    prev_ma5: Option<f64>,
    prev_ma10: Option<f64>,
    ma60_prev10: Option<f64>,
    // Exact causal weekly MA tail state
    last_bar_week: (i32, u32),
    last_bar_close: f64,
    completed_tail_3_sum: Option<f64>,
    completed_tail_4_sum: Option<f64>,
    completed_tail_8_sum: Option<f64>,
    completed_tail_9_sum: Option<f64>,
    weekly_ma10_prev: Option<f64>,
    // Wilder ATR14 tail state
    prev_atr14: Option<f64>,
    atr14_partial_sum: Option<f64>,
    // Static volume baseline
    vol_ma5_prev: Option<f64>,
    // Pullback / N-stop tail state
    prev_high25: Option<f64>,
    prev_high25_age: u16,
    post_peak_low: Option<f64>,
    deep_state_prior: DeepPullbackState,
    // Trailing completed daily closes for intraday live MA5 / MA10
    prev_closes_for_ma5: [f64; 4],
    prev_closes_ma5_len: u8,
    prev_closes_for_ma10: [f64; 9],
    prev_closes_ma10_len: u8,
    // Precomputed sums of trailing (period - 1) closes for NEARBY_MA_PERIODS [5,10,20,30,60,120]
    nearby_ma_sums: [Option<f64>; 6],
    // O(1) causal active support MA tail
    active_support_tail: ActiveSupportTail,
    // O(1) causal relative strength tail
    strength_tail: StrengthLiveTail,
    is_etf: bool,
}

impl Default for LiveTailState {
    fn default() -> Self {
        Self {
            position_days: Default::default(),
            prior_len: 0,
            prev_bar_close: 0.0,
            sma5_state: None,
            sma10_state: None,
            sma20_state: None,
            sma30_state: None,
            sma60_state: None,
            prev_ma5: None,
            prev_ma10: None,
            ma60_prev10: None,
            last_bar_week: (0, 0),
            last_bar_close: 0.0,
            completed_tail_3_sum: None,
            completed_tail_4_sum: None,
            completed_tail_8_sum: None,
            completed_tail_9_sum: None,
            weekly_ma10_prev: None,
            prev_atr14: None,
            atr14_partial_sum: None,
            vol_ma5_prev: None,
            prev_high25: None,
            prev_high25_age: 0,
            post_peak_low: None,
            deep_state_prior: DeepPullbackState::default(),
            prev_closes_for_ma5: [0.0; 4],
            prev_closes_ma5_len: 0,
            prev_closes_for_ma10: [0.0; 9],
            prev_closes_ma10_len: 0,
            nearby_ma_sums: [None; 6],
            active_support_tail: ActiveSupportTail::default(),
            strength_tail: StrengthLiveTail::default(),
            is_etf: false,
        }
    }
}

fn sma_state_with_lookback(
    values: &[f64],
    period: usize,
    lookback_idx: Option<usize>,
) -> (Option<(f64, f64)>, Option<f64>, Option<f64>) {
    let m = values.len();
    if period == 0 || m == 0 {
        return (None, None, None);
    }
    let mut sum = 0.0;
    let mut last_val = None;
    let mut lookback_val = None;
    for (i, &v) in values.iter().enumerate() {
        sum += v;
        if i >= period {
            sum -= values[i - period];
        }
        if i + 1 >= period {
            let ma = sum / period as f64;
            if i == m - 1 {
                last_val = Some(ma);
            }
            if lookback_idx == Some(i) {
                lookback_val = Some(ma);
            }
        }
    }
    let tail_state = if m + 1 >= period {
        let evict = if m >= period { values[m - period] } else { 0.0 };
        Some((sum, evict))
    } else {
        None
    };
    (tail_state, last_val, lookback_val)
}

impl LiveTailState {
    fn from_prior(
        prior: &[KLineData],
        bench_bars: Option<&[KLineData]>,
        industry_bars: Option<&[KLineData]>,
        is_etf: bool,
    ) -> Self {
        let m = prior.len();
        if m == 0 {
            return Self {
                is_etf,
                ..Self::default()
            };
        }
        let closes: Vec<f64> = prior.iter().map(|b| b.close).collect();
        let volumes: Vec<f64> = prior.iter().map(|b| b.volume as f64).collect();

        let (sma5_state, prev_ma5, _) = sma_state_with_lookback(&closes, 5, None);
        let (sma10_state, prev_ma10, _) = sma_state_with_lookback(&closes, 10, None);
        let (sma20_state, _, _) = sma_state_with_lookback(&closes, 20, None);
        let (sma30_state, _, _) = sma_state_with_lookback(&closes, 30, None);
        let (sma60_state, _, ma60_prev10) =
            sma_state_with_lookback(&closes, 60, Some(m.saturating_sub(10)));

        let ma5_all = sma(&closes, 5);
        let ma10_all = sma(&closes, 10);
        let ma20_all = sma(&closes, 20);
        let ma30_all = sma(&closes, 30);
        let active_support_tail =
            ActiveSupportTail::from_prior(prior, &ma10_all, &ma20_all, &ma30_all);
        let strength_tail = StrengthLiveTail::from_prior(
            prior,
            bench_bars,
            if is_etf { None } else { industry_bars },
            is_etf,
        );

        // Weekly MA tail state matching `causal_weekly_mas_ext`
        let mut completed: Vec<f64> = Vec::with_capacity(m / 5 + 2);
        let mut cur_week: Option<(i32, u32)> = None;
        let mut cur_close: Option<f64> = None;
        for (i, bar) in prior.iter().enumerate() {
            let wk = parse_iso_week(&bar.date).unwrap_or((0, (i / 5) as u32));
            if let Some(prev_wk) = cur_week {
                if prev_wk != wk {
                    if let Some(c) = cur_close {
                        completed.push(c);
                    }
                }
            }
            cur_week = Some(wk);
            cur_close = Some(bar.close);
        }
        let cl = completed.len();
        let completed_tail_3_sum = (cl >= 3).then(|| completed[cl - 3..].iter().sum());
        let completed_tail_4_sum = (cl >= 4).then(|| completed[cl - 4..].iter().sum());
        let completed_tail_8_sum = (cl >= 8).then(|| completed[cl - 8..].iter().sum());
        let completed_tail_9_sum = (cl >= 9).then(|| completed[cl - 9..].iter().sum());
        let weekly_ma10_prev =
            (cl >= 10).then(|| completed[cl - 10..].iter().sum::<f64>() / 10.0);

        let (prev_atr14, atr14_partial_sum) = atr_tail_state(prior, 14);
        let vol_ma5_prev = prev_sma_next(&volumes, 5);

        // Exclude the peak bar and the advance preceding it, as in compute_pullback_metrics.
        let win25_start = m.saturating_sub(25);
        let mut peak_h = f64::NEG_INFINITY;
        let mut peak_idx = win25_start;
        for k in win25_start..m {
            let h = prior[k].high;
            if h.is_finite() && h >= peak_h {
                peak_h = h;
                peak_idx = k;
            }
        }
        let (prev_high25, prev_high25_age) = if peak_h.is_finite() && peak_h > 0.0 {
            (Some(peak_h), (m - peak_idx) as u16)
        } else {
            (None, 0)
        };

        let low_start = (peak_idx + 1).min(m);
        let mut min_l = f64::INFINITY;
        for b in &prior[low_start..m] {
            if b.low.is_finite() && b.low > 0.0 && b.low < min_l {
                min_l = b.low;
            }
        }
        let post_peak_low = min_l.is_finite().then_some(min_l);

        // Replay causal deep pullback state over `prior`
        let (_, days, depths, lows) = super::indicators::compute_pullback_metrics(prior);
        let (deep_state_prior, position_days) = position_days(
            prior,
            &ma5_all,
            &ma10_all,
            &days,
            &depths,
            &lows,
            &super::indicators::atr(prior, 14),
        );

        let mut prev_closes_for_ma5 = [0.0f64; 4];
        let take5 = m.min(4);
        prev_closes_for_ma5[..take5].copy_from_slice(&closes[m - take5..m]);

        let mut prev_closes_for_ma10 = [0.0f64; 9];
        let take10 = m.min(9);
        prev_closes_for_ma10[..take10].copy_from_slice(&closes[m - take10..m]);

        let mut nearby_ma_sums = [None; 6];
        for (idx, &period) in NEARBY_MA_PERIODS.iter().enumerate() {
            let need = (period as usize).saturating_sub(1);
            if m >= need {
                nearby_ma_sums[idx] = Some(closes[m - need..].iter().sum());
            }
        }

        Self {
            position_days,
            prior_len: m,
            prev_bar_close: closes[m - 1],
            sma5_state,
            sma10_state,
            sma20_state,
            sma30_state,
            sma60_state,
            prev_ma5,
            prev_ma10,
            ma60_prev10,
            last_bar_week: cur_week.unwrap_or((0, 0)),
            last_bar_close: cur_close.unwrap_or(0.0),
            completed_tail_3_sum,
            completed_tail_4_sum,
            completed_tail_8_sum,
            completed_tail_9_sum,
            weekly_ma10_prev,
            prev_atr14,
            atr14_partial_sum,
            vol_ma5_prev,
            prev_high25,
            prev_high25_age,
            post_peak_low,
            deep_state_prior,
            prev_closes_for_ma5,
            prev_closes_ma5_len: take5 as u8,
            prev_closes_for_ma10,
            prev_closes_ma10_len: take10 as u8,
            nearby_ma_sums,
            active_support_tail,
            strength_tail,
            is_etf,
        }
    }

    #[inline]
    fn eval_point_and_deep(
        &self,
        quote: &Quote,
        today_week: Option<(i32, u32)>,
        above_vwap: Option<bool>,
    ) -> (EvalPoint, DeepPullbackState) {
        let close = quote.price;
        let open = if quote.open > 0.0 { quote.open } else { close };
        let high = if quote.high > 0.0 {
            quote.high.max(close)
        } else {
            open.max(close)
        };
        let low = if quote.low > 0.0 {
            quote.low.min(close)
        } else {
            open.min(close)
        };

        let ma5 = self.sma5_state.map(|(s, e)| ((s + close) - e) / 5.0);
        let ma10 = self.sma10_state.map(|(s, e)| ((s + close) - e) / 10.0);
        let ma20 = self.sma20_state.map(|(s, e)| ((s + close) - e) / 20.0);
        let ma30 = self.sma30_state.map(|(s, e)| ((s + close) - e) / 30.0);
        let ma60 = self.sma60_state.map(|(s, e)| ((s + close) - e) / 60.0);

        let live_wk = today_week.unwrap_or((0, (self.prior_len / 5) as u32));
        let (weekly_ma5, weekly_ma10, weekly_ma10_prev) = if live_wk == self.last_bar_week {
            (
                self.completed_tail_4_sum.map(|s| (s + close) / 5.0),
                self.completed_tail_9_sum.map(|s| (s + close) / 10.0),
                self.weekly_ma10_prev,
            )
        } else {
            // Week rollover: last_bar_close becomes a newly completed week
            let prev_w10 = self
                .completed_tail_9_sum
                .map(|s| (s + self.last_bar_close) / 10.0);
            (
                self.completed_tail_3_sum
                    .map(|s| ((s + self.last_bar_close) + close) / 5.0),
                self.completed_tail_8_sum
                    .map(|s| ((s + self.last_bar_close) + close) / 10.0),
                prev_w10,
            )
        };

        let tr = true_range(high, low, self.prev_bar_close);
        let atr14 = if let Some(prev) = self.prev_atr14 {
            Some((prev * 13.0 + tr) / 14.0)
        } else {
            self.atr14_partial_sum.map(|p| (p + tr) / 14.0)
        };
        let atr_pct = atr14
            .filter(|&a| a.is_finite() && close > 0.0 && close.is_finite())
            .map(|a| (a / close) * 100.0);

        let (pullback_days, pullback_depth_pct) = match self.prev_high25 {
            Some(peak_h) if peak_h > 0.0 => {
                if high >= peak_h {
                    let dd = (1.0 - close / high) * 100.0;
                    (0, if dd.is_finite() && dd > 0.0 { dd } else { 0.0 })
                } else {
                    let dd = (1.0 - close / peak_h) * 100.0;
                    (
                        self.prev_high25_age,
                        if dd.is_finite() && dd > 0.0 { dd } else { 0.0 },
                    )
                }
            }
            _ => (0, 0.0),
        };

        let n_low = (pullback_days > 0).then(|| self.post_peak_low.map_or(low, |pl| pl.min(low)));

        let active_support_ma = self
            .active_support_tail
            .eval_live(close, low, ma10, ma20, ma30, ma60);

        let mut deep = self.deep_state_prior;
        deep.step(pullback_days, pullback_depth_pct, close, high, low, ma5);

        let pt = EvalPoint {
            open,
            high,
            low,
            close,
            volume: quote.volume,
            prev_close: (self.prior_len > 0).then_some(self.prev_bar_close),
            ma5,
            ma10,
            ma20,
            ma60,
            prev_ma5: self.prev_ma5,
            prev_ma10: self.prev_ma10,
            ma60_prev10: self.ma60_prev10,
            weekly_ma5,
            weekly_ma10,
            weekly_ma10_prev,
            atr14,
            atr_pct,
            vol_ma5_prev: self.vol_ma5_prev,
            pullback_days,
            pullback_depth_pct,
            n_low,
            active_support_ma,
            strength: StrengthPoint::default(),
            is_etf: self.is_etf,
            above_vwap,
        };
        (pt, deep)
    }
}

/// Cached indicator tails and entry-day snapshots. Held positions replay
/// completed sessions since the actual entry, independent of simulated fills.
#[derive(Debug, Clone)]
pub struct PreparedLiveHistory {
    for_today: String,
    has_today_bar: bool,
    today_iso_week: Option<(i32, u32)>,
    last_close: f64,
    second_last_close: f64,
    is_etf: bool,
    full: LiveTailState,
    trimmed: Option<LiveTailState>,
}

impl PreparedLiveHistory {
    pub fn from_historical_with_context(
        historical: &[KLineData],
        bench_bars: Option<&[KLineData]>,
        industry_bars: Option<&[KLineData]>,
        is_etf: bool,
        today_date: &str,
    ) -> Self {
        let mut already_clean = true;
        let mut prev_day: Option<&str> = None;
        for b in historical {
            let dk = day_key(&b.date);
            if dk >= today_date || !b.close.is_finite() || b.close <= 0.0 {
                already_clean = false;
                break;
            }
            if let Some(pd) = prev_day {
                if pd >= dk {
                    already_clean = false;
                    break;
                }
            }
            prev_day = Some(dk);
        }

        let owned_prior: Vec<KLineData>;
        let prior: &[KLineData] = if already_clean {
            historical
        } else {
            let mut v: Vec<KLineData> = historical
                .iter()
                .filter(|b| day_key(&b.date) < today_date && b.close.is_finite() && b.close > 0.0)
                .cloned()
                .collect();
            v.sort_by(|a, b| day_key(&a.date).cmp(day_key(&b.date)));
            v.dedup_by(|a, b| day_key(&a.date) == day_key(&b.date));
            owned_prior = v;
            &owned_prior
        };

        let m = prior.len();
        let last_close = if m >= 1 { prior[m - 1].close } else { 0.0 };
        let second_last_close = if m >= 2 { prior[m - 2].close } else { 0.0 };
        let ind_bars = if is_etf { None } else { industry_bars };
        let full = LiveTailState::from_prior(prior, bench_bars, ind_bars, is_etf);
        let trimmed = (m >= 2)
            .then(|| LiveTailState::from_prior(&prior[..m - 1], bench_bars, ind_bars, is_etf));

        Self {
            for_today: today_date.to_string(),
            has_today_bar: historical.iter().any(|b| day_key(&b.date) == today_date && b.volume > 0),
            today_iso_week: parse_iso_week(today_date),
            last_close,
            second_last_close,
            is_etf,
            full,
            trimmed,
        }
    }

    pub fn from_historical(historical: &[KLineData], today_date: &str) -> Self {
        Self::from_historical_with_context(historical, None, None, false, today_date)
    }

    #[inline]
    pub fn is_for_today(&self, today_date: &str) -> bool {
        self.for_today == today_date
    }

    #[inline]
    fn select_tail(&self, prev_close: Option<f64>) -> &LiveTailState {
        if let Some(pc) = prev_close {
            if let Some(ref trimmed) = self.trimmed {
                if should_trim_stale_last_close(
                    self.full.prior_len,
                    self.last_close,
                    self.second_last_close,
                    pc,
                ) {
                    return trimmed;
                }
            }
        }
        &self.full
    }

    #[inline]
    pub fn nearby_ma_prior_sums(&self, prev_close: Option<f64>) -> [Option<f64>; 6] {
        if self.full.prior_len == 0 {
            return [None; 6];
        }
        self.select_tail(prev_close).nearby_ma_sums
    }

    /// Last 4 completed daily closes for intraday live MA5 evaluation.
    #[inline]
    pub fn prev_closes_for_ma5(&self, prev_close: Option<f64>) -> &[f64] {
        let tail = self.select_tail(prev_close);
        &tail.prev_closes_for_ma5[..tail.prev_closes_ma5_len as usize]
    }

    /// Last 9 completed daily closes for intraday live MA10 evaluation.
    #[inline]
    pub fn prev_closes_for_ma10(&self, prev_close: Option<f64>) -> &[f64] {
        let tail = self.select_tail(prev_close);
        &tail.prev_closes_for_ma10[..tail.prev_closes_ma10_len as usize]
    }

    /// Previous completed daily close.
    #[inline]
    pub fn prev_bar_close(&self, prev_close: Option<f64>) -> Option<f64> {
        let tail = self.select_tail(prev_close);
        (tail.prior_len > 0 && tail.prev_bar_close > 0.0).then_some(tail.prev_bar_close)
    }
}

pub fn merge_live_daily_bars(
    historical: &[KLineData],
    quote: &Quote,
    today_date: &str,
) -> Vec<KLineData> {
    let mut prior: Vec<KLineData> = historical
        .iter()
        .filter(|b| day_key(&b.date) < today_date && b.close.is_finite() && b.close > 0.0)
        .cloned()
        .collect();
    prior.sort_by(|a, b| day_key(&a.date).cmp(day_key(&b.date)));
    prior.dedup_by(|a, b| day_key(&a.date) == day_key(&b.date));

    let prev_close = quote.price - quote.change;
    trim_stale_last_close(&mut prior, |b| b.close, prev_close);

    if quote.price.is_finite() && quote.price > 0.0 {
        let open = if quote.open > 0.0 {
            quote.open
        } else {
            quote.price
        };
        let high = if quote.high > 0.0 {
            quote.high.max(quote.price)
        } else {
            open.max(quote.price)
        };
        let low = if quote.low > 0.0 {
            quote.low.min(quote.price)
        } else {
            open.min(quote.price)
        };
        prior.push(KLineData {
            date: today_date.to_string(),
            open,
            high,
            low,
            close: quote.price,
            volume: quote.volume,
            turnover: quote.turnover,
        });
    }

    prior
}

#[inline]
fn resolve_eff_vol_ratio(
    explicit_vr: Option<f64>,
    quote_volume: u64,
    vol_ma5_prev: Option<f64>,
    vol_progress: f64,
) -> Option<f64> {
    explicit_vr
        .filter(|v| v.is_finite() && *v > 0.0)
        .or_else(|| {
            let base = vol_ma5_prev?;
            if !vol_progress.is_finite()
                || vol_progress <= 0.0
                || base <= 0.0
                || quote_volume == 0
            {
                return None;
            }
            let vp = vol_progress.clamp(0.05, 1.0);
            let vr = (quote_volume as f64) / (base * vp);
            (vr.is_finite() && vr > 0.0).then_some(vr)
        })
}

fn regime_suffix(regime: MarketRegime) -> &'static str {
    match regime {
        MarketRegime::Bullish => "",
        MarketRegime::Neutral => "（大盘震荡区建议减半仓）",
        MarketRegime::Bearish => "（大盘弱势·逆势强股）",
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_live_signal_from_point(
    code: &str,
    market: &str,
    name: &str,
    pt: Option<&EvalPoint>,
    deep: DeepPullbackState,
    total_bars: usize,
    quote: &Quote,
    _best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    shrunk_win_rate: f64,
    oos_win_rate: f64,
    is_etf: bool,
    has_today_bar: bool,
    holding: Option<HoldingState>,
    position: Option<&StockPosition>,
    strength_context: Option<StrengthContext>,
    eff_vol_ratio: Option<f64>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let daily_regime = ctx.benchmark_regime.unwrap_or(MarketRegime::Neutral);
    let adj = adjust_regime_intraday(daily_regime, ctx.market_up, ctx.market_down);
    let effective_regime = adj.regime;
    let reg_note = regime_suffix(effective_regime);

    let eff_vwap = ctx
        .intraday
        .as_ref()
        .and_then(|s| s.vwap)
        .or(ctx.vwap);
    let vwap_diff_pct = eff_vwap
        .filter(|&v| v > 0.0 && quote.price > 0.0)
        .map(|v| round2(((quote.price - v) / v) * 100.0));

    let diag: StageDiagnosis = match pt {
        Some(p) if total_bars >= 62 => diagnose_stage(p, deep),
        _ => StageDiagnosis {
            stage: StockStage::TrendBroken,
            stage_note: "历史日K样本不足，暂无法生成实时信号".to_string(),
            ..StageDiagnosis::default()
        },
    };

    // Rank comparable setups without turning preferences into entry filters.
    let candidate = pt.filter(|_| position.is_none() && diag.stage == StockStage::PullbackReady);
    let wide_stop = candidate.is_some_and(|p| {
        p.structure_low(deep).is_some_and(|low| p.close - low > p.partial_target() - p.close)
    });
    let priority = candidate.map_or(0, |p| {
        let preferred_days = (5..=10).contains(&p.pullback_days);
        let shrinking = eff_vol_ratio.is_some_and(|v| v < 1.0);
        let rising_lows = ctx.intraday.as_ref().is_some_and(|s| s.support_higher_lows);
        2 * i8::from(preferred_days) + i8::from(shrinking) + i8::from(rising_lows) - 10 * i8::from(wide_stop)
    });
    let entry_low = position
        .and_then(|p| p.auto_stop_price)
        .or_else(|| holding.and_then(|h| h.entry_low))
        .filter(|v| v.is_finite() && *v > 0.0);
    let finish = |kind: SignalKind,
                  score: u8,
                  reference_price: Option<f64>,
                  stop_loss_price: Option<f64>,
                  target_price: Option<f64>,
                  position_pnl_pct: Option<f64>,
                  has_position: bool,
                  reason: String,
                  badge_text: String,
                  intraday_tag: Option<String>| LiveSignal {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        kind,
        strategy: StrategyId::TrendPullback,
        strategy_name: StrategyId::TrendPullback.display_name().to_string(),
        confidence,
        win_rate: round2(win_rate),
        shrunk_win_rate: round2(shrunk_win_rate),
        oos_win_rate: round2(oos_win_rate),
        is_etf,
        score: score.saturating_add_signed(priority),
        current_price: round4(quote.price),
        reference_price: reference_price.map(round4),
        stop_loss_price: stop_loss_price.map(round4),
        target_price: target_price.map(round4),
        volume_ratio: eff_vol_ratio.map(round2),
        vwap_diff_pct,
        market_regime: effective_regime,
        position_pnl_pct: position_pnl_pct.map(round2),
        has_position,
        reason: if wide_stop {
            format!("{} · 止损距离大于第一目标空间，降低优先级", reason)
        } else {
            reason
        },
        badge_text,
        strength_context: strength_context.clone(),
        factors: Vec::new(),
        stage: diag.stage,
        intraday_tag,
        pullback_days: diag.pullback_days,
        pullback_depth_pct: diag.pullback_depth_pct,
        n_stop_price: if has_position { entry_low.map(round4) } else { diag.n_stop_price },
        updated_at: now_ts,
    };

    let Some(pt) = pt else {
        return finish(
            SignalKind::Neutral,
            0,
            None,
            None,
            None,
            None,
            position.is_some(),
            "历史日K样本不足，暂无法生成实时信号".to_string(),
            "观望".to_string(),
            None,
        );
    };
    if (total_bars < 62 && position.is_none()) || !quote.price.is_finite() || quote.price <= 0.0 {
        return finish(
            SignalKind::Neutral,
            0,
            None,
            None,
            None,
            None,
            position.is_some(),
            "历史日K样本不足，暂无法生成实时信号".to_string(),
            "观望".to_string(),
            None,
        );
    }

    let intraday = ctx.intraday.as_ref();

    // ── A. Held position (all sessions, strict N-stop & dynamic MA5/MA10 1h drop & reverse-T) ──
    if let Some(pos) = position {
        if pos.cost_price > 0.0 {
            let pnl_pct = ((quote.price - pos.cost_price) / pos.cost_price) * 100.0;
            let manual = pos.stop_loss_price.filter(|v| v.is_finite() && *v > 0.0);
            let pct_stop = pos
                .stop_loss_pct
                .filter(|p| p.is_finite() && *p > 0.0)
                .map(|pct| pos.cost_price * (1.0 - pct / 100.0));
            let hard_stop = manual
                .or(pct_stop)
                .or(entry_low)
                .unwrap_or(pos.cost_price * if is_etf { 0.94 } else { 0.90 });
            let stop_label = if manual.is_some() {
                "手动N字"
            } else if pct_stop.is_some() {
                "百分比"
            } else if entry_low.is_some() {
                "入场N字"
            } else {
                "成本兜底"
            };
            let protection = pos.cost_price * 0.985;
            let effective_stop = if pos.partial_tp_done { hard_stop.max(protection) } else { hard_stop };
            let same_day = pos.entry_date.as_deref() == Some(ctx.today_date.as_str());

            let custom_target = pos
                .take_profit_pct
                .filter(|&p| p.is_finite() && p > 0.0)
                .map(|pct| pos.cost_price * (1.0 + pct / 100.0));
            let live_atr = holding
                .and_then(|h| h.entry_atr)
                .or(pt.atr14)
                .unwrap_or(pos.cost_price * if is_etf { 0.018 } else { 0.025 })
                .max(pos.cost_price * if is_etf { 0.005 } else { 0.010 });
            let auto_tp1 = compute_partial_tp1_price(pos.cost_price, live_atr, is_etf);
            let tp1_pct = ((auto_tp1 - pos.cost_price) / pos.cost_price) * 100.0;
            let effective_target = custom_target.or_else(|| (!pos.partial_tp_done).then_some(auto_tp1));

            // An intraday fill is never inferred from an alert or the low before the entry.
            if same_day {
                let hit = quote.price <= hard_stop;
                return finish(
                    SignalKind::Hold,
                    55,
                    Some(pos.cost_price),
                    Some(effective_stop),
                    effective_target,
                    Some(pnl_pct),
                    true,
                    if hit {
                        "买入日已触及止损位，按T+1观察下一交易日".into()
                    } else {
                        "买入当日，按T+1跟踪，暂不发出卖出信号".into()
                    },
                    if hit { "触止·T+1".into() } else { "持·首日".into() },
                    None,
                );
            }

            // Only count completed trading bars. Late-session estimates cannot trigger a time exit.
            let at_close = ctx.phase == RadarPhase::Closed
                && quote.volume > 0
                && (now_ts + 8 * 3600).rem_euclid(86400) >= 15 * 3600
                && (has_today_bar || intraday.is_some_and(|snapshot| snapshot.bar_count > 0));
            let mut confirmed = holding;
            if at_close {
                if let Some(state) = &mut confirmed {
                    state.advance(pos.cost_price, pt.close, pt.ma10);
                }
            }
            let last_close = if at_close { Some(pt.close) } else { pt.prev_close };
            let soft_hit =
                pos.partial_tp_done && last_close.is_some_and(|c| c < protection) && quote.price < protection;
            // A dip between quote polls also counts for a stop already in place
            // before today's session. Never infer a fill from a daily low.
            let prior_touch = pos.entry_date.as_deref().is_some_and(|d| d < ctx.today_date.as_str())
                && day_key(&pos.updated_at) < ctx.today_date.as_str()
                && (has_today_bar || intraday.is_some_and(|s| s.bar_count > 0))
                && quote.low > 0.0
                && quote.low <= hard_stop;
            let hard_hit = quote.price <= hard_stop || prior_touch;
            if hard_hit || soft_hit {
                let label = if hard_hit { stop_label } else { "余仓收盘保护" };
                let badge = if label.contains("N字") {
                    "破N止损"
                } else if label == "余仓收盘保护" {
                    "余仓保护"
                } else {
                    "触发止损"
                };
                return finish(
                    SignalKind::StopLoss,
                    96,
                    Some(pos.cost_price),
                    Some(if hard_hit { hard_stop } else { protection }),
                    effective_target,
                    Some(pnl_pct),
                    true,
                    format!(
                        "{}{}止损位 {:.2}（成本 {:.2}，浮盈亏 {:+.1}%）",
                        if prior_touch && quote.price > hard_stop { "盘中曾触及" } else { "触及" },
                        label,
                        if hard_hit { hard_stop } else { protection },
                        pos.cost_price,
                        pnl_pct
                    ),
                    badge.into(),
                    Some(badge.into()),
                );
            }

            // 2. Explicit custom take-profit target (full exit; auto TP1 uses 止盈减4成)
            if let Some(tp) = custom_target {
                if quote.price >= tp {
                    return finish(
                        SignalKind::Sell,
                        92,
                        Some(pos.cost_price),
                        Some(effective_stop),
                        Some(tp),
                        Some(pnl_pct),
                        true,
                        format!("到达止盈目标 {:.2}（持仓浮盈 {:+.1}%）", tp, pnl_pct),
                        "止盈".to_string(),
                        Some("止盈达标".to_string()),
                    );
                }
            }

            let prev_broke_ma10 = pt
                .prev_close
                .zip(pt.prev_ma10)
                .is_some_and(|(pc, pm10)| pc < pm10);
            let prev_broke_ma5 = pt
                .prev_close
                .zip(pt.prev_ma5)
                .is_some_and(|(pc, pm5)| pc < pm5);
            if !pos.partial_tp_done && confirmed.is_some_and(|h| h.weak)
                && quote.price < pos.cost_price && pt.ma10.is_some_and(|m| quote.price < m)
            {
                return finish(
                    SignalKind::Sell,
                    85,
                    Some(pos.cost_price),
                    Some(effective_stop),
                    effective_target,
                    Some(pnl_pct),
                    true,
                    "持满5个交易日，最高收盘浮盈未达2%，收盘低于成本和MA10".into(),
                    "未启动退".into(),
                    Some("5日未启动".into()),
                );
            }

            // Without a dated history a cost price cannot prove MA10 was reclaimed.
            let armed = pos.partial_tp_done || holding.is_some_and(|h| h.armed);
            let ma10_exit_armed = prev_broke_ma10 && armed;
            let ma5_exit_armed = prev_broke_ma5 && armed;

            // 3. A previous MA10 break requires real 1-minute confirmation.
            if ma10_exit_armed {
                if intraday.is_some_and(|s| s.sustained_drop_1h_below_ma10)
                    && pt.ma10.is_some_and(|m| pt.close < m)
                    && eff_vwap.is_none_or(|v| pt.close <= v * 1.001)
                {
                    return finish(
                        SignalKind::Sell,
                        88,
                        Some(pos.cost_price),
                        Some(effective_stop),
                        effective_target,
                        Some(pnl_pct),
                        true,
                        "昨收低于MA10，今日分时持续走弱约1小时，提示退出".to_string(),
                        "破10卖".to_string(),
                        Some("破MA10持续1h".to_string()),
                    );
                }
            }

            // 4. Previous bar broke MA5 (armed, while above MA10) + sustained 1h drop below live MA5
            if ma5_exit_armed && !ma10_exit_armed {
                if intraday.is_some_and(|s| s.sustained_drop_1h_below_ma5)
                    && pt.ma5.is_some_and(|m| pt.close < m)
                    && eff_vwap.is_none_or(|v| pt.close <= v * 1.001)
                {
                    return finish(
                        SignalKind::Hold,
                        82,
                        Some(pos.cost_price),
                        Some(effective_stop),
                        effective_target,
                        Some(pnl_pct),
                        true,
                        "破MA5持续走弱约1小时，可轻减仓，主仓以MA10防守".to_string(),
                        "破5预警".to_string(),
                        Some("破MA5持续1h".to_string()),
                    );
                }
            }

            // 5. Reverse-T high-sell alert (profitable + dual uptrend + spike above VWAP then break)
            if pnl_pct > 0.0
                && diag.daily_bullish
                && diag.weekly_bullish
                && intraday.is_some_and(|s| s.reverse_t_high_sell)
            {
                return finish(
                    SignalKind::Sell,
                    78,
                    Some(pos.cost_price),
                    Some(effective_stop),
                    effective_target,
                    Some(pnl_pct),
                    true,
                    "盘中冲高偏离均价线后跌破均价线，可高抛反T，尾盘/次日低接".to_string(),
                    "反T高抛".to_string(),
                    Some("反T高抛".to_string()),
                );
            }

            // 5b. Auto first-target partial take-profit reminder (no custom TP set)
            if !pos.partial_tp_done
                && custom_target.is_none()
                && pnl_pct >= tp1_pct
                && pnl_pct <= tp1_pct + 4.0
            {
                return finish(
                    SignalKind::Sell,
                    80,
                    Some(pos.cost_price),
                    Some(effective_stop),
                    Some(auto_tp1),
                    Some(pnl_pct),
                    true,
                    format!(
                        "达一目标 {:.2}（浮盈 {:+.1}%），建议先止盈4成锁利，余仓6成守MA10并上移止损至成本附近",
                        auto_tp1, pnl_pct
                    ),
                    "止盈减4成".to_string(),
                    Some("达一目标".to_string()),
                );
            }

            // 6. Hold with clear status & MA10 / N-stop levels
            let ma10_txt = pt
                .ma10
                .map(|m| format!("MA10 {:.2}", m))
                .unwrap_or_else(|| "MA10 --".to_string());
            let (badge, intraday_tag, status_prefix) = if ma10_exit_armed {
                let mins = intraday.map(|s| s.weak_below_ma10_mins).unwrap_or(0);
                if mins > 0 {
                    (
                        "破10观察".to_string(),
                        Some(format!("破MA10弱{}分", mins)),
                        format!("破MA10观察中(已弱{}分)", mins),
                    )
                } else {
                    ("破10观察".to_string(), None, "昨破MA10观察今日能否站回".to_string())
                }
            } else if ma5_exit_armed {
                let mins = intraday.map(|s| s.weak_below_ma5_mins).unwrap_or(0);
                if mins > 0 {
                    (
                        "破5观察".to_string(),
                        Some(format!("破MA5弱{}分", mins)),
                        format!("破MA5观察中(已弱{}分)", mins),
                    )
                } else {
                    ("破5观察".to_string(), None, "昨破MA5观察承接".to_string())
                }
            } else if pos.partial_tp_done {
                ("持·守10".to_string(), Some("已减4成".to_string()), "首笔止盈已确认，余仓守MA10".to_string())
            } else if total_bars < 62 {
                ("持仓".into(), None, "历史日K不足，仅跟踪持仓风险".into())
            } else if !diag.daily_bullish || !diag.weekly_bullish {
                ("持·趋势弱".to_string(), None, "趋势转弱注意防守".to_string())
            } else if custom_target.is_none() && pnl_pct > tp1_pct + 4.0 {
                (
                    "待确认减仓".to_string(),
                    Some("过一目标".to_string()),
                    "已过第一目标，尚未确认减仓".to_string(),
                )
            } else {
                if let Some(state) = holding {
                    if state.armed {
                        ("持·守10".into(), None, "趋势已启动，主仓守MA10".into())
                    } else {
                        ("持·观察".into(), None, format!("已持{}个完整交易日，观察企稳", state.held))
                    }
                } else {
                    ("持仓".into(), None, "缺少买入日期或当日K线，暂停持仓天数和均线退出判断".into())
                }
            };

            return finish(
                SignalKind::Hold,
                50,
                Some(pos.cost_price),
                Some(effective_stop),
                effective_target,
                Some(pnl_pct),
                true,
                format!(
                    "{}（浮盈亏 {:+.1}% · {} · {}止损 {:.2}）",
                    status_prefix,
                    pnl_pct,
                    ma10_txt,
                    if effective_stop > hard_stop { "收盘保护" } else { stop_label },
                    effective_stop
                ),
                badge,
                intraday_tag,
            );
        }
    }

    // ── B. No position (watchlist scanning) ──
    match diag.stage {
        StockStage::TrendBroken => {
            return finish(
                SignalKind::Neutral,
                10,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                diag.stage_note.clone(),
                "趋势破".to_string(),
                None,
            );
        }
        StockStage::WaitBWave => {
            return finish(
                SignalKind::Neutral,
                25,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                format!("{}（勿接飞刀）", diag.stage_note),
                if deep.retested && pt.near_support_ma() {
                    "二探观察"
                } else if deep.retested && diag.support_ma_price.is_some_and(|p| pt.close > p) {
                    "等回踩"
                } else if deep.retested {
                    "等收复支撑"
                } else if deep.a_rebound_done {
                    "等二探"
                } else {
                    "等B浪"
                }
                .to_string(),
                None,
            );
        }
        StockStage::WaitPullback => {
            return finish(
                SignalKind::Neutral,
                30,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                diag.stage_note.clone(),
                if pt.pullback_days >= 4 && pt.pullback_depth_pct >= 4.0 {
                    "回调中".to_string()
                } else {
                    "等回调".to_string()
                },
                None,
            );
        }
        StockStage::PullbackReady => {}
    }

    // Stage == PullbackReady: run intraday microstructure radar
    let sup_p = diag.support_ma_period.unwrap_or(20);
    let vr = eff_vol_ratio.unwrap_or(1.0);

    if let Some(snap) = intraday {
        // 1. Intraday trap filters first
        if snap.rally_vol_trap {
            return finish(
                SignalKind::Neutral,
                20,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                "盘中冲高放量回落，存在套牢盘，今日不接".to_string(),
                "冲高套牢".to_string(),
                Some("冲高套牢".to_string()),
            );
        }
        if snap.late_new_low_dump {
            return finish(
                SignalKind::Neutral,
                15,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                "尾盘放量创新低未止跌，今日不接".to_string(),
                "尾盘新低".to_string(),
                Some("尾盘新低".to_string()),
            );
        }

        // 2. Primary Ace Buy: 1-hour rising VWAP hold (with heavy-vol retest & <= +5% chase discipline)
        let vwap_signal =
            snap.vwap_1h_uptrend || (snap.vwap_1h_triggered_today && snap.vwap_1h_retest_held);
        if vwap_signal {
            if pt.day_ret_pct().is_some_and(|r| r > 5.0) {
                return finish(
                    SignalKind::Neutral,
                    38,
                    eff_vwap.or(diag.support_ma_price),
                    diag.n_stop_price,
                    None,
                    None,
                    false,
                    "分时走强但当日涨幅已超5%，严控追高风险，等回踩再看".to_string(),
                    "涨超5不追".to_string(),
                    Some("当日涨超5%".to_string()),
                );
            }
            if super::templates::evaluate_entry_point(
                StrategyId::TrendPullback,
                code,
                pt,
                total_bars - 1,
                effective_regime,
                deep,
                eff_vol_ratio,
            )
            .is_none()
                || snap.bar_count < 60
                || eff_vwap.is_none_or(|v| v <= 0.0 || pt.close < v * 0.9985)
            {
                let wait = if !pt.reclaimed_ma5() { "等收复5" } else { "等量价确认" };
                return finish(
                    SignalKind::Neutral,
                    50,
                    diag.support_ma_price,
                    diag.n_stop_price,
                    None,
                    None,
                    false,
                    format!("分时有反弹，{}，暂不触发买点", wait),
                    wait.into(),
                    None,
                );
            }
            if vr > 1.30 {
                if snap.vwap_1h_retest_held {
                    return finish(
                        SignalKind::Buy,
                        92,
                        eff_vwap.or(diag.support_ma_price),
                        diag.n_stop_price,
                        None,
                        None,
                        false,
                        format!("放量站稳均价线1小时后回踩企稳（主买点）{}", reg_note),
                        "买·放量踩".to_string(),
                        Some("放量回踩稳".to_string()),
                    );
                }
                return finish(
                    SignalKind::WatchBuy,
                    76,
                    eff_vwap.or(diag.support_ma_price),
                    diag.n_stop_price,
                    None,
                    None,
                    false,
                    format!(
                        "放量站稳均价线1小时，不追高，等回踩均价线稳住再买{}",
                        reg_note
                    ),
                    "等踩均价".to_string(),
                    Some("放量1h等踩".to_string()),
                );
            }

            if snap.vwap_1h_uptrend {
                return finish(
                    SignalKind::Buy,
                    90,
                    eff_vwap.or(diag.support_ma_price),
                    diag.n_stop_price,
                    None,
                    None,
                    false,
                    format!(
                        "连续1小时站稳分时均价线上方上升，右侧买点{}",
                        reg_note
                    ),
                    "买·1h均".to_string(),
                    Some(format!("1h均价线{}分", snap.vwap_1h_minutes)),
                );
            }
        }

        // 3. Left-side probe: >= 2 intraday holds of support MA with higher lows
        if snap.support_hold_count >= 2 && snap.support_higher_lows && vr <= 1.25 {
            if ctx.benchmark_live_pct.is_some_and(|p| p <= -1.0) {
                return finish(
                    SignalKind::Neutral,
                    40,
                    diag.support_ma_price,
                    diag.n_stop_price,
                    None,
                    None,
                    false,
                    "大盘当日跌超1%，暂缓左侧低吸，等次日分时确认".to_string(),
                    "大盘急跌".to_string(),
                    Some("大盘急跌".to_string()),
                );
            }
            return finish(
                SignalKind::WatchBuy,
                72,
                diag.support_ma_price,
                diag.n_stop_price,
                None,
                None,
                false,
                format!(
                    "回踩MA{}分时稳住{}次，仅观察，等收复MA5及1小时均价线确认{}",
                    sup_p, snap.support_hold_count, reg_note
                ),
                "观·稳2次".to_string(),
                Some(format!("稳MA{}{}/抬低", sup_p, snap.support_hold_count)),
            );
        }
    }

    // 4. Daily-only ready (no intraday trigger yet)
    let badge = if diag.b_wave_ready {
        "B浪到位".to_string()
    } else {
        "回调到位".to_string()
    };
    finish(
        SignalKind::Neutral,
        55,
        diag.support_ma_price,
        diag.n_stop_price,
        None,
        None,
        false,
        format!(
            "日周双多头 · 回调{}天(-{:.1}%)近MA{} · {}{}",
            diag.pullback_days,
            diag.pullback_depth_pct,
            sup_p,
            if pt.reclaimed_ma5() {
                "已收复MA5，等分时确认"
            } else {
                "等重新收复MA5和分时确认"
            },
            reg_note
        ),
        badge,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn evaluate_live_signal_from_base_inner(
    code: &str,
    market: &str,
    name: &str,
    prepared: &PreparedLiveHistory,
    quote: &Quote,
    best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    shrunk_win_rate: f64,
    oos_win_rate: f64,
    is_etf: bool,
    _active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let valid_quote = quote.price.is_finite() && quote.price > 0.0;
    if !valid_quote {
        return evaluate_live_signal_from_point(
            code,
            market,
            name,
            None,
            DeepPullbackState::default(),
            prepared.full.prior_len,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            false,
            None,
            position,
            None,
            ctx.volume_ratio,
            ctx,
            now_ts,
        );
    }

    let prev_close = quote.price - quote.change;
    let tail = prepared.select_tail(Some(prev_close));
    let total_bars = tail.prior_len + 1;
    if total_bars < 62 && position.is_none() {
        return evaluate_live_signal_from_point(
            code,
            market,
            name,
            None,
            DeepPullbackState::default(),
            total_bars,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            false,
            None,
            position,
            None,
            ctx.volume_ratio,
            ctx,
            now_ts,
        );
    }

    let eff_vwap = ctx
        .intraday
        .as_ref()
        .and_then(|s| s.vwap)
        .or(ctx.vwap);
    let above_vwap = eff_vwap
        .filter(|&v| v.is_finite() && v > 0.0)
        .map(|v| quote.price >= v);
    let today_week = if prepared.is_for_today(&ctx.today_date) {
        prepared.today_iso_week
    } else {
        parse_iso_week(&ctx.today_date)
    };
    let (mut pt, deep) = tail.eval_point_and_deep(quote, today_week, above_vwap);
    pt.is_etf = is_etf;
    let eff_vr = resolve_eff_vol_ratio(
        ctx.volume_ratio,
        quote.volume,
        pt.vol_ma5_prev,
        ctx.vol_progress,
    );
    let (strength_pt, strength_ctx) = tail.strength_tail.eval_live(
        code,
        quote,
        pt.ma20,
        pt.atr_pct,
        eff_vr,
        above_vwap,
        ctx.benchmark_live_pct,
        if is_etf {
            None
        } else {
            ctx.industry_name.as_deref()
        },
        if is_etf { None } else { ctx.industry_live_pct },
        if is_etf { None } else { ctx.industry_d5 },
        if is_etf { None } else { ctx.industry_d20 },
        ctx.phase,
        ctx.allow_sector_lag,
        ctx.market_up,
        ctx.market_down,
        ctx.previous_strength_tag,
    );
    pt.strength = strength_pt;

    evaluate_live_signal_from_point(
        code,
        market,
        name,
        Some(&pt),
        deep,
        total_bars,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        prepared.is_for_today(&ctx.today_date) && prepared.has_today_bar,
        position.and_then(|p| HoldingState::from_days(&tail.position_days, p)),
        position,
        Some(strength_ctx),
        eff_vr,
        ctx,
        now_ts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_live_signal_from_base(
    code: &str,
    market: &str,
    name: &str,
    prepared: &PreparedLiveHistory,
    quote: &Quote,
    best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    oos_win_rate: f64,
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let is_etf = prepared.is_etf || is_cn_etf(code, market);
    evaluate_live_signal_from_base_inner(
        code,
        market,
        name,
        prepared,
        quote,
        best_strategy,
        confidence,
        win_rate,
        win_rate,
        oos_win_rate,
        is_etf,
        active_open_trade,
        position,
        ctx,
        now_ts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_live_signal_raw_with_context(
    code: &str,
    market: &str,
    name: &str,
    historical_bars: &[KLineData],
    bench_bars: Option<&[KLineData]>,
    industry_bars: Option<&[KLineData]>,
    is_etf: bool,
    quote: &Quote,
    best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    shrunk_win_rate: f64,
    oos_win_rate: f64,
    _active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let bars = merge_live_daily_bars(historical_bars, quote, &ctx.today_date);
    let n = bars.len();
    if n == 0 || (n < 62 && position.is_none()) || !quote.price.is_finite() || quote.price <= 0.0 {
        return evaluate_live_signal_from_point(
            code,
            market,
            name,
            None,
            DeepPullbackState::default(),
            n,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            false,
            None,
            position,
            None,
            ctx.volume_ratio,
            ctx,
            now_ts,
        );
    }
    let ind = IndicatorSeries::compute(&bars);
    let last = n - 1;
    let (mut deep, history) = position_days(
        &bars[..last],
        &ind.ma5,
        &ind.ma10,
        &ind.pullback_days,
        &ind.pullback_depth_pct,
        &ind.n_low,
        &ind.atr14,
    );
    let b = &bars[last];
    deep.step(ind.pullback_days[last], ind.pullback_depth_pct[last], b.close, b.high, b.low, ind.ma5[last]);
    let eff_vwap = ctx
        .intraday
        .as_ref()
        .and_then(|s| s.vwap)
        .or(ctx.vwap);
    let above_vwap = eff_vwap
        .filter(|&v| v.is_finite() && v > 0.0)
        .map(|v| quote.price >= v);
    let mut pt =
        EvalPoint::from_series(&bars, &ind, last, StrengthPoint::default(), is_etf, above_vwap);
    let eff_vr = resolve_eff_vol_ratio(
        ctx.volume_ratio,
        quote.volume,
        pt.vol_ma5_prev,
        ctx.vol_progress,
    );
    let ind_bars = if is_etf { None } else { industry_bars };
    let strength_tail = StrengthLiveTail::from_prior(&bars[..last], bench_bars, ind_bars, is_etf);
    let (strength_pt, strength_ctx) = strength_tail.eval_live(
        code,
        quote,
        pt.ma20,
        pt.atr_pct,
        eff_vr,
        above_vwap,
        ctx.benchmark_live_pct,
        if is_etf {
            None
        } else {
            ctx.industry_name.as_deref()
        },
        if is_etf { None } else { ctx.industry_live_pct },
        if is_etf { None } else { ctx.industry_d5 },
        if is_etf { None } else { ctx.industry_d20 },
        ctx.phase,
        ctx.allow_sector_lag,
        ctx.market_up,
        ctx.market_down,
        ctx.previous_strength_tag,
    );
    pt.strength = strength_pt;

    evaluate_live_signal_from_point(
        code,
        market,
        name,
        Some(&pt),
        deep,
        n,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        historical_bars.iter().any(|b| day_key(&b.date) == ctx.today_date && b.volume > 0),
        position.and_then(|p| HoldingState::from_days(&history, p)),
        position,
        Some(strength_ctx),
        eff_vr,
        ctx,
        now_ts,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_live_signal_raw(
    code: &str,
    market: &str,
    name: &str,
    historical_bars: &[KLineData],
    quote: &Quote,
    best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    oos_win_rate: f64,
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let is_etf = is_cn_etf(code, market);
    evaluate_live_signal_raw_with_context(
        code,
        market,
        name,
        historical_bars,
        None,
        None,
        is_etf,
        quote,
        best_strategy,
        confidence,
        win_rate,
        win_rate,
        oos_win_rate,
        active_open_trade,
        position,
        ctx,
        now_ts,
    )
}

#[inline]
fn profile_signal_params<'a>(
    code: &str,
    market: &str,
    profile: Option<&'a StockStrategyProfile>,
) -> (
    StrategyId,
    ConfidenceLevel,
    f64,
    f64,
    f64,
    bool,
    Option<&'a ActiveOpenTradeSnapshot>,
) {
    match profile {
        Some(p) => (
            StrategyId::TrendPullback,
            p.confidence,
            p.win_rate,
            p.shrunk_win_rate,
            p.oos_win_rate,
            p.is_etf || is_cn_etf(code, market),
            p.best_eval().and_then(|e| e.active_open_trade.as_ref()),
        ),
        None => (
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            0.0,
            0.0,
            0.0,
            is_cn_etf(code, market),
            None,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_symbol_signal_from_base(
    debouncer: &mut SignalDebouncer,
    key: &str,
    code: &str,
    market: &str,
    name: &str,
    prepared: &PreparedLiveHistory,
    quote: &Quote,
    profile: Option<&StockStrategyProfile>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
    immediate: bool,
) -> LiveSignal {
    let (best_strategy, confidence, win_rate, shrunk_win_rate, oos_win_rate, is_etf, active_open) =
        profile_signal_params(code, market, profile);
    let raw = evaluate_live_signal_from_base_inner(
        code,
        market,
        name,
        prepared,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        active_open,
        position,
        ctx,
        now_ts,
    );
    if immediate {
        debouncer.apply_immediate(key, raw)
    } else {
        debouncer.update(key, raw)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_symbol_signal_debounced(
    debouncer: &mut SignalDebouncer,
    key: &str,
    code: &str,
    market: &str,
    name: &str,
    bars: &[KLineData],
    quote: &Quote,
    profile: Option<&StockStrategyProfile>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
    immediate: bool,
) -> LiveSignal {
    let (best_strategy, confidence, win_rate, shrunk_win_rate, oos_win_rate, is_etf, active_open) =
        profile_signal_params(code, market, profile);
    let raw = evaluate_live_signal_raw_with_context(
        code,
        market,
        name,
        bars,
        None,
        None,
        is_etf,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        active_open,
        position,
        ctx,
        now_ts,
    );
    if immediate {
        debouncer.apply_immediate(key, raw)
    } else {
        debouncer.update(key, raw)
    }
}

/// 盘中防闪烁确认状态机。
#[derive(Debug, Default)]
pub struct SignalDebouncer {
    entries: HashMap<String, DebounceEntry>,
    confirm_ticks: u8,
    cooldown_secs: i64,
}

#[derive(Debug, Clone)]
struct DebounceEntry {
    confirmed: LiveSignal,
    pending_kind: Option<SignalKind>,
    pending_streak: u8,
    last_transition_ts: i64,
}

impl SignalDebouncer {
    pub fn new(confirm_ticks: u8, cooldown_secs: i64) -> Self {
        Self {
            entries: HashMap::new(),
            confirm_ticks: confirm_ticks.max(1),
            cooldown_secs: cooldown_secs.max(0),
        }
    }

    pub fn apply_immediate(&mut self, key: &str, signal: LiveSignal) -> LiveSignal {
        let ts = signal.updated_at;
        self.entries.insert(
            key.to_string(),
            DebounceEntry {
                confirmed: signal.clone(),
                pending_kind: None,
                pending_streak: 0,
                last_transition_ts: ts,
            },
        );
        signal
    }

    pub fn update(&mut self, key: &str, raw: LiveSignal) -> LiveSignal {
        if raw.kind == SignalKind::StopLoss || self.entries.get(key).is_some_and(|e|
            raw.has_position != e.confirmed.has_position
            || (e.confirmed.kind == SignalKind::Buy && raw.kind != SignalKind::Buy))
        {
            return self.apply_immediate(key, raw);
        }
        let Some(entry) = self.entries.get_mut(key) else {
            return self.apply_immediate(key, raw);
        };

        if raw.kind == entry.confirmed.kind {
            entry.confirmed = raw.clone();
            entry.pending_kind = None;
            entry.pending_streak = 0;
            return raw;
        }

        let required_streak = match raw.kind {
            SignalKind::StopLoss => 1,
            SignalKind::Buy | SignalKind::Sell | SignalKind::WatchBuy => self.confirm_ticks,
            SignalKind::Neutral | SignalKind::Hold => {
                if entry.confirmed.kind.is_actionable()
                    && (raw.updated_at - entry.last_transition_ts) < self.cooldown_secs
                {
                    self.confirm_ticks
                } else {
                    2
                }
            }
        };

        if entry.pending_kind == Some(raw.kind) {
            entry.pending_streak = entry.pending_streak.saturating_add(1);
        } else {
            entry.pending_kind = Some(raw.kind);
            entry.pending_streak = 1;
        }

        if entry.pending_streak >= required_streak {
            entry.confirmed = raw.clone();
            entry.pending_kind = None;
            entry.pending_streak = 0;
            entry.last_transition_ts = raw.updated_at;
            raw
        } else {
            let mut held = entry.confirmed.clone();
            held.current_price = raw.current_price;
            held.position_pnl_pct = raw.position_pnl_pct;
            held.volume_ratio = raw.volume_ratio;
            held.vwap_diff_pct = raw.vwap_diff_pct;
            held.strength_context = raw.strength_context;
            held.stage = raw.stage;
            held.intraday_tag = raw.intraday_tag;
            held.pullback_days = raw.pullback_days;
            held.pullback_depth_pct = raw.pullback_depth_pct;
            held.n_stop_price = raw.n_stop_price;
            held.updated_at = raw.updated_at;
            entry.confirmed = held.clone();
            held
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Duration, NaiveDate, Weekday};

    fn make_uptrend_bars(count: usize, end_inclusive: NaiveDate) -> Vec<KLineData> {
        let mut dates = Vec::with_capacity(count);
        let mut d = end_inclusive;
        while dates.len() < count {
            if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                dates.push(d.format("%Y-%m-%d").to_string());
            }
            d -= Duration::days(1);
        }
        dates.reverse();

        let mut price = 10.0f64;
        dates
            .into_iter()
            .map(|date| {
                let prev = price;
                price = (price * 1.008).max(2.0);
                KLineData {
                    date,
                    open: prev * 0.997,
                    high: price * 1.006,
                    low: prev * 0.996,
                    close: price,
                    volume: 120_000,
                    turnover: price * 120_000.0,
                }
            })
            .collect()
    }

    fn make_uptrend_pullback_bars(count: usize, end_inclusive: NaiveDate) -> Vec<KLineData> {
        let mut dates = Vec::with_capacity(count);
        let mut d = end_inclusive;
        while dates.len() < count {
            if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                dates.push(d.format("%Y-%m-%d").to_string());
            }
            d -= Duration::days(1);
        }
        dates.reverse();

        let mut price = 10.0f64;
        dates
            .into_iter()
            .enumerate()
            .map(|(i, date)| {
                let (ret, vol) = if i >= count - 7 {
                    // 7-day pullback (~-8% from peak) into golden zone
                    (-0.012, 75_000u64)
                } else {
                    (0.008, 120_000u64)
                };
                let prev = price;
                price = (price * (1.0 + ret)).max(2.0);
                let open = prev * if ret >= 0.0 { 0.997 } else { 1.002 };
                let high = open.max(price) * 1.006;
                let low = open.min(price) * 0.994;
                KLineData {
                    date,
                    open,
                    high,
                    low,
                    close: price,
                    volume: vol,
                    turnover: price * vol as f64,
                }
            })
            .collect()
    }

    fn dummy_signal(kind: SignalKind, ts: i64, price: f64) -> LiveSignal {
        LiveSignal {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            name: "贵州茅台".to_string(),
            kind,
            strategy: StrategyId::TrendPullback,
            strategy_name: StrategyId::TrendPullback.display_name().to_string(),
            confidence: ConfidenceLevel::High,
            win_rate: 68.0,
            shrunk_win_rate: 61.0,
            oos_win_rate: 60.0,
            is_etf: false,
            score: 85,
            current_price: price,
            reference_price: Some(1500.0),
            stop_loss_price: Some(1450.0),
            target_price: Some(1600.0),
            volume_ratio: Some(0.9),
            vwap_diff_pct: Some(0.2),
            market_regime: MarketRegime::Bullish,
            position_pnl_pct: None,
            has_position: false,
            reason: "test".to_string(),
            badge_text: "买·1h均".to_string(),
            strength_context: None,
            factors: vec![],
            stage: StockStage::PullbackReady,
            intraday_tag: None,
            pullback_days: 7,
            pullback_depth_pct: 8.0,
            n_stop_price: Some(1450.0),
            updated_at: ts,
        }
    }

    #[test]
    fn debouncer_prevents_single_tick_flicker() {
        let mut d = SignalDebouncer::new(3, 30);
        let key = "CN:sh600519";
        assert_eq!(d.update(key, dummy_signal(SignalKind::Neutral, 100, 1500.0)).kind, SignalKind::Neutral);
        assert_eq!(d.update(key, dummy_signal(SignalKind::Buy, 102, 1501.0)).kind, SignalKind::Neutral);
        assert_eq!(d.update(key, dummy_signal(SignalKind::Buy, 104, 1502.0)).kind, SignalKind::Neutral);
        assert_eq!(d.update(key, dummy_signal(SignalKind::Buy, 106, 1503.0)).kind, SignalKind::Buy);
        // An invalidated buy is withdrawn immediately.
        let s4 = d.update(key, dummy_signal(SignalKind::Neutral, 108, 1502.5));
        assert_eq!(s4.kind, SignalKind::Neutral);
        assert_eq!(s4.current_price, 1502.5);
        let mut held = dummy_signal(SignalKind::Hold, 110, 1490.0);
        held.has_position = true;
        assert_eq!(d.update(key, held.clone()).kind, SignalKind::Hold);
        held.kind = SignalKind::StopLoss;
        assert_eq!(d.update(key, held).kind, SignalKind::StopLoss);
    }

    #[test]
    fn stock_position_validated_new_enforces_stop_loss_price_bound() {
        let pos = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            1500.0,
            Some(100.0),
            Some(5.0),
            Some(20.0),
            Some(1420.5),
            "2026-12-22T10:00:00".into(),
        )
        .unwrap();
        assert_eq!(pos.stop_loss_price, Some(1420.5));

        let bad_stop = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            1500.0,
            None,
            None,
            None,
            Some(-1.0),
            "2026-12-22T10:00:00".into(),
        )
        .unwrap();
        assert_eq!(bad_stop.stop_loss_price, None);
    }

    #[test]
    fn pullback_ready_fires_intraday_buy_watch_and_traps() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let bars = make_uptrend_pullback_bars(130, fri);
        let last_c = bars.last().unwrap().close;
        let q = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 1.03,
            change: last_c * 0.03,
            change_pct: 3.0,
            open: last_c * 0.995,
            high: last_c * 1.035,
            low: last_c * 0.992,
            volume: 80_000,
            turnover: 80_000.0 * last_c,
            turnover_rate: Some(1.2),
            timestamp: 1_765_000_000,
        };

        // Moderate volume + 1h VWAP uptrend -> Buy 买·1h均
        let ctx_buy = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Neutral),
            volume_ratio: Some(1.05),
            intraday: Some(IntradayPatternSnapshot {
                vwap: Some(last_c * 1.002),
                bar_count: 65,
                vwap_1h_uptrend: true,
                vwap_1h_triggered_today: true,
                vwap_1h_minutes: 62,
                ..IntradayPatternSnapshot::default()
            }),
            ..IntradayContext::default()
        };
        let sig = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::Low, 0.0, 0.0, None, None, &ctx_buy, 100,
        );
        assert_eq!(sig.stage, StockStage::PullbackReady);
        assert_eq!(sig.kind, SignalKind::Buy);
        assert_eq!(sig.badge_text, "买·1h均");
        assert!(sig.reason.contains("震荡区建议减半仓"));

        assert!(sig.n_stop_price.is_some());
        assert_eq!(sig.stop_loss_price, sig.n_stop_price);
        for (price, minutes) in [(q.price, 59), (last_c * 1.002, 65)] {
            let mut current = q.clone();
            current.price = price;
            current.change = price - last_c;
            let mut ctx = ctx_buy.clone();
            ctx.intraday.as_mut().unwrap().bar_count = minutes;
            let watch = evaluate_live_signal_raw(
                "sh600519",
                "CN",
                "测试股",
                &bars,
                &current,
                StrategyId::TrendPullback,
                ConfidenceLevel::Low,
                0.0,
                0.0,
                None,
                None,
                &ctx,
                100,
            );
            assert_ne!(watch.kind, SignalKind::Buy);
        }

        // Heavy volume + 1h VWAP uptrend without retest -> WatchBuy 等踩均价
        let ctx_wait = IntradayContext {
            volume_ratio: Some(1.55),
            ..ctx_buy.clone()
        };
        let sig_wait = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::Low, 0.0, 0.0, None, None, &ctx_wait, 100,
        );
        assert_eq!(sig_wait.kind, SignalKind::WatchBuy);
        assert_eq!(sig_wait.badge_text, "等踩均价");

        // Heavy volume + retest held -> Buy 买·放量踩
        let ctx_retest = IntradayContext {
            volume_ratio: Some(1.55),
            intraday: Some(IntradayPatternSnapshot {
                vwap: Some(last_c * 1.002),
                bar_count: 80,
                vwap_1h_uptrend: true,
                vwap_1h_triggered_today: true,
                vwap_1h_retest_held: true,
                ..IntradayPatternSnapshot::default()
            }),
            ..ctx_buy.clone()
        };
        let sig_retest = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::Low, 0.0, 0.0, None, None, &ctx_retest, 100,
        );
        assert_eq!(sig_retest.kind, SignalKind::Buy);
        assert_eq!(sig_retest.badge_text, "买·放量踩");

        // Trap blocks buy
        let ctx_trap = IntradayContext {
            intraday: Some(IntradayPatternSnapshot {
                rally_vol_trap: true,
                ..IntradayPatternSnapshot::default()
            }),
            ..ctx_buy
        };
        let sig_trap = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::Low, 0.0, 0.0, None, None, &ctx_trap, 100,
        );
        assert_eq!(sig_trap.kind, SignalKind::Neutral);
        assert_eq!(sig_trap.badge_text, "冲高套牢");
    }

    #[test]
    fn pullback_ready_blocks_intraday_chase_above_5pct() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let mut bars = make_uptrend_pullback_bars(130, fri);
        // Deepen the 7-day pullback to ~-13% so a +5.8% surge still leaves dd >= 7% (PullbackReady)
        let n = bars.len();
        let mut p = bars[n - 8].close;
        for b in &mut bars[n - 7..n] {
            p *= 0.980;
            b.open = p * 1.005;
            b.high = p * 1.010;
            b.low = p * 0.995;
            b.close = p;
        }
        let last_c = bars.last().unwrap().close;
        let q_chase = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 1.058,
            change: last_c * 0.058,
            change_pct: 5.8,
            open: last_c * 1.005,
            high: last_c * 1.060,
            low: last_c * 1.002,
            volume: 95_000,
            turnover: 95_000.0 * last_c * 1.058,
            turnover_rate: Some(1.5),
            timestamp: 1_765_000_000,
        };
        let ctx_chase = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            volume_ratio: Some(1.1),
            intraday: Some(IntradayPatternSnapshot {
                vwap: Some(last_c * 1.03),
                bar_count: 80,
                vwap_1h_uptrend: false,
                vwap_1h_triggered_today: true,
                vwap_1h_retest_held: true,
                ..IntradayPatternSnapshot::default()
            }),
            ..IntradayContext::default()
        };
        let sig_chase = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q_chase,
            StrategyId::TrendPullback, ConfidenceLevel::Low, 0.0, 0.0, None, None, &ctx_chase, 100,
        );
        assert_eq!(sig_chase.stage, StockStage::PullbackReady);
        assert_eq!(sig_chase.kind, SignalKind::Neutral);
        assert_eq!(sig_chase.badge_text, "涨超5不追");
    }

    #[test]
    fn held_position_handles_n_stop_ma10_drop_and_reverse_t() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let bars = make_uptrend_pullback_bars(130, fri);
        let last_c = bars.last().unwrap().close;
        let q = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 0.99,
            change: -last_c * 0.01,
            change_pct: -1.0,
            open: last_c,
            high: last_c * 1.04,
            low: last_c * 0.985,
            volume: 100_000,
            turnover: 100_000.0 * last_c,
            turnover_rate: Some(1.0),
            timestamp: 100,
        };
        // Explicit stop_loss_price triggers 破N止损
        let pos_stop = StockPosition {
            code: "sh600519".into(),
            market: "CN".into(),
            cost_price: last_c * 1.02,
            quantity: Some(100.0),
            stop_loss_pct: None,
            take_profit_pct: None,
            stop_loss_price: Some(last_c * 0.995),
            entry_date: None,
            auto_stop_price: None,
            partial_tp_done: false,
            updated_at: "2026-12-21".into(),
        };
        let ctx = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            ..IntradayContext::default()
        };
        let s_stop = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_stop), &ctx, 100,
        );
        assert_eq!(s_stop.kind, SignalKind::StopLoss);
        assert_eq!(s_stop.badge_text, "破N止损");

        // A user-defined stop remains actionable without enough bars for a trend.
        let empty = PreparedLiveHistory::from_historical(&[], &ctx.today_date);
        let short = evaluate_live_signal_from_base(
            "sh600519",
            "CN",
            "测试股",
            &empty,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            0.0,
            0.0,
            None,
            Some(&pos_stop),
            &ctx,
            100,
        );
        assert_eq!(short.kind, SignalKind::StopLoss);

        let mut tracked = pos_stop.clone();
        tracked.auto_stop_price = tracked.stop_loss_price.take();
        tracked.entry_date = Some(ctx.today_date.clone());
        let first_day = evaluate_live_signal_raw(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            60.0,
            60.0,
            None,
            Some(&tracked),
            &ctx,
            100,
        );
        assert_eq!(first_day.kind, SignalKind::Hold);
        assert_eq!(first_day.badge_text, "触止·T+1");
        tracked.entry_date = Some("2026-12-18".into());
        let prep = PreparedLiveHistory::from_historical(&bars, &ctx.today_date);
        tracked.freeze_entry_low(&prep);
        assert_eq!(tracked.auto_stop_price, pos_stop.stop_loss_price);
        let next_day = evaluate_live_signal_from_base(
            "sh600519",
            "CN",
            "测试股",
            &prep,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            60.0,
            60.0,
            None,
            Some(&tracked),
            &ctx,
            100,
        );
        assert_eq!(next_day.kind, SignalKind::StopLoss);
        assert_eq!(next_day.n_stop_price, next_day.stop_loss_price);

        let mut recent = tracked.clone();
        recent.auto_stop_price = Some(last_c * 0.987);
        recent.updated_at = "2026-12-18".into();
        let live_ctx = IntradayContext {
            intraday: Some(IntradayPatternSnapshot { bar_count: 45, ..IntradayPatternSnapshot::default() }),
            ..ctx.clone()
        };
        let recovered = evaluate_live_signal_from_base(
            "sh600519",
            "CN",
            "测试股",
            &prep,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            60.0,
            60.0,
            None,
            Some(&recent),
            &live_ctx,
            100,
        );
        assert_eq!(recovered.kind, SignalKind::StopLoss);
        assert!(recovered.reason.contains("盘中曾触及"));

        // The fifth session counts only with a completed bar or actual intraday data.
        let weak = StockPosition {
            cost_price: bars[bars.len() - 5].close,
            entry_date: Some(bars[bars.len() - 5].date.clone()),
            stop_loss_price: Some(last_c * 0.85),
            ..pos_stop.clone()
        };
        let check_weak = |context: &IntradayContext, now_ts| {
            evaluate_live_signal_from_base(
                "sh600519",
                "CN",
                "测试股",
                &prep,
                &q,
                StrategyId::TrendPullback,
                ConfidenceLevel::High,
                60.0,
                60.0,
                None,
                Some(&weak),
                context,
                now_ts,
            )
        };
        assert_eq!(check_weak(&live_ctx, 7 * 3600 - 1).kind, SignalKind::Hold);
        assert_eq!(check_weak(&ctx, 7 * 3600).kind, SignalKind::Hold);
        assert_eq!(check_weak(&live_ctx, 7 * 3600).badge_text, "未启动退");

        // Sustained 1h drop below MA10 when position was entered at/above MA10 (armed)
        let pos_ma10 = StockPosition {
            cost_price: last_c * 1.06,
            entry_date: Some(bars[bars.len() - 15].date.clone()),
            stop_loss_price: Some(last_c * 0.85),
            ..pos_stop.clone()
        };
        let ctx_ma10 = IntradayContext {
            intraday: Some(IntradayPatternSnapshot {
                sustained_drop_1h_below_ma10: true,
                weak_below_ma10_mins: 65,
                ..IntradayPatternSnapshot::default()
            }),
            ..ctx.clone()
        };
        let s_ma10 = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_ma10), &ctx_ma10, 100,
        );
        assert_eq!(s_ma10.kind, SignalKind::Sell);
        assert_eq!(s_ma10.badge_text, "破10卖");

        // Fresh pullback buy entered well below MA10 must NOT falsely fire 破10卖 while above N-stop
        let pos_pullback_below_ma10 = StockPosition {
            cost_price: last_c,
            stop_loss_price: Some(last_c * 0.92),
            ..pos_stop.clone()
        };
        let s_pb_hold = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_pullback_below_ma10), &ctx_ma10, 100,
        );
        assert_eq!(s_pb_hold.kind, SignalKind::Hold);

        // Reverse-T high sell when profitable in dual uptrend
        let pos_profit = StockPosition {
            cost_price: last_c * 0.88,
            stop_loss_price: Some(last_c * 0.80),
            ..pos_stop
        };
        let ctx_rt = IntradayContext {
            intraday: Some(IntradayPatternSnapshot {
                reverse_t_high_sell: true,
                ..IntradayPatternSnapshot::default()
            }),
            ..ctx
        };
        let s_rt = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_profit), &ctx_rt, 100,
        );
        assert_eq!(s_rt.kind, SignalKind::Sell);
        assert_eq!(s_rt.badge_text, "反T高抛");
    }

    fn live_auto_tp1(bars: &[KLineData], quote: &Quote, cost: f64, is_etf: bool) -> (f64, f64) {
        let merged = merge_live_daily_bars(bars, quote, "2026-12-21");
        let ind = IndicatorSeries::compute(&merged);
        let last = merged.len() - 1;
        let live_atr = ind.atr14[last]
            .unwrap_or(cost * if is_etf { 0.018 } else { 0.025 })
            .max(cost * if is_etf { 0.005 } else { 0.010 });
        let auto_tp1 = compute_partial_tp1_price(cost, live_atr, is_etf);
        let tp1_pct = ((auto_tp1 - cost) / cost) * 100.0;
        (auto_tp1, tp1_pct)
    }

    #[test]
    fn held_position_partial_tp1_and_runner_hold() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        // Keep the last completed bar above MA10 so 持·守10 is not masked by 破10观察.
        let bars = make_uptrend_bars(130, fri);
        let last_c = bars.last().unwrap().close;
        let ctx = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            ..IntradayContext::default()
        };

        // Inside [tp1_pct, tp1_pct+4%] -> 止盈减4成
        let cost_tp1 = last_c * 0.94;
        let q_tp1 = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c,
            change: last_c * 0.004,
            change_pct: 0.4,
            open: last_c * 0.997,
            high: last_c * 1.006,
            low: last_c * 0.994,
            volume: 90_000,
            turnover: 90_000.0 * last_c,
            turnover_rate: Some(1.0),
            timestamp: 100,
        };
        let (_tp1_px, tp1_pct) = live_auto_tp1(&bars, &q_tp1, cost_tp1, false);
        let pnl_tp1 = ((q_tp1.price - cost_tp1) / cost_tp1) * 100.0;
        assert!(
            pnl_tp1 >= tp1_pct && pnl_tp1 <= tp1_pct + 4.0,
            "fixture pnl {:.2} should sit in [{:.2}, {:.2}]",
            pnl_tp1,
            tp1_pct,
            tp1_pct + 4.0
        );
        let pos_tp1 = StockPosition {
            code: "sh600519".into(),
            market: "CN".into(),
            cost_price: cost_tp1,
            quantity: Some(100.0),
            stop_loss_pct: None,
            take_profit_pct: None,
            stop_loss_price: Some(cost_tp1 * 0.90),
            entry_date: None,
            auto_stop_price: None,
            partial_tp_done: false,
            updated_at: "2026-12-21".into(),
        };
        let s_tp1 = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q_tp1,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_tp1), &ctx, 100,
        );
        assert_eq!(s_tp1.kind, SignalKind::Sell);
        assert_eq!(s_tp1.badge_text, "止盈减4成");
        assert_eq!(s_tp1.intraday_tag.as_deref(), Some("达一目标"));

        let reduced = StockPosition { partial_tp_done: true, ..pos_tp1.clone() };
        let remaining = evaluate_live_signal_raw(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            &q_tp1,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            60.0,
            60.0,
            None,
            Some(&reduced),
            &ctx,
            100,
        );
        assert_eq!(remaining.kind, SignalKind::Hold);
        assert_eq!(remaining.target_price, None);
        assert_eq!(remaining.stop_loss_price, Some(round4(cost_tp1 * 0.985)));

        // Far beyond target: do not assume the user reduced their position.
        let cost_run = last_c * 0.86;
        let q_run = q_tp1.clone();
        let (_tp1_run, tp1_run_pct) = live_auto_tp1(&bars, &q_run, cost_run, false);
        let pnl_run = ((q_run.price - cost_run) / cost_run) * 100.0;
        assert!(
            pnl_run > tp1_run_pct + 4.0,
            "runner pnl {:.2} should exceed {:.2}",
            pnl_run,
            tp1_run_pct + 4.0
        );
        let pos_run = StockPosition {
            cost_price: cost_run,
            stop_loss_price: Some(cost_run * 0.90),
            ..pos_tp1.clone()
        };
        let s_run = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q_run,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_run), &ctx, 100,
        );
        assert_eq!(s_run.kind, SignalKind::Hold);
        assert_eq!(s_run.badge_text, "待确认减仓");
        assert_eq!(s_run.intraday_tag.as_deref(), Some("过一目标"));

        // Explicit take_profit_pct still triggers full 止盈
        let pos_custom = StockPosition {
            cost_price: cost_tp1,
            take_profit_pct: Some((tp1_pct - 0.4).max(1.0)),
            stop_loss_price: Some(cost_tp1 * 0.90),
            ..pos_tp1
        };
        let s_custom = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q_tp1,
            StrategyId::TrendPullback, ConfidenceLevel::High, 60.0, 60.0, None, Some(&pos_custom), &ctx, 100,
        );
        assert_eq!(s_custom.kind, SignalKind::Sell);
        assert_eq!(s_custom.badge_text, "止盈");
    }

    #[test]
    fn prepared_live_history_matches_raw_signal() {
        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let bars = make_uptrend_pullback_bars(130, fri);
        let last_c = bars.last().unwrap().close;
        let q = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 1.008,
            change: last_c * 0.008,
            change_pct: 0.8,
            open: last_c * 0.996,
            high: last_c * 1.012,
            low: last_c * 0.993,
            volume: 95_000,
            turnover: 95_000.0 * last_c,
            turnover_rate: Some(1.1),
            timestamp: 100,
        };
        let ctx = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            volume_ratio: Some(1.05),
            ..IntradayContext::default()
        };
        let raw = evaluate_live_signal_raw(
            "sh600519", "CN", "测试股", &bars, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 65.0, 60.0, None, None, &ctx, 100,
        );
        let prep = PreparedLiveHistory::from_historical(&bars, "2026-12-21");
        let fast = evaluate_live_signal_from_base(
            "sh600519", "CN", "测试股", &prep, &q,
            StrategyId::TrendPullback, ConfidenceLevel::High, 65.0, 60.0, None, None, &ctx, 100,
        );
        assert_eq!(raw.kind, fast.kind);
        assert_eq!(raw.stage, fast.stage);
        assert_eq!(raw.badge_text, fast.badge_text);
        assert_eq!(raw.pullback_days, fast.pullback_days);
        assert_eq!(raw.pullback_depth_pct, fast.pullback_depth_pct);
        assert_eq!(raw.n_stop_price, fast.n_stop_price);
        assert_eq!(raw.reason, fast.reason);

        let mut position = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            last_c,
            None,
            None,
            None,
            None,
            ctx.today_date.clone(),
        )
        .unwrap()
        .with_tracking(Some(bars.last().unwrap().date.clone()), None, false)
        .unwrap();
        position.freeze_entry_low(&prep);
        assert!(position.auto_stop_price.is_some());
        let held = evaluate_live_signal_raw(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            65.0,
            60.0,
            None,
            Some(&position),
            &ctx,
            100,
        );
        let cached = evaluate_live_signal_from_base(
            "sh600519",
            "CN",
            "测试股",
            &prep,
            &q,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            65.0,
            60.0,
            None,
            Some(&position),
            &ctx,
            100,
        );
        assert_eq!(held.kind, cached.kind);
        assert_eq!(held.reason, cached.reason);
        assert_eq!(held.n_stop_price, position.auto_stop_price.map(round4));
        assert_eq!(held.stop_loss_price, cached.stop_loss_price);
        assert_eq!(held.target_price, cached.target_price);
        assert!(position.with_tracking(Some("2026-12-22".into()), None, false).is_err());
    }
}
