use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, Weekday};

use crate::datasource::market_clock::beijing_now_iso;

use super::v14_engine::{BOND_ETF_CODE, BOND_ETF_NAME};
use super::v14_types::{
    default_tranches, V14ActionPlan, V14EngineKind, V14EtfTargetView, V14Holding, V14LedgerEntry,
    V14MarketSnapshot, V14NavPoint, V14OrderAction, V14PlanStatus, V14RiskAlert, V14StockCandidate,
    V14TradeOrder, V14TrancheStatus, V14UserState,
};

const TRANCHE_HOLD_TRADING_DAYS: i64 = 20;
const ETF_REBALANCE_TRADING_DAYS: i64 = 10;
const ETF_DRIFT_THRESHOLD: f64 = 0.04;
const BRAKE_COOLDOWN_TRADING_DAYS: i32 = 5;

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Round target yuan value down to an A-share / ETF board lot (multiple of 100 shares).
pub fn round_lot_shares(amount: f64, price: f64) -> u64 {
    if !amount.is_finite() || !price.is_finite() || amount <= 0.0 || price <= 0.0 {
        return 0;
    }
    let lots = (amount / (price * 100.0)).floor().max(0.0) as u64;
    lots * 100
}

/// Add `n` weekday trading days (approx calendar Mon–Fri) to `YYYY-MM-DD`.
pub fn add_trading_days(date_str: &str, mut trading_days: i64) -> Option<String> {
    let mut d = NaiveDate::parse_from_str(date_str, "%Y-%m-%d").ok()?;
    while trading_days > 0 {
        d += Duration::days(1);
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            trading_days -= 1;
        }
    }
    Some(d.format("%Y-%m-%d").to_string())
}

/// Signed weekday count from `from` to `to` (`>0` means `to` is in the future).
pub fn trading_days_between(from: &str, to: &str) -> i32 {
    let (Ok(mut a), Ok(b)) = (
        NaiveDate::parse_from_str(from, "%Y-%m-%d"),
        NaiveDate::parse_from_str(to, "%Y-%m-%d"),
    ) else {
        return 0;
    };
    if a == b {
        return 0;
    }
    let sign = if b > a { 1 } else { -1 };
    let (mut cur, end) = if b > a { (a, b) } else { (b, a) };
    let mut cnt = 0i32;
    while cur < end {
        cur += Duration::days(1);
        if !matches!(cur.weekday(), Weekday::Sat | Weekday::Sun) {
            cnt += 1;
        }
    }
    let _ = &mut a;
    cnt * sign
}

fn ensure_four_tranches(state: &mut V14UserState) {
    if state.tranches.len() != 4 {
        let mut by_id: HashMap<String, _> = state
            .tranches
            .drain(..)
            .map(|t| (t.id.clone(), t))
            .collect();
        state.tranches = default_tranches()
            .into_iter()
            .map(|def| by_id.remove(&def.id).unwrap_or(def))
            .collect();
    }
}

/// Lookup reference price using live quote map first, falling back to snapshot close, then holding cost.
fn resolve_price(
    code: &str,
    live_prices: &HashMap<String, f64>,
    snap: &V14MarketSnapshot,
    fallback: f64,
) -> f64 {
    live_prices
        .get(code)
        .copied()
        .filter(|p| p.is_finite() && *p > 0.0)
        .or_else(|| {
            snap.ref_prices
                .get(code)
                .copied()
                .filter(|p| p.is_finite() && *p > 0.0)
        })
        .unwrap_or(fallback)
}

/// Build the user-facing "Today's Action Command Plan" from current `V14UserState` + `V14MarketSnapshot`.
pub fn build_action_plan(
    user_state: &V14UserState,
    snap: &V14MarketSnapshot,
    live_prices: &HashMap<String, f64>,
) -> V14ActionPlan {
    let mut state = user_state.clone();
    ensure_four_tranches(&mut state);

    let as_of = snap.as_of_date.as_str();
    let cfg = &state.config;
    let tier = cfg.tier;
    let stock_engine_w = tier.stock_engine_weight();
    let etf_engine_w = tier.etf_engine_weight();

    // Active candidate pool & keep buffer respecting `exclude_star_688`
    let candidates: &[V14StockCandidate] = if cfg.exclude_star_688 {
        &snap.top_no688
    } else {
        &snap.top_all
    };
    let keep_ranks = if cfg.exclude_star_688 {
        &snap.keep_ranks_no688
    } else {
        &snap.keep_ranks_all
    };
    let skipped_today: HashSet<&str> = if state.skipped_today_date.as_deref() == Some(as_of) {
        state
            .skipped_today_codes
            .iter()
            .map(String::as_str)
            .collect()
    } else {
        HashSet::new()
    };

    // Compute current portfolio market value across stock tranches, parking bond, ETFs & cash
    let mut stock_mv = 0.0f64;
    let mut tranche_mvs = Vec::with_capacity(4);
    for tr in &state.tranches {
        let mv: f64 = tr
            .holdings
            .iter()
            .map(|h| h.shares as f64 * resolve_price(&h.code, live_prices, snap, h.cost_price))
            .sum();
        stock_mv += mv;
        tranche_mvs.push(mv);
    }
    let parking_mv: f64 = state
        .parking_holdings
        .iter()
        .map(|h| h.shares as f64 * resolve_price(&h.code, live_prices, snap, h.cost_price))
        .sum();
    let etf_mv: f64 = state
        .etf_holdings
        .iter()
        .map(|h| h.shares as f64 * resolve_price(&h.code, live_prices, snap, h.cost_price))
        .sum();

    let has_any_holdings = stock_mv > 1.0 || parking_mv > 1.0 || etf_mv > 1.0;
    let total_mv = if has_any_holdings {
        (stock_mv + parking_mv + etf_mv + state.cash_balance.max(0.0)).max(1.0)
    } else {
        cfg.total_capital.max(10_000.0)
    };

    let target_engine1_total = total_mv * stock_engine_w;
    let target_engine2_total = total_mv * etf_engine_w;
    let thermo_equity_frac = snap.thermometer.target_equity_pct as f64 / 100.0;
    let target_stock_total = target_engine1_total * thermo_equity_frac;
    let target_parking_total = target_engine1_total * (1.0 - thermo_equity_frac);

    let current_equity_pct = if target_engine1_total > 1.0 {
        r2((stock_mv / target_engine1_total) * 100.0)
    } else {
        0.0
    };
    let target_equity_pct = snap.thermometer.target_equity_pct as f64;

    // Count tranches that have already been initiated so brake/recovery checks measure
    // utilization against built tranches (never prematurely breaking B/C/D stagger during ramp-up).
    let is_tranche_built = |tr: &super::v14_types::V14Tranche| {
        tr.last_rotate_date.is_some() || !tr.holdings.is_empty()
    };
    let built_tranche_count = state.tranches.iter().filter(|t| is_tranche_built(t)).count();
    let built_engine1_budget = target_engine1_total * (built_tranche_count as f64 / 4.0);
    let effective_equity_pct = if built_engine1_budget > 1.0 {
        (stock_mv / built_engine1_budget) * 100.0
    } else {
        0.0
    };

    // 1. Check sudden risk alerts on held stocks
    let mut risk_alerts: Vec<V14RiskAlert> = Vec::new();
    for tr in &state.tranches {
        for h in &tr.holdings {
            if let Some(reasons) = snap.market_alerts.get(&h.code) {
                risk_alerts.push(V14RiskAlert {
                    code: h.code.clone(),
                    name: h.name.clone(),
                    tranche_id: tr.id.clone(),
                    reasons: reasons.clone(),
                });
            }
        }
    }

    // 2. Determine which of the 4 staggered tranches are due today
    let mut tranche_statuses = Vec::with_capacity(4);
    let mut due_tranches = Vec::new();
    let mut min_days_to_next = i32::MAX;
    let mut next_tranche_hint = String::new();

    for (idx, tr) in state.tranches.iter().enumerate() {
        let (is_due, days_rem, next_dt) = if !has_any_holdings {
            // Initial build: Tranche A builds today; B/C/D stagger +6/+12/+18 trading days
            let due = idx == 0;
            let rem = tr.offset_days as i32;
            let nd = add_trading_days(as_of, tr.offset_days as i64);
            (due, rem, nd)
        } else if let Some(ref nd) = tr.next_rotate_date {
            let rem = trading_days_between(as_of, nd);
            (rem <= 0, rem.max(0), Some(nd.clone()))
        } else {
            // Tranche never built yet after initial start: compute from start_date + offset
            let base_d = cfg.start_date.as_deref().unwrap_or(as_of);
            let target_d = add_trading_days(base_d, tr.offset_days as i64)
                .unwrap_or_else(|| as_of.to_string());
            let rem = trading_days_between(as_of, &target_d);
            (rem <= 0, rem.max(0), Some(target_d))
        };

        if is_due {
            due_tranches.push(tr.id.clone());
        } else if days_rem < min_days_to_next {
            min_days_to_next = days_rem;
            next_tranche_hint = format!(
                "{} 仓（约 {} 个交易日后 · {}）",
                tr.id,
                days_rem,
                next_dt.as_deref().unwrap_or("--")
            );
        }

        tranche_statuses.push(V14TrancheStatus {
            id: tr.id.clone(),
            is_due,
            days_remaining: days_rem,
            next_rotate_date: next_dt,
            holding_count: tr.holdings.len(),
            market_value: r2(tranche_mvs[idx]),
        });
    }

    // 3. Engine 2 ETF Target View & biweekly (10d / 4%) rebalance check
    let active_etf_pool = if tier.uses_global_etf() {
        &snap.etf_g10
    } else {
        &snap.etf_dom6
    };
    let active_etf_codes: HashSet<&str> = active_etf_pool.iter().map(|e| e.code.as_str()).collect();
    let held_etf_map: HashMap<&str, &V14Holding> = state
        .etf_holdings
        .iter()
        .map(|h| (h.code.as_str(), h))
        .collect();

    let bond_px = resolve_price(BOND_ETF_CODE, live_prices, snap, snap.bond_etf.price);
    let held_park_bond_sh: u64 = state
        .parking_holdings
        .iter()
        .filter(|h| h.code == BOND_ETF_CODE)
        .map(|h| h.shares)
        .sum();
    let held_etf_bond_sh: u64 = state
        .etf_holdings
        .iter()
        .filter(|h| h.code == BOND_ETF_CODE)
        .map(|h| h.shares)
        .sum();
    let held_total_bond_sh = held_park_bond_sh + held_etf_bond_sh;
    let held_total_bond_mv = held_total_bond_sh as f64 * bond_px;

    let mut etf_allocations = Vec::new();
    let mut max_etf_drift = 0.0f64;
    let mut etf_bond_target_amt = 0.0f64;
    if etf_engine_w > 0.01 {
        for e in active_etf_pool {
            let px = resolve_price(&e.code, live_prices, snap, e.price);
            let target_amt = target_engine2_total * e.target_weight;
            if e.code == BOND_ETF_CODE {
                etf_bond_target_amt = target_amt;
            }
            let target_sh = round_lot_shares(target_amt, px);
            let cur_sh = held_etf_map.get(e.code.as_str()).map(|h| h.shares).unwrap_or(0);
            let cur_amt = cur_sh as f64 * px;
            if target_engine2_total > 1.0 {
                let eff_amt = if e.code == BOND_ETF_CODE {
                    (held_total_bond_mv - target_parking_total).max(0.0)
                } else {
                    cur_amt
                };
                let cur_w = eff_amt / target_engine2_total;
                max_etf_drift = max_etf_drift.max((cur_w - e.target_weight).abs());
            }
            etf_allocations.push(V14EtfTargetView {
                code: e.code.clone(),
                name: e.name.clone(),
                category: e.category.clone(),
                price: r2(px),
                trending: e.trending,
                above_ma20: e.above_ma20,
                r20_pct: e.r20_pct,
                vol20_pct: e.vol20_pct,
                target_weight: e.target_weight,
                target_amount: r2(target_amt),
                target_shares: target_sh,
                current_shares: cur_sh,
                current_amount: r2(cur_amt),
            });
        }
    }

    // Legacy out-of-pool ETF holdings left over after switching strategy tier (e.g. D3->D5 or D5->D0d)
    let legacy_etf_holdings: Vec<&V14Holding> = state
        .etf_holdings
        .iter()
        .filter(|h| {
            h.shares > 0
                && h.code != BOND_ETF_CODE
                && (etf_engine_w <= 0.01 || !active_etf_codes.contains(h.code.as_str()))
        })
        .collect();
    let has_legacy_etf_sells = !legacy_etf_holdings.is_empty();

    let etf_time_due = if etf_engine_w <= 0.01 {
        false
    } else if !has_any_holdings || etf_mv < 1.0 {
        true
    } else if let Some(ref last_d) = state.last_etf_rebalance_date {
        trading_days_between(last_d, as_of) >= ETF_REBALANCE_TRADING_DAYS as i32
            && max_etf_drift >= ETF_DRIFT_THRESHOLD
    } else {
        max_etf_drift >= ETF_DRIFT_THRESHOLD
    };
    let etf_rebalance_due = etf_time_due || has_legacy_etf_sells;

    // 4. Generate concrete actionable orders (100-share board lots)
    let mut orders: Vec<V14TradeOrder> = Vec::new();
    let mut order_seq = 0usize;
    let mut next_oid = |prefix: &str| {
        order_seq += 1;
        format!("{}_{}_{}", as_of, prefix, order_seq)
    };

    // 4a. Emergency sell for sudden risk alerts on held stocks
    let mut emergency_sold: HashSet<(String, String)> = HashSet::new();
    for alert in &risk_alerts {
        if let Some(tr) = state.tranches.iter().find(|t| t.id == alert.tranche_id) {
            if let Some(h) = tr.holdings.iter().find(|x| x.code == alert.code) {
                let px = resolve_price(&h.code, live_prices, snap, h.cost_price);
                orders.push(V14TradeOrder {
                    order_id: next_oid("alert_sell"),
                    action: V14OrderAction::Sell,
                    engine: V14EngineKind::Stock,
                    tranche_id: Some(tr.id.clone()),
                    code: h.code.clone(),
                    name: h.name.clone(),
                    shares: h.shares,
                    ref_price: r2(px),
                    est_amount: r2(h.shares as f64 * px),
                    reason: format!("突发排雷：{}", alert.reasons.join("；")),
                    tags: vec!["风控清仓".to_string()],
                    rank: None,
                    can_substitute: false,
                });
                emergency_sold.insert((tr.id.clone(), h.code.clone()));
            }
        }
    }

    // Dynamic 3% keep buffer (matching research `KEEP_TOP_PCT = 0.03`, replacing hardcoded 200)
    let per_tranche_stock_budget = target_stock_total / 4.0;
    let slots_per_tranche: usize = if per_tranche_stock_budget >= 25_000.0 {
        if snap.thermometer.attack_mode { 2 } else { 3 }
    } else {
        1
    };
    let eligible_count = if cfg.exclude_star_688 {
        snap.eligible_no688_count
    } else {
        snap.eligible_all_count
    };
    let keep_cutoff: usize = ((eligible_count as f64 * 0.03).round() as usize)
        .max(slots_per_tranche * 2)
        .max(20);

    // 4b. Weekly bidirectional brake / recovery check (5-trading-day cooldown matching backtest `t % 5 == 0`)
    let brake_cadence_ok = state
        .last_brake_date
        .as_deref()
        .map(|d| trading_days_between(d, as_of) >= BRAKE_COOLDOWN_TRADING_DAYS)
        .unwrap_or(true);
    let brake_triggered = brake_cadence_ok
        && has_any_holdings
        && built_tranche_count > 0
        && stock_mv > 1.0
        && (effective_equity_pct - target_equity_pct) >= 20.0;
    let recovery_triggered = brake_cadence_ok
        && has_any_holdings
        && built_tranche_count > 0
        && (target_equity_pct - effective_equity_pct) >= 20.0;

    if brake_triggered {
        let trim_ratio = ((effective_equity_pct - target_equity_pct) / effective_equity_pct.max(1.0))
            .clamp(0.15, 0.85);
        for tr in &state.tranches {
            if due_tranches.contains(&tr.id) {
                continue; // Handled directly by full tranche rotation below
            }
            for h in &tr.holdings {
                if emergency_sold.contains(&(tr.id.clone(), h.code.clone())) {
                    continue;
                }
                let px = resolve_price(&h.code, live_prices, snap, h.cost_price);
                let sell_sh = (((h.shares as f64 * trim_ratio) / 100.0).round() as u64 * 100)
                    .min(h.shares);
                if sell_sh >= 100 {
                    orders.push(V14TradeOrder {
                        order_id: next_oid("brake_sell"),
                        action: V14OrderAction::Sell,
                        engine: V14EngineKind::Stock,
                        tranche_id: Some(tr.id.clone()),
                        code: h.code.clone(),
                        name: h.name.clone(),
                        shares: sell_sh,
                        ref_price: r2(px),
                        est_amount: r2(sell_sh as f64 * px),
                        reason: format!(
                            "大盘降温刹车（目标股仓 {}% ← 当前 {:.0}%）",
                            snap.thermometer.target_equity_pct, effective_equity_pct
                        ),
                        tags: vec!["大盘刹车".to_string()],
                        rank: None,
                        can_substitute: false,
                    });
                }
            }
        }
    }

    // Track symbols already held in OTHER non-due tranches to avoid duplicate concentration
    let mut other_tranche_codes: HashSet<String> = HashSet::new();
    for tr in &state.tranches {
        if !due_tranches.contains(&tr.id) {
            for h in &tr.holdings {
                if !emergency_sold.contains(&(tr.id.clone(), h.code.clone())) {
                    other_tranche_codes.insert(h.code.clone());
                }
            }
        }
    }

    let mut chosen_buy_codes: HashSet<String> = HashSet::new();

    // 4b-2. Bidirectional recovery buyback on non-due ALREADY-BUILT tranches when market heats up
    //       or hits extreme ice-point (100% equity), without breaking unbuilt B/C/D stagger.
    if recovery_triggered && per_tranche_stock_budget >= 1_500.0 {
        let slot_budget = per_tranche_stock_budget / slots_per_tranche as f64;
        for tr in &state.tranches {
            if !is_tranche_built(tr) || due_tranches.contains(&tr.id) {
                continue;
            }
            let mut active_codes: HashSet<String> = HashSet::new();
            let mut tr_ind: HashMap<String, usize> = HashMap::new();
            for h in &tr.holdings {
                if emergency_sold.contains(&(tr.id.clone(), h.code.clone())) {
                    continue;
                }
                active_codes.insert(h.code.clone());
                if let Some(c) = candidates.iter().find(|x| x.code == h.code) {
                    *tr_ind.entry(c.industry.clone()).or_insert(0) += 1;
                }
                let px = resolve_price(&h.code, live_prices, snap, h.cost_price);
                let cur_mv = h.shares as f64 * px;
                if cur_mv < slot_budget * 0.80 {
                    let add_sh = round_lot_shares(slot_budget - cur_mv, px);
                    if add_sh >= 100 {
                        orders.push(V14TradeOrder {
                            order_id: next_oid("recov_buy"),
                            action: V14OrderAction::Buy,
                            engine: V14EngineKind::Stock,
                            tranche_id: Some(tr.id.clone()),
                            code: h.code.clone(),
                            name: h.name.clone(),
                            shares: add_sh,
                            ref_price: r2(px),
                            est_amount: r2(add_sh as f64 * px),
                            reason: format!(
                                "大盘升温/冰点加仓回补（目标股仓 {}% ← 当前 {:.0}%）",
                                snap.thermometer.target_equity_pct, effective_equity_pct
                            ),
                            tags: vec!["升温回补".to_string()],
                            rank: keep_ranks.get(&h.code).copied(),
                            can_substitute: false,
                        });
                    }
                }
            }
            let need_fill = slots_per_tranche.saturating_sub(active_codes.len());
            if need_fill > 0 {
                let mut added = 0usize;
                for cand in candidates {
                    if added >= need_fill {
                        break;
                    }
                    if active_codes.contains(&cand.code)
                        || chosen_buy_codes.contains(&cand.code)
                        || skipped_today.contains(cand.code.as_str())
                    {
                        continue;
                    }
                    if other_tranche_codes.contains(&cand.code) && candidates.len() >= 15 {
                        continue;
                    }
                    if tr_ind.get(&cand.industry).copied().unwrap_or(0) >= 2 {
                        continue;
                    }
                    let px = resolve_price(&cand.code, live_prices, snap, cand.price);
                    let shares = round_lot_shares(slot_budget, px);
                    if shares < 100 {
                        continue;
                    }
                    chosen_buy_codes.insert(cand.code.clone());
                    *tr_ind.entry(cand.industry.clone()).or_insert(0) += 1;
                    added += 1;
                    orders.push(V14TradeOrder {
                        order_id: next_oid("recov_buy"),
                        action: V14OrderAction::Buy,
                        engine: V14EngineKind::Stock,
                        tranche_id: Some(tr.id.clone()),
                        code: cand.code.clone(),
                        name: cand.name.clone(),
                        shares,
                        ref_price: r2(px),
                        est_amount: r2(shares as f64 * px),
                        reason: format!(
                            "大盘升温/冰点加仓回补 {}仓 #{} · {}",
                            tr.id,
                            cand.rank,
                            cand.tags.join(" · ")
                        ),
                        tags: vec!["升温回补".to_string()],
                        rank: Some(cand.rank),
                        can_substitute: true,
                    });
                }
            }
        }
    }

    // 4c. Routine tranche rotation for due tranches (respecting dynamic 3% keep buffer + max 2 per industry
    //     + top-up/trim on kept holdings so previously braked positions restore cleanly to target weight)
    for tr_id in &due_tranches {
        let Some(tr) = state.tranches.iter().find(|t| &t.id == tr_id) else {
            continue;
        };
        let slot_budget = per_tranche_stock_budget / slots_per_tranche as f64;
        let mut kept_codes: HashSet<String> = HashSet::new();
        let mut kept_ind: HashMap<String, usize> = HashMap::new();
        for h in &tr.holdings {
            if emergency_sold.contains(&(tr.id.clone(), h.code.clone())) {
                continue;
            }
            let rank_opt = keep_ranks.get(&h.code).copied();
            let in_keep = rank_opt.is_some_and(|r| r <= keep_cutoff);
            let px = resolve_price(&h.code, live_prices, snap, h.cost_price);
            if in_keep && kept_codes.len() < slots_per_tranche {
                kept_codes.insert(h.code.clone());
                if let Some(c) = candidates.iter().find(|x| x.code == h.code) {
                    *kept_ind.entry(c.industry.clone()).or_insert(0) += 1;
                }
                let cur_mv = h.shares as f64 * px;
                if per_tranche_stock_budget >= 1_500.0 && cur_mv < slot_budget * 0.80 {
                    let add_sh = round_lot_shares(slot_budget - cur_mv, px);
                    if add_sh >= 100 {
                        orders.push(V14TradeOrder {
                            order_id: next_oid("rot_topup"),
                            action: V14OrderAction::Buy,
                            engine: V14EngineKind::Stock,
                            tranche_id: Some(tr.id.clone()),
                            code: h.code.clone(),
                            name: h.name.clone(),
                            shares: add_sh,
                            ref_price: r2(px),
                            est_amount: r2(add_sh as f64 * px),
                            reason: format!(
                                "{}仓到期保留并回补至目标仓位（前 {} 保护区）",
                                tr.id, keep_cutoff
                            ),
                            tags: vec![format!("{}仓回补", tr.id)],
                            rank: rank_opt,
                            can_substitute: false,
                        });
                    }
                } else if cur_mv > slot_budget * 1.25 {
                    let trim_sh = round_lot_shares(cur_mv - slot_budget, px).min(h.shares);
                    if trim_sh >= 100 && (h.shares - trim_sh >= 100 || per_tranche_stock_budget < 1_500.0) {
                        orders.push(V14TradeOrder {
                            order_id: next_oid("rot_trim"),
                            action: V14OrderAction::Sell,
                            engine: V14EngineKind::Stock,
                            tranche_id: Some(tr.id.clone()),
                            code: h.code.clone(),
                            name: h.name.clone(),
                            shares: trim_sh,
                            ref_price: r2(px),
                            est_amount: r2(trim_sh as f64 * px),
                            reason: format!(
                                "{}仓到期保留并减仓至目标股仓 {}%",
                                tr.id, snap.thermometer.target_equity_pct
                            ),
                            tags: vec![format!("{}仓调权", tr.id)],
                            rank: rank_opt,
                            can_substitute: false,
                        });
                    }
                }
            } else {
                let reason = if in_keep {
                    format!("{}仓进攻模式精简仓位（保留前 {} 只）", tr.id, slots_per_tranche)
                } else {
                    format!("{}仓到期轮出（已跌出全市场前 {} 保护区）", tr.id, keep_cutoff)
                };
                orders.push(V14TradeOrder {
                    order_id: next_oid("rot_sell"),
                    action: V14OrderAction::Sell,
                    engine: V14EngineKind::Stock,
                    tranche_id: Some(tr.id.clone()),
                    code: h.code.clone(),
                    name: h.name.clone(),
                    shares: h.shares,
                    ref_price: r2(px),
                    est_amount: r2(h.shares as f64 * px),
                    reason,
                    tags: vec![format!("{}仓到期", tr.id)],
                    rank: rank_opt,
                    can_substitute: false,
                });
            }
        }

        let need_new = slots_per_tranche.saturating_sub(kept_codes.len());
        if need_new > 0 && per_tranche_stock_budget >= 1_500.0 {
            let mut added = 0usize;
            for cand in candidates {
                if added >= need_new {
                    break;
                }
                if kept_codes.contains(&cand.code)
                    || chosen_buy_codes.contains(&cand.code)
                    || skipped_today.contains(cand.code.as_str())
                {
                    continue;
                }
                // Prefer distinct stocks across A/B/C/D when enough candidates exist
                if other_tranche_codes.contains(&cand.code) && candidates.len() >= 15 {
                    continue;
                }
                if kept_ind.get(&cand.industry).copied().unwrap_or(0) >= 2 {
                    continue;
                }
                let px = resolve_price(&cand.code, live_prices, snap, cand.price);
                let shares = round_lot_shares(slot_budget, px);
                if shares < 100 {
                    continue;
                }
                chosen_buy_codes.insert(cand.code.clone());
                *kept_ind.entry(cand.industry.clone()).or_insert(0) += 1;
                added += 1;
                orders.push(V14TradeOrder {
                    order_id: next_oid("rot_buy"),
                    action: V14OrderAction::Buy,
                    engine: V14EngineKind::Stock,
                    tranche_id: Some(tr.id.clone()),
                    code: cand.code.clone(),
                    name: cand.name.clone(),
                    shares,
                    ref_price: r2(px),
                    est_amount: r2(shares as f64 * px),
                    reason: format!(
                        "{}仓轮入 全市场 #{} · {}",
                        tr.id,
                        cand.rank,
                        cand.tags.join(" · ")
                    ),
                    tags: cand.tags.clone(),
                    rank: Some(cand.rank),
                    can_substitute: true,
                });
            }
        }
    }

    // 4d. Netted 10Y Treasury Bond ETF (`sh511260`) across Engine 1 parking + Engine 2 bond sleeve.
    //     Eliminates contradictory buy+sell orders and cuts double 100-share lot truncation cash drag!
    let combined_bond_target_amt = target_parking_total + etf_bond_target_amt;
    let combined_bond_target_sh = round_lot_shares(combined_bond_target_amt, bond_px);
    let net_bond_diff_sh = combined_bond_target_sh as i64 - held_total_bond_sh as i64;
    let bond_diff_yuan = (combined_bond_target_amt - held_total_bond_mv).abs();
    let bond_trigger = !due_tranches.is_empty()
        || brake_triggered
        || recovery_triggered
        || !has_any_holdings
        || etf_rebalance_due;
    let bond_significant = bond_diff_yuan >= (bond_px * 100.0 * 0.65)
        || !has_any_holdings
        || combined_bond_target_sh == 0
        || (held_total_bond_sh == 0 && combined_bond_target_sh >= 100);

    if bond_trigger && net_bond_diff_sh.abs() >= 100 && bond_significant {
        if net_bond_diff_sh > 0 {
            let sh = net_bond_diff_sh as u64;
            let engine = if etf_bond_target_amt >= target_parking_total && etf_engine_w > 0.01 {
                V14EngineKind::AllWeatherEtf
            } else {
                V14EngineKind::ParkingBond
            };
            let reason = if etf_bond_target_amt > 1.0 && target_parking_total > 1.0 {
                format!(
                    "双引擎轧差买入十年国债ETF（引擎1泊车 ¥{:.0} + 引擎2底仓 ¥{:.0}）",
                    target_parking_total, etf_bond_target_amt
                )
            } else if etf_bond_target_amt > 1.0 {
                format!("双周风险平价配置十年国债底仓（目标 ¥{:.0}）", etf_bond_target_amt)
            } else {
                format!(
                    "引擎1闲置股仓（{}%）泊入十年国债ETF吃息防震",
                    100 - snap.thermometer.target_equity_pct
                )
            };
            orders.push(V14TradeOrder {
                order_id: next_oid("bond_buy"),
                action: V14OrderAction::Buy,
                engine,
                tranche_id: None,
                code: BOND_ETF_CODE.to_string(),
                name: BOND_ETF_NAME.to_string(),
                shares: sh,
                ref_price: r2(bond_px),
                est_amount: r2(sh as f64 * bond_px),
                reason,
                tags: vec!["国债轧差配置".to_string()],
                rank: None,
                can_substitute: false,
            });
        } else {
            let sh = net_bond_diff_sh.unsigned_abs().min(held_total_bond_sh);
            if sh >= 100 {
                let engine = if held_park_bond_sh > 0 && target_parking_total < parking_mv {
                    V14EngineKind::ParkingBond
                } else if held_etf_bond_sh > 0 {
                    V14EngineKind::AllWeatherEtf
                } else {
                    V14EngineKind::ParkingBond
                };
                orders.push(V14TradeOrder {
                    order_id: next_oid("bond_sell"),
                    action: V14OrderAction::Sell,
                    engine,
                    tranche_id: None,
                    code: BOND_ETF_CODE.to_string(),
                    name: BOND_ETF_NAME.to_string(),
                    shares: sh,
                    ref_price: r2(bond_px),
                    est_amount: r2(sh as f64 * bond_px),
                    reason: "双引擎轧差释放十年国债资金转入股票/趋势ETF".to_string(),
                    tags: vec!["国债轧差释放".to_string()],
                    rank: None,
                    can_substitute: false,
                });
            }
        }
    }

    // 4e. Legacy out-of-pool ETF liquidation after strategy tier switch
    for h in &legacy_etf_holdings {
        let px = resolve_price(&h.code, live_prices, snap, h.cost_price);
        orders.push(V14TradeOrder {
            order_id: next_oid("etf_legacy_sell"),
            action: V14OrderAction::Sell,
            engine: V14EngineKind::AllWeatherEtf,
            tranche_id: None,
            code: h.code.clone(),
            name: h.name.clone(),
            shares: h.shares,
            ref_price: r2(px),
            est_amount: r2(h.shares as f64 * px),
            reason: "已切换策略档位，清出原池 ETF".to_string(),
            tags: vec!["档位切换清出".to_string()],
            rank: None,
            can_substitute: false,
        });
    }

    // 4f. Engine 2 All-Weather ETF biweekly rebalance orders (non-bond ETFs; 511260 already netted above)
    if etf_time_due {
        for e in &etf_allocations {
            if e.code == BOND_ETF_CODE {
                continue;
            }
            let diff_sh = e.target_shares as i64 - e.current_shares as i64;
            let diff_amt = (diff_sh.abs() as f64) * e.price;
            if diff_sh.abs() < 100 || diff_amt < (target_engine2_total * 0.04).max(500.0) {
                continue;
            }
            if diff_sh < 0 {
                orders.push(V14TradeOrder {
                    order_id: next_oid("etf_sell"),
                    action: V14OrderAction::Sell,
                    engine: V14EngineKind::AllWeatherEtf,
                    tranche_id: None,
                    code: e.code.clone(),
                    name: e.name.clone(),
                    shares: diff_sh.unsigned_abs(),
                    ref_price: e.price,
                    est_amount: r2(diff_amt),
                    reason: if e.target_weight <= 0.001 {
                        "趋势转弱跌破均线，双周调出转入国债".to_string()
                    } else {
                        format!("双周风险平价降权至 {:.0}%", e.target_weight * 100.0)
                    },
                    tags: vec!["引擎2再平衡".to_string()],
                    rank: None,
                    can_substitute: false,
                });
            } else {
                orders.push(V14TradeOrder {
                    order_id: next_oid("etf_buy"),
                    action: V14OrderAction::Buy,
                    engine: V14EngineKind::AllWeatherEtf,
                    tranche_id: None,
                    code: e.code.clone(),
                    name: e.name.clone(),
                    shares: diff_sh as u64,
                    ref_price: e.price,
                    est_amount: r2(diff_amt),
                    reason: format!("双周风险平价目标权重 {:.0}%", e.target_weight * 100.0),
                    tags: vec!["引擎2配置".to_string()],
                    rank: None,
                    can_substitute: false,
                });
            }
        }
    }

    // Sort: Sells first (free cash), then Buys
    orders.sort_by_key(|o| match (o.action, o.engine) {
        (V14OrderAction::Sell, V14EngineKind::Stock) => 0,
        (V14OrderAction::Sell, V14EngineKind::ParkingBond) => 1,
        (V14OrderAction::Sell, V14EngineKind::AllWeatherEtf) => 2,
        (V14OrderAction::Buy, V14EngineKind::Stock) => 3,
        (V14OrderAction::Buy, V14EngineKind::ParkingBond) => 4,
        (V14OrderAction::Buy, V14EngineKind::AllWeatherEtf) => 5,
    });

    // Determine overall status banner
    let (status, headline, subline) = if !risk_alerts.is_empty() {
        (
            V14PlanStatus::RiskAlert,
            format!("持仓突发排雷告警（{} 只标的需立即处理）", risk_alerts.len()),
            "检测到持仓股触发 ST/预亏/大解禁/大幅减持，建议优先按下方卖出清单风控离场".to_string(),
        )
    } else if brake_triggered && !orders.is_empty() {
        (
            V14PlanStatus::BrakeDefense,
            format!(
                "大盘降温触发防守刹车（目标股仓 {}% ← 当前 {:.0}%）",
                snap.thermometer.target_equity_pct, effective_equity_pct
            ),
            "每周最多触发 1 次双向刹车，建议 14:40–14:50 先减仓股票、将回笼资金泊入十年国债ETF"
                .to_string(),
        )
    } else if !has_any_holdings {
        (
            V14PlanStatus::InitialBuild,
            "首次建仓引导：启动 A 仓与引擎 2 全天候配置".to_string(),
            "B/C/D 仓将自动每隔 6 个交易日错峰建仓，避免单日追高踩坑，建议 14:40–14:50 下单".to_string(),
        )
    } else if !due_tranches.is_empty() && !orders.is_empty() {
        (
            V14PlanStatus::RoutineRotate,
            format!(
                "今日例行轮换 {} 仓（共 {} 笔指令 · 建议 14:40–14:50 从容下单）",
                due_tranches.join("/"),
                orders.len()
            ),
            "其余分仓今日无需动，严格按 100 股整手操作后点击「我已按单成交」".to_string(),
        )
    } else if recovery_triggered && !orders.is_empty() {
        (
            V14PlanStatus::RoutineRotate,
            format!(
                "大盘升温/冰点触发加仓回补（目标股仓 {}% ← 当前 {:.0}%）",
                snap.thermometer.target_equity_pct, effective_equity_pct
            ),
            "仅回补已建仓分仓（其余分仓保持错峰节奏），建议 14:40–14:50 从容下单".to_string(),
        )
    } else if etf_rebalance_due && !orders.is_empty() {
        (
            V14PlanStatus::EtfRebalance,
            if has_legacy_etf_sells {
                format!("今日引擎 2 档位切换与再平衡（共 {} 笔 ETF 调整）", orders.len())
            } else {
                format!("今日引擎 2 双周再平衡（共 {} 笔 ETF 调整）", orders.len())
            },
            "A 股 4 分仓今日无需动，仅调整偏离超过 4% 或已切换档位的全天候 ETF".to_string(),
        )
    } else {
        (
            V14PlanStatus::Rest,
            "今日无需操作 · 安心工作，不必盯盘".to_string(),
            if next_tranche_hint.is_empty() {
                "所有持仓均处于正常保护期内，无大盘刹车与突发排雷".to_string()
            } else {
                format!("下次例行轮换：{}", next_tranche_hint)
            },
        )
    };

    let next_action_hint = if !next_tranche_hint.is_empty() {
        format!("下次分仓轮换：{}", next_tranche_hint)
    } else {
        "按每 6 个交易日轮换 1 份节奏自动推进".to_string()
    };

    V14ActionPlan {
        as_of_date: snap.as_of_date.clone(),
        status,
        headline,
        subline,
        execution_window: "14:40–14:50（尾盘防滑点与冰点飞刀）".to_string(),
        due_tranches,
        etf_rebalance_due,
        tranche_statuses,
        orders,
        risk_alerts,
        current_equity_pct,
        target_equity_pct,
        total_market_value: r2(total_mv),
        stock_market_value: r2(stock_mv),
        etf_market_value: r2(etf_mv),
        parking_market_value: r2(parking_mv),
        cash_balance: r2(state.cash_balance),
        next_action_hint,
        etf_allocations,
    }
}

fn deduct_holding_shares(list: &mut Vec<V14Holding>, code: &str, shares: u64) -> u64 {
    let mut rem = shares;
    if let Some(pos) = list.iter().position(|x| x.code == code) {
        if list[pos].shares <= rem {
            rem -= list[pos].shares;
            list.remove(pos);
        } else {
            list[pos].shares -= rem;
            rem = 0;
        }
    }
    rem
}

/// Apply one or more confirmed executions to `V14UserState`, updating holdings, cash,
/// tranche rotation schedule (without corrupting stagger on brake/alert trades!),
/// brake cooldown date, execution ledger, and daily real NAV point.
pub fn record_executions(
    state: &mut V14UserState,
    as_of_date: &str,
    entries: &[V14LedgerEntry],
    snap: Option<&V14MarketSnapshot>,
    live_prices: &HashMap<String, f64>,
) {
    ensure_four_tranches(state);
    if state.config.start_date.is_none() {
        state.config.start_date = Some(as_of_date.to_string());
    }

    // Determine which tranches were genuinely due on `as_of_date` BEFORE applying entries,
    // so emergency alert sells or weekly brake trims NEVER overwrite another tranche's stagger!
    let had_any_before = state.tranches.iter().any(|t| !t.holdings.is_empty())
        || !state.parking_holdings.is_empty()
        || !state.etf_holdings.is_empty();
    let mut due_before: HashSet<String> = HashSet::new();
    for (idx, tr) in state.tranches.iter().enumerate() {
        let is_due = if !had_any_before {
            idx == 0
        } else if let Some(ref nd) = tr.next_rotate_date {
            trading_days_between(as_of_date, nd) <= 0
        } else {
            let base_d = state.config.start_date.as_deref().unwrap_or(as_of_date);
            let target_d = add_trading_days(base_d, tr.offset_days as i64)
                .unwrap_or_else(|| as_of_date.to_string());
            trading_days_between(as_of_date, &target_d) <= 0
        };
        if is_due {
            due_before.insert(tr.id.clone());
        }
    }

    let mut touched_rotation_tranches: HashSet<String> = HashSet::new();
    let mut touched_etf = false;
    let mut touched_brake = false;

    for e in entries {
        if e.shares == 0 || !e.price.is_finite() || e.price <= 0.0 {
            continue;
        }
        let amount = r2(e.shares as f64 * e.price);
        let fee = if e.fee > 0.0 {
            e.fee
        } else {
            match e.engine {
                V14EngineKind::Stock => {
                    let comm = (amount * 0.00025).max(5.0);
                    let stamp = if matches!(e.action, V14OrderAction::Sell) {
                        amount * 0.0005
                    } else {
                        0.0
                    };
                    r2(comm + stamp)
                }
                _ => r2((amount * 0.0002).max(1.0)),
            }
        };

        let mut logged = e.clone();
        logged.amount = amount;
        logged.fee = fee;
        if logged.date.is_empty() {
            logged.date = as_of_date.to_string();
        }
        state.ledger.insert(0, logged);

        match e.action {
            V14OrderAction::Buy => {
                state.cash_balance = (state.cash_balance - amount - fee).max(0.0);
            }
            V14OrderAction::Sell => {
                state.cash_balance += (amount - fee).max(0.0);
            }
        }

        if e.note.contains("大盘降温刹车")
            || e.note.contains("大盘升温")
            || e.note.contains("冰点加仓")
        {
            touched_brake = true;
        }

        match e.engine {
            V14EngineKind::Stock => {
                let tid = e.tranche_id.as_deref().unwrap_or("A");
                let is_non_rotation = e.note.contains("突发排雷")
                    || e.note.contains("大盘降温刹车")
                    || e.note.contains("大盘升温")
                    || e.note.contains("冰点加仓");
                if due_before.contains(tid) && !is_non_rotation {
                    touched_rotation_tranches.insert(tid.to_string());
                }
                if let Some(tr) = state.tranches.iter_mut().find(|t| t.id == tid) {
                    match e.action {
                        V14OrderAction::Buy => {
                            if let Some(h) = tr.holdings.iter_mut().find(|x| x.code == e.code) {
                                let old_val = h.shares as f64 * h.cost_price;
                                let new_sh = h.shares + e.shares;
                                h.cost_price = r2((old_val + amount) / new_sh.max(1) as f64);
                                h.shares = new_sh;
                            } else {
                                tr.holdings.push(V14Holding {
                                    code: e.code.clone(),
                                    name: e.name.clone(),
                                    shares: e.shares,
                                    cost_price: r2(e.price),
                                    entry_date: as_of_date.to_string(),
                                });
                            }
                        }
                        V14OrderAction::Sell => {
                            deduct_holding_shares(&mut tr.holdings, &e.code, e.shares);
                        }
                    }
                }
            }
            V14EngineKind::ParkingBond => match e.action {
                V14OrderAction::Buy => {
                    if let Some(h) = state.parking_holdings.iter_mut().find(|x| x.code == e.code) {
                        let old_val = h.shares as f64 * h.cost_price;
                        let new_sh = h.shares + e.shares;
                        h.cost_price = r2((old_val + amount) / new_sh.max(1) as f64);
                        h.shares = new_sh;
                    } else {
                        state.parking_holdings.push(V14Holding {
                            code: e.code.clone(),
                            name: e.name.clone(),
                            shares: e.shares,
                            cost_price: r2(e.price),
                            entry_date: as_of_date.to_string(),
                        });
                    }
                }
                V14OrderAction::Sell => {
                    let rem = deduct_holding_shares(&mut state.parking_holdings, &e.code, e.shares);
                    if rem > 0 && e.code == BOND_ETF_CODE {
                        deduct_holding_shares(&mut state.etf_holdings, &e.code, rem);
                    }
                }
            },
            V14EngineKind::AllWeatherEtf => {
                touched_etf = true;
                match e.action {
                    V14OrderAction::Buy => {
                        if let Some(h) = state.etf_holdings.iter_mut().find(|x| x.code == e.code) {
                            let old_val = h.shares as f64 * h.cost_price;
                            let new_sh = h.shares + e.shares;
                            h.cost_price = r2((old_val + amount) / new_sh.max(1) as f64);
                            h.shares = new_sh;
                        } else {
                            state.etf_holdings.push(V14Holding {
                                code: e.code.clone(),
                                name: e.name.clone(),
                                shares: e.shares,
                                cost_price: r2(e.price),
                                entry_date: as_of_date.to_string(),
                            });
                        }
                    }
                    V14OrderAction::Sell => {
                        let rem = deduct_holding_shares(&mut state.etf_holdings, &e.code, e.shares);
                        if rem > 0 && e.code == BOND_ETF_CODE {
                            deduct_holding_shares(&mut state.parking_holdings, &e.code, rem);
                        }
                    }
                }
            }
        }
    }

    for tid in touched_rotation_tranches {
        if let Some(tr) = state.tranches.iter_mut().find(|t| t.id == tid) {
            tr.last_rotate_date = Some(as_of_date.to_string());
            tr.next_rotate_date = add_trading_days(as_of_date, TRANCHE_HOLD_TRADING_DAYS);
        }
    }
    if touched_etf {
        state.last_etf_rebalance_date = Some(as_of_date.to_string());
    }
    if touched_brake {
        state.last_brake_date = Some(as_of_date.to_string());
    }

    // Record / update today's real NAV point
    let mut stock_v = 0.0;
    for tr in &state.tranches {
        for h in &tr.holdings {
            let px = snap
                .map(|s| resolve_price(&h.code, live_prices, s, h.cost_price))
                .unwrap_or(h.cost_price);
            stock_v += h.shares as f64 * px;
        }
    }
    let mut etf_v = 0.0;
    for h in state.etf_holdings.iter().chain(state.parking_holdings.iter()) {
        let px = snap
            .map(|s| resolve_price(&h.code, live_prices, s, h.cost_price))
            .unwrap_or(h.cost_price);
        etf_v += h.shares as f64 * px;
    }
    let total_v = stock_v + etf_v + state.cash_balance;
    let base_cap = state.config.total_capital.max(1.0);
    let pt = V14NavPoint {
        date: as_of_date.to_string(),
        total_value: r2(total_v),
        nav: (total_v / base_cap * 10_000.0).round() / 10_000.0,
        stock_value: r2(stock_v),
        etf_value: r2(etf_v),
        cash_value: r2(state.cash_balance),
    };
    if let Some(existing) = state.nav_history.iter_mut().find(|x| x.date == as_of_date) {
        *existing = pt;
    } else {
        state.nav_history.push(pt);
    }

    state.ledger.truncate(500);
    state.updated_at = beijing_now_iso();
}

/// Skip a buy candidate for today (e.g. limit-up / suspended / user dislike) so the planner
/// automatically substitutes the next ranked candidate on the next plan computation.
pub fn skip_candidate_for_date(state: &mut V14UserState, as_of_date: &str, code: &str) {
    if state.skipped_today_date.as_deref() != Some(as_of_date) {
        state.skipped_today_date = Some(as_of_date.to_string());
        state.skipped_today_codes.clear();
    }
    if !state.skipped_today_codes.iter().any(|c| c == code) {
        state.skipped_today_codes.push(code.to_string());
    }
    state.updated_at = beijing_now_iso();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::v14_types::{
        V14EtfItem, V14FactorBreakdown, V14ShieldStatus, V14Thermometer,
    };

    fn dummy_snap() -> V14MarketSnapshot {
        let mk_cand = |rank: usize, code: &str, name: &str, ind: &str, price: f64| {
            V14StockCandidate {
                rank,
                code: code.into(),
                name: name.into(),
                industry: ind.into(),
                price,
                fmc_yi: 25.0,
                score: 95.0 - rank as f64,
                pb: Some(1.2),
                div_yield: Some(3.0),
                amt20_wan: 3500.0,
                r5_pct: -1.0,
                r20_pct: 2.0,
                tags: vec!["回购1.1%".into(), "占款+24%".into()],
                shields: V14ShieldStatus {
                    non_st: true,
                    profit_positive: true,
                    ocf_healthy: true,
                    no_bad_forecast: true,
                    no_major_unlock_30d: true,
                    no_heavy_insider_sell: true,
                    warnings: vec![],
                },
                factors: V14FactorBreakdown {
                    amihud_cold_pct: 85.0,
                    overnight_smart_pct: 80.0,
                    industry_anti_crowd_pct: 75.0,
                    industry_overnight_pct: 70.0,
                    chain_working_cap_pct: Some(24.0),
                    commodity_boost: 0.0,
                    unlock_pre_ratio_pct: 0.0,
                    buyback_pct: 1.1,
                    holder_chg_pct: Some(-5.0),
                    eps_rev_pct: None,
                    intraday_30m_boost: None,
                },
            }
        };
        let top = vec![
            mk_cand(1, "sh600368", "五洲交通", "铁路公路", 4.55),
            mk_cand(2, "sh600987", "航民股份", "纺织制造", 7.20),
            mk_cand(3, "sh603223", "恒通股份", "燃气", 8.10),
        ];
        let bond = V14EtfItem {
            code: BOND_ETF_CODE.into(),
            name: BOND_ETF_NAME.into(),
            category: "bond".into(),
            price: 132.0,
            r20_pct: 0.4,
            r60_pct: 1.2,
            above_ma20: true,
            trending: true,
            r2_trend_score: 0.05,
            vol20_pct: 0.25,
            target_weight: 0.4,
        };
        let gold = V14EtfItem {
            code: "sh518880".into(),
            name: "黄金ETF".into(),
            category: "commodity".into(),
            price: 6.20,
            r20_pct: 3.1,
            r60_pct: 9.0,
            above_ma20: true,
            trending: true,
            r2_trend_score: 0.30,
            vol20_pct: 1.1,
            target_weight: 0.6,
        };
        let mut ref_prices = HashMap::new();
        ref_prices.insert("sh600368".into(), 4.55);
        ref_prices.insert("sh600987".into(), 7.20);
        ref_prices.insert("sh603223".into(), 8.10);
        ref_prices.insert("sh518880".into(), 6.20);
        ref_prices.insert(BOND_ETF_CODE.into(), 132.0);
        V14MarketSnapshot {
            as_of_date: "2026-12-25".into(),
            updated_at: "2026-12-25T15:25:00".into(),
            source: "test".into(),
            universe_count: 5000,
            eligible_all_count: 1500,
            eligible_no688_count: 1300,
            intraday_30m_applied: false,
            thermometer: V14Thermometer {
                score: 80,
                regime_label: "强势进攻".into(),
                tone: "bull".into(),
                target_equity_pct: 90,
                attack_mode: true,
                small_cap_ok: true,
                breadth_ma20_pct: 60.0,
                breadth_up_pct: 65.0,
                zz1000_above_ma20: true,
                zz1000_above_ma60: true,
                sh_above_ma60: true,
                cap_mode_desc: "进攻冷门小盘 (≤30亿)".into(),
                parking_etf_code: BOND_ETF_CODE.into(),
                parking_etf_name: BOND_ETF_NAME.into(),
                guidance: "ok".into(),
            },
            top_all: top.clone(),
            top_no688: top,
            etf_dom6: vec![gold.clone(), bond.clone()],
            etf_g10: vec![gold, bond.clone()],
            bond_etf: bond,
            market_alerts: HashMap::new(),
            keep_ranks_all: HashMap::from([("sh600368".into(), 1), ("sh600987".into(), 2)]),
            keep_ranks_no688: HashMap::from([("sh600368".into(), 1), ("sh600987".into(), 2)]),
            ref_prices,
            index_closes: HashMap::from([
                ("sh000300".into(), 3900.0),
                ("sh000852".into(), 6100.0),
                ("sh000001".into(), 3400.0),
            ]),
        }
    }

    #[test]
    fn initial_build_rounds_to_100_shares_and_supports_substitute() {
        let mut st = V14UserState::default();
        let snap = dummy_snap();
        let plan = build_action_plan(&st, &snap, &HashMap::new());
        assert_eq!(plan.status, V14PlanStatus::InitialBuild);
        let stock_buy = plan
            .orders
            .iter()
            .find(|o| o.engine == V14EngineKind::Stock && o.action == V14OrderAction::Buy)
            .expect("must have stock buy order");
        assert_eq!(stock_buy.code, "sh600368");
        assert_eq!(stock_buy.shares % 100, 0);
        assert!(stock_buy.shares >= 100);
        // Netted 511260: at most ONE 511260 order across both engines!
        let bond_orders: Vec<_> = plan
            .orders
            .iter()
            .filter(|o| o.code == BOND_ETF_CODE)
            .collect();
        assert_eq!(bond_orders.len(), 1);

        // Substitute #1 -> should automatically pick #2 (`sh600987`)
        skip_candidate_for_date(&mut st, "2026-12-25", "sh600368");
        let plan2 = build_action_plan(&st, &snap, &HashMap::new());
        let stock_buy2 = plan2
            .orders
            .iter()
            .find(|o| o.engine == V14EngineKind::Stock && o.action == V14OrderAction::Buy)
            .expect("must substitute to rank #2");
        assert_eq!(stock_buy2.code, "sh600987");
    }

    #[test]
    fn recording_executions_advances_tranche_schedule_and_rest_state() {
        let mut st = V14UserState::default();
        let snap = dummy_snap();
        let plan = build_action_plan(&st, &snap, &HashMap::new());
        let entries: Vec<V14LedgerEntry> = plan
            .orders
            .iter()
            .map(|o| V14LedgerEntry {
                id: o.order_id.clone(),
                date: "2026-12-25".into(),
                action: o.action,
                engine: o.engine,
                tranche_id: o.tranche_id.clone(),
                code: o.code.clone(),
                name: o.name.clone(),
                shares: o.shares,
                price: o.ref_price,
                amount: o.est_amount,
                fee: 0.0,
                note: o.reason.clone(),
            })
            .collect();
        record_executions(&mut st, "2026-12-25", &entries, Some(&snap), &HashMap::new());
        assert!(!st.tranches[0].holdings.is_empty());
        assert!(st.tranches[0].next_rotate_date.is_some());
        assert!(!st.etf_holdings.is_empty());
        assert_eq!(st.nav_history.len(), 1);

        // Next plan on same day should be Rest!
        let plan_after = build_action_plan(&st, &snap, &HashMap::new());
        assert_eq!(plan_after.status, V14PlanStatus::Rest);
        assert!(plan_after.orders.is_empty());
    }

    #[test]
    fn brake_preserves_stagger_and_enforces_weekly_cooldown() {
        let mut st = V14UserState::default();
        st.config.start_date = Some("2026-11-01".into());
        st.cash_balance = 6_000.0;
        // All 4 tranches built & staggered with distinct future rotate dates
        st.tranches[0].last_rotate_date = Some("2026-12-10".into());
        st.tranches[0].next_rotate_date = Some("2027-01-08".into());
        st.tranches[0].holdings.push(V14Holding {
            code: "sh600368".into(),
            name: "五洲交通".into(),
            shares: 3000,
            cost_price: 4.55,
            entry_date: "2026-12-10".into(),
        });
        st.tranches[1].last_rotate_date = Some("2026-12-18".into());
        st.tranches[1].next_rotate_date = Some("2027-01-18".into());
        st.tranches[1].holdings.push(V14Holding {
            code: "sh600987".into(),
            name: "航民股份".into(),
            shares: 2000,
            cost_price: 7.20,
            entry_date: "2026-12-18".into(),
        });
        st.tranches[2].last_rotate_date = Some("2026-12-22".into());
        st.tranches[2].next_rotate_date = Some("2027-01-22".into());
        st.tranches[2].holdings.push(V14Holding {
            code: "sh603223".into(),
            name: "恒通股份".into(),
            shares: 1800,
            cost_price: 8.10,
            entry_date: "2026-12-22".into(),
        });
        st.tranches[3].last_rotate_date = Some("2026-12-24".into());
        st.tranches[3].next_rotate_date = Some("2027-01-26".into());
        st.tranches[3].holdings.push(V14Holding {
            code: "sh600368".into(),
            name: "五洲交通".into(),
            shares: 3000,
            cost_price: 4.55,
            entry_date: "2026-12-24".into(),
        });
        st.etf_holdings.push(V14Holding {
            code: "sh518880".into(),
            name: "黄金ETF".into(),
            shares: 4000,
            cost_price: 6.20,
            entry_date: "2026-12-10".into(),
        });
        st.etf_holdings.push(V14Holding {
            code: BOND_ETF_CODE.into(),
            name: BOND_ETF_NAME.into(),
            shares: 100,
            cost_price: 132.0,
            entry_date: "2026-12-10".into(),
        });
        st.last_etf_rebalance_date = Some("2026-12-24".into());

        // Market cools down to 30% target equity -> triggers weekly brake!
        let mut snap = dummy_snap();
        snap.thermometer.target_equity_pct = 30;
        let plan = build_action_plan(&st, &snap, &HashMap::new());
        assert_eq!(plan.status, V14PlanStatus::BrakeDefense);
        assert!(plan.orders.iter().any(|o| o.order_id.contains("brake_sell")));

        let entries: Vec<V14LedgerEntry> = plan
            .orders
            .iter()
            .map(|o| V14LedgerEntry {
                id: o.order_id.clone(),
                date: "2026-12-25".into(),
                action: o.action,
                engine: o.engine,
                tranche_id: o.tranche_id.clone(),
                code: o.code.clone(),
                name: o.name.clone(),
                shares: o.shares,
                price: o.ref_price,
                amount: o.est_amount,
                fee: 0.0,
                note: o.reason.clone(),
            })
            .collect();
        record_executions(&mut st, "2026-12-25", &entries, Some(&snap), &HashMap::new());

        // Stagger dates MUST remain completely intact!
        assert_eq!(st.tranches[0].next_rotate_date.as_deref(), Some("2027-01-08"));
        assert_eq!(st.tranches[1].next_rotate_date.as_deref(), Some("2027-01-18"));
        assert_eq!(st.tranches[2].next_rotate_date.as_deref(), Some("2027-01-22"));
        assert_eq!(st.tranches[3].next_rotate_date.as_deref(), Some("2027-01-26"));
        assert_eq!(st.last_brake_date.as_deref(), Some("2026-12-25"));

        // Next trading day (`2026-12-28`, only 1 trading day later): brake cooldown prevents re-firing!
        snap.as_of_date = "2026-12-28".into();
        snap.thermometer.target_equity_pct = 90; // Even if thermo jumps back up immediately, waits 5d cooldown
        let plan_next_day = build_action_plan(&st, &snap, &HashMap::new());
        assert_eq!(plan_next_day.status, V14PlanStatus::Rest);

        // 5 trading days later (`2027-01-01` -> 5 weekdays after 2026-12-25): bidirectional recovery triggers!
        snap.as_of_date = "2027-01-01".into();
        let plan_recov = build_action_plan(&st, &snap, &HashMap::new());
        assert_eq!(plan_recov.status, V14PlanStatus::RoutineRotate);
        assert!(plan_recov.orders.iter().any(|o| o.order_id.contains("recov_buy")));
    }

    #[test]
    fn dynamic_keep_cutoff_and_tier_switch_liquidate_legacy_etfs() {
        let mut st = V14UserState::default();
        st.config.tier = super::super::v14_types::V14Tier::D5Dom60;
        st.config.start_date = Some("2026-11-01".into());
        st.cash_balance = 10_000.0;
        st.tranches[0].last_rotate_date = Some("2026-11-25".into());
        st.tranches[0].next_rotate_date = Some("2026-12-25".into()); // Due today
        // Stock ranked #95: outside 3% of 1300 (= 39), would have been falsely kept under old r <= 200!
        st.tranches[0].holdings.push(V14Holding {
            code: "sz000001".into(),
            name: "测试旧股".into(),
            shares: 1000,
            cost_price: 10.0,
            entry_date: "2026-11-25".into(),
        });
        // Legacy global ETF (`sh513100` Nasdaq) left over after switching D3 -> D5
        st.etf_holdings.push(V14Holding {
            code: "sh513100".into(),
            name: "纳指ETF".into(),
            shares: 5000,
            cost_price: 1.80,
            entry_date: "2026-11-25".into(),
        });
        st.last_etf_rebalance_date = Some("2026-12-24".into());

        let mut snap = dummy_snap();
        snap.keep_ranks_no688.insert("sz000001".into(), 95);
        snap.ref_prices.insert("sz000001".into(), 10.0);
        snap.ref_prices.insert("sh513100".into(), 1.80);

        let plan = build_action_plan(&st, &snap, &HashMap::new());
        assert!(
            plan.orders
                .iter()
                .any(|o| o.code == "sz000001" && o.action == V14OrderAction::Sell),
            "rank #95 must be rotated out when 3% cutoff is 39"
        );
        assert!(
            plan.orders
                .iter()
                .any(|o| o.code == "sh513100" && o.action == V14OrderAction::Sell && o.shares == 5000),
            "legacy out-of-pool ETF must be liquidated immediately on tier switch"
        );
    }
}
