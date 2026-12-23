use super::backtest::{round2, round4, ActiveOpenTradeSnapshot, ConfidenceLevel};
use super::indicators::{atr_tail_state, parse_iso_week, sma, true_range};
use super::intraday::IntradayPatternSnapshot;
use super::regime::{adjust_regime_intraday, day_key, MarketRegime};
use super::strength::{StrengthContext, StrengthLiveTail, StrengthTag};
use super::templates::{
    weekly_up, AttentionTier, DeepPullbackState, FactorScore, RadarSetup, RadarStatus, SetupFacts,
    StockStage, StrategyId,
};
use super::universe::is_cn_etf;
use super::StockStrategyProfile;
use crate::domain::{KLineData, Quote, RadarPhase};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Daily MA periods used for nearby-MA detection across desktop, server, and `PreparedLiveHistory`.
pub const NEARBY_MA_PERIODS: [u32; 6] = [5, 10, 20, 30, 60, 120];

/// 用户手工录入的个股持仓（可选，用于融合真实成本价、结构防线与自定义止盈止损）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockPosition {
    pub code: String,
    pub market: String,
    pub cost_price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,
    /// 自定义止损百分比（正数，如 `5.0` 表示跌 5% 止损）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_pct: Option<f64>,
    /// 自定义止盈百分比（正数，如 `12.0` 表示涨 12% 止盈）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<f64>,
    /// 手动止损价优先于止损百分比和自动防线。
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
            self.auto_stop_price = self
                .entry_date
                .as_deref()
                .and_then(|d| history.full.position_days.get(d))
                .and_then(|day| day.structure_low);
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
pub fn trim_stale_last_close<T>(prior: &mut Vec<T>, close_of: impl Fn(&T) -> f64, prev_close: f64) {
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
    pub beijing_hhmm: Option<u32>,
    pub composite_regime: Option<MarketRegime>,
    pub index_intraday_pct: Option<f64>,
    pub index_above_vwap: Option<bool>,
    pub sector_strong: Option<bool>,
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
            beijing_hhmm: None,
            composite_regime: None,
            index_intraday_pct: None,
            index_above_vwap: None,
            sector_strong: None,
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
    #[serde(default)]
    pub attention_tier: AttentionTier,
    #[serde(default)]
    pub radar_status: RadarStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<RadarSetup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_level_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_level_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidation_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidation_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resonance_tag: Option<String>,
    #[serde(default)]
    pub sample_low: bool,
    #[serde(default)]
    pub backtest_trade_count: usize,
    #[serde(default)]
    pub backtest_win_rate: f64,
    #[serde(default)]
    pub backtest_profit_factor: f64,
    #[serde(default)]
    pub backtest_avg_return_pct: f64,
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
    peak: f64,
    structure_low: Option<f64>,
}

// The suffix maximum makes a position lookup independent of holding duration.
fn position_days(
    bars: &[KLineData],
    closes: &[f64],
) -> std::sync::Arc<HashMap<String, PositionDay>> {
    let mut deep = DeepPullbackState::default();
    let mut history = HashMap::with_capacity(bars.len());
    let ma5 = sma(closes, 5);
    let (_, days, depths, lows) = super::indicators::compute_pullback_metrics(bars);
    for (i, b) in bars.iter().enumerate() {
        deep.step(days[i], depths[i], b.close, b.high, b.low, ma5[i]);
        history.insert(
            day_key(&b.date).to_owned(),
            PositionDay {
                peak: b.high,
                structure_low: deep.structure_low(lows[i]),
            },
        );
    }
    let mut peak = 0_f64;
    for b in bars.iter().rev() {
        peak = peak.max(b.high);
        history.get_mut(day_key(&b.date)).unwrap().peak = peak;
    }
    history.into()
}

#[derive(Debug, Clone)]
struct LiveTailState {
    facts: SetupFacts,
    position_days: std::sync::Arc<HashMap<String, PositionDay>>,
    prior_len: usize,
    prev_bar_close: f64,
    nearby_ma_sums: [Option<f64>; 6],
    recent: Vec<f64>,
    atr_sum: Option<f64>,
    peak25: f64,
    peak_age: u16,
    strength_tail: StrengthLiveTail,
}
impl LiveTailState {
    fn from_prior(
        prior: &[KLineData],
        bench_bars: Option<&[KLineData]>,
        industry_bars: Option<&[KLineData]>,
        is_etf: bool,
    ) -> Self {
        let m = prior.len();
        let closes: Vec<_> = prior.iter().map(|b| b.close).collect();
        let nearby_ma_sums = NEARBY_MA_PERIODS.map(|p| {
            m.checked_sub(p as usize - 1)
                .map(|start| closes[start..].iter().sum())
        });
        let (prev, partial) = atr_tail_state(prior, 14);
        let (peak_age, peak25) =
            prior
                .iter()
                .rev()
                .take(25)
                .enumerate()
                .fold((0, 0.0), |(age, high), (i, b)| {
                    if b.high > high {
                        ((i + 1) as u16, b.high)
                    } else {
                        (age, high)
                    }
                });
        Self {
            facts: SetupFacts::new(
                prior,
                prior,
                weekly_up(prior).last().copied().unwrap_or(false),
            )
            .unwrap_or_default(),
            position_days: position_days(prior, &closes),
            prior_len: m,
            prev_bar_close: closes.last().copied().unwrap_or_default(),
            nearby_ma_sums,
            recent: closes[m.saturating_sub(9)..].to_vec(),
            atr_sum: prev.map(|x| x * 13.0).or(partial),
            peak25,
            peak_age,
            strength_tail: StrengthLiveTail::from_prior(prior, bench_bars, industry_bars, is_etf),
        }
    }
}

/// Completed daily facts, independent of simulated fills.
#[derive(Debug, Clone)]
pub struct PreparedLiveHistory {
    for_today: String,
    today_bar: Option<KLineData>,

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
            today_bar: historical
                .iter()
                .rev()
                .find(|b| day_key(&b.date) == today_date && b.volume > 0)
                .cloned(),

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
        &tail.recent[tail.recent.len().saturating_sub(4)..]
    }

    /// Last 9 completed daily closes for intraday live MA10 evaluation.
    #[inline]
    pub fn prev_closes_for_ma10(&self, prev_close: Option<f64>) -> &[f64] {
        let tail = self.select_tail(prev_close);
        &tail.recent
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

impl LiveSignal {
    fn set_backtest(&mut self, p: &StockStrategyProfile) {
        self.sample_low = p.trade_count < 4;
        self.backtest_trade_count = p.trade_count;
        self.backtest_win_rate = p.win_rate;
        self.backtest_profit_factor = p.profit_factor;
        self.backtest_avg_return_pct = p.expectancy_pct;
    }
}
impl RadarStatus {
    fn display(
        self,
    ) -> (
        SignalKind,
        StockStage,
        AttentionTier,
        &'static str,
        &'static str,
    ) {
        use AttentionTier::*;
        use RadarStatus::*;
        use SignalKind::*;
        use StockStage::*;
        match self {
            StopLossHit => (
                StopLoss,
                WaitPullback,
                PositionAlert,
                "触及止损",
                "已跌至止损价，按计划止损",
            ),
            NearStopLoss => (
                StopLoss,
                WaitPullback,
                PositionAlert,
                "临近防线",
                "距防线不超过2%，留意破位",
            ),
            IntradayFadeTrim => (
                Sell,
                WaitPullback,
                PositionAlert,
                "冲高减仓",
                "冲高回落，连续5分钟跌破分时均价，考虑减仓",
            ),
            TrailingTakeProfit => (
                Sell,
                WaitPullback,
                PositionAlert,
                "止盈提醒",
                "已触发止盈条件，注意锁定利润",
            ),
            HoldingSafe => (
                Hold,
                WaitPullback,
                Quiet,
                "继续持有",
                "尚未触及止损或止盈条件",
            ),
            BuyBreakout => (
                Buy,
                PullbackReady,
                BuyTriggered,
                "平台突破",
                "放量突破近15日收盘高点",
            ),
            BuyPullbackMa20 => (
                Buy,
                PullbackReady,
                BuyTriggered,
                "回踩企稳",
                "缩量回踩MA20后放量收阳",
            ),
            BuyDeepRebound => (
                Buy,
                WaitBWave,
                BuyTriggered,
                "深调反包",
                "深调后放量反弹，股价回到昨日高点附近",
            ),
            EarlyWatch => (
                WatchBuy,
                PullbackReady,
                BuyApproaching,
                "早盘观察",
                "开盘波动大，等到09:40再确认",
            ),
            AfternoonCaution => (
                WatchBuy,
                PullbackReady,
                BuyApproaching,
                "午后慎追",
                "午后拉升，等到14:15再确认",
            ),
            NearMa20 => (
                WatchBuy,
                PullbackReady,
                BuyApproaching,
                "临近MA20",
                "接近MA20支撑，等待放量企稳",
            ),
            NearBreakout => (
                WatchBuy,
                PullbackReady,
                BuyApproaching,
                "临近突破",
                "接近平台上沿，等待放量突破",
            ),
            DeepWatch => (
                WatchBuy,
                WaitBWave,
                BuyApproaching,
                "深调观察",
                "深调至MA60附近，等待反包",
            ),
            WeakExcluded => (
                Neutral,
                TrendBroken,
                Quiet,
                "弱势不做",
                "MA60未上行或股价已跌破防线",
            ),
            DefenseBlocked => (
                Neutral,
                WaitPullback,
                Quiet,
                "逆风防守",
                "大盘走弱，暂停开仓",
            ),
            Overheated => (
                Neutral,
                WaitPullback,
                Quiet,
                "过热不追",
                "近60日涨幅超过50%，等待回调",
            ),
            WatchQuiet => (Neutral, WaitPullback, Quiet, "观望", "暂未出现合适买点"),
        }
    }
}

fn format_px(v: f64, is_etf: bool) -> String {
    if is_etf {
        format!("{:.3}", v)
    } else {
        format!("{:.2}", v)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_radar_reason(
    status: RadarStatus,
    fallback: &'static str,
    c: f64,
    is_etf: bool,
    f: &SetupFacts,
    level: Option<(f64, &'static str)>,
    stop: Option<f64>,
    eff_vr: Option<f64>,
    tag: Option<&'static str>,
    pnl_pct: Option<f64>,
    above_vwap: Option<bool>,
) -> String {
    use RadarStatus::*;
    let tag_suffix = tag
        .filter(|t| *t != "午后慎追" && *t != "大盘逆风")
        .map(|t| format!(" · {t}"))
        .unwrap_or_default();
    let vwap_suffix = if above_vwap == Some(true) {
        " · 分时站稳均价"
    } else {
        ""
    };
    let vr_text = eff_vr
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| format!("({v:.1}x)"))
        .unwrap_or_default();
    let signed = |v: f64| format!("{v:+.1}%");

    match status {
        StopLossHit => {
            let s = stop
                .map(|v| format_px(v, is_etf))
                .unwrap_or_else(|| "--".into());
            let pnl = pnl_pct
                .map(|p| format!(" · 浮盈{}", signed(p)))
                .unwrap_or_default();
            format!("已跌破止损位{s}{pnl} · 按计划止损")
        }
        NearStopLoss => match level {
            Some((lv, "MA60防线")) if lv > 0.0 => {
                let dist = (c / lv - 1.0) * 100.0;
                format!(
                    "已破MA20 · 距MA60防线{}仅{} · 留意破位",
                    format_px(lv, is_etf),
                    signed(dist)
                )
            }
            Some((lv, _)) if lv > 0.0 => {
                let dist = (c / lv - 1.0) * 100.0;
                format!(
                    "距止损位{}仅{} · 留意破位",
                    format_px(lv, is_etf),
                    signed(dist)
                )
            }
            _ => fallback.into(),
        },
        IntradayFadeTrim => {
            let pnl = pnl_pct
                .map(|p| format!("浮盈{}", signed(p)))
                .unwrap_or_else(|| "盈利中".into());
            format!("{pnl}冲高回落破分时均价 · 留意减仓锁利")
        }
        TrailingTakeProfit => match level {
            Some((lv, lbl)) if lv > 0.0 => {
                format!("触及{lbl}({}) · 注意锁定利润", format_px(lv, is_etf))
            }
            _ => fallback.into(),
        },
        HoldingSafe => match stop {
            Some(v) if v > 0.0 => format!("趋势正常 · 防线看{}", format_px(v, is_etf)),
            _ => fallback.into(),
        },
        BuyBreakout => {
            let lv = level
                .map(|(v, _)| format_px(v, is_etf))
                .unwrap_or_default();
            format!("放量{vr_text}过15日高点{lv}{vwap_suffix}{tag_suffix}")
        }
        BuyPullbackMa20 => {
            let lv = level
                .map(|(v, _)| format_px(v, is_etf))
                .unwrap_or_default();
            format!("缩量回踩MA20({lv})后放量{vr_text}企稳{vwap_suffix}{tag_suffix}")
        }
        BuyDeepRebound => {
            format!("破MA20深调后放量{vr_text}反包昨高{vwap_suffix}{tag_suffix} · 高波动博弈")
        }
        EarlyWatch => "早盘异动 · 待09:40后站稳分时均价确认".into(),
        AfternoonCaution => "13:00-14:15午后拉升回落率高 · 谨慎观察".into(),
        NearMa20 if f.ma20 > 0.0 => {
            let dist = (c / f.ma20 - 1.0) * 100.0;
            format!(
                "距MA20支撑{}仅{} · 盯分时站稳均价转强",
                format_px(f.ma20, is_etf),
                signed(dist)
            )
        }
        NearBreakout if f.breakout > 0.0 => {
            let dist = (c / f.breakout - 1.0) * 100.0;
            format!(
                "距15日高点{}仅{} · 盯放量突破",
                format_px(f.breakout, is_etf),
                signed(dist)
            )
        }
        DeepWatch if f.ma60 > 0.0 => {
            let dist = (c / f.ma60 - 1.0) * 100.0;
            format!(
                "破MA20回踩MA60防线{}({}) · 等放量强阳反包",
                format_px(f.ma60, is_etf),
                signed(dist)
            )
        }
        Overheated => format!("近60日已涨+{:.0}% · 鱼尾风险高暂不追", f.ret60),
        _ => fallback.into(),
    }
}

#[derive(Default)]
struct Decision {
    status: RadarStatus,
    setup: Option<RadarSetup>,
    level: Option<(f64, &'static str)>,
    stop: Option<f64>,
    tag: Option<&'static str>,
}

fn holding(
    pos: &StockPosition,
    b: &KLineData,
    ma: [Option<f64>; 4],
    prior_peak: f64,
    bull: bool,
    fade: bool,
) -> Decision {
    use RadarStatus::*;
    let [ma5, ma10, ma20, ma60] = ma;
    let c = b.close;
    let cost = pos.cost_price;
    let stop = pos
        .stop_loss_price
        .or_else(|| pos.stop_loss_pct.map(|p| cost * (1.0 - p / 100.0)))
        .unwrap_or_else(|| (cost * 0.93).max(pos.auto_stop_price.unwrap_or_default()));
    let defense = ma60.filter(|&m| c >= m && ma20.is_some_and(|m20| c < m20));
    let mut level = defense.map(|v| (v, "MA60防线")).unwrap_or((stop, "止损线"));
    let peak = prior_peak.max(b.high).max(c);
    let status = if c <= stop {
        level = (stop, "止损线");
        StopLossHit
    } else if c <= stop * 1.02 || defense.is_some_and(|m| c <= m * 1.02) {
        if !defense.is_some_and(|m| c <= m * 1.02) {
            level = (stop, "止损线")
        }
        NearStopLoss
    } else if fade && peak >= cost * if bull { 1.12 } else { 1.07 } {
        IntradayFadeTrim
    } else if let Some(target) = pos
        .take_profit_pct
        .map(|p| cost * (1.0 + p / 100.0))
        .filter(|&v| c >= v)
    {
        level = (target, "目标止盈");
        TrailingTakeProfit
    } else if bull && peak >= cost * 1.08 && (ma10.is_some_and(|m| c < m) || c <= cost * 1.01) {
        level = if c <= cost * 1.01 {
            (cost * 1.01, "保本止盈")
        } else {
            (ma10.unwrap(), "MA10止盈")
        };
        TrailingTakeProfit
    } else if !bull && peak >= cost * 1.06 && ma5.is_some_and(|m| c < m) {
        level = (ma5.unwrap(), "MA5止盈");
        TrailingTakeProfit
    } else {
        HoldingSafe
    };
    Decision {
        status,
        level: Some(level),
        stop: Some(stop),
        ..Default::default()
    }
}

fn watch(
    f: &SetupFacts,
    b: &KLineData,
    etf: bool,
    limit: f64,
    vr: f64,
    regime: MarketRegime,
    ctx: &IntradayContext,
) -> Decision {
    use RadarSetup::*;
    use RadarStatus::*;
    let c = b.close;
    let gate = |status| Decision {
        status,
        ..Default::default()
    };
    if !f.ma60_up || c < f.ma60 * 0.985 {
        return gate(WeakExcluded);
    }
    if regime == MarketRegime::Bearish {
        return Decision {
            tag: Some("大盘逆风"),
            ..gate(DefenseBlocked)
        };
    }
    if c >= f.ma20 * 0.995 && f.ret60 > 50.0 {
        return gate(Overheated);
    }
    let trading = ctx.phase != RadarPhase::Closed;
    let snap = ctx.intraday.as_ref().filter(|s| trading && s.bar_count > 0);
    let hhmm = ctx
        .intraday
        .as_ref()
        .and_then(|s| s.latest_hhmm)
        .or(ctx.beijing_hhmm);
    let weak =
        ctx.index_intraday_pct.is_some_and(|p| p <= -1.0) && ctx.index_above_vwap == Some(false);
    let mut tag = if weak {
        Some("逆势抗跌")
    } else if ctx.index_above_vwap == Some(true) && ctx.index_intraday_pct >= Some(0.0) {
        Some("大盘共振")
    } else if ctx.sector_strong == Some(true) {
        Some("板块共振")
    } else {
        None
    };
    let ok = snap.map_or_else(
        || b.high > b.low && (c - b.low) / (b.high - b.low) >= 0.55,
        |s| s.above_vwap_streak_mins >= 5 && s.pos_in_day_range >= Some(0.55),
    );
    let cap = if limit > 0.1 { 1.175 } else { 1.088 };
    let thresholds = if weak {
        [1.6, 1.5, 1.5]
    } else {
        [1.6, 1.2, 1.3]
    };
    let trigger = f
        .trigger(b, etf, vr, thresholds)
        .filter(|_| ok && (!trading || c < f.prev * cap));
    let (setup, status, stop) = if let Some(setup) = trigger {
        let status = if trading && hhmm < Some(940) {
            EarlyWatch
        } else if trading && matches!(hhmm, Some(1300..=1414)) {
            tag = Some("午后慎追");
            AfternoonCaution
        } else {
            match setup {
                BreakoutA2 => BuyBreakout,
                PullbackMa20A1 => BuyPullbackMa20,
                DeepReboundB1 => BuyDeepRebound,
            }
        };
        (setup, status, f.stop(b, setup, etf))
    } else if f.ret60 <= 35.0 && f.ma20_up && (0.995..=1.035).contains(&(c / f.ma20)) {
        (PullbackMa20A1, NearMa20, f.ma20 * 0.985)
    } else if f.ret60 <= 50.0
        && f.ma20_up
        && f.range10 <= 16.0
        && (0.965..=1.02).contains(&(c / f.breakout))
    {
        (BreakoutA2, NearBreakout, f.breakout * 0.97)
    } else if f.weekly_up && f.prev < f.ma20 * 0.985 && (0.98..=1.06).contains(&(c / f.ma60)) {
        (DeepReboundB1, DeepWatch, f.ma60 * 0.97)
    } else {
        return gate(WatchQuiet);
    };
    Decision {
        status,
        setup: Some(setup),
        level: Some(f.level(setup)),
        stop: Some(stop),
        tag,
    }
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
    let tail = prepared.select_tail(Some(quote.price - quote.change));
    let valid = quote.price.is_finite() && quote.price > 0.0;
    let f = &tail.facts;
    let trading = ctx.phase != RadarPhase::Closed;
    let daily = prepared
        .today_bar
        .as_ref()
        .filter(|_| !trading && prepared.is_for_today(&ctx.today_date));
    let volume = if quote.volume > 0 {
        quote.volume
    } else {
        daily.map_or(0, |b| b.volume)
    };
    let eff_vr = ctx
        .volume_ratio
        .filter(|v| v.is_finite() && *v >= 0.0)
        .or_else(|| (!trading && f.vma20 > 0.0).then(|| volume as f64 / f.vma20));
    let eff_vwap = ctx.intraday.as_ref().and_then(|s| s.vwap).or(ctx.vwap);
    let above_vwap = eff_vwap
        .filter(|&v| v.is_finite() && v > 0.0)
        .map(|v| quote.price >= v);
    let snap = ctx.intraday.as_ref().filter(|_| trading);
    let c = if valid { quote.price } else { 0.0 };
    let open = if quote.open > 0.0 {
        quote.open
    } else {
        snap.and_then(|s| s.day_open)
            .or_else(|| daily.map(|b| b.open))
            .unwrap_or(c)
    };
    let high = quote
        .high
        .max(daily.map_or(0.0, |b| b.high))
        .max(c)
        .max(open)
        .max(snap.and_then(|s| s.day_high).unwrap_or_default());
    let low = if quote.low > 0.0 {
        quote.low
    } else {
        snap.and_then(|s| s.day_low)
            .or_else(|| daily.map(|b| b.low))
            .unwrap_or(open)
    }
    .min(c)
    .min(open);
    let b = KLineData {
        date: String::new(),
        open,
        high,
        low,
        close: c,
        volume,
        turnover: quote.turnover,
    };
    let ma = |k: usize| tail.nearby_ma_sums[k].map(|sum| (sum + c) / NEARBY_MA_PERIODS[k] as f64);
    let atr_pct = tail
        .atr_sum
        .filter(|_| valid)
        .map(|sum| (sum + true_range(high, low, tail.prev_bar_close)) / 14.0 / c * 100.0);
    let pullback_days = if high >= tail.peak25 {
        0
    } else {
        tail.peak_age
    };
    let depth = if valid {
        (1.0 - c / high.max(tail.peak25)) * 100.0
    } else {
        0.0
    };
    let (_, strength_ctx) = tail.strength_tail.eval_live(
        code,
        quote,
        ma(2),
        atr_pct,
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
    let regime = adjust_regime_intraday(
        ctx.composite_regime
            .or(ctx.benchmark_regime)
            .unwrap_or(MarketRegime::Neutral),
        ctx.market_up,
        ctx.market_down,
    )
    .regime;
    let d = if !valid {
        Decision {
            status: if position.is_some() {
                RadarStatus::HoldingSafe
            } else {
                RadarStatus::WatchQuiet
            },
            ..Default::default()
        }
    } else if let Some(pos) = position {
        let peak = pos
            .entry_date
            .as_deref()
            .and_then(|date| tail.position_days.get(date))
            .map_or(0.0, |day| day.peak);
        holding(
            pos,
            &b,
            [ma(0), ma(1), ma(2), ma(4)],
            peak,
            regime == MarketRegime::Bullish,
            snap.is_some_and(|s| s.vwap_fade_trim_ready),
        )
    } else {
        watch(
            f,
            &b,
            is_etf,
            super::limit_rate_for(code),
            eff_vr.unwrap_or_default(),
            regime,
            ctx,
        )
    };
    let (kind, stage, attention_tier, badge, fallback_reason) = d.status.display();
    let level = d.level.map(|l| round4(l.0));
    let stop_rounded = d.stop.map(round4);
    let pnl_pct = position
        .filter(|_| valid)
        .map(|p| round2((c / p.cost_price - 1.0) * 100.0));
    let dynamic_reason = if valid {
        build_radar_reason(
            d.status,
            fallback_reason,
            c,
            is_etf,
            f,
            d.level,
            stop_rounded,
            eff_vr,
            d.tag,
            pnl_pct,
            above_vwap,
        )
    } else {
        "暂无有效报价".into()
    };
    LiveSignal {
        code: code.into(),
        market: market.into(),
        name: name.into(),
        kind,
        stage,
        attention_tier,
        radar_status: d.status,
        setup: d.setup,
        key_level_price: level,
        key_level_label: d.level.map(|l| l.1.into()),
        invalidation_price: stop_rounded,
        invalidation_pct: stop_rounded
            .filter(|_| valid)
            .map(|v| round2((v / c - 1.0) * 100.0)),
        resonance_tag: d.tag.map(Into::into),
        sample_low: true,
        backtest_trade_count: 0,
        backtest_win_rate: win_rate,
        backtest_profit_factor: 0.0,
        backtest_avg_return_pct: 0.0,
        strategy: best_strategy,
        strategy_name: best_strategy.display_name().into(),
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        score: kind.sort_rank(),
        current_price: round4(c),
        reference_price: level,
        stop_loss_price: stop_rounded,
        target_price: position
            .and_then(|p| p.take_profit_pct.map(|v| round4(p.cost_price * (1.0 + v / 100.0)))),
        volume_ratio: eff_vr.map(round2),
        vwap_diff_pct: eff_vwap
            .filter(|&v| v > 0.0 && valid)
            .map(|v| round2((c / v - 1.0) * 100.0)),
        market_regime: regime,
        position_pnl_pct: pnl_pct,
        has_position: position.is_some(),
        reason: dynamic_reason,
        badge_text: if valid {
            badge.into()
        } else {
            "等待报价".into()
        },
        strength_context: valid.then_some(strength_ctx),
        factors: vec![],
        intraday_tag: d.tag.map(Into::into),
        pullback_days,
        pullback_depth_pct: round2(depth),
        n_stop_price: position
            .and_then(|p| p.auto_stop_price)
            .or(d.stop)
            .map(round4),
        updated_at: now_ts,
    }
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
    let prepared = PreparedLiveHistory::from_historical_with_context(
        historical_bars,
        bench_bars,
        industry_bars,
        is_etf,
        &ctx.today_date,
    );
    evaluate_live_signal_from_base_inner(
        code,
        market,
        name,
        &prepared,
        quote,
        best_strategy,
        confidence,
        win_rate,
        shrunk_win_rate,
        oos_win_rate,
        is_etf,
        _active_open_trade,
        position,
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
    let mut raw = evaluate_live_signal_from_base_inner(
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

    if let Some(p) = profile {
        raw.set_backtest(p)
    }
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
    let mut raw = evaluate_live_signal_raw_with_context(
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

    if let Some(p) = profile {
        raw.set_backtest(p)
    }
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
        if raw.kind == SignalKind::StopLoss
            || self.entries.get(key).is_some_and(|e| {
                raw.has_position != e.confirmed.has_position
                    || (e.confirmed.kind == SignalKind::Buy && raw.kind != SignalKind::Buy)
            })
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
            held.invalidation_pct = held
                .invalidation_price
                .filter(|_| raw.current_price > 0.0)
                .map(|p| round2((p / raw.current_price - 1.0) * 100.0));
            held.sample_low = raw.sample_low;
            held.backtest_trade_count = raw.backtest_trade_count;
            held.backtest_win_rate = raw.backtest_win_rate;
            held.backtest_profit_factor = raw.backtest_profit_factor;
            held.backtest_avg_return_pct = raw.backtest_avg_return_pct;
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
            attention_tier: Default::default(),
            radar_status: Default::default(),
            setup: Default::default(),
            key_level_price: Default::default(),
            key_level_label: Default::default(),
            invalidation_price: Default::default(),
            invalidation_pct: Default::default(),
            resonance_tag: Default::default(),
            sample_low: Default::default(),
            backtest_trade_count: Default::default(),
            backtest_win_rate: Default::default(),
            backtest_profit_factor: Default::default(),
            backtest_avg_return_pct: Default::default(),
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
        assert_eq!(
            d.update(key, dummy_signal(SignalKind::Neutral, 100, 1500.0))
                .kind,
            SignalKind::Neutral
        );
        assert_eq!(
            d.update(key, dummy_signal(SignalKind::Buy, 102, 1501.0))
                .kind,
            SignalKind::Neutral
        );
        assert_eq!(
            d.update(key, dummy_signal(SignalKind::Buy, 104, 1502.0))
                .kind,
            SignalKind::Neutral
        );
        assert_eq!(
            d.update(key, dummy_signal(SignalKind::Buy, 106, 1503.0))
                .kind,
            SignalKind::Buy
        );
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
            None,
            &ctx,
            100,
        );
        let prep = PreparedLiveHistory::from_historical(&bars, "2026-12-21");
        let fast = evaluate_live_signal_from_base(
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
            None,
            &ctx,
            100,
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
        assert!(position
            .with_tracking(Some("2026-12-22".into()), None, false)
            .is_err());
    }
    use super::super::templates::setup_bars;
    use RadarSetup::*;
    use RadarStatus::*;
    fn sample(setup: RadarSetup) -> (Vec<KLineData>, Quote, IntradayContext) {
        let mut bars = setup_bars(setup);
        let b = bars.pop().unwrap();
        let change = b.close - bars.last().unwrap().close;
        let quote = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "样本".into(),
            price: b.close,
            open: b.open,
            low: b.low,
            high: b.high,
            volume: b.volume,
            change,
            change_pct: change / (b.close - change) * 100.0,
            turnover: 0.0,
            turnover_rate: None,
            timestamp: 1,
        };
        let ctx = IntradayContext {
            today_date: b.date,
            phase: RadarPhase::Intraday,
            beijing_hhmm: Some(1000),
            volume_ratio: Some(2.0),
            intraday: Some(IntradayPatternSnapshot {
                bar_count: 30,
                above_vwap_streak_mins: 5,
                pos_in_day_range: Some(0.8),
                ..Default::default()
            }),
            ..Default::default()
        };
        (bars, quote, ctx)
    }
    fn live(
        bars: &[KLineData],
        q: &Quote,
        ctx: &IntradayContext,
        pos: Option<&StockPosition>,
    ) -> LiveSignal {
        evaluate_live_signal_raw(
            &q.code,
            &q.market,
            &q.name,
            bars,
            q,
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            0.0,
            0.0,
            None,
            pos,
            ctx,
            10,
        )
    }
    #[test]
    fn radar_triggers_and_session_boundaries() {
        for (setup, status) in [
            (BreakoutA2, BuyBreakout),
            (PullbackMa20A1, BuyPullbackMa20),
            (DeepReboundB1, BuyDeepRebound),
        ] {
            let (bars, q, mut ctx) = sample(setup);
            for (time, want) in [
                (939, EarlyWatch),
                (940, status),
                (1300, AfternoonCaution),
                (1414, AfternoonCaution),
                (1415, status),
            ] {
                ctx.intraday.as_mut().unwrap().latest_hhmm = Some(time);
                let sig = live(&bars, &q, &ctx, None);
                assert_eq!(sig.radar_status, want, "{setup:?} {time}");
                assert_eq!(sig.setup, Some(setup));
                assert_eq!(sig.stop_loss_price, sig.invalidation_price);
                assert!(sig.invalidation_pct.unwrap() < 0.0);
                assert_eq!(
                    sig.attention_tier,
                    if want == status {
                        AttentionTier::BuyTriggered
                    } else {
                        AttentionTier::BuyApproaching
                    }
                );
            }
            ctx.intraday.as_mut().unwrap().above_vwap_streak_mins = 4;
            assert_ne!(live(&bars, &q, &ctx, None).kind, SignalKind::Buy);
            ctx.phase = RadarPhase::Closed;
            ctx.volume_ratio = None;
            assert_eq!(live(&bars, &q, &ctx, None).radar_status, status);
        }
    }
    #[test]
    fn chase_cap_and_closed_daily_fallback() {
        let (mut bars, mut q, mut ctx) = sample(BreakoutA2);
        let pc = bars.last().unwrap().close;
        q.price = pc * 1.088;
        q.change = q.price - pc;
        q.high = q.price;
        assert_ne!(live(&bars, &q, &ctx, None).kind, SignalKind::Buy);
        q.code = "sz300001".into();
        assert_eq!(live(&bars, &q, &ctx, None).kind, SignalKind::Buy);
        q.price = pc * 1.175;
        q.change = q.price - pc;
        q.high = q.price;
        assert_ne!(live(&bars, &q, &ctx, None).kind, SignalKind::Buy);
        ctx.phase = RadarPhase::Closed;
        ctx.volume_ratio = None;
        bars.push(KLineData {
            date: ctx.today_date.clone(),
            open: pc,
            high: q.price,
            low: pc,
            close: q.price,
            volume: q.volume,
            turnover: 0.0,
        });
        q.open = 0.0;
        q.high = 0.0;
        q.low = 0.0;
        q.volume = 0;
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, BuyBreakout);
    }

    #[test]
    fn radar_gates_and_watch_zones() {
        let (mut bars, mut q, mut ctx) = sample(BreakoutA2);
        ctx.composite_regime = Some(MarketRegime::Bearish);
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, DefenseBlocked);
        ctx.composite_regime = Some(MarketRegime::Neutral);
        q.price = 89.0;
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, WeakExcluded);
        q.price = 101.0;
        bars[119].close = 60.0;
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, Overheated);
        bars[119].close = 70.0;
        q.price = 98.0;
        ctx.volume_ratio = Some(0.5);
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, NearBreakout);
        bars[119].close = 92.0;
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, NearMa20);
        q.price = 106.0;
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, WatchQuiet);
        let (bars, q, mut ctx) = sample(DeepReboundB1);
        ctx.volume_ratio = Some(1.0);
        assert_eq!(live(&bars, &q, &ctx, None).radar_status, DeepWatch);
    }
    #[test]
    fn weak_index_raises_volume_threshold_without_freezing() {
        let (bars, q, mut ctx) = sample(PullbackMa20A1);
        ctx.index_intraday_pct = Some(-1.0);
        ctx.index_above_vwap = Some(false);
        ctx.volume_ratio = Some(1.49);
        assert_ne!(live(&bars, &q, &ctx, None).kind, SignalKind::Buy);
        ctx.volume_ratio = Some(1.5);
        let s = live(&bars, &q, &ctx, None);
        assert_eq!(s.kind, SignalKind::Buy);
        assert_eq!(s.resonance_tag.as_deref(), Some("逆势抗跌"));
        ctx.index_above_vwap = Some(true);
        ctx.index_intraday_pct = Some(0.0);
        assert_eq!(
            live(&bars, &q, &ctx, None).resonance_tag.as_deref(),
            Some("大盘共振")
        );
        ctx.index_above_vwap = None;
        ctx.sector_strong = Some(true);
        assert_eq!(
            live(&bars, &q, &ctx, None).resonance_tag.as_deref(),
            Some("板块共振")
        );
    }
    #[test]
    fn holding_priority_manual_stops_and_peak_tracking() {
        let (mut bars, mut q, mut ctx) = sample(BreakoutA2);
        let mut p = StockPosition::validated_new(
            q.code.clone(),
            q.market.clone(),
            100.0,
            None,
            Some(4.0),
            None,
            Some(95.0),
            ctx.today_date.clone(),
        )
        .unwrap();
        ctx.beijing_hhmm = Some(931);
        for (price, want) in [
            (95.0, StopLossHit),
            (96.0, NearStopLoss),
            (101.0, HoldingSafe),
        ] {
            q.price = price;
            let sig = live(&bars, &q, &ctx, Some(&p));
            assert_eq!(sig.radar_status, want);
            assert_eq!(sig.invalidation_price, Some(95.0));
            assert_ne!(sig.kind, SignalKind::Buy);
        }
        p.stop_loss_price = None;
        assert_eq!(live(&bars, &q, &ctx, Some(&p)).stop_loss_price, Some(96.0));
        p.entry_date = Some(bars[175].date.clone());
        bars[176].high = 108.0;
        ctx.intraday.as_mut().unwrap().vwap_fade_trim_ready = true;
        assert_eq!(
            live(&bars, &q, &ctx, Some(&p)).radar_status,
            IntradayFadeTrim
        );
        ctx.composite_regime = Some(MarketRegime::Bullish);
        assert_eq!(
            live(&bars, &q, &ctx, Some(&p)).radar_status,
            TrailingTakeProfit
        );
        bars[176].high = 113.0;
        assert_eq!(
            live(&bars, &q, &ctx, Some(&p)).radar_status,
            IntradayFadeTrim
        );
        p.entry_date = None;
        p.take_profit_pct = Some(1.0);
        assert_eq!(
            live(&bars, &q, &ctx, Some(&p)).radar_status,
            TrailingTakeProfit
        );
        p.stop_loss_pct = None;
        p.stop_loss_price = Some(85.0);
        q.price = 95.5;
        let near = live(&bars, &q, &ctx, Some(&p));
        assert_eq!(near.radar_status, NearStopLoss);
        assert_eq!(near.key_level_label.as_deref(), Some("MA60防线"));
        assert_eq!(near.invalidation_price, Some(85.0));
    }
    #[test]
    fn profile_summary_and_legacy_wire_defaults() {
        let (bars, q, ctx) = sample(BreakoutA2);
        let mut p = super::super::evaluate_stock_profile(
            &q.code,
            &q.market,
            &q.name,
            &bars,
            &HashMap::new(),
            String::new(),
        );
        p.win_rate = 55.0;
        p.profit_factor = 1.7;
        p.expectancy_pct = 2.0;
        for n in [3, 4] {
            p.trade_count = n;
            let s = evaluate_symbol_signal_debounced(
                &mut SignalDebouncer::default(),
                "a",
                &q.code,
                &q.market,
                &q.name,
                &bars,
                &q,
                Some(&p),
                None,
                &ctx,
                100,
                true,
            );
            assert_eq!(
                (
                    s.sample_low,
                    s.backtest_trade_count,
                    s.backtest_win_rate,
                    s.backtest_profit_factor,
                    s.backtest_avg_return_pct
                ),
                (n < 4, n, 55.0, 1.7, 2.0)
            );
            let mut wire = serde_json::to_value(s).unwrap();
            assert_eq!(wire["setup"], "breakout_a2");
            for k in [
                "attention_tier",
                "radar_status",
                "setup",
                "backtest_trade_count",
            ] {
                wire.as_object_mut().unwrap().remove(k);
            }
            let legacy: LiveSignal = serde_json::from_value(wire).unwrap();
            assert_eq!(legacy.radar_status, WatchQuiet);
            assert_eq!(legacy.attention_tier, AttentionTier::Quiet);
        }
    }
}
