use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Weekday};
use quant_core::domain::{KLineData, MinuteData, Quote};
use quant_core::strategy::indicators::{
    atr, bollinger, causal_weekly_mas, macd, prev_max, prev_sma, rsi, sma, IndicatorSeries,
};
use quant_core::strategy::{
    backtest_strategy, compute_benchmark_regimes_with_latest, compute_intraday_vwap,
    compute_trend_summary, evaluate_live_signal_from_base, evaluate_live_signal_raw,
    evaluate_stock_profile, evaluate_symbol_signal_debounced, evaluate_symbol_signal_from_base,
    is_eligible_a_share, merge_live_daily_bars, select_best_strategy, BenchmarkRegimeStore,
    ConfidenceLevel, IntradayContext, LiveSignal, MarketRegime, PreparedLiveHistory,
    SignalDebouncer, SignalKind, StockPosition, StockStrategyProfile, StrategyId,
};

struct CountingAlloc;

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_LIVE_BYTES: AtomicU64 = AtomicU64::new(0);

#[inline]
fn update_peak(live: u64) {
    let mut peak = PEAK_LIVE_BYTES.load(Ordering::Relaxed);
    while live > peak {
        match PEAK_LIVE_BYTES.compare_exchange_weak(
            peak,
            live,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(cur) => peak = cur,
        }
    }
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = System.alloc(layout);
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(sz, Ordering::Relaxed);
            let live = LIVE_BYTES.fetch_add(sz, Ordering::Relaxed) + sz;
            update_peak(live);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout);
        LIVE_BYTES.fetch_sub(layout.size() as u64, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = System.realloc(ptr, layout, new_size);
        if !new_ptr.is_null() {
            let old_sz = layout.size() as u64;
            let new_sz = new_size as u64;
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_sz, Ordering::Relaxed);
            if new_sz >= old_sz {
                let delta = new_sz - old_sz;
                let live = LIVE_BYTES.fetch_add(delta, Ordering::Relaxed) + delta;
                update_peak(live);
            } else {
                LIVE_BYTES.fetch_sub(old_sz - new_sz, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Debug, Clone, Copy)]
struct AllocSnapshot {
    alloc_count: u64,
    alloc_bytes: u64,
    peak_live_delta: u64,
}

fn reset_alloc_stats() -> u64 {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    let live = LIVE_BYTES.load(Ordering::SeqCst);
    PEAK_LIVE_BYTES.store(live, Ordering::SeqCst);
    live
}

fn snapshot_alloc_stats(baseline_live: u64) -> AllocSnapshot {
    let alloc_count = ALLOC_COUNT.load(Ordering::SeqCst);
    let alloc_bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    let peak_live_total = PEAK_LIVE_BYTES.load(Ordering::SeqCst);
    AllocSnapshot {
        alloc_count,
        alloc_bytes,
        peak_live_delta: peak_live_total.saturating_sub(baseline_live),
    }
}

#[derive(Clone, Copy)]
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }
}

fn trading_dates(start: NaiveDate, count: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(count);
    let mut d = start;
    while out.len() < count {
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            out.push(d.format("%Y-%m-%d").to_string());
        }
        d += ChronoDuration::days(1);
    }
    out
}

fn next_trading_day(last_date: &str) -> String {
    let mut d = NaiveDate::parse_from_str(last_date, "%Y-%m-%d").unwrap() + ChronoDuration::days(1);
    while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
        d += ChronoDuration::days(1);
    }
    d.format("%Y-%m-%d").to_string()
}

fn generate_stock_codes(n: usize) -> Vec<String> {
    let per_board = n / 4;
    let mut codes = Vec::with_capacity(n);
    for i in 0..per_board {
        codes.push(format!("sh{:06}", 600000 + i));
    }
    for i in 0..per_board {
        codes.push(format!("sz{:06}", 1 + i));
    }
    for i in 0..per_board {
        codes.push(format!("sz{:06}", 300001 + i));
    }
    let rem = n - codes.len();
    for i in 0..rem {
        codes.push(format!("sh{:06}", 688001 + i));
    }
    for c in &codes {
        assert!(is_eligible_a_share(c, "CN"), "Expected eligible A-share: {}", c);
    }
    codes
}

fn generate_stock_bars(
    dates: &[String],
    pattern: usize,
    seed: u64,
    base_price: f64,
) -> Vec<KLineData> {
    let mut rng = XorShift64::new(seed);
    let mut price = base_price;
    let n = dates.len();
    let mut bars = Vec::with_capacity(n);

    for (i, date) in dates.iter().enumerate() {
        let (ret, vol_mult) = match pattern % 4 {
            // 0: Trending uptrend with periodic pullbacks (favors MaTrendSwing & TrendPullback)
            0 => {
                let phase = i % 24;
                if phase < 14 {
                    (rng.range_f64(0.002, 0.017), rng.range_f64(1.0, 1.4))
                } else if phase < 19 {
                    (rng.range_f64(-0.022, -0.005), rng.range_f64(0.55, 0.85))
                } else if phase == 19 {
                    (rng.range_f64(0.008, 0.025), rng.range_f64(0.75, 1.05))
                } else {
                    (rng.range_f64(0.001, 0.012), rng.range_f64(0.95, 1.25))
                }
            }
            // 1: Deep pullback in medium uptrend (favors TrendPullback)
            1 => {
                let phase = i % 20;
                if phase < 11 {
                    (rng.range_f64(0.004, 0.016), rng.range_f64(1.1, 1.45))
                } else if phase < 16 {
                    (rng.range_f64(-0.024, -0.008), rng.range_f64(0.5, 0.8))
                } else if phase == 16 {
                    (rng.range_f64(0.006, 0.022), rng.range_f64(0.7, 0.95))
                } else {
                    (rng.range_f64(0.003, 0.015), rng.range_f64(1.0, 1.3))
                }
            }
            // 2: Tight consolidation base followed by high-volume breakouts (favors VolumeBreakout)
            2 => {
                let phase = i % 32;
                if phase < 22 {
                    (rng.range_f64(-0.005, 0.0055), rng.range_f64(0.65, 0.95))
                } else if phase == 22 || phase == 23 {
                    (rng.range_f64(0.022, 0.048), rng.range_f64(1.85, 2.7))
                } else if phase < 28 {
                    (rng.range_f64(0.002, 0.018), rng.range_f64(1.2, 1.7))
                } else {
                    (rng.range_f64(-0.012, -0.002), rng.range_f64(0.7, 0.95))
                }
            }
            // 3: Range-bound with sharp oversold dips & rebounds (favors OversoldRebound)
            _ => {
                let phase = i % 18;
                if phase < 5 {
                    (rng.range_f64(-0.032, -0.012), rng.range_f64(0.8, 1.15))
                } else if phase == 5 {
                    (rng.range_f64(0.010, 0.035), rng.range_f64(0.85, 1.15))
                } else if phase < 12 {
                    (rng.range_f64(0.004, 0.022), rng.range_f64(1.0, 1.35))
                } else {
                    (rng.range_f64(-0.008, 0.006), rng.range_f64(0.8, 1.05))
                }
            }
        };

        let prev = price;
        price = (price * (1.0 + ret)).max(1.5);
        let open = if ret >= 0.0 {
            prev * rng.range_f64(0.994, 1.001)
        } else {
            prev * rng.range_f64(0.999, 1.006)
        };
        let high = open.max(price) * rng.range_f64(1.003, 1.016);
        let low = open.min(price) * rng.range_f64(0.984, 0.997);
        let base_vol = 200_000.0 + (pattern as f64) * 15_000.0;
        let volume = (base_vol * vol_mult * rng.range_f64(0.9, 1.1)) as u64;
        bars.push(KLineData {
            date: date.clone(),
            open,
            high,
            low,
            close: price,
            volume,
            turnover: price * volume as f64,
        });
    }
    bars
}

fn generate_index_bars(dates: &[String], seed: u64, base: f64) -> Vec<KLineData> {
    let mut rng = XorShift64::new(seed);
    let mut price = base;
    let mut bars = Vec::with_capacity(dates.len());
    for (i, date) in dates.iter().enumerate() {
        let wave = ((i as f64) * 0.07).sin() * 0.004 + 0.0009;
        let ret = wave + rng.range_f64(-0.006, 0.006);
        let prev = price;
        price = (price * (1.0 + ret)).max(500.0);
        let open = prev * (1.0 + rng.range_f64(-0.002, 0.002));
        let high = open.max(price) * (1.0 + rng.range_f64(0.001, 0.006));
        let low = open.min(price) * (1.0 - rng.range_f64(0.001, 0.006));
        let vol = rng.range_f64(250_000_000.0, 450_000_000.0) as u64;
        bars.push(KLineData {
            date: date.clone(),
            open,
            high,
            low,
            close: price,
            volume: vol,
            turnover: price * vol as f64,
        });
    }
    bars
}

fn generate_minute_bars(today: &str, count: usize, base_price: f64, seed: u64) -> Vec<MinuteData> {
    let mut rng = XorShift64::new(seed);
    let mut out = Vec::with_capacity(count);
    let mut price = base_price;
    let prev_day = (NaiveDate::parse_from_str(today, "%Y-%m-%d").unwrap() - ChronoDuration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let today_count = count.min(242);
    let prev_count = count.saturating_sub(today_count);

    for i in 0..count {
        let is_today = i >= prev_count;
        let day = if is_today { today } else { prev_day.as_str() };
        let m_idx = if is_today { i - prev_count } else { i } % 242;
        let (h, m) = if m_idx < 121 {
            let total = 9 * 60 + 30 + m_idx;
            (total / 60, total % 60)
        } else {
            let total = 13 * 60 + (m_idx - 121);
            (total / 60, total % 60)
        };
        let open = price;
        price = (price * (1.0 + rng.range_f64(-0.003, 0.0032))).max(1.0);
        let high = open.max(price) * (1.0 + rng.range_f64(0.0, 0.0015));
        let low = open.min(price) * (1.0 - rng.range_f64(0.0, 0.0015));
        let vol = rng.range_f64(2_000.0, 25_000.0) as u64;
        out.push(MinuteData {
            time: format!("{} {:02}:{:02}", day, h, m),
            price,
            open,
            high,
            low,
            volume: vol,
            avg_price: (open + price) * 0.5,
            leading_price: None,
        });
    }
    out
}

#[derive(Debug, Clone)]
struct Stats {
    p50_us: f64,
    p95_us: f64,
    p99_us: f64,
    mean_us: f64,
}

fn calc_stats(mut samples_us: Vec<f64>) -> Stats {
    samples_us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = samples_us.len();
    let pct = |p: f64| -> f64 {
        if n == 0 {
            return 0.0;
        }
        let idx = ((n as f64 - 1.0) * p).round() as usize;
        samples_us[idx.min(n - 1)]
    };
    let mean_us = if n == 0 {
        0.0
    } else {
        samples_us.iter().sum::<f64>() / n as f64
    };
    Stats {
        p50_us: pct(0.50),
        p95_us: pct(0.95),
        p99_us: pct(0.99),
        mean_us,
    }
}

fn fmt_dur_us(us: f64) -> String {
    if us >= 1000.0 {
        format!("{:7.3} ms", us / 1000.0)
    } else {
        format!("{:7.1} µs", us)
    }
}

fn fmt_bytes_mb(bytes: f64) -> String {
    format!("{:7.3} MB", bytes / (1024.0 * 1024.0))
}

fn fmt_bytes_kb_mb(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:6.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:6.1} KB", bytes as f64 / 1024.0)
    }
}

fn signal_kind_code(k: SignalKind) -> u64 {
    match k {
        SignalKind::Buy => 1,
        SignalKind::WatchBuy => 2,
        SignalKind::Sell => 3,
        SignalKind::StopLoss => 4,
        SignalKind::Hold => 5,
        SignalKind::Neutral => 6,
    }
}

fn fnv1a_f64(hash: &mut u64, v: f64) {
    let bits = if v == 0.0 { 0u64 } else { v.to_bits() };
    for b in bits.to_le_bytes() {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn fnv1a_u64(hash: &mut u64, v: u64) {
    for b in v.to_le_bytes() {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn fnv1a_str(hash: &mut u64, s: &str) {
    for b in s.as_bytes() {
        *hash ^= *b as u64;
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

struct StockFixture {
    code: String,
    name: String,
    bars: Vec<KLineData>,
    quote: Quote,
    position: Option<StockPosition>,
    profile: StockStrategyProfile,
}

fn main() {
    println!("==========================================================================================");
    println!("quant-core Baseline Performance & Allocation Benchmark (offline deterministic synthetic)");
    println!("==========================================================================================");

    const TOTAL_STOCKS: usize = 200;
    const BAR_COUNT: usize = 360;
    let start_date = NaiveDate::from_ymd_opt(2025, 1, 2).unwrap();
    let dates = trading_dates(start_date, BAR_COUNT);
    let today_date = next_trading_day(dates.last().unwrap());
    let now_ts: i64 = 1_765_000_000;

    // 1. Generate benchmark indices & regime store
    let bench_defs = [
        ("sh000001", 3300.0, 0x1001u64),
        ("sz399001", 10500.0, 0x1002u64),
        ("sz399006", 2200.0, 0x1003u64),
        ("sh000688", 1000.0, 0x1004u64),
        ("bj899050", 1200.0, 0x1005u64),
    ];
    let mut bench_bars: Vec<(&'static str, Vec<KLineData>)> = Vec::new();
    let mut bench_store = BenchmarkRegimeStore::new();
    for (code, base, seed) in bench_defs {
        let bars = generate_index_bars(&dates, seed, base);
        bench_store.update(code, &bars);
        bench_bars.push((code, bars));
    }

    // 2. Generate 200 stocks + quotes + positions (15%) + precomputed profiles
    let codes = generate_stock_codes(TOTAL_STOCKS);
    let mut fixtures: Vec<StockFixture> = Vec::with_capacity(TOTAL_STOCKS);
    let mut rng = XorShift64::new(0xDEAD_BEEF_CAFE_BABEu64);

    for (i, code) in codes.into_iter().enumerate() {
        let base_price = 8.0 + (i % 50) as f64 * 1.4;
        let bars = generate_stock_bars(&dates, i, 0xA000 + i as u64 * 131, base_price);
        let last = bars.last().unwrap();
        let day_move = match i % 5 {
            0 => -0.025,
            1 => 0.032,
            2 => -0.008,
            3 => 0.015,
            _ => rng.range_f64(-0.015, 0.018),
        };
        let price = (last.close * (1.0 + day_move)).max(1.0);
        let open = last.close * (1.0 + day_move * 0.2);
        let high = open.max(price) * 1.008;
        let low = open.min(price) * 0.992;
        let quote = Quote {
            code: code.clone(),
            market: "CN".to_string(),
            name: format!("合成股{:03}", i + 1),
            price,
            change: price - last.close,
            change_pct: day_move * 100.0,
            open,
            high,
            low,
            volume: (last.volume as f64 * if i % 4 == 2 { 1.9 } else { 0.95 }) as u64,
            turnover: price * last.volume as f64,
            turnover_rate: Some(rng.range_f64(0.8, 6.5)),
            timestamp: now_ts,
        };
        let position = if i % 20 < 3 {
            // 15% of stocks
            let cost_mult = match i % 3 {
                0 => 1.12, // triggers StopLoss
                1 => 0.85, // triggers TakeProfit Sell
                _ => 0.99, // Hold
            };
            Some(StockPosition {
                code: code.clone(),
                market: "CN".to_string(),
                cost_price: price * cost_mult,
                quantity: Some(1000.0),
                stop_loss_pct: Some(6.0),
                take_profit_pct: Some(12.0),
                updated_at: format!("{}T09:35:00", today_date),
            })
        } else {
            None
        };
        let bench_map = bench_store.regimes_for(&code).cloned().unwrap_or_default();
        let profile = evaluate_stock_profile(
            &code,
            "CN",
            &quote.name,
            &bars,
            &bench_map,
            format!("{}T09:30:00", today_date),
        );
        fixtures.push(StockFixture {
            code,
            name: quote.name.clone(),
            bars,
            quote,
            position,
            profile,
        });
    }

    // Build IntradayContext per stock
    let ctxs: Vec<IntradayContext> = fixtures
        .iter()
        .enumerate()
        .map(|(i, f)| IntradayContext {
            today_date: today_date.clone(),
            benchmark_regime: bench_store.latest_for(&f.code),
            market_up: 2800,
            market_down: 2100,
            volume_ratio: Some(if i % 4 == 2 { 1.85 } else { 0.92 }),
            vwap: Some(f.quote.price * (1.0 + if i % 7 == 0 { -0.04 } else { -0.005 })),
            ..IntradayContext::default()
        })
        .collect();

    println!(
        "Dataset: N={} eligible A-shares, {} daily bars each ({}..{}), today_date={}, positions={}",
        fixtures.len(),
        BAR_COUNT,
        dates.first().unwrap(),
        dates.last().unwrap(),
        today_date,
        fixtures.iter().filter(|f| f.position.is_some()).count(),
    );

    // Strategy / signal distribution sanity check
    let mut strat_counts = [0usize; 4];
    let mut conf_counts = [0usize; 3];
    for f in &fixtures {
        let s_idx = match f.profile.best_strategy {
            StrategyId::MaTrendSwing => 0,
            StrategyId::TrendPullback => 1,
            StrategyId::VolumeBreakout => 2,
            StrategyId::OversoldRebound => 3,
        };
        strat_counts[s_idx] += 1;
        let c_idx = match f.profile.confidence {
            ConfidenceLevel::High => 0,
            ConfidenceLevel::Medium => 1,
            ConfidenceLevel::Low => 2,
        };
        conf_counts[c_idx] += 1;
    }
    println!(
        "Best strategy dist: MaTrendSwing={}, TrendPullback={}, VolumeBreakout={}, OversoldRebound={}",
        strat_counts[0], strat_counts[1], strat_counts[2], strat_counts[3]
    );
    println!(
        "Confidence dist: High={}, Medium={}, Low={}",
        conf_counts[0], conf_counts[1], conf_counts[2]
    );

    // Precompute PreparedLiveHistory for all 200 stocks (and measure one-time setup for N=100)
    let prep_base = reset_alloc_stats();
    let t_prep = Instant::now();
    let prepared_histories: Vec<PreparedLiveHistory> = fixtures
        .iter()
        .map(|f| PreparedLiveHistory::from_historical(&f.bars, &today_date))
        .collect();
    let prep_200_us = t_prep.elapsed().as_secs_f64() * 1_000_000.0;
    let prep_200_alloc = snapshot_alloc_stats(prep_base);
    println!(
        "PreparedLiveHistory::from_historical (N=100 est): mean={:.3} ms, allocs={:.0}, MB={:.3}",
        (prep_200_us / 2.0) / 1000.0,
        prep_200_alloc.alloc_count as f64 / 2.0,
        (prep_200_alloc.alloc_bytes as f64 / 2.0) / (1024.0 * 1024.0),
    );

    // -------------------------------------------------------------------------
    // Section 1: Realtime 2s Poll Simulation
    // -------------------------------------------------------------------------
    println!("\n--- 1. Realtime 2s Poll Simulation (30 ticks per N) ---");
    println!(
        "{:<34} | {:>10} | {:>10} | {:>10} | {:>10} | {:>10} | {:>10} | {:>10} | {:>9}",
        "Benchmark", "P50", "P95", "P99", "Mean", "Stocks/s", "Allocs/tk", "MB/tick", "PeakLive"
    );
    println!("{}", "-".repeat(134));

    const TICKS: usize = 30;
    for &n in &[20usize, 50, 100, 200] {
        // Warmup
        for _ in 0..3 {
            for i in 0..n {
                let f = &fixtures[i];
                let p = &f.profile;
                let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
                black_box(evaluate_live_signal_raw(
                    &f.code,
                    "CN",
                    &f.name,
                    &f.bars,
                    &f.quote,
                    p.best_strategy,
                    p.confidence,
                    p.win_rate,
                    p.oos_win_rate,
                    active,
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts,
                ));
            }
        }

        let mut samples = Vec::with_capacity(TICKS);
        let base_live = reset_alloc_stats();
        for t in 0..TICKS {
            let t0 = Instant::now();
            for i in 0..n {
                let f = &fixtures[i];
                let p = &f.profile;
                let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
                let sig = evaluate_live_signal_raw(
                    &f.code,
                    "CN",
                    &f.name,
                    &f.bars,
                    &f.quote,
                    p.best_strategy,
                    p.confidence,
                    p.win_rate,
                    p.oos_win_rate,
                    active,
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts + (t as i64) * 2,
                );
                black_box(sig);
            }
            samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let alloc = snapshot_alloc_stats(base_live);
        let st = calc_stats(samples);
        let stocks_per_s = (n as f64) / (st.mean_us / 1_000_000.0);
        let allocs_per_tick = alloc.alloc_count as f64 / TICKS as f64;
        let bytes_per_tick = alloc.alloc_bytes as f64 / TICKS as f64;
        println!(
            "{:<34} | {} | {} | {} | {} | {:10.0} | {:10.0} | {} | {}",
            format!("raw evaluate (N={})", n),
            fmt_dur_us(st.p50_us),
            fmt_dur_us(st.p95_us),
            fmt_dur_us(st.p99_us),
            fmt_dur_us(st.mean_us),
            stocks_per_s,
            allocs_per_tick,
            fmt_bytes_mb(bytes_per_tick),
            fmt_bytes_kb_mb(alloc.peak_live_delta),
        );
        let cpu_pct_2s = (st.mean_us / 2_000_000.0) * 100.0;
        let mb_per_min = (bytes_per_tick * 30.0) / (1024.0 * 1024.0);
        let allocs_per_min = allocs_per_tick * 30.0;
        println!(
            "  -> implied 2s poll load (N={}): {:.3}% single-core CPU, {:.1} allocs/min, {:.2} MB/min",
            n, cpu_pct_2s, allocs_per_min, mb_per_min
        );

        // Debounced path
        let mut debouncer = SignalDebouncer::new(3, 30);
        let keys: Vec<String> = (0..n).map(|i| format!("CN:{}", fixtures[i].code)).collect();
        for i in 0..n {
            let f = &fixtures[i];
            black_box(evaluate_symbol_signal_debounced(
                &mut debouncer,
                &keys[i],
                &f.code,
                "CN",
                &f.name,
                &f.bars,
                &f.quote,
                Some(&f.profile),
                f.position.as_ref(),
                &ctxs[i],
                now_ts,
                true,
            ));
        }
        let mut d_samples = Vec::with_capacity(TICKS);
        let d_base = reset_alloc_stats();
        for t in 0..TICKS {
            let t0 = Instant::now();
            for i in 0..n {
                let f = &fixtures[i];
                let sig = evaluate_symbol_signal_debounced(
                    &mut debouncer,
                    &keys[i],
                    &f.code,
                    "CN",
                    &f.name,
                    &f.bars,
                    &f.quote,
                    Some(&f.profile),
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts + ((t + 1) as i64) * 2,
                    false,
                );
                black_box(sig);
            }
            d_samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let d_alloc = snapshot_alloc_stats(d_base);
        let d_st = calc_stats(d_samples);
        let d_stocks_per_s = (n as f64) / (d_st.mean_us / 1_000_000.0);
        let d_allocs_per_tick = d_alloc.alloc_count as f64 / TICKS as f64;
        let d_bytes_per_tick = d_alloc.alloc_bytes as f64 / TICKS as f64;
        println!(
            "{:<34} | {} | {} | {} | {} | {:10.0} | {:10.0} | {} | {}",
            format!("debounced evaluate (N={})", n),
            fmt_dur_us(d_st.p50_us),
            fmt_dur_us(d_st.p95_us),
            fmt_dur_us(d_st.p99_us),
            fmt_dur_us(d_st.mean_us),
            d_stocks_per_s,
            d_allocs_per_tick,
            fmt_bytes_mb(d_bytes_per_tick),
            fmt_bytes_kb_mb(d_alloc.peak_live_delta),
        );

        // PreparedLiveHistory: raw from_base
        for _ in 0..3 {
            for i in 0..n {
                let f = &fixtures[i];
                let p = &f.profile;
                let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
                black_box(evaluate_live_signal_from_base(
                    &f.code,
                    "CN",
                    &f.name,
                    &prepared_histories[i],
                    &f.quote,
                    p.best_strategy,
                    p.confidence,
                    p.win_rate,
                    p.oos_win_rate,
                    active,
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts,
                ));
            }
        }
        let mut fb_samples = Vec::with_capacity(TICKS);
        let fb_base = reset_alloc_stats();
        for t in 0..TICKS {
            let t0 = Instant::now();
            for i in 0..n {
                let f = &fixtures[i];
                let p = &f.profile;
                let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
                black_box(evaluate_live_signal_from_base(
                    &f.code,
                    "CN",
                    &f.name,
                    &prepared_histories[i],
                    &f.quote,
                    p.best_strategy,
                    p.confidence,
                    p.win_rate,
                    p.oos_win_rate,
                    active,
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts + (t as i64) * 2,
                ));
            }
            fb_samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let fb_alloc = snapshot_alloc_stats(fb_base);
        let fb_st = calc_stats(fb_samples);
        let fb_stocks_per_s = (n as f64) / (fb_st.mean_us / 1_000_000.0);
        let fb_allocs_per_tick = fb_alloc.alloc_count as f64 / TICKS as f64;
        let fb_bytes_per_tick = fb_alloc.alloc_bytes as f64 / TICKS as f64;
        println!(
            "{:<34} | {} | {} | {} | {} | {:10.0} | {:10.0} | {} | {}",
            format!("from_base evaluate (N={})", n),
            fmt_dur_us(fb_st.p50_us),
            fmt_dur_us(fb_st.p95_us),
            fmt_dur_us(fb_st.p99_us),
            fmt_dur_us(fb_st.mean_us),
            fb_stocks_per_s,
            fb_allocs_per_tick,
            fmt_bytes_mb(fb_bytes_per_tick),
            fmt_bytes_kb_mb(fb_alloc.peak_live_delta),
        );

        // PreparedLiveHistory: debounced from_base
        let mut fb_debouncer = SignalDebouncer::new(3, 30);
        for i in 0..n {
            let f = &fixtures[i];
            black_box(evaluate_symbol_signal_from_base(
                &mut fb_debouncer,
                &keys[i],
                &f.code,
                "CN",
                &f.name,
                &prepared_histories[i],
                &f.quote,
                Some(&f.profile),
                f.position.as_ref(),
                &ctxs[i],
                now_ts,
                true,
            ));
        }
        let mut fbd_samples = Vec::with_capacity(TICKS);
        let fbd_base = reset_alloc_stats();
        for t in 0..TICKS {
            let t0 = Instant::now();
            for i in 0..n {
                let f = &fixtures[i];
                black_box(evaluate_symbol_signal_from_base(
                    &mut fb_debouncer,
                    &keys[i],
                    &f.code,
                    "CN",
                    &f.name,
                    &prepared_histories[i],
                    &f.quote,
                    Some(&f.profile),
                    f.position.as_ref(),
                    &ctxs[i],
                    now_ts + ((t + 1) as i64) * 2,
                    false,
                ));
            }
            fbd_samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let fbd_alloc = snapshot_alloc_stats(fbd_base);
        let fbd_st = calc_stats(fbd_samples);
        let fbd_stocks_per_s = (n as f64) / (fbd_st.mean_us / 1_000_000.0);
        let fbd_allocs_per_tick = fbd_alloc.alloc_count as f64 / TICKS as f64;
        let fbd_bytes_per_tick = fbd_alloc.alloc_bytes as f64 / TICKS as f64;
        println!(
            "{:<34} | {} | {} | {} | {} | {:10.0} | {:10.0} | {} | {}",
            format!("from_base debounced (N={})", n),
            fmt_dur_us(fbd_st.p50_us),
            fmt_dur_us(fbd_st.p95_us),
            fmt_dur_us(fbd_st.p99_us),
            fmt_dur_us(fbd_st.mean_us),
            fbd_stocks_per_s,
            fbd_allocs_per_tick,
            fmt_bytes_mb(fbd_bytes_per_tick),
            fmt_bytes_kb_mb(fbd_alloc.peak_live_delta),
        );
    }

    // -------------------------------------------------------------------------
    // Section 2: Stage-by-Stage Micro-Profile of evaluate_live_signal_raw (N=100, 30 runs)
    // -------------------------------------------------------------------------
    println!("\n--- 2. Stage-by-Stage Micro-Profile of evaluate_live_signal_raw (N=100, 30 runs) ---");
    const MICRO_N: usize = 100;
    const MICRO_RUNS: usize = 30;
    let total_iters = (MICRO_N * MICRO_RUNS) as f64;

    // Pre-build merged bars for isolating IndicatorSeries & sub-indicators
    let merged_bars: Vec<Vec<KLineData>> = (0..MICRO_N)
        .map(|i| merge_live_daily_bars(&fixtures[i].bars, &fixtures[i].quote, &ctxs[i].today_date))
        .collect();
    let closes_vec: Vec<Vec<f64>> = merged_bars
        .iter()
        .map(|bs| bs.iter().map(|b| b.close).collect())
        .collect();
    let volumes_vec: Vec<Vec<f64>> = merged_bars
        .iter()
        .map(|bs| bs.iter().map(|b| b.volume as f64).collect())
        .collect();

    // Total evaluate_live_signal_raw
    let b_tot = reset_alloc_stats();
    let t_tot = Instant::now();
    for _ in 0..MICRO_RUNS {
        for i in 0..MICRO_N {
            let f = &fixtures[i];
            let p = &f.profile;
            let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
            black_box(evaluate_live_signal_raw(
                &f.code,
                "CN",
                &f.name,
                &f.bars,
                &f.quote,
                p.best_strategy,
                p.confidence,
                p.win_rate,
                p.oos_win_rate,
                active,
                f.position.as_ref(),
                &ctxs[i],
                now_ts,
            ));
        }
    }
    let total_us = t_tot.elapsed().as_secs_f64() * 1_000_000.0;
    let total_alloc = snapshot_alloc_stats(b_tot);

    // Stage A: merge_live_daily_bars
    let b_a = reset_alloc_stats();
    let t_a = Instant::now();
    for _ in 0..MICRO_RUNS {
        for i in 0..MICRO_N {
            black_box(merge_live_daily_bars(
                &fixtures[i].bars,
                &fixtures[i].quote,
                &ctxs[i].today_date,
            ));
        }
    }
    let stage_a_us = t_a.elapsed().as_secs_f64() * 1_000_000.0;
    let stage_a_alloc = snapshot_alloc_stats(b_a);

    // Stage B: IndicatorSeries::compute
    let b_b = reset_alloc_stats();
    let t_b = Instant::now();
    for _ in 0..MICRO_RUNS {
        for i in 0..MICRO_N {
            black_box(IndicatorSeries::compute(&merged_bars[i]));
        }
    }
    let stage_b_us = t_b.elapsed().as_secs_f64() * 1_000_000.0;
    let stage_b_alloc = snapshot_alloc_stats(b_b);

    // Stage B sub-breakdown
    macro_rules! measure_sub {
        ($label:expr, $expr:expr) => {{
            let bl = reset_alloc_stats();
            let t0 = Instant::now();
            for _ in 0..MICRO_RUNS {
                for i in 0..MICRO_N {
                    let bars = &merged_bars[i];
                    let closes = &closes_vec[i];
                    let volumes = &volumes_vec[i];
                    let _ = (bars, closes, volumes);
                    black_box($expr(bars, closes, volumes));
                }
            }
            let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            let al = snapshot_alloc_stats(bl);
            ($label, us, al)
        }};
    }

    let sub_calls = vec![
        measure_sub!("sma x5 (5,10,20,30,60)", |_b: &[KLineData], c: &[f64], _v: &[f64]| {
            (sma(c, 5), sma(c, 10), sma(c, 20), sma(c, 30), sma(c, 60))
        }),
        measure_sub!("causal_weekly_mas", |b: &[KLineData], _c: &[f64], _v: &[f64]| {
            causal_weekly_mas(b)
        }),
        measure_sub!("atr(14)", |b: &[KLineData], _c: &[f64], _v: &[f64]| atr(b, 14)),
        measure_sub!("rsi x2 (6, 14)", |_b: &[KLineData], c: &[f64], _v: &[f64]| {
            (rsi(c, 6), rsi(c, 14))
        }),
        measure_sub!("macd(12,26,9)", |_b: &[KLineData], c: &[f64], _v: &[f64]| {
            macd(c, 12, 26, 9)
        }),
        measure_sub!("bollinger(20, 2.0)", |_b: &[KLineData], c: &[f64], _v: &[f64]| {
            bollinger(c, 20, 2.0)
        }),
        measure_sub!("prev_sma x2 (vol 5,20)", |_b: &[KLineData], _c: &[f64], v: &[f64]| {
            (prev_sma(v, 5), prev_sma(v, 20))
        }),
        measure_sub!("prev_max(close, 20)", |_b: &[KLineData], c: &[f64], _v: &[f64]| {
            prev_max(c, 20)
        }),
    ];

    let sum_sub_us: f64 = sub_calls.iter().map(|x| x.1).sum();
    let sum_sub_allocs: u64 = sub_calls.iter().map(|x| x.2.alloc_count).sum();
    let sum_sub_bytes: u64 = sub_calls.iter().map(|x| x.2.alloc_bytes).sum();

    let stage_c_us = (total_us - stage_a_us - stage_b_us).max(0.0);
    let stage_c_allocs = total_alloc
        .alloc_count
        .saturating_sub(stage_a_alloc.alloc_count + stage_b_alloc.alloc_count);
    let stage_c_bytes = total_alloc
        .alloc_bytes
        .saturating_sub(stage_a_alloc.alloc_bytes + stage_b_alloc.alloc_bytes);

    let ind_res_us = (stage_b_us - sum_sub_us).max(0.0);
    let ind_res_allocs = stage_b_alloc.alloc_count.saturating_sub(sum_sub_allocs);
    let ind_res_bytes = stage_b_alloc.alloc_bytes.saturating_sub(sum_sub_bytes);

    let print_stage = |name: &str, us: f64, allocs: u64, bytes: u64| {
        let pct_t = if total_us > 0.0 { us / total_us * 100.0 } else { 0.0 };
        let pct_a = if total_alloc.alloc_count > 0 {
            allocs as f64 / total_alloc.alloc_count as f64 * 100.0
        } else {
            0.0
        };
        let pct_b = if total_alloc.alloc_bytes > 0 {
            bytes as f64 / total_alloc.alloc_bytes as f64 * 100.0
        } else {
            0.0
        };
        println!(
            "{:<42} | {:>10} | {:>6.2}% | {:>10.1} | {:>6.2}% | {:>10.1} KB | {:>6.2}%",
            name,
            fmt_dur_us(us / MICRO_RUNS as f64),
            pct_t,
            allocs as f64 / MICRO_RUNS as f64,
            pct_a,
            (bytes as f64 / MICRO_RUNS as f64) / 1024.0,
            pct_b,
        );
    };

    println!(
        "{:<42} | {:>10} | {:>7} | {:>10} | {:>7} | {:>13} | {:>7}",
        "Stage (per 100-stock tick)", "Mean/tick", "Time%", "Allocs/tk", "Alloc%", "KB/tick", "Byte%"
    );
    println!("{}", "-".repeat(118));
    print_stage(
        "TOTAL evaluate_live_signal_raw",
        total_us,
        total_alloc.alloc_count,
        total_alloc.alloc_bytes,
    );
    print_stage(
        "  A. merge_live_daily_bars",
        stage_a_us,
        stage_a_alloc.alloc_count,
        stage_a_alloc.alloc_bytes,
    );
    print_stage(
        "  B. IndicatorSeries::compute (total)",
        stage_b_us,
        stage_b_alloc.alloc_count,
        stage_b_alloc.alloc_bytes,
    );
    for (name, us, al) in &sub_calls {
        print_stage(&format!("     - {}", name), *us, al.alloc_count, al.alloc_bytes);
    }
    print_stage(
        "     - residual (pct60+bias20+vecs)",
        ind_res_us,
        ind_res_allocs,
        ind_res_bytes,
    );
    print_stage(
        "  C. Rules + signal build (residual)",
        stage_c_us,
        stage_c_allocs,
        stage_c_bytes,
    );
    println!(
        "  Per-stock mean: {:.2} µs, {:.1} allocs, {:.2} KB allocated",
        total_us / total_iters,
        total_alloc.alloc_count as f64 / total_iters,
        total_alloc.alloc_bytes as f64 / total_iters / 1024.0
    );

    // -------------------------------------------------------------------------
    // Section 3: Full Backtest & Profile Generation (N = 50, 100, 200)
    // -------------------------------------------------------------------------
    println!("\n--- 3. Full Backtest & Profile Generation (evaluate_stock_profile) ---");
    let bench_maps: Vec<HashMap<String, MarketRegime>> = fixtures
        .iter()
        .map(|f| bench_store.regimes_for(&f.code).cloned().unwrap_or_default())
        .collect();
    let updated_at = format!("{}T09:30:00", today_date);

    println!(
        "{:<26} | {:>10} | {:>10} | {:>10} | {:>10} | {:>10} | {:>10} | {:>9}",
        "Batch", "Stock P50", "Stock P95", "Stock P99", "BatchWall", "Allocs", "MB alloc", "PeakLive"
    );
    println!("{}", "-".repeat(118));
    for &n in &[50usize, 100, 200] {
        // Warmup 5
        for i in 0..5 {
            black_box(evaluate_stock_profile(
                &fixtures[i].code,
                "CN",
                &fixtures[i].name,
                &fixtures[i].bars,
                &bench_maps[i],
                updated_at.clone(),
            ));
        }
        let mut per_stock = Vec::with_capacity(n);
        let bl = reset_alloc_stats();
        let t_batch = Instant::now();
        for i in 0..n {
            let t0 = Instant::now();
            let p = evaluate_stock_profile(
                &fixtures[i].code,
                "CN",
                &fixtures[i].name,
                &fixtures[i].bars,
                &bench_maps[i],
                updated_at.clone(),
            );
            per_stock.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
            black_box(p);
        }
        let batch_us = t_batch.elapsed().as_secs_f64() * 1_000_000.0;
        let al = snapshot_alloc_stats(bl);
        let st = calc_stats(per_stock);
        println!(
            "{:<26} | {} | {} | {} | {} | {:10} | {} | {}",
            format!("evaluate_stock_profile({})", n),
            fmt_dur_us(st.p50_us),
            fmt_dur_us(st.p95_us),
            fmt_dur_us(st.p99_us),
            fmt_dur_us(batch_us),
            al.alloc_count,
            fmt_bytes_mb(al.alloc_bytes as f64),
            fmt_bytes_kb_mb(al.peak_live_delta),
        );
    }

    // Breakdown for N=100 x 10 runs
    const BT_RUNS: usize = 10;
    const BT_N: usize = 100;
    let pre_inds: Vec<IndicatorSeries> = (0..BT_N)
        .map(|i| IndicatorSeries::compute(&fixtures[i].bars))
        .collect();
    let pre_evals: Vec<Vec<_>> = (0..BT_N)
        .map(|i| {
            StrategyId::ALL
                .iter()
                .map(|&s| {
                    backtest_strategy(
                        &fixtures[i].code,
                        &fixtures[i].bars,
                        &pre_inds[i],
                        &bench_maps[i],
                        s,
                    )
                })
                .collect()
        })
        .collect();

    let bl_bt_tot = reset_alloc_stats();
    let t_bt_tot = Instant::now();
    for _ in 0..BT_RUNS {
        for i in 0..BT_N {
            black_box(evaluate_stock_profile(
                &fixtures[i].code,
                "CN",
                &fixtures[i].name,
                &fixtures[i].bars,
                &bench_maps[i],
                updated_at.clone(),
            ));
        }
    }
    let bt_tot_us = t_bt_tot.elapsed().as_secs_f64() * 1_000_000.0;
    let bt_tot_al = snapshot_alloc_stats(bl_bt_tot);

    let bl_ind = reset_alloc_stats();
    let t_ind = Instant::now();
    for _ in 0..BT_RUNS {
        for i in 0..BT_N {
            black_box(IndicatorSeries::compute(&fixtures[i].bars));
        }
    }
    let bt_ind_us = t_ind.elapsed().as_secs_f64() * 1_000_000.0;
    let bt_ind_al = snapshot_alloc_stats(bl_ind);

    let bl_4bt = reset_alloc_stats();
    let t_4bt = Instant::now();
    for _ in 0..BT_RUNS {
        for i in 0..BT_N {
            for &s in &StrategyId::ALL {
                black_box(backtest_strategy(
                    &fixtures[i].code,
                    &fixtures[i].bars,
                    &pre_inds[i],
                    &bench_maps[i],
                    s,
                ));
            }
        }
    }
    let bt_4bt_us = t_4bt.elapsed().as_secs_f64() * 1_000_000.0;
    let bt_4bt_al = snapshot_alloc_stats(bl_4bt);

    let bl_ts = reset_alloc_stats();
    let t_ts = Instant::now();
    for _ in 0..BT_RUNS {
        for i in 0..BT_N {
            let best_idx = select_best_strategy(&pre_evals[i]);
            black_box(compute_trend_summary(
                &fixtures[i].bars,
                &pre_inds[i],
                &pre_evals[i][best_idx],
            ));
        }
    }
    let bt_ts_us = t_ts.elapsed().as_secs_f64() * 1_000_000.0;
    let bt_ts_al = snapshot_alloc_stats(bl_ts);

    let bt_res_us = (bt_tot_us - bt_ind_us - bt_4bt_us - bt_ts_us).max(0.0);
    let bt_res_allocs = bt_tot_al
        .alloc_count
        .saturating_sub(bt_ind_al.alloc_count + bt_4bt_al.alloc_count + bt_ts_al.alloc_count);
    let bt_res_bytes = bt_tot_al
        .alloc_bytes
        .saturating_sub(bt_ind_al.alloc_bytes + bt_4bt_al.alloc_bytes + bt_ts_al.alloc_bytes);

    println!("\n  Breakdown (N=100 stocks, mean of {} runs):", BT_RUNS);
    let p_bt = |lbl: &str, us: f64, allocs: u64, bytes: u64| {
        println!(
            "    {:<34} | {} ({:5.1}%) | {:8.0} allocs ({:5.1}%) | {} ({:5.1}%)",
            lbl,
            fmt_dur_us(us / BT_RUNS as f64),
            us / bt_tot_us * 100.0,
            allocs as f64 / BT_RUNS as f64,
            allocs as f64 / bt_tot_al.alloc_count.max(1) as f64 * 100.0,
            fmt_bytes_mb(bytes as f64 / BT_RUNS as f64),
            bytes as f64 / bt_tot_al.alloc_bytes.max(1) as f64 * 100.0,
        );
    };
    p_bt("TOTAL evaluate_stock_profile(100)", bt_tot_us, bt_tot_al.alloc_count, bt_tot_al.alloc_bytes);
    p_bt("IndicatorSeries::compute", bt_ind_us, bt_ind_al.alloc_count, bt_ind_al.alloc_bytes);
    p_bt("4 x backtest_strategy", bt_4bt_us, bt_4bt_al.alloc_count, bt_4bt_al.alloc_bytes);
    p_bt("select_best + compute_trend_summary", bt_ts_us, bt_ts_al.alloc_count, bt_ts_al.alloc_bytes);
    p_bt("Residual (clone/strings/struct)", bt_res_us, bt_res_allocs, bt_res_bytes);

    // -------------------------------------------------------------------------
    // Section 4: Intraday VWAP & Benchmark Regime Helpers
    // -------------------------------------------------------------------------
    println!("\n--- 4. Intraday VWAP & Benchmark Regime Helpers ---");
    let min_242: Vec<Vec<MinuteData>> = (0..100)
        .map(|i| generate_minute_bars(&today_date, 242, 10.0 + i as f64 * 0.5, 0x5000 + i as u64))
        .collect();
    let min_1200: Vec<Vec<MinuteData>> = (0..100)
        .map(|i| generate_minute_bars(&today_date, 1200, 10.0 + i as f64 * 0.5, 0x6000 + i as u64))
        .collect();

    for (label, data) in [
        ("compute_intraday_vwap (242 x 100)", &min_242),
        ("compute_intraday_vwap (1200 x 100)", &min_1200),
    ] {
        // Warmup
        for m in data.iter() {
            black_box(compute_intraday_vwap(m, &today_date));
        }
        let mut samples = Vec::with_capacity(50);
        let bl = reset_alloc_stats();
        for _ in 0..50 {
            let t0 = Instant::now();
            for m in data.iter() {
                black_box(compute_intraday_vwap(m, &today_date));
            }
            samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let al = snapshot_alloc_stats(bl);
        let st = calc_stats(samples);
        println!(
            "{:<42} | P50={} | P95={} | P99={} | Mean={} | Allocs/run={:.1} | Bytes/run={:.0}",
            label,
            fmt_dur_us(st.p50_us),
            fmt_dur_us(st.p95_us),
            fmt_dur_us(st.p99_us),
            fmt_dur_us(st.mean_us),
            al.alloc_count as f64 / 50.0,
            al.alloc_bytes as f64 / 50.0,
        );
    }

    // Warmup benchmark regimes
    for (_, bars) in &bench_bars {
        black_box(compute_benchmark_regimes_with_latest(bars));
    }
    let mut b_samples = Vec::with_capacity(50);
    let bl_reg = reset_alloc_stats();
    for _ in 0..50 {
        let t0 = Instant::now();
        for (_, bars) in &bench_bars {
            black_box(compute_benchmark_regimes_with_latest(bars));
        }
        b_samples.push(t0.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let al_reg = snapshot_alloc_stats(bl_reg);
    let st_reg = calc_stats(b_samples);
    println!(
        "{:<42} | P50={} | P95={} | P99={} | Mean={} | Allocs/run={:.1} | KB/run={:.2}",
        "compute_benchmark_regimes_with_latest (5)",
        fmt_dur_us(st_reg.p50_us),
        fmt_dur_us(st_reg.p95_us),
        fmt_dur_us(st_reg.p99_us),
        fmt_dur_us(st_reg.mean_us),
        al_reg.alloc_count as f64 / 50.0,
        al_reg.alloc_bytes as f64 / 50.0 / 1024.0,
    );

    // -------------------------------------------------------------------------
    // Section 5: Deterministic Correctness Digest (for Phase 2 equivalence proof)
    // -------------------------------------------------------------------------
    println!("\n--- 5. Deterministic Correctness Digest (N=200) ---");
    let mut kind_counts: [usize; 6] = [0; 6];
    let mut score_sum: u64 = 0;
    let mut live_hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut base_hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut profile_hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut total_trades: usize = 0;

    let hash_live = |h: &mut u64, sig: &LiveSignal| {
        let k_code = signal_kind_code(sig.kind);
        fnv1a_str(h, &sig.code);
        fnv1a_u64(h, k_code);
        fnv1a_u64(h, sig.score as u64);
        fnv1a_f64(h, sig.current_price);
        fnv1a_f64(h, sig.reference_price.unwrap_or(-1.0));
        fnv1a_f64(h, sig.stop_loss_price.unwrap_or(-1.0));
        fnv1a_f64(h, sig.target_price.unwrap_or(-1.0));
        fnv1a_f64(h, sig.position_pnl_pct.unwrap_or(-999.0));
        fnv1a_str(h, &sig.badge_text);
        fnv1a_str(h, &sig.reason);
    };

    for (i, f) in fixtures.iter().enumerate() {
        let p = &f.profile;
        let active = p.best_eval().and_then(|e| e.active_open_trade.as_ref());
        let sig: LiveSignal = evaluate_live_signal_raw(
            &f.code,
            "CN",
            &f.name,
            &f.bars,
            &f.quote,
            p.best_strategy,
            p.confidence,
            p.win_rate,
            p.oos_win_rate,
            active,
            f.position.as_ref(),
            &ctxs[i],
            now_ts,
        );
        let sig_base: LiveSignal = evaluate_live_signal_from_base(
            &f.code,
            "CN",
            &f.name,
            &prepared_histories[i],
            &f.quote,
            p.best_strategy,
            p.confidence,
            p.win_rate,
            p.oos_win_rate,
            active,
            f.position.as_ref(),
            &ctxs[i],
            now_ts,
        );
        assert_eq!(sig.code, sig_base.code);
        assert_eq!(sig.market, sig_base.market);
        assert_eq!(sig.name, sig_base.name);
        assert_eq!(sig.kind, sig_base.kind);
        assert_eq!(sig.strategy, sig_base.strategy);
        assert_eq!(sig.strategy_name, sig_base.strategy_name);
        assert_eq!(sig.confidence, sig_base.confidence);
        assert_eq!(sig.win_rate.to_bits(), sig_base.win_rate.to_bits());
        assert_eq!(
            sig.shrunk_win_rate.to_bits(),
            sig_base.shrunk_win_rate.to_bits()
        );
        assert_eq!(sig.oos_win_rate.to_bits(), sig_base.oos_win_rate.to_bits());
        assert_eq!(sig.is_etf, sig_base.is_etf);
        assert_eq!(sig.score, sig_base.score);
        assert_eq!(sig.current_price.to_bits(), sig_base.current_price.to_bits());
        assert_eq!(
            sig.reference_price.map(f64::to_bits),
            sig_base.reference_price.map(f64::to_bits)
        );
        assert_eq!(
            sig.stop_loss_price.map(f64::to_bits),
            sig_base.stop_loss_price.map(f64::to_bits)
        );
        assert_eq!(
            sig.target_price.map(f64::to_bits),
            sig_base.target_price.map(f64::to_bits)
        );
        assert_eq!(
            sig.volume_ratio.map(f64::to_bits),
            sig_base.volume_ratio.map(f64::to_bits)
        );
        assert_eq!(
            sig.vwap_diff_pct.map(f64::to_bits),
            sig_base.vwap_diff_pct.map(f64::to_bits)
        );
        assert_eq!(sig.market_regime, sig_base.market_regime);
        assert_eq!(
            sig.position_pnl_pct.map(f64::to_bits),
            sig_base.position_pnl_pct.map(f64::to_bits)
        );
        assert_eq!(sig.has_position, sig_base.has_position);
        assert_eq!(sig.reason, sig_base.reason);
        assert_eq!(sig.badge_text, sig_base.badge_text);
        assert_eq!(sig.strength_context, sig_base.strength_context);
        assert_eq!(sig.factors, sig_base.factors);
        assert_eq!(sig.updated_at, sig_base.updated_at);

        let k_code = signal_kind_code(sig.kind);
        kind_counts[(k_code - 1) as usize] += 1;
        score_sum += sig.score as u64;
        hash_live(&mut live_hash, &sig);
        hash_live(&mut base_hash, &sig_base);

        fnv1a_str(&mut profile_hash, &p.code);
        fnv1a_str(&mut profile_hash, &p.best_strategy_name);
        fnv1a_u64(&mut profile_hash, p.trade_count as u64);
        fnv1a_f64(&mut profile_hash, p.win_rate);
        fnv1a_f64(&mut profile_hash, p.oos_win_rate);
        fnv1a_f64(&mut profile_hash, p.expectancy_pct);
        fnv1a_f64(&mut profile_hash, p.total_return_pct);
        fnv1a_f64(&mut profile_hash, p.max_drawdown_pct);
        total_trades += p.all_strategies.iter().map(|s| s.trade_count).sum::<usize>();
    }

    println!(
        "SignalKind counts: Buy={}, WatchBuy={}, Sell={}, StopLoss={}, Hold={}, Neutral={}",
        kind_counts[0], kind_counts[1], kind_counts[2], kind_counts[3], kind_counts[4], kind_counts[5]
    );
    println!("Sum of scores: {}", score_sum);
    println!("Total backtest trades across 200x4 strategies: {}", total_trades);
    println!("LiveSignal raw  FNV-1a: 0x{:016x}", live_hash);
    println!("LiveSignal base FNV-1a: 0x{:016x}", base_hash);
    println!("Profile    FNV-1a digest: 0x{:016x}", profile_hash);
    assert_eq!(live_hash, base_hash, "raw and from_base digests must match");

    // Extra VWAP digest
    let vwap_sum: f64 = min_242
        .iter()
        .filter_map(|m| compute_intraday_vwap(m, &today_date))
        .sum();
    println!("VWAP(242x100) sum: {:.6}", vwap_sum);
}
