use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::{KLineData, MinuteData, Quote, RadarPhase};
use super::StockStrategyProfile;
use super::backtest::{round2, round4, ActiveOpenTradeSnapshot, ConfidenceLevel};
use super::indicators::{
    atr_tail_state, bollinger, macd_tail_state, parse_iso_week, prev_sma_next, rolling_percentile,
    rsi_from_avgs, rsi_tail_avgs, sma, true_range, ActiveSupportTail, IndicatorSeries,
    MacdTailState,
};
use super::regime::{adjust_regime_intraday, day_key, MarketRegime};
use super::strength::{StrengthContext, StrengthLiveTail, StrengthPoint, StrengthTag};
use super::templates::{
    evaluate_entry_point, evaluate_exit_point, EvalPoint, ExitReason, FactorScore, OpenTradeState,
    StrategyId,
};
use super::universe::is_cn_etf;

/// Daily MA periods used for nearby-MA detection across desktop, server, and `PreparedLiveHistory`.
pub const NEARBY_MA_PERIODS: [u32; 6] = [5, 10, 20, 30, 60, 120];

/// 用户手工录入的个股持仓（可选，用于融合真实成本价与自定义止盈止损卖点）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockPosition {
    pub code: String,
    pub market: String,
    pub cost_price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,
    /// 自定义止损百分比（正数，如 `5.0` 表示跌 5% 止损）；未填时走策略 ATR 止损
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_pct: Option<f64>,
    /// 自定义止盈百分比（正数，如 `12.0` 表示涨 12% 止盈）；未填时走策略目标/移动止盈
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<f64>,
    #[serde(default)]
    pub updated_at: String,
}

impl StockPosition {
    /// Construct and validate a user-entered position with unified bounds across desktop & server:
    /// - `cost_price`: finite and `> 0`
    /// - `quantity`: kept only when finite and `> 0`
    /// - `stop_loss_pct`: kept only when finite and in `(0, 50]`
    /// - `take_profit_pct`: kept only when finite and in `(0, 300]`
    pub fn validated_new(
        code: String,
        market: String,
        cost_price: f64,
        quantity: Option<f64>,
        stop_loss_pct: Option<f64>,
        take_profit_pct: Option<f64>,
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
            updated_at,
        })
    }
}

/// Compute volume-weighted average price (VWAP) strictly for bars matching `today_date` (`YYYY-MM-DD`).
///
/// Intraday minute APIs return a multi-day rolling window; filtering by `day_key(&b.time) == today_date`
/// prevents yesterday's session from polluting today's VWAP.
pub fn compute_intraday_vwap(bars: &[MinuteData], today_date: &str) -> Option<f64> {
    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;
    for b in bars {
        if day_key(&b.time) != today_date {
            continue;
        }
        if b.price.is_finite() && b.price > 0.0 && b.volume > 0 {
            let v = b.volume as f64;
            sum_pv += b.price * v;
            sum_v += v;
        }
    }
    (sum_v > 0.0).then_some(sum_pv / sum_v)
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

/// Remove the trailing historical bar when the second-to-last close matches `prev_close` within 0.1%
/// (i.e. the quote has frozen on the prior trading day on weekends/pre-open while the K-line feed
/// already includes that day's bar). Shared by `merge_live_daily_bars` and server `compute_nearby_ma`.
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
    /// 推荐买点（高/中置信策略条件满足且通过大盘/量比/VWAP 过滤与防抖确认）
    Buy,
    /// 临近买点（接近关键支撑/突破位，或受大盘冰点/追高偏离降级观察）
    WatchBuy,
    /// 推荐卖点 / 止盈
    Sell,
    /// 破位止损警示（最高优先级风控）
    StopLoss,
    /// 持仓跟踪中（已录入持仓或最近模拟买点跟踪中，尚未触发卖点）
    Hold,
    /// 观望 / 无信号
    Neutral,
}

impl SignalKind {
    pub fn is_actionable(self) -> bool {
        matches!(
            self,
            SignalKind::Buy | SignalKind::WatchBuy | SignalKind::Sell | SignalKind::StopLoss
        )
    }

    /// 排序权重（数值越大越优先）：止损 > 买点 > 卖点 > 临近买点 > 持仓 > 观望。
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

/// 盘中实时上下文（来自 `MarketSummary`、`VolumeCompare`、候选股分时 VWAP 与实时相对强弱行情）。
#[derive(Debug, Clone)]
pub struct IntradayContext {
    /// 当前北京时间日期 `YYYY-MM-DD`
    pub today_date: String,
    /// 基准大盘指数截至最新交易日的日线环境
    pub benchmark_regime: Option<MarketRegime>,
    /// 市场涨跌家数（来自 `MarketSummary`）
    pub market_up: u32,
    pub market_down: u32,
    /// 个股盘中同分钟今昨量比（来自 `VolumeCompareClient`）
    pub volume_ratio: Option<f64>,
    /// 候选股当日分时累计均价（VWAP）
    pub vwap: Option<f64>,
    /// 当前交易时段相位（盘初 Early 仅观察不发新 Buy，止损/卖出全时段生效）
    pub phase: RadarPhase,
    /// 是否启用「强板掉队」判定与买点降级（通常 10:30 后开启）
    pub allow_sector_lag: bool,
    /// 当前日内累计成交时间进度 `(0, 1]`，用于无 `VolumeCompare` 时的量比兜底估算
    pub vol_progress: f64,
    /// 基准指数实时涨跌幅（%）
    pub benchmark_live_pct: Option<f64>,
    /// 个股主行业名称（ETF 为 None）
    pub industry_name: Option<String>,
    /// 主行业实时涨跌幅（%）
    pub industry_live_pct: Option<f64>,
    /// 主行业近 5 日涨跌幅（%）
    pub industry_d5: Option<f64>,
    /// 主行业近 20 日涨跌幅（%）
    pub industry_d20: Option<f64>,
    /// 上一轮强弱状态标签（用于盘中/尾盘滞回防抖）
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
    /// 历史回测原始胜率（%）
    pub win_rate: f64,
    /// 经验贝叶斯收缩胜率（%）
    #[serde(default)]
    pub shrunk_win_rate: f64,
    /// 样本外回测胜率（%）
    pub oos_win_rate: f64,
    /// 是否为场内 ETF
    #[serde(default)]
    pub is_etf: bool,
    /// 综合条件评分 `[0, 100]`
    pub score: u8,
    pub current_price: f64,
    /// 触发参考价（买点支撑/突破价，或持仓成本价）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_price: Option<f64>,
    /// 建议止损价
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss_price: Option<f64>,
    /// 建议目标止盈价
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_price: Option<f64>,
    /// 实时同分钟量比（如有）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_ratio: Option<f64>,
    /// 相对当日分时均价偏离（%）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vwap_diff_pct: Option<f64>,
    /// 当前大盘状态
    pub market_regime: MarketRegime,
    /// 若已录入持仓，返回实时浮盈亏（%）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_pnl_pct: Option<f64>,
    pub has_position: bool,
    /// 面向用户的一句话核心依据
    pub reason: String,
    /// 用于行情条的极简标签（如 `买·回踩` / `临买` / `卖·止盈` / `止损`）
    pub badge_text: String,
    /// 客观横截面强弱上下文（含 Hold/Neutral/Low 在内始终尽可能挂载）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength_context: Option<StrengthContext>,
    /// 策略连续评分的因子归因明细
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub factors: Vec<FactorScore>,
    /// 更新时间戳（Unix 秒）
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
struct LiveTailState {
    prior_len: usize,
    prev_bar_close: f64,
    close_20_ago: Option<f64>,
    // Exact running-sum prefix states for SMA(5, 10, 20, 30, 60): (sum_after_last, evict_val)
    sma5_state: Option<(f64, f64)>,
    sma10_state: Option<(f64, f64)>,
    sma20_state: Option<(f64, f64)>,
    sma30_state: Option<(f64, f64)>,
    sma60_state: Option<(f64, f64)>,
    prev_ma10: Option<f64>,
    prev_ma20: Option<f64>,
    ma60_prev10: Option<f64>,
    // Exact causal weekly MA tail state
    last_bar_week: (i32, u32),
    last_bar_close: f64,
    completed_tail_3_sum: Option<f64>,
    completed_tail_4_sum: Option<f64>,
    completed_tail_8_sum: Option<f64>,
    completed_tail_9_sum: Option<f64>,
    // Wilder ATR14 & RSI6 / RSI14 tail states
    prev_atr14: Option<f64>,
    atr14_partial_sum: Option<f64>,
    rsi6_avgs: Option<(f64, f64)>,
    rsi14_avgs: Option<(f64, f64)>,
    // MACD(12, 26, 9) tail state
    macd_state: MacdTailState,
    // Bollinger(20, 2.0) last 19 closes
    last_19_closes: [f64; 19],
    has_boll_tail: bool,
    // boll_bw_pct60 state: sorted finite values from m.saturating_sub(59)..m
    prev_boll_bw_pct60: Option<f64>,
    bw_window_59: [f64; 59],
    bw_window_len: u8,
    bw_non_finite_fallback: Option<Vec<Option<f64>>>,
    // Static constants for the live bar
    vol_ma5_prev: Option<f64>,
    vol_ma20_prev: Option<f64>,
    prev_high20_close: Option<f64>,
    // Precomputed sums of trailing (period - 1) closes for NEARBY_MA_PERIODS [5,10,20,30,60,120]
    nearby_ma_sums: [Option<f64>; 6],
    // O(1) causal active support MA tail (last 44 prior bars)
    active_support_tail: ActiveSupportTail,
    // O(1) causal relative strength tail
    strength_tail: StrengthLiveTail,
    is_etf: bool,
}

impl Default for LiveTailState {
    fn default() -> Self {
        Self {
            prior_len: 0,
            prev_bar_close: 0.0,
            close_20_ago: None,
            sma5_state: None,
            sma10_state: None,
            sma20_state: None,
            sma30_state: None,
            sma60_state: None,
            prev_ma10: None,
            prev_ma20: None,
            ma60_prev10: None,
            last_bar_week: (0, 0),
            last_bar_close: 0.0,
            completed_tail_3_sum: None,
            completed_tail_4_sum: None,
            completed_tail_8_sum: None,
            completed_tail_9_sum: None,
            prev_atr14: None,
            atr14_partial_sum: None,
            rsi6_avgs: None,
            rsi14_avgs: None,
            macd_state: MacdTailState::default(),
            last_19_closes: [0.0; 19],
            has_boll_tail: false,
            prev_boll_bw_pct60: None,
            bw_window_59: [0.0; 59],
            bw_window_len: 0,
            bw_non_finite_fallback: None,
            vol_ma5_prev: None,
            vol_ma20_prev: None,
            prev_high20_close: None,
            nearby_ma_sums: [None; 6],
            active_support_tail: ActiveSupportTail::default(),
            strength_tail: StrengthLiveTail::default(),
            is_etf: false,
        }
    }
}

/// Computes `(sma_tail_state, val_at_last, val_at_lookback)` matching `sma()`'s exact running-sum order.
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

#[inline]
fn next_rsi(avgs: Option<(f64, f64)>, prev_close: f64, live_close: f64, period: usize) -> Option<f64> {
    let (avg_gain, avg_loss) = avgs?;
    let delta = live_close - prev_close;
    let gain = delta.max(0.0);
    let loss = (-delta).max(0.0);
    let p = period as f64;
    let ag = (avg_gain * (p - 1.0) + gain) / p;
    let al = (avg_loss * (p - 1.0) + loss) / p;
    Some(rsi_from_avgs(ag, al))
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

        let (sma5_state, _, _) = sma_state_with_lookback(&closes, 5, None);
        let (sma10_state, prev_ma10, _) = sma_state_with_lookback(&closes, 10, None);
        let (sma20_state, prev_ma20, _) = sma_state_with_lookback(&closes, 20, None);
        let (sma30_state, _, _) = sma_state_with_lookback(&closes, 30, None);
        let (sma60_state, _, ma60_prev10) =
            sma_state_with_lookback(&closes, 60, Some(m.saturating_sub(10)));

        let ma10_all = sma(&closes, 10);
        let ma20_all = sma(&closes, 20);
        let ma30_all = sma(&closes, 30);
        let active_support_tail = ActiveSupportTail::from_prior(prior, &ma10_all, &ma20_all, &ma30_all);
        let strength_tail = StrengthLiveTail::from_prior(
            prior,
            bench_bars,
            if is_etf { None } else { industry_bars },
            is_etf,
        );

        // Weekly MA tail state matching `causal_weekly_mas`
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

        let (prev_atr14, atr14_partial_sum) = atr_tail_state(prior, 14);
        let rsi6_avgs = rsi_tail_avgs(&closes, 6);
        let rsi14_avgs = rsi_tail_avgs(&closes, 14);
        let macd_state = macd_tail_state(&closes, 12, 26, 9);

        let mut last_19_closes = [0.0f64; 19];
        let has_boll_tail = m >= 19;
        if has_boll_tail {
            last_19_closes.copy_from_slice(&closes[m - 19..m]);
        }

        let (_, _, _, boll_bw) = bollinger(&closes, 20, 2.0);
        let bw_pct = rolling_percentile(&boll_bw, 60);
        let prev_boll_bw_pct60 = bw_pct[m - 1];

        let tail_bw = &boll_bw[m.saturating_sub(59)..m];
        let mut bw_window_59 = [0.0f64; 59];
        let mut bw_window_len = 0usize;
        let mut has_non_finite = false;
        for &v in tail_bw {
            if let Some(x) = v {
                if x.is_finite() {
                    bw_window_59[bw_window_len] = x;
                    bw_window_len += 1;
                } else {
                    has_non_finite = true;
                }
            }
        }
        let bw_non_finite_fallback = if has_non_finite {
            Some(tail_bw.to_vec())
        } else {
            bw_window_59[..bw_window_len].sort_by(|a, b| a.total_cmp(b));
            None
        };

        let vol_ma5_prev = prev_sma_next(&volumes, 5);
        let vol_ma20_prev = prev_sma_next(&volumes, 20);
        let prev_high20_close = if m >= 20 {
            let mut max_v = f64::NEG_INFINITY;
            for &v in &closes[m - 20..m] {
                if v > max_v {
                    max_v = v;
                }
            }
            max_v.is_finite().then_some(max_v)
        } else {
            None
        };

        let mut nearby_ma_sums = [None; 6];
        for (idx, &period) in NEARBY_MA_PERIODS.iter().enumerate() {
            let need = (period as usize).saturating_sub(1);
            if m >= need {
                nearby_ma_sums[idx] = Some(closes[m - need..].iter().sum());
            }
        }

        Self {
            prior_len: m,
            prev_bar_close: closes[m - 1],
            close_20_ago: (m >= 20).then(|| closes[m - 20]),
            sma5_state,
            sma10_state,
            sma20_state,
            sma30_state,
            sma60_state,
            prev_ma10,
            prev_ma20,
            ma60_prev10,
            last_bar_week: cur_week.unwrap_or((0, 0)),
            last_bar_close: cur_close.unwrap_or(0.0),
            completed_tail_3_sum,
            completed_tail_4_sum,
            completed_tail_8_sum,
            completed_tail_9_sum,
            prev_atr14,
            atr14_partial_sum,
            rsi6_avgs,
            rsi14_avgs,
            macd_state,
            last_19_closes,
            has_boll_tail,
            prev_boll_bw_pct60,
            bw_window_59,
            bw_window_len: bw_window_len as u8,
            bw_non_finite_fallback,
            vol_ma5_prev,
            vol_ma20_prev,
            prev_high20_close,
            nearby_ma_sums,
            active_support_tail,
            strength_tail,
            is_etf,
        }
    }

    #[inline]
    fn eval_point(
        &self,
        quote: &Quote,
        today_week: Option<(i32, u32)>,
        above_vwap: Option<bool>,
    ) -> EvalPoint {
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
        let (weekly_ma5, weekly_ma10) = if live_wk == self.last_bar_week {
            (
                self.completed_tail_4_sum.map(|s| (s + close) / 5.0),
                self.completed_tail_9_sum.map(|s| (s + close) / 10.0),
            )
        } else {
            (
                self.completed_tail_3_sum
                    .map(|s| ((s + self.last_bar_close) + close) / 5.0),
                self.completed_tail_8_sum
                    .map(|s| ((s + self.last_bar_close) + close) / 10.0),
            )
        };

        let tr = true_range(high, low, self.prev_bar_close);
        let atr14 = if let Some(prev) = self.prev_atr14 {
            Some((prev * 13.0 + tr) / 14.0)
        } else {
            self.atr14_partial_sum.map(|p| (p + tr) / 14.0)
        };

        let rsi6 = next_rsi(self.rsi6_avgs, self.prev_bar_close, close, 6);
        let rsi14 = next_rsi(self.rsi14_avgs, self.prev_bar_close, close, 14);
        let macd_hist = self
            .macd_state
            .next_hist(close, 12, 26, 9, self.prior_len);

        let (boll_mid, boll_lower, boll_bw) = if self.has_boll_tail {
            let mut win = [0.0f64; 20];
            win[..19].copy_from_slice(&self.last_19_closes);
            win[19] = close;
            let mean: f64 = win.iter().sum::<f64>() / 20.0;
            let var: f64 = win
                .iter()
                .map(|&x| {
                    let d = x - mean;
                    d * d
                })
                .sum::<f64>()
                / 20.0;
            let sd = var.sqrt();
            let u = mean + 2.0 * sd;
            let l = mean - 2.0 * sd;
            let bw = (mean > 0.0).then_some((u - l) / mean);
            (Some(mean), Some(l), bw)
        } else {
            (None, None, None)
        };

        let boll_bw_pct60 = boll_bw.and_then(|cur| {
            if let Some(ref raw) = self.bw_non_finite_fallback {
                let mut total = 1usize;
                let mut le = if cur <= cur { 1usize } else { 0usize };
                for &v in raw {
                    if let Some(x) = v {
                        total += 1;
                        if x <= cur {
                            le += 1;
                        }
                    }
                }
                (total >= 20).then_some(le as f64 / total as f64)
            } else if cur.is_finite() {
                let len = self.bw_window_len as usize;
                let total = len + 1;
                let le = self.bw_window_59[..len].partition_point(|&x| x <= cur) + 1;
                (total >= 20).then_some(le as f64 / total as f64)
            } else {
                let len = self.bw_window_len as usize;
                let mut total = 1usize;
                let mut le = if cur <= cur { 1usize } else { 0usize };
                for &x in &self.bw_window_59[..len] {
                    total += 1;
                    if x <= cur {
                        le += 1;
                    }
                }
                (total >= 20).then_some(le as f64 / total as f64)
            }
        });

        let atr_pct = atr14
            .filter(|&a| a.is_finite() && close > 0.0 && close.is_finite())
            .map(|a| (a / close) * 100.0);
        let z_bias20 = match (atr14, ma20) {
            (Some(a), Some(m)) if a > 0.0 && a.is_finite() && close.is_finite() => {
                Some((close - m) / a)
            }
            _ => None,
        };
        let ret20_pct = self.close_20_ago.and_then(|c20| {
            (c20 > 0.0 && c20.is_finite() && close.is_finite()).then_some(((close / c20) - 1.0) * 100.0)
        });
        let active_support_ma = self
            .active_support_tail
            .eval_live(close, low, ma10, ma20, ma30, ma60);

        EvalPoint {
            open,
            high,
            low,
            close,
            volume: quote.volume,
            prev_close: Some(self.prev_bar_close),
            close_20_ago: self.close_20_ago,
            ma5,
            ma10,
            ma20,
            ma60,
            prev_ma10: self.prev_ma10,
            prev_ma20: self.prev_ma20,
            ma60_prev10: self.ma60_prev10,
            weekly_ma5,
            weekly_ma10,
            atr14,
            atr_pct,
            rsi6,
            rsi14,
            macd_hist,
            prev_macd_hist: self.macd_state.prev_hist,
            boll_mid,
            boll_lower,
            boll_bw_pct60,
            prev_boll_bw_pct60: self.prev_boll_bw_pct60,
            vol_ma5_prev: self.vol_ma5_prev,
            vol_ma20_prev: self.vol_ma20_prev,
            prev_high20_close: self.prev_high20_close,
            z_bias20,
            ret20_pct,
            active_support_ma,
            strength: StrengthPoint::default(),
            is_etf: self.is_etf,
            above_vwap,
        }
    }
}

/// Precomputed historical indicator & strength tail state for O(1), allocation-free live signal
/// and nearby-MA evaluation on every incoming quote tick.
#[derive(Debug, Clone)]
pub struct PreparedLiveHistory {
    for_today: String,
    today_iso_week: Option<(i32, u32)>,
    last_close: f64,
    second_last_close: f64,
    is_etf: bool,
    full: LiveTailState,
    trimmed: Option<LiveTailState>,
}

impl PreparedLiveHistory {
    /// Precompute tail states including optional benchmark & primary industry histories for O(1)
    /// live relative strength + signal evaluation.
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
        let trimmed = (m >= 2).then(|| LiveTailState::from_prior(&prior[..m - 1], bench_bars, ind_bars, is_etf));

        Self {
            for_today: today_date.to_string(),
            today_iso_week: parse_iso_week(today_date),
            last_close,
            second_last_close,
            is_etf,
            full,
            trimmed,
        }
    }

    /// Precompute tail states for `historical` relative to `today_date` (`YYYY-MM-DD`).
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

    /// Returns precomputed trailing `(period - 1)` close sums for `NEARBY_MA_PERIODS`
    /// (`[5, 10, 20, 30, 60, 120]`), honoring `trim_stale_last_close` in O(1).
    #[inline]
    pub fn nearby_ma_prior_sums(&self, prev_close: Option<f64>) -> [Option<f64>; 6] {
        if self.full.prior_len == 0 {
            return [None; 6];
        }
        self.select_tail(prev_close).nearby_ma_sums
    }
}

/// 用历史已完成日 K（严格 `< today_date`）+ 当日实时 `Quote` 合成含在途 K 线的完整日 K 序列。
///
/// 处理周末/盘前/休市时 `quote` 停留在上一交易日的情形（通过 `prev_close` 对齐，与 `nearbyMa.ts` 同口径）。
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
            if !vol_progress.is_finite() || vol_progress <= 0.0 || base <= 0.0 || quote_volume == 0 {
                return None;
            }
            let vp = vol_progress.clamp(0.05, 1.0);
            let vr = (quote_volume as f64) / (base * vp);
            (vr.is_finite() && vr > 0.0).then_some(vr)
        })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_live_signal_from_point(
    code: &str,
    market: &str,
    name: &str,
    pt: Option<&EvalPoint>,
    last_bar_index: usize,
    total_bars: usize,
    quote: &Quote,
    best_strategy: StrategyId,
    confidence: ConfidenceLevel,
    win_rate: f64,
    shrunk_win_rate: f64,
    oos_win_rate: f64,
    is_etf: bool,
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    strength_context: Option<StrengthContext>,
    eff_vol_ratio: Option<f64>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let daily_regime = ctx.benchmark_regime.unwrap_or(MarketRegime::Neutral);
    let adj = adjust_regime_intraday(daily_regime, ctx.market_up, ctx.market_down);
    let effective_regime = adj.regime;

    let vwap_diff_pct = ctx
        .vwap
        .filter(|&v| v > 0.0 && quote.price > 0.0)
        .map(|v| round2(((quote.price - v) / v) * 100.0));

    let finish = |kind: SignalKind,
                  score: u8,
                  reference_price: Option<f64>,
                  stop_loss_price: Option<f64>,
                  target_price: Option<f64>,
                  position_pnl_pct: Option<f64>,
                  has_position: bool,
                  reason: String,
                  badge_text: String,
                  factors: Vec<FactorScore>| LiveSignal {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        kind,
        strategy: best_strategy,
        strategy_name: best_strategy.display_name().to_string(),
        confidence,
        win_rate: round2(win_rate),
        shrunk_win_rate: round2(shrunk_win_rate),
        oos_win_rate: round2(oos_win_rate),
        is_etf,
        score,
        current_price: round4(quote.price),
        reference_price: reference_price.map(round4),
        stop_loss_price: stop_loss_price.map(round4),
        target_price: target_price.map(round4),
        volume_ratio: eff_vol_ratio.map(round2),
        vwap_diff_pct,
        market_regime: effective_regime,
        position_pnl_pct: position_pnl_pct.map(round2),
        has_position,
        reason,
        badge_text,
        strength_context: strength_context.clone(),
        factors,
        updated_at: now_ts,
    };

    let base_neutral = |reason: String| {
        finish(
            SignalKind::Neutral,
            0,
            None,
            None,
            None,
            None,
            position.is_some(),
            reason,
            "观望".to_string(),
            Vec::new(),
        )
    };

    let Some(pt) = pt else {
        return base_neutral("历史日K样本不足，暂无法生成实时信号".to_string());
    };
    if total_bars < 62 || !quote.price.is_finite() || quote.price <= 0.0 {
        return base_neutral("历史日K样本不足，暂无法生成实时信号".to_string());
    }

    let atr_floor = if is_etf { 0.005 } else { 0.012 };
    let atr = pt.atr14.unwrap_or(quote.price * 0.025).max(quote.price * atr_floor);

    // ── 路径 A：用户已录入真实持仓，全时段（含 Early）优先执行止损与止盈风控 ──
    if let Some(pos) = position {
        if pos.cost_price > 0.0 {
            let pnl_pct = ((quote.price - pos.cost_price) / pos.cost_price) * 100.0;
            let stop_price = match pos.stop_loss_pct.filter(|&p| p > 0.0) {
                Some(pct) => pos.cost_price * (1.0 - pct / 100.0),
                None if best_strategy == StrategyId::MaTrendSwing => {
                    (pos.cost_price - 2.6 * atr).max(pos.cost_price * if is_etf { 0.92 } else { 0.88 })
                }
                None => (pos.cost_price - 2.0 * atr).max(pos.cost_price * if is_etf { 0.94 } else { 0.91 }),
            };
            let target_price = match pos.take_profit_pct.filter(|&p| p > 0.0) {
                Some(pct) => pos.cost_price * (1.0 + pct / 100.0),
                None if best_strategy == StrategyId::MaTrendSwing => {
                    pos.cost_price + 5.0 * atr
                }
                None => (pos.cost_price + 2.8 * atr).max(pos.cost_price * if is_etf { 1.03 } else { 1.05 }),
            };

            if quote.price <= stop_price {
                return finish(
                    SignalKind::StopLoss,
                    95,
                    Some(pos.cost_price),
                    Some(stop_price),
                    Some(target_price),
                    Some(pnl_pct),
                    true,
                    format!(
                        "触及持仓止损位 {:.2}（成本 {:.2}，浮亏 {:.1}%）",
                        stop_price, pos.cost_price, pnl_pct
                    ),
                    "止损".to_string(),
                    Vec::new(),
                );
            }

            if quote.price >= target_price {
                return finish(
                    SignalKind::Sell,
                    90,
                    Some(pos.cost_price),
                    Some(stop_price),
                    Some(target_price),
                    Some(pnl_pct),
                    true,
                    format!(
                        "到达止盈目标 {:.2}（持仓浮盈 +{:.1}%）",
                        target_price, pnl_pct
                    ),
                    "卖·止盈".to_string(),
                    Vec::new(),
                );
            }

            let entry_index = last_bar_index.saturating_sub(2);
            let virtual_state = OpenTradeState {
                entry_index,
                entry_price: pos.cost_price,
                stop_loss: stop_price,
                target_price,
                breakout_level: None,
                peak_high: quote.high.max(quote.price).max(pos.cost_price),
                entry_atr: atr,
            };
            if let Some(exit) = evaluate_exit_point(
                best_strategy,
                pt,
                last_bar_index.saturating_sub(entry_index),
                &virtual_state,
                eff_vol_ratio,
            ) {
                let is_stop = matches!(exit.reason, ExitReason::StopLoss);
                return finish(
                    if is_stop {
                        SignalKind::StopLoss
                    } else {
                        SignalKind::Sell
                    },
                    85,
                    Some(pos.cost_price),
                    Some(stop_price),
                    Some(target_price),
                    Some(pnl_pct),
                    true,
                    format!("{}（持仓浮盈 {:+.1}%）", exit.note, pnl_pct),
                    if is_stop {
                        "止损".to_string()
                    } else {
                        format!(
                            "卖·{}",
                            exit.reason.label().chars().take(2).collect::<String>()
                        )
                    },
                    Vec::new(),
                );
            }

            return finish(
                SignalKind::Hold,
                50,
                Some(pos.cost_price),
                Some(stop_price),
                Some(target_price),
                Some(pnl_pct),
                true,
                format!(
                    "持仓跟踪（浮盈 {:+.1}%，止损 {:.2} / 目标 {:.2}）",
                    pnl_pct, stop_price, target_price
                ),
                "持有".to_string(),
                Vec::new(),
            );
        }
    }

    // ── 路径 B：未录入持仓，但最近回测买点仍在跟踪期内 → 全时段（含 Early）追踪卖点 ──
    if let Some(open) = active_open_trade {
        let entry_idx = last_bar_index.saturating_sub(open.holding_days.max(1));
        let state = OpenTradeState {
            entry_index: entry_idx,
            entry_price: open.entry_price,
            stop_loss: open.stop_loss,
            target_price: open.target_price,
            breakout_level: open.breakout_level,
            peak_high: open.peak_high.max(quote.high.max(quote.price)),
            entry_atr: open.entry_atr,
        };
        if let Some(exit) = evaluate_exit_point(
            best_strategy,
            pt,
            last_bar_index.saturating_sub(entry_idx),
            &state,
            eff_vol_ratio,
        ) {
            let is_stop = matches!(exit.reason, ExitReason::StopLoss);
            return finish(
                if is_stop {
                    SignalKind::StopLoss
                } else {
                    SignalKind::Sell
                },
                82,
                Some(open.entry_price),
                Some(open.stop_loss),
                Some(open.target_price),
                None,
                false,
                format!("跟踪信号({})触发{}", open.entry_date, exit.note),
                if is_stop {
                    "卖·破位".to_string()
                } else {
                    "卖·止盈".to_string()
                },
                Vec::new(),
            );
        }
    }

    // ── 路径 C：检查买点 / 临近买点 ──
    if confidence == ConfidenceLevel::Low {
        return base_neutral("近2.5年回测未达置信度门槛，不推荐买点".to_string());
    }

    if let Some(eval) = evaluate_entry_point(
        best_strategy,
        code,
        pt,
        last_bar_index,
        effective_regime,
        eff_vol_ratio,
        true,
    ) {
        let chasing_vwap = vwap_diff_pct.map(|d| d > 3.5).unwrap_or(false);
        let above_vwap_ok = vwap_diff_pct.map(|d| d >= -0.5 && d <= 2.5).unwrap_or(false);
        let is_early = ctx.phase == RadarPhase::Early;
        let is_sector_lag = ctx.allow_sector_lag
            && strength_context.as_ref().and_then(|s| s.tag) == Some(StrengthTag::SectorLag);

        let (kind, badge, reason) = if eval.triggered && !chasing_vwap && !adj.headwind_downgrade {
            if is_early {
                (
                    SignalKind::WatchBuy,
                    format!("临买·{}", best_strategy.short_tag()),
                    format!("[盘初观察·待确认] {}", eval.reason),
                )
            } else if is_sector_lag {
                (
                    SignalKind::WatchBuy,
                    format!("临买·{}", best_strategy.short_tag()),
                    format!("所属行业走强但个股掉队，降级观察（{}）", eval.reason),
                )
            } else {
                let mut r = eval.reason;
                if above_vwap_ok {
                    r.push_str("，站稳分时均价");
                }
                (
                    SignalKind::Buy,
                    format!("买·{}", best_strategy.short_tag()),
                    r,
                )
            }
        } else if eval.triggered && chasing_vwap {
            (
                SignalKind::WatchBuy,
                format!("临买·{}", best_strategy.short_tag()),
                format!(
                    "{}；但高于分时均价 +{:.1}%，防追高等待回踩",
                    eval.reason,
                    vwap_diff_pct.unwrap_or(0.0)
                ),
            )
        } else {
            (
                SignalKind::WatchBuy,
                format!("临买·{}", best_strategy.short_tag()),
                eval.reason,
            )
        };

        return finish(
            kind,
            eval.score,
            Some(eval.reference_price),
            Some(eval.stop_loss),
            Some(eval.target_price),
            None,
            false,
            reason,
            badge,
            eval.factors,
        );
    }

    // 额外处理：若大盘冰点导致原日线买点被压制，给出清晰提示
    if adj.headwind_downgrade {
        if let Some(eval) = evaluate_entry_point(
            best_strategy,
            code,
            pt,
            last_bar_index,
            MarketRegime::Neutral,
            eff_vol_ratio,
            true,
        ) {
            if eval.triggered {
                return finish(
                    SignalKind::WatchBuy,
                    eval.score.saturating_sub(20),
                    Some(eval.reference_price),
                    Some(eval.stop_loss),
                    Some(eval.target_price),
                    None,
                    false,
                    format!("大盘普跌冰点降级观察（原触发：{}）", eval.reason),
                    "逆风观望".to_string(),
                    eval.factors,
                );
            }
        }
    }

    base_neutral("当前处于常规波动区，耐心等待结构信号".to_string())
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
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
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
            0,
            prepared.full.prior_len,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            active_open_trade,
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
    if total_bars < 62 {
        return evaluate_live_signal_from_point(
            code,
            market,
            name,
            None,
            tail.prior_len,
            total_bars,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            active_open_trade,
            position,
            None,
            ctx.volume_ratio,
            ctx,
            now_ts,
        );
    }

    let above_vwap = ctx
        .vwap
        .filter(|&v| v.is_finite() && v > 0.0)
        .map(|v| quote.price >= v);
    let today_week = if prepared.is_for_today(&ctx.today_date) {
        prepared.today_iso_week
    } else {
        parse_iso_week(&ctx.today_date)
    };
    let mut pt = tail.eval_point(quote, today_week, above_vwap);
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
        tail.prior_len,
        total_bars,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        active_open_trade,
        position,
        Some(strength_ctx),
        eff_vr,
        ctx,
        now_ts,
    )
}

/// O(1) live signal evaluation using a precomputed `PreparedLiveHistory` (zero daily-bar clones
/// and zero `IndicatorSeries` recomputation per quote tick).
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

/// Full raw live signal evaluation with explicit benchmark/industry histories and shrunk win rate.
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
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
    position: Option<&StockPosition>,
    ctx: &IntradayContext,
    now_ts: i64,
) -> LiveSignal {
    let bars = merge_live_daily_bars(historical_bars, quote, &ctx.today_date);
    let n = bars.len();
    if n < 62 || !quote.price.is_finite() || quote.price <= 0.0 {
        return evaluate_live_signal_from_point(
            code,
            market,
            name,
            None,
            n.saturating_sub(1),
            n,
            quote,
            best_strategy,
            confidence,
            win_rate,
            shrunk_win_rate,
            oos_win_rate,
            is_etf,
            active_open_trade,
            position,
            None,
            ctx.volume_ratio,
            ctx,
            now_ts,
        );
    }
    let ind = IndicatorSeries::compute(&bars);
    let last = n - 1;
    let above_vwap = ctx
        .vwap
        .filter(|&v| v.is_finite() && v > 0.0)
        .map(|v| quote.price >= v);
    let mut pt = EvalPoint::from_series(&bars, &ind, last, StrengthPoint::default(), is_etf, above_vwap);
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
        last,
        n,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        active_open_trade,
        position,
        Some(strength_ctx),
        eff_vr,
        ctx,
        now_ts,
    )
}

/// 计算单只 A 股或场内 ETF 当前时刻的原始（未防抖）实时信号。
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
            p.best_strategy,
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

/// Evaluate a symbol's live signal from a precomputed `PreparedLiveHistory` and push it
/// through the caller's `SignalDebouncer`.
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

/// Evaluate a symbol's live signal from an optional cached strategy profile + optional manual position
/// and push it through the caller's `SignalDebouncer`.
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

/// 盘中防闪烁确认状态机：防止价格在均线/阈值上下 1 分钱反复跳变导致行情条每秒乱闪。
///
/// - `Neutral`/`Hold` → `Buy`/`WatchBuy`/`Sell`：需连续 `confirm_ticks` 轮（默认 3 轮 ≈ 6s）稳定满足才升级；
/// - `StopLoss`：连续 2 轮即刻确认，风控优先；
/// - 已进入可操作态后，带 `cooldown_secs`（默认 30s）短暂保持，避免单 tick 抖动退回。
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

    /// 首次评估或强制刷新（如持仓变更、非交易时段首载）直接落地，不需等待多轮。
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

    /// 盘中 2s 轮询路径：对状态跃迁做连续确认与冷却防抖。
    pub fn update(&mut self, key: &str, raw: LiveSignal) -> LiveSignal {
        let Some(entry) = self.entries.get_mut(key) else {
            return self.apply_immediate(key, raw);
        };

        if raw.kind == entry.confirmed.kind {
            entry.confirmed = raw.clone();
            entry.pending_kind = None;
            entry.pending_streak = 0;
            return raw;
        }

        // 决定切换所需的连续确认轮数
        let required_streak = match raw.kind {
            SignalKind::StopLoss => self.confirm_ticks.min(2),
            SignalKind::Buy | SignalKind::Sell | SignalKind::WatchBuy => self.confirm_ticks,
            SignalKind::Neutral | SignalKind::Hold => {
                // 若刚切入买/卖信号不到 cooldown_secs，要求多一轮确认再撤回，防止闪烁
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
            // 维持原状态但同步最新价格与盈亏数字
            let mut held = entry.confirmed.clone();
            held.current_price = raw.current_price;
            held.position_pnl_pct = raw.position_pnl_pct;
            held.volume_ratio = raw.volume_ratio;
            held.vwap_diff_pct = raw.vwap_diff_pct;
            held.strength_context = raw.strength_context;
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

    fn assert_live_signal_eq(a: &LiveSignal, b: &LiveSignal, label: &str) {
        assert_eq!(a.code, b.code, "{}: code", label);
        assert_eq!(a.market, b.market, "{}: market", label);
        assert_eq!(a.name, b.name, "{}: name", label);
        assert_eq!(a.kind, b.kind, "{}: kind", label);
        assert_eq!(a.strategy, b.strategy, "{}: strategy", label);
        assert_eq!(a.strategy_name, b.strategy_name, "{}: strategy_name", label);
        assert_eq!(a.confidence, b.confidence, "{}: confidence", label);
        assert_eq!(a.win_rate.to_bits(), b.win_rate.to_bits(), "{}: win_rate", label);
        assert_eq!(
            a.shrunk_win_rate.to_bits(),
            b.shrunk_win_rate.to_bits(),
            "{}: shrunk_win_rate",
            label
        );
        assert_eq!(a.oos_win_rate.to_bits(), b.oos_win_rate.to_bits(), "{}: oos_win_rate", label);
        assert_eq!(a.is_etf, b.is_etf, "{}: is_etf", label);
        assert_eq!(a.score, b.score, "{}: score", label);
        assert_eq!(a.current_price.to_bits(), b.current_price.to_bits(), "{}: current_price", label);
        assert_eq!(
            a.reference_price.map(f64::to_bits),
            b.reference_price.map(f64::to_bits),
            "{}: reference_price",
            label
        );
        assert_eq!(
            a.stop_loss_price.map(f64::to_bits),
            b.stop_loss_price.map(f64::to_bits),
            "{}: stop_loss_price",
            label
        );
        assert_eq!(
            a.target_price.map(f64::to_bits),
            b.target_price.map(f64::to_bits),
            "{}: target_price",
            label
        );
        assert_eq!(
            a.volume_ratio.map(f64::to_bits),
            b.volume_ratio.map(f64::to_bits),
            "{}: volume_ratio",
            label
        );
        assert_eq!(
            a.vwap_diff_pct.map(f64::to_bits),
            b.vwap_diff_pct.map(f64::to_bits),
            "{}: vwap_diff_pct",
            label
        );
        assert_eq!(a.market_regime, b.market_regime, "{}: market_regime", label);
        assert_eq!(
            a.position_pnl_pct.map(f64::to_bits),
            b.position_pnl_pct.map(f64::to_bits),
            "{}: position_pnl_pct",
            label
        );
        assert_eq!(a.has_position, b.has_position, "{}: has_position", label);
        assert_eq!(a.reason, b.reason, "{}: reason", label);
        assert_eq!(a.badge_text, b.badge_text, "{}: badge_text", label);
        assert_eq!(a.strength_context, b.strength_context, "{}: strength_context", label);
        assert_eq!(a.factors, b.factors, "{}: factors", label);
        assert_eq!(a.updated_at, b.updated_at, "{}: updated_at", label);
    }

    fn make_trading_bars(count: usize, end_inclusive: NaiveDate, pattern: usize) -> Vec<KLineData> {
        let mut dates = Vec::with_capacity(count);
        let mut d = end_inclusive;
        while dates.len() < count {
            if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                dates.push(d.format("%Y-%m-%d").to_string());
            }
            d -= Duration::days(1);
        }
        dates.reverse();
        let mut price = 12.0f64;
        dates
            .into_iter()
            .enumerate()
            .map(|(i, date)| {
                let phase = i % 20;
                let (ret, vol) = match pattern {
                    0 => {
                        if phase < 12 { (0.008, 120_000u64) }
                        else if phase < 17 { (-0.015, 70_000u64) }
                        else { (0.012, 95_000u64) }
                    }
                    1 => {
                        if i < count - 5 { (0.002, 90_000u64) }
                        else { (0.015, 190_000u64) }
                    }
                    _ => {
                        if phase < 6 { (-0.025, 105_000u64) }
                        else { (0.014, 110_000u64) }
                    }
                };
                let prev = price;
                price = (price * (1.0 + ret)).max(2.0);
                let open = prev * if ret >= 0.0 { 0.997 } else { 1.003 };
                let high = open.max(price) * 1.01;
                let low = open.min(price) * 0.99;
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
            strategy_name: "顺势回踩".to_string(),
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
            badge_text: "买·回踩".to_string(),
            strength_context: None,
            factors: vec![],
            updated_at: ts,
        }
    }

    #[test]
    fn debouncer_prevents_single_tick_flicker() {
        let mut d = SignalDebouncer::new(3, 30);
        let key = "CN:sh600519";
        let s0 = d.update(key, dummy_signal(SignalKind::Neutral, 100, 1500.0));
        assert_eq!(s0.kind, SignalKind::Neutral);

        // 连续 2 轮 Buy 仍保持 Neutral
        let s1 = d.update(key, dummy_signal(SignalKind::Buy, 102, 1501.0));
        assert_eq!(s1.kind, SignalKind::Neutral);
        let s2 = d.update(key, dummy_signal(SignalKind::Buy, 104, 1502.0));
        assert_eq!(s2.kind, SignalKind::Neutral);

        // 第 3 轮 Buy 正式确认升级
        let s3 = d.update(key, dummy_signal(SignalKind::Buy, 106, 1503.0));
        assert_eq!(s3.kind, SignalKind::Buy);

        // 冷却期内单 tick 抖动回 Neutral 不会立刻撤回 Buy
        let s4 = d.update(key, dummy_signal(SignalKind::Neutral, 108, 1502.5));
        assert_eq!(s4.kind, SignalKind::Buy);
        assert_eq!(s4.current_price, 1502.5);
    }

    #[test]
    fn position_stop_loss_overrides_low_confidence() {
        let mut bars = Vec::new();
        for i in 0..80 {
            let p = 10.0 + (i as f64) * 0.01;
            bars.push(KLineData {
                date: format!("2025-{:02}-{:02}", (i / 28) + 1, (i % 28) + 1),
                open: p,
                high: p * 1.01,
                low: p * 0.99,
                close: p,
                volume: 100_000,
                turnover: p * 100_000.0,
            });
        }
        let quote = Quote {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            name: "测试股".to_string(),
            price: 9.2,
            change: -0.8,
            change_pct: -8.0,
            open: 9.9,
            high: 9.9,
            low: 9.15,
            volume: 200_000,
            turnover: 1_840_000.0,
            turnover_rate: Some(2.0),
            timestamp: 1_700_000_000,
        };
        let pos = StockPosition {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            cost_price: 10.0,
            quantity: Some(1000.0),
            stop_loss_pct: Some(5.0),
            take_profit_pct: Some(15.0),
            updated_at: "2026-01-01".to_string(),
        };
        let ctx = IntradayContext {
            today_date: "2026-12-14".to_string(),
            benchmark_regime: Some(MarketRegime::Neutral),
            market_up: 2000,
            market_down: 2000,
            volume_ratio: Some(1.5),
            vwap: Some(9.5),
            ..IntradayContext::default()
        };

        let sig = evaluate_live_signal_raw(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            40.0,
            30.0,
            None,
            Some(&pos),
            &ctx,
            1_700_000_000,
        );
        assert_eq!(sig.kind, SignalKind::StopLoss);
        assert!(sig.position_pnl_pct.unwrap() < -7.0);
    }

    #[test]
    fn low_confidence_without_position_never_recommends_buy() {
        let mut bars = Vec::new();
        for i in 0..80 {
            let p = 10.0 + (i as f64) * 0.05;
            bars.push(KLineData {
                date: format!("2025-{:02}-{:02}", (i / 28) + 1, (i % 28) + 1),
                open: p - 0.05,
                high: p + 0.1,
                low: p - 0.1,
                close: p,
                volume: 100_000,
                turnover: p * 100_000.0,
            });
        }
        let quote = Quote {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            name: "测试股".to_string(),
            price: 14.0,
            change: 0.1,
            change_pct: 0.72,
            open: 13.9,
            high: 14.1,
            low: 13.85,
            volume: 80_000,
            turnover: 1_120_000.0,
            turnover_rate: Some(1.0),
            timestamp: 1_700_000_000,
        };
        let ctx = IntradayContext {
            today_date: "2026-12-14".to_string(),
            benchmark_regime: Some(MarketRegime::Bullish),
            market_up: 3500,
            market_down: 1500,
            volume_ratio: Some(0.8),
            vwap: Some(13.95),
            ..IntradayContext::default()
        };
        let sig = evaluate_live_signal_raw(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            45.0,
            30.0,
            None,
            None,
            &ctx,
            1_700_000_000,
        );
        assert_eq!(sig.kind, SignalKind::Neutral);
    }

    #[test]
    fn intraday_vwap_excludes_previous_day_bars() {
        let mk_min = |time: &str, price: f64, volume: u64| MinuteData {
            time: time.to_string(),
            price,
            open: price,
            high: price,
            low: price,
            volume,
            avg_price: price,
            leading_price: None,
        };
        let bars = vec![
            mk_min("2026-12-18 14:59", 100.0, 10_000),
            mk_min("2026-12-18 15:00", 100.0, 10_000),
            mk_min("2026-12-19 09:30", 10.0, 100),
            mk_min("2026-12-19 09:31", 20.0, 300),
        ];
        let vwap = compute_intraday_vwap(&bars, "2026-12-19").expect("today has bars");
        // (10*100 + 20*300) / 400 = 17.5 — yesterday's 100.0 bars must be ignored
        assert!((vwap - 17.5).abs() < 1e-9, "got {}", vwap);
        assert_eq!(compute_intraday_vwap(&bars, "2026-12-20"), None);
    }

    #[test]
    fn stock_position_validated_new_enforces_bounds() {
        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert!(StockPosition::validated_new(
                "sh600519".into(),
                "CN".into(),
                bad,
                None,
                None,
                None,
                "2026-12-19T10:00:00".into(),
            )
            .is_err());
        }

        let pos = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            1500.0,
            Some(-10.0),
            Some(50.1),
            Some(300.1),
            "2026-12-19T10:00:00".into(),
        )
        .unwrap();
        assert_eq!(pos.quantity, None);
        assert_eq!(pos.stop_loss_pct, None);
        assert_eq!(pos.take_profit_pct, None);

        let edge = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            1500.0,
            Some(100.0),
            Some(50.0),
            Some(300.0),
            "2026-12-19T10:00:00".into(),
        )
        .unwrap();
        assert_eq!(edge.quantity, Some(100.0));
        assert_eq!(edge.stop_loss_pct, Some(50.0));
        assert_eq!(edge.take_profit_pct, Some(300.0));
    }

    #[test]
    fn prepared_live_history_matches_raw_across_all_scenarios() {
        // Friday 2026-12-18 -> Monday 2026-12-21 (week rollover) AND Thursday -> Friday (same week)
        let friday = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let thursday = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let mut scenarios: Vec<(&str, Vec<KLineData>, &str, Quote, Option<StockPosition>, Option<ActiveOpenTradeSnapshot>, ConfidenceLevel, IntradayContext)> = Vec::new();

        for pattern in 0..3 {
            let bars_fri = make_trading_bars(130, friday, pattern);
            let last_c = bars_fri.last().unwrap().close;
            let second_last_c = bars_fri[bars_fri.len() - 2].close;

            // Normal Monday week rollover
            let q_norm = Quote {
                code: "sh600519".into(),
                market: "CN".into(),
                name: "测试股".into(),
                price: last_c * 1.012,
                change: last_c * 0.012,
                change_pct: 1.2,
                open: last_c * 1.001,
                high: last_c * 1.02,
                low: last_c * 0.995,
                volume: 160_000,
                turnover: 160_000.0 * last_c,
                turnover_rate: Some(1.5),
                timestamp: 1_765_000_000,
            };
            let ctx_norm = IntradayContext {
                today_date: "2026-12-21".into(),
                benchmark_regime: Some(MarketRegime::Bullish),
                market_up: 3200,
                market_down: 1800,
                volume_ratio: Some(1.55),
                vwap: Some(last_c * 1.005),
                ..IntradayContext::default()
            };
            scenarios.push(("week_rollover", bars_fri.clone(), "2026-12-21", q_norm.clone(), None, None, ConfidenceLevel::High, ctx_norm));

            // Stale-quote weekend trim (prev_close matches second_last_close!)
            let q_stale = Quote {
                price: last_c,
                change: last_c - second_last_c,
                change_pct: ((last_c - second_last_c) / second_last_c) * 100.0,
                ..q_norm.clone()
            };
            let ctx_stale = IntradayContext {
                today_date: "2026-12-19".into(),
                benchmark_regime: Some(MarketRegime::Neutral),
                market_up: 2500,
                market_down: 2500,
                volume_ratio: None,
                vwap: None,
                ..IntradayContext::default()
            };
            scenarios.push(("stale_trim", bars_fri.clone(), "2026-12-19", q_stale, None, None, ConfidenceLevel::High, ctx_stale));

            // Same-week Friday bar
            let bars_thu = make_trading_bars(130, thursday, pattern);
            let thu_c = bars_thu.last().unwrap().close;
            let q_same_wk = Quote {
                price: thu_c * 0.96,
                change: -thu_c * 0.04,
                change_pct: -4.0,
                open: thu_c * 0.99,
                high: thu_c * 0.995,
                low: thu_c * 0.955,
                volume: 85_000,
                ..q_norm.clone()
            };
            let ctx_same_wk = IntradayContext {
                today_date: "2026-12-18".into(),
                benchmark_regime: Some(MarketRegime::Bearish),
                market_up: 700,
                market_down: 4300, // headwind downgrade
                volume_ratio: Some(0.9),
                vwap: Some(thu_c * 0.92), // chasing vwap (> +3.5%)
                ..IntradayContext::default()
            };
            scenarios.push(("same_week_headwind_vwap", bars_thu, "2026-12-18", q_same_wk, None, None, ConfidenceLevel::Medium, ctx_same_wk));

            // Limit-up blocked bar
            let q_limit_up = Quote {
                price: last_c * 1.10,
                change: last_c * 0.10,
                change_pct: 10.0,
                open: last_c * 1.05,
                high: last_c * 1.10,
                low: last_c * 1.05,
                ..q_norm.clone()
            };
            scenarios.push((
                "limit_up_blocked",
                bars_fri.clone(),
                "2026-12-21",
                q_limit_up,
                None,
                None,
                ConfidenceLevel::High,
                IntradayContext {
                    today_date: "2026-12-21".into(),
                    benchmark_regime: Some(MarketRegime::Bullish),
                    market_up: 3500,
                    market_down: 1500,
                    volume_ratio: Some(2.0),
                    vwap: None,
                    ..IntradayContext::default()
                },
            ));

            // Manual positions: StopLoss, Sell, TechExit/Hold
            for (lbl, cost_mult) in [("pos_stop", 1.12), ("pos_sell", 0.85), ("pos_hold", 0.99)] {
                let pos = StockPosition {
                    code: "sh600519".into(),
                    market: "CN".into(),
                    cost_price: q_norm.price * cost_mult,
                    quantity: Some(1000.0),
                    stop_loss_pct: Some(5.0),
                    take_profit_pct: Some(10.0),
                    updated_at: "2026-12-21T09:30:00".into(),
                };
                scenarios.push((
                    lbl,
                    bars_fri.clone(),
                    "2026-12-21",
                    q_norm.clone(),
                    Some(pos),
                    None,
                    ConfidenceLevel::Low,
                    IntradayContext {
                        today_date: "2026-12-21".into(),
                        benchmark_regime: Some(MarketRegime::Neutral),
                        market_up: 2200,
                        market_down: 2200,
                        volume_ratio: Some(1.9),
                        vwap: Some(q_norm.price),
                        ..IntradayContext::default()
                    },
                ));
            }

            // Active open trade exit tracking
            let open = ActiveOpenTradeSnapshot {
                strategy: StrategyId::MaTrendSwing,
                entry_date: "2026-12-10".into(),
                entry_price: last_c * 0.95,
                stop_loss: last_c * 1.05, // triggers StopLoss exit immediately
                target_price: last_c * 1.25,
                breakout_level: Some(last_c * 0.98),
                peak_high: last_c * 1.02,
                entry_atr: last_c * 0.025,
                holding_days: 6,
                unrealized_pnl_pct: 5.0,
                is_oos: true,
            };
            scenarios.push((
                "active_open_exit",
                bars_fri.clone(),
                "2026-12-21",
                q_norm.clone(),
                None,
                Some(open),
                ConfidenceLevel::High,
                IntradayContext {
                    today_date: "2026-12-21".into(),
                    benchmark_regime: Some(MarketRegime::Neutral),
                    market_up: 2500,
                    market_down: 2500,
                    volume_ratio: Some(1.2),
                    vwap: None,
                    ..IntradayContext::default()
                },
            ));

            // Insufficient bars (< 62) & Low confidence
            let short_bars = bars_fri[..50].to_vec();
            scenarios.push((
                "insufficient_bars",
                short_bars,
                "2026-12-21",
                q_norm.clone(),
                None,
                None,
                ConfidenceLevel::High,
                IntradayContext {
                    today_date: "2026-12-21".into(),
                    benchmark_regime: Some(MarketRegime::Bullish),
                    market_up: 3000,
                    market_down: 1000,
                    volume_ratio: Some(1.0),
                    vwap: None,
                    ..IntradayContext::default()
                },
            ));
            scenarios.push((
                "low_conf",
                bars_fri,
                "2026-12-21",
                q_norm,
                None,
                None,
                ConfidenceLevel::Low,
                IntradayContext {
                    today_date: "2026-12-21".into(),
                    benchmark_regime: Some(MarketRegime::Bullish),
                    market_up: 3000,
                    market_down: 1000,
                    volume_ratio: Some(1.0),
                    vwap: None,
                    ..IntradayContext::default()
                },
            ));
        }

        // Unsorted + duplicate dates + future date >= today_date
        let mut messy_bars = make_trading_bars(130, friday, 0);
        let dup = messy_bars[40].clone();
        messy_bars.push(dup);
        let mut future = messy_bars[0].clone();
        future.date = "2026-12-21".into();
        messy_bars.push(future);
        messy_bars.reverse();
        let last_c = make_trading_bars(130, friday, 0).last().unwrap().close;
        let q_messy = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 1.005,
            change: last_c * 0.005,
            change_pct: 0.5,
            open: last_c,
            high: last_c * 1.01,
            low: last_c * 0.99,
            volume: 100_000,
            turnover: 100_000.0 * last_c,
            turnover_rate: None,
            timestamp: 1_765_000_000,
        };
        scenarios.push((
            "messy_unsorted_dups",
            messy_bars,
            "2026-12-21",
            q_messy,
            None,
            None,
            ConfidenceLevel::High,
            IntradayContext {
                today_date: "2026-12-21".into(),
                benchmark_regime: Some(MarketRegime::Bullish),
                market_up: 3000,
                market_down: 2000,
                volume_ratio: Some(1.0),
                vwap: None,
                ..IntradayContext::default()
            },
        ));

        for (label, bars, today, quote, pos, open, conf, ctx) in &scenarios {
            let prepared = PreparedLiveHistory::from_historical(bars, today);
            assert!(prepared.is_for_today(today));
            for &strat in &StrategyId::ALL {
                let raw = evaluate_live_signal_raw(
                    "sh600519",
                    "CN",
                    "测试股",
                    bars,
                    quote,
                    strat,
                    *conf,
                    62.5,
                    55.0,
                    open.as_ref(),
                    pos.as_ref(),
                    ctx,
                    1_765_000_000,
                );
                let fast = evaluate_live_signal_from_base(
                    "sh600519",
                    "CN",
                    "测试股",
                    &prepared,
                    quote,
                    strat,
                    *conf,
                    62.5,
                    55.0,
                    open.as_ref(),
                    pos.as_ref(),
                    ctx,
                    1_765_000_000,
                );
                assert_live_signal_eq(&raw, &fast, &format!("{}:{:?}", label, strat));
            }
        }
    }

    #[test]
    fn early_phase_downgrades_buy_but_keeps_stop_loss_immediate() {
        // Construct a clean TrendPullback setup that triggers Buy when Closed/Intraday
        let bars = make_trading_bars(140, NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), 0);
        let last_c = bars.last().unwrap().close;
        let mut pt = {
            let ind = IndicatorSeries::compute(&bars);
            EvalPoint::from_series(&bars, &ind, bars.len() - 1, StrengthPoint::default(), false, Some(true))
        };
        let atr = last_c * 0.025;
        pt.ma20 = Some(last_c * 1.01);
        pt.ma60 = Some(last_c * 0.97);
        pt.ma60_prev10 = Some(last_c * 0.95);
        pt.atr14 = Some(atr);
        pt.atr_pct = Some(2.5);
        pt.rsi6 = Some(30.0);
        pt.open = last_c * 0.995;
        pt.low = last_c * 0.985;
        pt.high = last_c * 1.01;
        pt.close = last_c;
        pt.prev_close = Some(last_c * 0.995);
        pt.active_support_ma = Some((20, last_c * 1.01));
        pt.z_bias20 = Some((last_c - last_c * 1.01) / atr);
        pt.strength = StrengthPoint {
            rs20_pct120: Some(0.8),
            rs5_pct120: Some(0.75),
            ..StrengthPoint::default()
        };
        pt.above_vwap = Some(true);

        let quote = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c,
            change: last_c * 0.005,
            change_pct: 0.5,
            open: last_c * 0.995,
            high: last_c * 1.01,
            low: last_c * 0.985,
            volume: 80_000,
            turnover: 80_000.0 * last_c,
            turnover_rate: None,
            timestamp: 1_765_000_000,
        };

        let ctx_intraday = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            market_up: 3000,
            market_down: 1800,
            volume_ratio: Some(0.80),
            vwap: Some(last_c * 0.995),
            phase: RadarPhase::Intraday,
            allow_sector_lag: true,
            vol_progress: 0.5,
            ..IntradayContext::default()
        };
        let sig_buy = evaluate_live_signal_from_point(
            "sh600519",
            "CN",
            "测试股",
            Some(&pt),
            bars.len() - 1,
            bars.len(),
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            68.0,
            60.0,
            62.0,
            false,
            None,
            None,
            None,
            Some(0.80),
            &ctx_intraday,
            1_765_000_000,
        );
        assert_eq!(sig_buy.kind, SignalKind::Buy);
        assert!(!sig_buy.factors.is_empty());

        let ctx_early = IntradayContext {
            phase: RadarPhase::Early,
            ..ctx_intraday.clone()
        };
        let sig_early = evaluate_live_signal_from_point(
            "sh600519",
            "CN",
            "测试股",
            Some(&pt),
            bars.len() - 1,
            bars.len(),
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            68.0,
            60.0,
            62.0,
            false,
            None,
            None,
            None,
            Some(0.80),
            &ctx_early,
            1_765_000_000,
        );
        assert_eq!(sig_early.kind, SignalKind::WatchBuy);
        assert!(sig_early.reason.contains("[盘初观察·待确认]"));

        // StopLoss executes immediately even during RadarPhase::Early!
        let pos = StockPosition {
            code: "sh600519".into(),
            market: "CN".into(),
            cost_price: last_c * 1.15,
            quantity: Some(100.0),
            stop_loss_pct: Some(5.0),
            take_profit_pct: Some(15.0),
            updated_at: "2026-12-21".into(),
        };
        let sig_stop = evaluate_live_signal_from_point(
            "sh600519",
            "CN",
            "测试股",
            Some(&pt),
            bars.len() - 1,
            bars.len(),
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            40.0,
            40.0,
            30.0,
            false,
            None,
            Some(&pos),
            None,
            Some(0.80),
            &ctx_early,
            1_765_000_000,
        );
        assert_eq!(sig_stop.kind, SignalKind::StopLoss);

        // SectorLag downgrades Buy -> WatchBuy
        let lag_ctx = StrengthContext {
            tag: Some(StrengthTag::SectorLag),
            label: "强板掉队".into(),
            short_tag: "掉队".into(),
            tone: "down".into(),
            metric_text: "板+3.0%".into(),
            industry_name: Some("白酒".into()),
            alpha_d1: Some(-1.0),
            rs5: Some(0.0),
            rs20: Some(0.0),
            rs20_pct: Some(50.0),
            phase: RadarPhase::Intraday,
            note: "lag".into(),
        };
        let sig_lag = evaluate_live_signal_from_point(
            "sh600519",
            "CN",
            "测试股",
            Some(&pt),
            bars.len() - 1,
            bars.len(),
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::High,
            68.0,
            60.0,
            62.0,
            false,
            None,
            None,
            Some(lag_ctx),
            Some(0.80),
            &ctx_intraday,
            1_765_000_000,
        );
        assert_eq!(sig_lag.kind, SignalKind::WatchBuy);
        assert!(sig_lag.reason.contains("掉队"));
    }

    #[test]
    fn vol_progress_fallback_and_strength_context_with_bench_parity() {
        assert_eq!(resolve_eff_vol_ratio(None, 50_000, Some(100_000.0), 0.25), Some(2.0));
        assert_eq!(resolve_eff_vol_ratio(Some(1.3), 50_000, Some(100_000.0), 0.25), Some(1.3));
        assert_eq!(resolve_eff_vol_ratio(None, 50_000, Some(100_000.0), 0.0), None);

        let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let bars = make_trading_bars(130, fri, 0);
        let bench: Vec<KLineData> = bars
            .iter()
            .enumerate()
            .map(|(i, b)| KLineData {
                date: b.date.clone(),
                open: 3000.0 + i as f64,
                high: 3015.0 + i as f64,
                low: 2990.0 + i as f64,
                close: 3005.0 + i as f64,
                volume: 10_000_000,
                turnover: 3e10,
            })
            .collect();
        let last_c = bars.last().unwrap().close;
        let quote = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "测试股".into(),
            price: last_c * 1.01,
            change: last_c * 0.01,
            change_pct: 1.0,
            open: last_c,
            high: last_c * 1.02,
            low: last_c * 0.99,
            volume: 60_000,
            turnover: 60_000.0 * last_c,
            turnover_rate: None,
            timestamp: 1_765_000_000,
        };
        let ctx = IntradayContext {
            today_date: "2026-12-21".into(),
            benchmark_regime: Some(MarketRegime::Bullish),
            market_up: 3000,
            market_down: 1800,
            volume_ratio: None, // force vol_progress fallback
            vwap: Some(last_c * 1.005),
            phase: RadarPhase::Intraday,
            allow_sector_lag: true,
            vol_progress: 0.5,
            benchmark_live_pct: Some(-1.5),
            industry_name: Some("白酒".into()),
            industry_live_pct: Some(-0.5),
            industry_d5: Some(1.0),
            industry_d20: Some(3.0),
            previous_strength_tag: None,
        };
        let prepared = PreparedLiveHistory::from_historical_with_context(
            &bars,
            Some(&bench),
            None,
            false,
            "2026-12-21",
        );
        let raw = evaluate_live_signal_raw_with_context(
            "sh600519",
            "CN",
            "测试股",
            &bars,
            Some(&bench),
            None,
            false,
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            50.0,
            48.0,
            45.0,
            None,
            None,
            &ctx,
            1_765_000_000,
        );
        let fast = evaluate_live_signal_from_base_inner(
            "sh600519",
            "CN",
            "测试股",
            &prepared,
            &quote,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            50.0,
            48.0,
            45.0,
            false,
            None,
            None,
            &ctx,
            1_765_000_000,
        );
        assert_live_signal_eq(&raw, &fast, "strength_parity_low_conf");
        assert!(fast.strength_context.is_some(), "strength_context must be attached even on Low/Neutral");
        assert!(fast.volume_ratio.is_some(), "vol_progress fallback must populate volume_ratio");
    }
}
