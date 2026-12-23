use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Weekday};
use quant_core::strategy::{
    evaluate_stock_profile, evaluate_symbol_signal_from_base, is_eligible_a_share,
    BenchmarkRegimeStore, IntradayContext, PreparedLiveHistory, SignalDebouncer, StockPosition,
    StockStrategyProfile,
};
use quant_desktop_lib::db::Database;
use quant_desktop_lib::domain::{sym_key, KLineData, Quote};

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

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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
        assert!(is_eligible_a_share(c, "CN"));
    }
    codes
}

fn generate_stock_bars(dates: &[String], pattern: usize, seed: u64, base_price: f64) -> Vec<KLineData> {
    let mut rng = XorShift64::new(seed);
    let mut price = base_price;
    let mut bars = Vec::with_capacity(dates.len());
    for (i, date) in dates.iter().enumerate() {
        let (ret, vol_mult) = match pattern % 4 {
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
        let volume = ((200_000.0 + pattern as f64 * 15_000.0) * vol_mult) as u64;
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

#[derive(Debug, Clone)]
struct Stats {
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    mean_ms: f64,
    max_ms: f64,
}

fn calc_stats(mut samples_ms: Vec<f64>) -> Stats {
    samples_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = samples_ms.len();
    let pct = |p: f64| -> f64 {
        if n == 0 {
            return 0.0;
        }
        let idx = ((n as f64 - 1.0) * p).round() as usize;
        samples_ms[idx.min(n - 1)]
    };
    let mean_ms = if n == 0 {
        0.0
    } else {
        samples_ms.iter().sum::<f64>() / n as f64
    };
    let max_ms = samples_ms.last().copied().unwrap_or(0.0);
    Stats {
        p50_ms: pct(0.50),
        p95_ms: pct(0.95),
        p99_ms: pct(0.99),
        mean_ms,
        max_ms,
    }
}

fn fmt_ms(ms: f64) -> String {
    if ms < 1.0 {
        format!("{:7.1} µs", ms * 1000.0)
    } else {
        format!("{:7.3} ms", ms)
    }
}

fn main() {
    println!("==========================================================================================");
    println!("src-tauri Desktop SQLite / Startup / Contention Benchmark (offline deterministic synthetic)");
    println!("==========================================================================================");

    let root = std::env::temp_dir().join(format!("qd-bench-desktop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let _guard = TempDirGuard(root.clone());

    const N_STOCKS: usize = 100;
    const BAR_COUNT: usize = 360;
    let dates = trading_dates(NaiveDate::from_ymd_opt(2025, 1, 2).unwrap(), BAR_COUNT);
    let today_date = next_trading_day(dates.last().unwrap());
    let now_ts: i64 = 1_765_000_000;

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

    let codes = generate_stock_codes(N_STOCKS);
    let mut stock_bars: Vec<(String, String, Vec<KLineData>)> = Vec::with_capacity(N_STOCKS);
    let mut quotes: Vec<Quote> = Vec::with_capacity(N_STOCKS);
    let mut profiles: Vec<StockStrategyProfile> = Vec::with_capacity(N_STOCKS);
    let mut positions: Vec<StockPosition> = Vec::new();

    let mut rng = XorShift64::new(0xBEEF_1234_5678_9ABCu64);
    for (i, code) in codes.into_iter().enumerate() {
        let name = format!("合成股{:03}", i + 1);
        let bars = generate_stock_bars(
            &dates,
            i,
            0xB000 + i as u64 * 97,
            10.0 + (i % 40) as f64 * 1.2,
        );
        let last = bars.last().unwrap();
        let day_move = rng.range_f64(-0.025, 0.032);
        let price = (last.close * (1.0 + day_move)).max(1.0);
        let quote = Quote {
            code: code.clone(),
            market: "CN".to_string(),
            name: name.clone(),
            price,
            change: price - last.close,
            change_pct: day_move * 100.0,
            open: last.close,
            high: price.max(last.close) * 1.007,
            low: price.min(last.close) * 0.993,
            volume: last.volume,
            turnover: price * last.volume as f64,
            turnover_rate: Some(rng.range_f64(0.6, 5.5)),
            timestamp: now_ts,
        };
        if i < 15 {
            positions.push(StockPosition {
                code: code.clone(),
                market: "CN".to_string(),
                cost_price: price * if i % 3 == 0 { 1.12 } else { 0.92 },
                quantity: Some(500.0),
                stop_loss_pct: Some(6.0),
                take_profit_pct: Some(12.0),
                stop_loss_price: None,
                entry_date: None,
                auto_stop_price: None,
                partial_tp_done: false,
                updated_at: format!("{}T09:35:00", today_date),
            });
        }
        let bench_map = bench_store.regimes_for(&code).cloned().unwrap_or_default();
        let profile = evaluate_stock_profile(
            &code,
            "CN",
            &name,
            &bars,
            &bench_map,
            format!("{}T09:30:00", today_date),
        );
        stock_bars.push((code, name, bars));
        quotes.push(quote);
        profiles.push(profile);
    }

    // -------------------------------------------------------------------------
    // 1. Fresh DB Cold Open (5 fresh temp dirs)
    // -------------------------------------------------------------------------
    println!("\n--- 1. Fresh DB Cold Open (WAL + single-tx init_defaults + read_conn) ---");
    let mut cold_samples = Vec::with_capacity(5);
    let bl_cold = reset_alloc_stats();
    for i in 0..5 {
        let dir = root.join(format!("cold-{}", i));
        let t0 = Instant::now();
        let db = Database::open(dir).expect("cold open");
        cold_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        black_box(&db);
        drop(db);
    }
    let al_cold = snapshot_alloc_stats(bl_cold);
    let st_cold = calc_stats(cold_samples);
    println!(
        "Fresh Database::open (n=5) | P50={} | P95={} | P99={} | Mean={} | Allocs/open={:.0} | MB/open={:.3} | PeakLive={:.3} MB",
        fmt_ms(st_cold.p50_ms),
        fmt_ms(st_cold.p95_ms),
        fmt_ms(st_cold.p99_ms),
        fmt_ms(st_cold.mean_ms),
        al_cold.alloc_count as f64 / 5.0,
        al_cold.alloc_bytes as f64 / 5.0 / (1024.0 * 1024.0),
        al_cold.peak_live_delta as f64 / (1024.0 * 1024.0),
    );

    // -------------------------------------------------------------------------
    // Populate realistic 100-stock DB
    // -------------------------------------------------------------------------
    let pop_dir = root.join("populated");
    let db = Database::open(pop_dir.clone()).expect("open populated");
    let default_gid = db.get_watchlist_snapshot().unwrap().default_group_id;
    let g2 = db.add_watch_group("趋势核心").unwrap().id;
    let g3 = db.add_watch_group("突破观察").unwrap().id;
    let g4 = db.add_watch_group("超跌备选").unwrap().id;
    let group_ids = [default_gid, g2, g3, g4];

    for (i, (code, name, bars)) in stock_bars.iter().enumerate() {
        let gid = group_ids[i % 4];
        db.add_watch(code, "CN", name, &[gid]).unwrap();
        db.upsert_daily_klines(code, "CN", bars).unwrap();
    }
    for (idx_code, bars) in &bench_bars {
        db.upsert_daily_klines(idx_code, "CN", bars).unwrap();
    }
    for p in &profiles {
        db.upsert_strategy_profile(p).unwrap();
    }
    db.cache_quotes(&quotes).unwrap();
    for pos in &positions {
        db.upsert_position(pos).unwrap();
    }
    let db_size_bytes = std::fs::metadata(pop_dir.join("quant-desktop.db"))
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "\nPopulated DB: {} (100 stocks x 360 bars + 5 benchmarks x 360 bars = {} kline rows, 100 profiles, 100 quotes, {} positions)",
        format!("{:.2} MB", db_size_bytes as f64 / (1024.0 * 1024.0)),
        (N_STOCKS + bench_bars.len()) * BAR_COUNT,
        positions.len()
    );
    drop(db);

    // -------------------------------------------------------------------------
    // 2. Populated DB Warm Open (10 runs)
    // -------------------------------------------------------------------------
    println!("\n--- 2. Populated DB Warm Open (10 runs) ---");
    let mut warm_samples = Vec::with_capacity(10);
    let bl_warm = reset_alloc_stats();
    for _ in 0..10 {
        let t0 = Instant::now();
        let db = Database::open(pop_dir.clone()).expect("warm open");
        warm_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        black_box(&db);
        drop(db);
    }
    let al_warm = snapshot_alloc_stats(bl_warm);
    let st_warm = calc_stats(warm_samples);
    println!(
        "Warm  Database::open (n=10)| P50={} | P95={} | P99={} | Mean={} | Allocs/open={:.0} | MB/open={:.3} | PeakLive={:.3} MB",
        fmt_ms(st_warm.p50_ms),
        fmt_ms(st_warm.p95_ms),
        fmt_ms(st_warm.p99_ms),
        fmt_ms(st_warm.mean_ms),
        al_warm.alloc_count as f64 / 10.0,
        al_warm.alloc_bytes as f64 / 10.0 / (1024.0 * 1024.0),
        al_warm.peak_live_delta as f64 / (1024.0 * 1024.0),
    );

    // Reopen for sections 3..7
    let db = Arc::new(Database::open(pop_dir.clone()).expect("reopen db"));

    // -------------------------------------------------------------------------
    // 3. Synchronous Startup Restore Breakdown (mirrors restore_from_db())
    // -------------------------------------------------------------------------
    println!("\n--- 3. Synchronous Startup Restore Breakdown (mean of 10 runs) ---");
    const START_RUNS: usize = 10;
    let mut t_quotes = 0.0;
    let mut t_watch = 0.0;
    let mut t_prof = 0.0;
    let mut t_pos = 0.0;
    let mut t_all_klines = 0.0;
    let mut t_bench_upd = 0.0;
    let mut t_prepare = 0.0;
    let mut t_first_eval = 0.0;
    let mut t_steady_eval = 0.0;

    let mut a_quotes = 0u64;
    let mut a_watch = 0u64;
    let mut a_prof = 0u64;
    let mut a_pos = 0u64;
    let mut a_all_klines = 0u64;
    let mut a_bench_upd = 0u64;
    let mut a_prepare = 0u64;
    let mut a_first_eval = 0u64;
    let mut a_steady_eval = 0u64;

    let mut b_quotes = 0u64;
    let mut b_watch = 0u64;
    let mut b_prof = 0u64;
    let mut b_pos = 0u64;
    let mut b_all_klines = 0u64;
    let mut b_bench_upd = 0u64;
    let mut b_prepare = 0u64;
    let mut b_first_eval = 0u64;
    let mut b_steady_eval = 0u64;

    // 1 warmup run
    {
        let _ = db.get_cached_quotes().unwrap();
        let _ = db.get_watchlist().unwrap();
        let _ = db.get_all_strategy_profiles().unwrap();
        let _ = db.get_all_positions().unwrap();
        let _ = db.get_all_daily_klines().unwrap();
    }

    for _ in 0..START_RUNS {
        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let cached_quotes = db.get_cached_quotes().unwrap();
        t_quotes += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_quotes += al.alloc_count;
        b_quotes += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let watchlist = db.get_watchlist().unwrap();
        t_watch += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_watch += al.alloc_count;
        b_watch += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let profs = db.get_all_strategy_profiles().unwrap();
        t_prof += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_prof += al.alloc_count;
        b_prof += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let poss = db.get_all_positions().unwrap();
        t_pos += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_pos += al.alloc_count;
        b_pos += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let mut all_klines = db.get_all_daily_klines().unwrap();
        t_all_klines += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_all_klines += al.alloc_count;
        b_all_klines += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let mut bstore = BenchmarkRegimeStore::new();
        for (idx_code, _) in &bench_bars {
            if let Some(bs) = all_klines.get(&sym_key("CN", idx_code)) {
                bstore.update(idx_code, bs);
            }
        }
        t_bench_upd += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_bench_upd += al.alloc_count;
        b_bench_upd += al.alloc_bytes;

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let mut prepared_map: HashMap<String, PreparedLiveHistory> =
            HashMap::with_capacity(watchlist.len());
        for w in &watchlist {
            let k = sym_key(&w.market, &w.code);
            if let Some(bs) = all_klines.remove(&k) {
                if !bs.is_empty() {
                    prepared_map.insert(k, PreparedLiveHistory::from_historical(&bs, &today_date));
                }
            }
        }
        t_prepare += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_prepare += al.alloc_count;
        b_prepare += al.alloc_bytes;

        let qmap: HashMap<String, Quote> = cached_quotes
            .into_iter()
            .map(|q| (sym_key(&q.market, &q.code), q))
            .collect();
        let pmap: HashMap<String, StockStrategyProfile> = profs
            .into_iter()
            .map(|p| (sym_key(&p.market, &p.code), p))
            .collect();
        let posmap: HashMap<String, StockPosition> = poss
            .into_iter()
            .map(|p| (sym_key(&p.market, &p.code), p))
            .collect();

        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        let mut debouncer = SignalDebouncer::new(3, 30);
        for w in &watchlist {
            let k = sym_key(&w.market, &w.code);
            let Some(q) = qmap.get(&k) else { continue };
            let Some(prep) = prepared_map.get(&k) else { continue };
            let ctx = IntradayContext {
                today_date: today_date.clone(),
                benchmark_regime: bstore.latest_for(&w.code),
                market_up: 0,
                market_down: 0,
                volume_ratio: None,
                vwap: None,
                ..Default::default()
            };
            let sig = evaluate_symbol_signal_from_base(
                &mut debouncer,
                &k,
                &w.code,
                &w.market,
                &w.name,
                prep,
                q,
                pmap.get(&k),
                posmap.get(&k),
                &ctx,
                now_ts,
                true,
            );
            black_box(sig);
        }
        t_first_eval += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_first_eval += al.alloc_count;
        b_first_eval += al.alloc_bytes;

        // Steady-state 2s poll eval (warm debouncer + prepared histories, immediate=false)
        let bl = reset_alloc_stats();
        let t0 = Instant::now();
        for w in &watchlist {
            let k = sym_key(&w.market, &w.code);
            let Some(q) = qmap.get(&k) else { continue };
            let Some(prep) = prepared_map.get(&k) else { continue };
            let ctx = IntradayContext {
                today_date: today_date.clone(),
                benchmark_regime: bstore.latest_for(&w.code),
                market_up: 0,
                market_down: 0,
                volume_ratio: None,
                vwap: None,
                ..Default::default()
            };
            let sig = evaluate_symbol_signal_from_base(
                &mut debouncer,
                &k,
                &w.code,
                &w.market,
                &w.name,
                prep,
                q,
                pmap.get(&k),
                posmap.get(&k),
                &ctx,
                now_ts + 2,
                false,
            );
            black_box(sig);
        }
        t_steady_eval += t0.elapsed().as_secs_f64() * 1000.0;
        let al = snapshot_alloc_stats(bl);
        a_steady_eval += al.alloc_count;
        b_steady_eval += al.alloc_bytes;
    }

    let total_startup_ms = (t_quotes
        + t_watch
        + t_prof
        + t_pos
        + t_all_klines
        + t_bench_upd
        + t_prepare
        + t_first_eval)
        / START_RUNS as f64;
    let total_startup_allocs = (a_quotes
        + a_watch
        + a_prof
        + a_pos
        + a_all_klines
        + a_bench_upd
        + a_prepare
        + a_first_eval) as f64
        / START_RUNS as f64;
    let total_startup_mb = (b_quotes
        + b_watch
        + b_prof
        + b_pos
        + b_all_klines
        + b_bench_upd
        + b_prepare
        + b_first_eval) as f64
        / START_RUNS as f64
        / (1024.0 * 1024.0);

    let print_step = |label: &str, t_sum: f64, a_sum: u64, b_sum: u64| {
        let ms = t_sum / START_RUNS as f64;
        let pct = ms / total_startup_ms * 100.0;
        println!(
            "  {:<44} | {} ({:5.1}%) | {:8.0} allocs | {:6.3} MB",
            label,
            fmt_ms(ms),
            pct,
            a_sum as f64 / START_RUNS as f64,
            b_sum as f64 / START_RUNS as f64 / (1024.0 * 1024.0),
        );
    };
    print_step("get_cached_quotes (100 quotes)", t_quotes, a_quotes, b_quotes);
    print_step("get_watchlist (100 items)", t_watch, a_watch, b_watch);
    print_step("get_all_strategy_profiles (100 JSON)", t_prof, a_prof, b_prof);
    print_step("get_all_positions (15 rows)", t_pos, a_pos, b_pos);
    print_step("get_all_daily_klines (105 syms, 37.8k rows)", t_all_klines, a_all_klines, b_all_klines);
    print_step("BenchmarkRegimeStore::update x5", t_bench_upd, a_bench_upd, b_bench_upd);
    print_step("PreparedLiveHistory::from_historical x100", t_prepare, a_prepare, b_prepare);
    print_step("first-frame from_base debounced eval x100", t_first_eval, a_first_eval, b_first_eval);
    println!(
        "  {:<44} | {} (100.0%) | {:8.0} allocs | {:6.3} MB",
        "TOTAL blocking startup restore",
        fmt_ms(total_startup_ms),
        total_startup_allocs,
        total_startup_mb,
    );
    println!(
        "  {:<44} | {}          | {:8.0} allocs | {:6.3} MB",
        "steady-state 2s poll from_base eval x100",
        fmt_ms(t_steady_eval / START_RUNS as f64),
        a_steady_eval as f64 / START_RUNS as f64,
        b_steady_eval as f64 / START_RUNS as f64 / (1024.0 * 1024.0),
    );

    // -------------------------------------------------------------------------
    // 4. 2s Quote Poll Disk Persistence — db.cache_quotes(&quotes)
    // -------------------------------------------------------------------------
    println!("\n--- 4. 2s Quote Poll Disk Persistence (db.cache_quotes, 30 iterations, WAL sync=NORMAL) ---");
    for &n in &[50usize, 100usize] {
        let slice = &quotes[..n];
        // warmup
        db.cache_quotes(slice).unwrap();
        let mut samples = Vec::with_capacity(30);
        let bl = reset_alloc_stats();
        for _ in 0..30 {
            let t0 = Instant::now();
            db.cache_quotes(slice).unwrap();
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let al = snapshot_alloc_stats(bl);
        let st = calc_stats(samples);
        println!(
            "cache_quotes (N={:3}) | P50={} | P95={} | P99={} | Mean={} | Allocs/call={:.0} | KB/call={:.1}",
            n,
            fmt_ms(st.p50_ms),
            fmt_ms(st.p95_ms),
            fmt_ms(st.p99_ms),
            fmt_ms(st.mean_ms),
            al.alloc_count as f64 / 30.0,
            al.alloc_bytes as f64 / 30.0 / 1024.0,
        );
    }

    // -------------------------------------------------------------------------
    // 5. Daily K-line Sync Persistence — upsert_daily_klines (50 stocks x 360 bars)
    // -------------------------------------------------------------------------
    println!("\n--- 5. Daily K-line Sync Persistence (db.upsert_daily_klines, 50 stocks x 360 bars) ---");
    let mut k_samples = Vec::with_capacity(50);
    let bl_uk = reset_alloc_stats();
    let t_uk_tot = Instant::now();
    for (code, _, bars) in stock_bars.iter().take(50) {
        let t0 = Instant::now();
        db.upsert_daily_klines(code, "CN", bars).unwrap();
        k_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let uk_tot_ms = t_uk_tot.elapsed().as_secs_f64() * 1000.0;
    let al_uk = snapshot_alloc_stats(bl_uk);
    let st_uk = calc_stats(k_samples);
    println!(
        "upsert_daily_klines (50 stocks) | per-stock P50={} | P95={} | P99={} | Mean={} | 50-total={} | proj-100={} | Allocs/stk={:.0} | KB/stk={:.1}",
        fmt_ms(st_uk.p50_ms),
        fmt_ms(st_uk.p95_ms),
        fmt_ms(st_uk.p99_ms),
        fmt_ms(st_uk.mean_ms),
        fmt_ms(uk_tot_ms),
        fmt_ms(uk_tot_ms * 2.0),
        al_uk.alloc_count as f64 / 50.0,
        al_uk.alloc_bytes as f64 / 50.0 / 1024.0,
    );

    // -------------------------------------------------------------------------
    // 6. needs_daily_refresh aggregate freshness queries
    // -------------------------------------------------------------------------
    println!("\n--- 6. needs_daily_refresh Covering-Index Freshness Queries ---");
    let mut batch_samples = Vec::with_capacity(10);
    let bl_batch = reset_alloc_stats();
    for _ in 0..10 {
        let t0 = Instant::now();
        let freshness = db.get_daily_kline_freshness().unwrap();
        let stale = freshness
            .values()
            .filter(|(cnt, last)| *cnt < 240 || last.as_str() < "2020-01-01")
            .count();
        black_box(stale);
        batch_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let al_batch = snapshot_alloc_stats(bl_batch);
    let st_batch = calc_stats(batch_samples);
    println!(
        "get_daily_kline_freshness (batch x1) | P50={} | P95={} | P99={} | Mean={} | Allocs/scan={:.0} | KB/scan={:.1}",
        fmt_ms(st_batch.p50_ms),
        fmt_ms(st_batch.p95_ms),
        fmt_ms(st_batch.p99_ms),
        fmt_ms(st_batch.mean_ms),
        al_batch.alloc_count as f64 / 10.0,
        al_batch.alloc_bytes as f64 / 10.0 / 1024.0,
    );

    let mut ndr_samples = Vec::with_capacity(10);
    let bl_ndr = reset_alloc_stats();
    for _ in 0..10 {
        let t0 = Instant::now();
        let mut stale = 0usize;
        for (code, _, _) in &stock_bars {
            let (cnt, last) = db.get_daily_kline_freshness_one(code, "CN").unwrap();
            if cnt < 240 || last.as_deref().unwrap_or("") < "2020-01-01" {
                stale += 1;
            }
        }
        black_box(stale);
        ndr_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let al_ndr = snapshot_alloc_stats(bl_ndr);
    let st_ndr = calc_stats(ndr_samples);
    println!(
        "get_daily_kline_freshness_one x100   | P50={} | P95={} | P99={} | Mean={} | Allocs/scan={:.0} | KB/scan={:.1}",
        fmt_ms(st_ndr.p50_ms),
        fmt_ms(st_ndr.p95_ms),
        fmt_ms(st_ndr.p99_ms),
        fmt_ms(st_ndr.mean_ms),
        al_ndr.alloc_count as f64 / 10.0,
        al_ndr.alloc_bytes as f64 / 10.0 / 1024.0,
    );

    // -------------------------------------------------------------------------
    // 7. SQLite Mutex Contention (WAL + separate read_conn)
    // -------------------------------------------------------------------------
    println!("\n--- 7. SQLite Mutex Contention (100 reader calls vs continuous cache_quotes(100) writer) ---");
    let mut base_snap = Vec::with_capacity(100);
    let mut base_set = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        black_box(db.get_watchlist_snapshot().unwrap());
        base_snap.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t1 = Instant::now();
        black_box(db.get_setting("theme").unwrap());
        base_set.push(t1.elapsed().as_secs_f64() * 1000.0);
    }
    let bs_snap = calc_stats(base_snap);
    let bs_set = calc_stats(base_set);

    let stop = Arc::new(AtomicBool::new(false));
    let writes_done = Arc::new(AtomicU64::new(0));
    let db_w = Arc::clone(&db);
    let stop_w = Arc::clone(&stop);
    let wd_w = Arc::clone(&writes_done);
    let q_clone = quotes.clone();

    let writer = std::thread::spawn(move || {
        while !stop_w.load(Ordering::Relaxed) {
            db_w.cache_quotes(&q_clone).unwrap();
            wd_w.fetch_add(1, Ordering::Relaxed);
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(5));

    let mut cont_snap = Vec::with_capacity(100);
    let mut cont_set = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        black_box(db.get_watchlist_snapshot().unwrap());
        cont_snap.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t1 = Instant::now();
        black_box(db.get_setting("theme").unwrap());
        cont_set.push(t1.elapsed().as_secs_f64() * 1000.0);
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().expect("writer join");
    let total_writes = writes_done.load(Ordering::Relaxed);

    let cs_snap = calc_stats(cont_snap);
    let cs_set = calc_stats(cont_set);
    println!(
        "Uncontended get_watchlist_snapshot | P50={} | P95={} | Max={} | Mean={}",
        fmt_ms(bs_snap.p50_ms),
        fmt_ms(bs_snap.p95_ms),
        fmt_ms(bs_snap.max_ms),
        fmt_ms(bs_snap.mean_ms)
    );
    println!(
        "Contended   get_watchlist_snapshot | P50={} | P95={} | Max={} | Mean={} (writers={})",
        fmt_ms(cs_snap.p50_ms),
        fmt_ms(cs_snap.p95_ms),
        fmt_ms(cs_snap.max_ms),
        fmt_ms(cs_snap.mean_ms),
        total_writes
    );
    println!(
        "Uncontended get_setting(\"theme\")   | P50={} | P95={} | Max={} | Mean={}",
        fmt_ms(bs_set.p50_ms),
        fmt_ms(bs_set.p95_ms),
        fmt_ms(bs_set.max_ms),
        fmt_ms(bs_set.mean_ms)
    );
    println!(
        "Contended   get_setting(\"theme\")   | P50={} | P95={} | Max={} | Mean={} (writers={})",
        fmt_ms(cs_set.p50_ms),
        fmt_ms(cs_set.p95_ms),
        fmt_ms(cs_set.max_ms),
        fmt_ms(cs_set.mean_ms),
        total_writes
    );

    drop(db);
}
