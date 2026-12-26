//! Concise V8 strategy smoke benchmark (backtest + O(1) live signal evaluation).
//! Run: `cargo run --release -p quant-core --example bench_core`

use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use quant_core::domain::{KLineData, Quote, RadarPhase};
use quant_core::strategy::{
    evaluate_stock_profile_with_context, evaluate_symbol_signal_from_base, BenchmarkRegimeStore,
    IntradayContext, PreparedLiveHistory, SignalDebouncer, StockEvalContext,
};

struct XorShift64(u64);
impl XorShift64 {
    fn next_f64(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x as f64) / (u64::MAX as f64)
    }
}

fn gen_bars(seed: u64, n: usize, start_price: f64) -> Vec<KLineData> {
    let mut rng = XorShift64(seed);
    let mut d = NaiveDate::from_ymd_opt(2023, 1, 3).unwrap();
    let mut price = start_price;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            d += Duration::days(1);
        }
        let open = price * (1.0 + (rng.next_f64() - 0.5) * 0.015);
        let close = (open * (1.0 + (rng.next_f64() - 0.495) * 0.05)).max(1.0);
        let high = open.max(close) * (1.0 + rng.next_f64() * 0.02);
        let low = open.min(close) * (1.0 - rng.next_f64() * 0.02);
        let volume = (500_000.0 * (0.5 + rng.next_f64() * 2.0)) as u64;
        out.push(KLineData {
            date: d.format("%Y-%m-%d").to_string(),
            open,
            high,
            low,
            close,
            volume,
            turnover: close * volume as f64,
        });
        price = close;
        d += Duration::days(1);
    }
    out
}

fn main() {
    const N_SYMBOLS: usize = 200;
    const N_BARS: usize = 750;
    const N_TICKS: usize = 50;

    let bench_bars = gen_bars(0xBEEF, N_BARS, 3200.0);
    let mut bench_store = BenchmarkRegimeStore::new();
    bench_store.update("sh000001", &bench_bars);
    let bench_regimes = bench_store
        .regimes_for("sh600001")
        .cloned()
        .unwrap_or_default();
    let today = bench_bars.last().unwrap().date.clone();

    let stocks: Vec<(String, Vec<KLineData>)> = (0..N_SYMBOLS)
        .map(|i| {
            let code = format!("sh60{:04}", i + 1);
            let bars = gen_bars(0x1000 + i as u64 * 97, N_BARS, 15.0 + (i % 40) as f64);
            (code, bars)
        })
        .collect();

    let t0 = Instant::now();
    let mut profiles = Vec::with_capacity(N_SYMBOLS);
    let mut histories = Vec::with_capacity(N_SYMBOLS);
    for (code, bars) in &stocks {
        let mut eval_ctx = StockEvalContext::new(&bench_regimes);
        eval_ctx.bench_bars = Some(&bench_bars);
        let p = evaluate_stock_profile_with_context(
            code,
            "CN",
            code,
            bars,
            &eval_ctx,
            format!("{today}T15:00:00"),
        );
        let lh = PreparedLiveHistory::from_historical_with_context(
            bars,
            Some(&bench_bars),
            None,
            false,
            &today,
        );
        profiles.push(p);
        histories.push(lh);
    }
    let backtest_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut debouncer = SignalDebouncer::new(3, 30);
    let ctx = IntradayContext {
        today_date: today.clone(),
        beijing_hhmm: Some(1430),
        phase: RadarPhase::Late,
        benchmark_regime: bench_store.latest_for("sh600001"),
        composite_regime: bench_store.latest_composite(),
        ..IntradayContext::default()
    };

    let quotes: Vec<Quote> = stocks
        .iter()
        .map(|(code, bars)| {
            let last = bars.last().unwrap();
            Quote {
                code: code.clone(),
                market: "CN".into(),
                name: code.clone(),
                price: last.close * 1.01,
                change: last.close * 0.01,
                change_pct: 1.0,
                open: last.open,
                high: last.high * 1.015,
                low: last.low,
                volume: last.volume,
                turnover: last.turnover,
                turnover_rate: Some(2.5),
                timestamp: 1_750_000_000,
            }
        })
        .collect();

    let t1 = Instant::now();
    let mut hits = 0usize;
    let mut latest = HashMap::with_capacity(N_SYMBOLS);
    for tick in 0..N_TICKS {
        let now_ts = 1_750_000_000 + tick as i64 * 2;
        for i in 0..N_SYMBOLS {
            let sig = evaluate_symbol_signal_from_base(
                &mut debouncer,
                &stocks[i].0,
                &stocks[i].0,
                "CN",
                &stocks[i].0,
                &histories[i],
                &quotes[i],
                Some(&profiles[i]),
                None,
                &ctx,
                now_ts,
                false,
            );
            hits += usize::from(sig.kind.is_actionable());
            latest.insert(stocks[i].0.as_str(), sig.kind);
        }
    }
    let live_ms = t1.elapsed().as_secs_f64() * 1000.0;
    black_box((hits, latest.len()));

    println!(
        "V8 smoke bench ({N_SYMBOLS} symbols x {N_BARS} bars): backtest={backtest_ms:.1}ms ({:.2}ms/sym), live={:.2}ms/tick ({N_TICKS} ticks)",
        backtest_ms / N_SYMBOLS as f64,
        live_ms / N_TICKS as f64,
    );
}
