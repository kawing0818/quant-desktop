use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::{KLineData, MinuteData, Quote};
use super::StockStrategyProfile;
use super::backtest::{round2, round4, ActiveOpenTradeSnapshot, ConfidenceLevel};
use super::indicators::IndicatorSeries;
use super::regime::{adjust_regime_intraday, day_key, MarketRegime};
use super::templates::{evaluate_entry, evaluate_exit, OpenTradeState, StrategyId};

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

/// Remove the trailing historical bar when the second-to-last close matches `prev_close` within 0.1%
/// (i.e. the quote has frozen on the prior trading day on weekends/pre-open while the K-line feed
/// already includes that day's bar). Shared by `merge_live_daily_bars` and server `compute_nearby_ma`.
pub fn trim_stale_last_close<T>(
    prior: &mut Vec<T>,
    close_of: impl Fn(&T) -> f64,
    prev_close: f64,
) {
    if prior.len() < 2 || !prev_close.is_finite() || prev_close <= 0.0 {
        return;
    }
    let last_close = close_of(&prior[prior.len() - 1]);
    let second_last = close_of(&prior[prior.len() - 2]);
    let err_last = (last_close - prev_close).abs();
    let err_second = (second_last - prev_close).abs();
    if err_second <= prev_close * 0.001 && err_last > err_second {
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

/// 盘中实时上下文（来自 `MarketSummary`、`VolumeCompare` 与候选股分时 VWAP）。
#[derive(Debug, Clone, Default)]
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
    /// 1 年历史回测胜率（%）
    pub win_rate: f64,
    /// 样本外回测胜率（%）
    pub oos_win_rate: f64,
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
    /// 更新时间戳（Unix 秒）
    pub updated_at: i64,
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

/// 计算单只 A 股当前时刻的原始（未防抖）实时信号。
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
    let daily_regime = ctx.benchmark_regime.unwrap_or(MarketRegime::Neutral);
    let adj = adjust_regime_intraday(daily_regime, ctx.market_up, ctx.market_down);
    let effective_regime = adj.regime;

    let bars = merge_live_daily_bars(historical_bars, quote, &ctx.today_date);
    let n = bars.len();
    let vwap_diff_pct = ctx
        .vwap
        .filter(|&v| v > 0.0 && quote.price > 0.0)
        .map(|v| round2(((quote.price - v) / v) * 100.0));

    let base_template = LiveSignal {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        kind: SignalKind::Neutral,
        strategy: best_strategy,
        strategy_name: best_strategy.display_name().to_string(),
        confidence,
        win_rate: round2(win_rate),
        oos_win_rate: round2(oos_win_rate),
        score: 0,
        current_price: round4(quote.price),
        reference_price: None,
        stop_loss_price: None,
        target_price: None,
        volume_ratio: ctx.volume_ratio.map(round2),
        vwap_diff_pct,
        market_regime: effective_regime,
        position_pnl_pct: None,
        has_position: position.is_some(),
        reason: String::new(),
        badge_text: "观望".to_string(),
        updated_at: now_ts,
    };

    let build_signal = |kind: SignalKind,
                        score: u8,
                        reference_price: Option<f64>,
                        stop_loss_price: Option<f64>,
                        target_price: Option<f64>,
                        position_pnl_pct: Option<f64>,
                        has_position: bool,
                        reason: String,
                        badge_text: String| LiveSignal {
        kind,
        score,
        reference_price: reference_price.map(round4),
        stop_loss_price: stop_loss_price.map(round4),
        target_price: target_price.map(round4),
        position_pnl_pct: position_pnl_pct.map(round2),
        has_position,
        reason,
        badge_text,
        ..base_template.clone()
    };

    let base_neutral = |reason: String| {
        build_signal(
            SignalKind::Neutral,
            0,
            None,
            None,
            None,
            None,
            position.is_some(),
            reason,
            "观望".to_string(),
        )
    };

    if n < 62 || !quote.price.is_finite() || quote.price <= 0.0 {
        return base_neutral("历史日K样本不足，暂无法生成实时信号".to_string());
    }

    let ind = IndicatorSeries::compute(&bars);
    let last = n - 1;
    let atr = ind.atr14[last].unwrap_or(quote.price * 0.025).max(quote.price * 0.012);

    // ── 路径 A：用户已录入真实持仓，优先做持仓风控止损与止盈卖点评估 ──
    if let Some(pos) = position {
        if pos.cost_price > 0.0 {
            let pnl_pct = ((quote.price - pos.cost_price) / pos.cost_price) * 100.0;
            let stop_price = match pos.stop_loss_pct.filter(|&p| p > 0.0) {
                Some(pct) => pos.cost_price * (1.0 - pct / 100.0),
                None if best_strategy == StrategyId::MaTrendSwing => {
                    (pos.cost_price - 2.5 * atr).max(pos.cost_price * 0.90)
                }
                None => (pos.cost_price - 1.8 * atr).max(pos.cost_price * 0.93),
            };
            let target_price = match pos.take_profit_pct.filter(|&p| p > 0.0) {
                Some(pct) => pos.cost_price * (1.0 + pct / 100.0),
                None if best_strategy == StrategyId::MaTrendSwing => {
                    (pos.cost_price + 4.5 * atr).max(pos.cost_price * 1.25)
                }
                None => (pos.cost_price + 2.5 * atr).max(pos.cost_price * 1.06),
            };

            // 1. 跌破止损线 → 最高优先级 StopLoss
            if quote.price <= stop_price {
                return build_signal(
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
                );
            }

            // 2. 达标止盈或技术卖点（高位放量滞涨 / 跌破 MA20 等）
            if quote.price >= target_price {
                return build_signal(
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
                );
            }

            // 构造虚拟持仓状态检查技术卖点（如放量滞涨、破 MA20）
            let virtual_state = OpenTradeState {
                entry_index: last.saturating_sub(2),
                entry_price: pos.cost_price,
                stop_loss: stop_price,
                target_price,
                breakout_level: None,
                peak_high: quote.high.max(quote.price).max(pos.cost_price),
                entry_atr: atr,
            };
            if let Some(exit) =
                evaluate_exit(best_strategy, &bars, &ind, last, &virtual_state, ctx.volume_ratio)
            {
                let is_stop = matches!(exit.reason, super::templates::ExitReason::StopLoss);
                return build_signal(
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
                        format!("卖·{}", exit.reason.label().chars().take(2).collect::<String>())
                    },
                );
            }

            // 未触发卖点 → 持仓跟踪态
            return build_signal(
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
            );
        }
    }

    // ── 路径 B：未录入持仓，但最近回测买点仍在跟踪期内 → 追踪技术卖点 ──
    if let Some(open) = active_open_trade {
        let entry_idx = last.saturating_sub(open.holding_days.max(1));
        let state = OpenTradeState {
            entry_index: entry_idx,
            entry_price: open.entry_price,
            stop_loss: open.stop_loss,
            target_price: open.target_price,
            breakout_level: open.breakout_level,
            peak_high: open.peak_high.max(quote.high.max(quote.price)),
            entry_atr: open.entry_atr,
        };
        if let Some(exit) =
            evaluate_exit(best_strategy, &bars, &ind, last, &state, ctx.volume_ratio)
        {
            let is_stop = matches!(exit.reason, super::templates::ExitReason::StopLoss);
            return build_signal(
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
            );
        }
    }

    // ── 路径 C：检查买点 / 临近买点 ──
    if confidence == ConfidenceLevel::Low {
        return base_neutral("近1年回测未达置信度门槛，不推荐买点".to_string());
    }

    if let Some(eval) = evaluate_entry(
        best_strategy,
        code,
        &bars,
        &ind,
        last,
        effective_regime,
        ctx.volume_ratio,
    ) {
        // 盘中 VWAP 防追高过滤：现价远高于分时均价（> +3.5%）时将强买降级为临近观察
        let chasing_vwap = vwap_diff_pct.map(|d| d > 3.5).unwrap_or(false);
        let above_vwap_ok = vwap_diff_pct.map(|d| d >= -0.5 && d <= 2.5).unwrap_or(false);

        let (kind, badge, reason) = if eval.triggered && !chasing_vwap && !adj.headwind_downgrade {
            let mut r = eval.reason;
            if above_vwap_ok {
                r.push_str("，站稳分时均价");
            }
            (
                SignalKind::Buy,
                format!("买·{}", best_strategy.short_tag()),
                r,
            )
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

        return build_signal(
            kind,
            eval.score,
            Some(eval.reference_price),
            Some(eval.stop_loss),
            Some(eval.target_price),
            None,
            false,
            reason,
            badge,
        );
    }

    // 额外处理：若大盘冰点导致原日线买点被压制，给出清晰提示
    if adj.headwind_downgrade {
        if let Some(eval) = evaluate_entry(
            best_strategy,
            code,
            &bars,
            &ind,
            last,
            MarketRegime::Neutral,
            ctx.volume_ratio,
        ) {
            if eval.triggered {
                return build_signal(
                    SignalKind::WatchBuy,
                    eval.score.saturating_sub(20),
                    Some(eval.reference_price),
                    Some(eval.stop_loss),
                    Some(eval.target_price),
                    None,
                    false,
                    format!("大盘普跌冰点降级观察（原触发：{}）", eval.reason),
                    "逆风观望".to_string(),
                );
            }
        }
    }

    base_neutral("当前处于常规波动区，耐心等待结构信号".to_string())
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
    let (best_strategy, confidence, win_rate, oos_win_rate, active_open) = match profile {
        Some(p) => (
            p.best_strategy,
            p.confidence,
            p.win_rate,
            p.oos_win_rate,
            p.best_eval().and_then(|e| e.active_open_trade.as_ref()),
        ),
        None => (
            StrategyId::TrendPullback,
            ConfidenceLevel::Low,
            0.0,
            0.0,
            None,
        ),
    };
    let raw = evaluate_live_signal_raw(
        code,
        market,
        name,
        bars,
        quote,
        best_strategy,
        confidence,
        win_rate,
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
            oos_win_rate: 60.0,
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
}
