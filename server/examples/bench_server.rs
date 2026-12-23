#![allow(dead_code, unused_imports)]

#[path = "../src/archiver.rs"]
mod archiver;
#[path = "../src/auth.rs"]
mod auth;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/db.rs"]
mod db;
#[path = "../src/market_api.rs"]
mod market_api;
#[path = "../src/state.rs"]
mod state;
#[path = "../src/strategy_api.rs"]
mod strategy_api;
#[path = "../src/sync_api.rs"]
mod sync_api;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use chrono::{Datelike, Duration as ChronoDuration, NaiveDate, Weekday};
use http_body_util::BodyExt;
use quant_core::datasource::hist_minute::PaidHistConfig;
use quant_core::datasource::market_clock::{beijing_now_iso, beijing_today_dash};
use quant_core::datasource::DEFAULT_INDEX_CODES;
use quant_core::domain::{
    sym_key, IndexQuote, KLineData, MarketSummary, MinuteData, Quote, SyncPayload, SyncWatchGroup,
    SyncWatchItem, SyncWatchlist,
};
use quant_core::strategy::{
    compute_intraday_vwap, evaluate_stock_profile, is_eligible_a_share, BenchmarkRegimeStore,
    StockPosition, StockStrategyProfile,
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

fn trading_dates_ending_before(today_str: &str, count: usize) -> Vec<String> {
    let mut d = NaiveDate::parse_from_str(today_str, "%Y-%m-%d").unwrap() - ChronoDuration::days(1);
    let mut rev = Vec::with_capacity(count);
    while rev.len() < count {
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            rev.push(d.format("%Y-%m-%d").to_string());
        }
        d -= ChronoDuration::days(1);
    }
    rev.reverse();
    rev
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
                if phase < 14 { (rng.range_f64(0.002, 0.017), rng.range_f64(1.0, 1.4)) }
                else if phase < 19 { (rng.range_f64(-0.022, -0.005), rng.range_f64(0.55, 0.85)) }
                else if phase == 19 { (rng.range_f64(0.008, 0.025), rng.range_f64(0.75, 1.05)) }
                else { (rng.range_f64(0.001, 0.012), rng.range_f64(0.95, 1.25)) }
            }
            1 => {
                let phase = i % 20;
                if phase < 11 { (rng.range_f64(0.004, 0.016), rng.range_f64(1.1, 1.45)) }
                else if phase < 16 { (rng.range_f64(-0.024, -0.008), rng.range_f64(0.5, 0.8)) }
                else if phase == 16 { (rng.range_f64(0.006, 0.022), rng.range_f64(0.7, 0.95)) }
                else { (rng.range_f64(0.003, 0.015), rng.range_f64(1.0, 1.3)) }
            }
            2 => {
                let phase = i % 32;
                if phase < 22 { (rng.range_f64(-0.005, 0.0055), rng.range_f64(0.65, 0.95)) }
                else if phase == 22 || phase == 23 { (rng.range_f64(0.022, 0.048), rng.range_f64(1.85, 2.7)) }
                else if phase < 28 { (rng.range_f64(0.002, 0.018), rng.range_f64(1.2, 1.7)) }
                else { (rng.range_f64(-0.012, -0.002), rng.range_f64(0.7, 0.95)) }
            }
            _ => {
                let phase = i % 18;
                if phase < 5 { (rng.range_f64(-0.032, -0.012), rng.range_f64(0.8, 1.15)) }
                else if phase == 5 { (rng.range_f64(0.010, 0.035), rng.range_f64(0.85, 1.15)) }
                else if phase < 12 { (rng.range_f64(0.004, 0.022), rng.range_f64(1.0, 1.35)) }
                else { (rng.range_f64(-0.008, 0.006), rng.range_f64(0.8, 1.05)) }
            }
        };
        let prev = price;
        price = (price * (1.0 + ret)).max(1.5);
        let open = if ret >= 0.0 { prev * rng.range_f64(0.994, 1.001) } else { prev * rng.range_f64(0.999, 1.006) };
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

fn generate_minute_bars(today: &str, count: usize, base_price: f64, seed: u64) -> Vec<MinuteData> {
    let mut rng = XorShift64::new(seed);
    let mut out = Vec::with_capacity(count);
    let mut price = base_price;
    for i in 0..count {
        let m_idx = i % 242;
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
            time: format!("{} {:02}:{:02}", today, h, m),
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

fn build_sync_payload(
    codes: &[String],
    quotes: &[Quote],
    positions: &[StockPosition],
) -> SyncPayload {
    let items: Vec<SyncWatchItem> = codes
        .iter()
        .enumerate()
        .map(|(i, c)| SyncWatchItem {
            code: c.clone(),
            market: "CN".to_string(),
            name: quotes[i].name.clone(),
        })
        .collect();

    let mut groups = vec![
        SyncWatchGroup { name: "自选股".to_string(), sort_order: 0, members: Vec::new() },
        SyncWatchGroup { name: "趋势核心".to_string(), sort_order: 1, members: Vec::new() },
        SyncWatchGroup { name: "超跌关注".to_string(), sort_order: 2, members: Vec::new() },
    ];
    for (i, c) in codes.iter().enumerate() {
        groups[i % 3].members.push((c.clone(), "CN".to_string()));
    }

    let mut settings = HashMap::new();
    settings.insert("theme".to_string(), "dark".to_string());
    settings.insert("color_scheme".to_string(), "cn".to_string());
    settings.insert("ticker_nearby_ma_mode".to_string(), "always".to_string());
    settings.insert("ticker_nearby_ma_threshold".to_string(), "2".to_string());
    settings.insert("ticker_signal_mode".to_string(), "active".to_string());
    settings.insert("ticker_signal_alert_mode".to_string(), "strong".to_string());
    settings.insert("ticker_show_overview".to_string(), "1".to_string());
    settings.insert("ticker_show_indices".to_string(), "1".to_string());
    settings.insert("ticker_show_turnover_delta".to_string(), "0".to_string());
    settings.insert("ticker_chart_mode".to_string(), "on".to_string());
    settings.insert("ticker_chart_style".to_string(), "axis".to_string());
    settings.insert("ticker_items_per_page".to_string(), "4".to_string());
    settings.insert(
        "index_codes".to_string(),
        serde_json::to_string(&DEFAULT_INDEX_CODES).unwrap(),
    );

    let pos_filtered: Vec<StockPosition> = positions
        .iter()
        .filter(|p| codes.contains(&p.code))
        .cloned()
        .collect();

    SyncPayload {
        schema_version: 1,
        watchlist: SyncWatchlist { items, groups },
        settings,
        positions: Some(pos_filtered),
    }
}

#[derive(Debug, Clone)]
struct Stats {
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    mean_ms: f64,
}

fn calc_stats(mut samples_ms: Vec<f64>) -> Stats {
    samples_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = samples_ms.len();
    let pct = |p: f64| -> f64 {
        if n == 0 { return 0.0; }
        let idx = ((n as f64 - 1.0) * p).round() as usize;
        samples_ms[idx.min(n - 1)]
    };
    let mean_ms = if n == 0 { 0.0 } else { samples_ms.iter().sum::<f64>() / n as f64 };
    Stats { p50_ms: pct(0.50), p95_ms: pct(0.95), p99_ms: pct(0.99), mean_ms }
}

fn fmt_ms(ms: f64) -> String {
    if ms < 1.0 {
        format!("{:7.1} µs", ms * 1000.0)
    } else {
        format!("{:7.3} ms", ms)
    }
}

async fn call_feed_bytes(state: &state::AppState, user_id: i64) -> (axum::http::StatusCode, Vec<u8>) {
    let resp = market_api::ticker_feed(State(state.clone()), auth::AuthUser { user_id }).await;
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, bytes)
}

#[tokio::main]
async fn main() {
    println!("==========================================================================================");
    println!("quant-server HTTP Feed / Cache / Strategy / Concurrency Benchmark (100% offline cached)");
    println!("==========================================================================================");

    let root = std::env::temp_dir().join(format!("qd-server-perf-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let _guard = TempDirGuard(root.clone());

    let today = beijing_today_dash();
    let updated_iso = beijing_now_iso();
    let now_ts = chrono::Utc::now().timestamp();

    const N_STOCKS: usize = 100;
    const BAR_COUNT: usize = 360;
    let dates = trading_dates_ending_before(&today, BAR_COUNT);

    let db_path = root.join("quant-server.db");
    let server_db = Arc::new(db::ServerDb::open(&db_path).expect("open ServerDb"));

    // Generate 5 benchmark indices
    let bench_defs = [
        ("sh000001", "上证指数", 3300.0, 0x1001u64),
        ("sz399001", "深证成指", 10500.0, 0x1002u64),
        ("sz399006", "创业板指", 2200.0, 0x1003u64),
        ("sh000688", "科创50", 1000.0, 0x1004u64),
        ("bj899050", "北证50", 1200.0, 0x1005u64),
    ];
    let mut bench_store = BenchmarkRegimeStore::new();
    let mut index_quotes: Vec<IndexQuote> = Vec::new();
    for (code, name, base, seed) in bench_defs {
        let bars = generate_index_bars(&dates, seed, base);
        bench_store.update(code, &bars);
        server_db
            .upsert_strategy_daily_kline(code, "CN", &bars, &today)
            .unwrap();
        let last = bars.last().unwrap();
        index_quotes.push(IndexQuote {
            code: code.to_string(),
            name: name.to_string(),
            price: last.close * 1.004,
            change: last.close * 0.004,
            change_pct: 0.4,
            volume: last.volume,
            turnover: last.turnover,
        });
    }
    // Also add extra default indices so all DEFAULT_INDEX_CODES resolve
    for raw in DEFAULT_INDEX_CODES {
        let code = raw.strip_prefix("s_").unwrap_or(raw);
        if !index_quotes.iter().any(|x| x.code == code) {
            index_quotes.push(IndexQuote {
                code: code.to_string(),
                name: code.to_string(),
                price: 5000.0,
                change: 15.0,
                change_pct: 0.3,
                volume: 100_000_000,
                turnover: 5.0e10,
            });
        }
    }

    // Generate 100 A-share stocks
    let codes_100 = generate_stock_codes(N_STOCKS);
    let codes_50 = codes_100[..50].to_vec();
    let mut quotes_100: Vec<Quote> = Vec::with_capacity(N_STOCKS);
    let mut bars_100: Vec<Vec<KLineData>> = Vec::with_capacity(N_STOCKS);
    let mut minute_100: Vec<Vec<MinuteData>> = Vec::with_capacity(N_STOCKS);
    let mut positions_15: Vec<StockPosition> = Vec::new();

    let mut rng = XorShift64::new(0xCAFE_BABE_1234_5678u64);
    for (i, code) in codes_100.iter().enumerate() {
        let name = format!("合成股{:03}", i + 1);
        let bars = generate_stock_bars(&dates, i, 0xC000 + i as u64 * 113, 10.0 + (i % 40) as f64 * 1.3);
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
            turnover_rate: Some(rng.range_f64(0.8, 5.2)),
            timestamp: now_ts,
        };
        if i < 15 {
            positions_15.push(StockPosition {
                code: code.clone(),
                market: "CN".to_string(),
                cost_price: price * if i % 3 == 0 { 1.12 } else { 0.92 },
                quantity: Some(1000.0),
                stop_loss_pct: Some(6.0),
                take_profit_pct: Some(12.0),
                stop_loss_price: None,
                entry_date: None,
                auto_stop_price: None,
                partial_tp_done: false,
                updated_at: updated_iso.clone(),
            });
        }
        let bench_map = bench_store.regimes_for(code).cloned().unwrap_or_default();
        let profile: StockStrategyProfile = evaluate_stock_profile(
            code,
            "CN",
            &name,
            &bars,
            &bench_map,
            updated_iso.clone(),
        );
        assert!(strategy_api::is_profile_fresh(&profile, &today));
        server_db
            .upsert_strategy_daily_kline(code, "CN", &bars, &today)
            .unwrap();
        server_db.upsert_strategy_profile(&profile, &today).unwrap();

        minute_100.push(generate_minute_bars(&today, 242, price, 0xD000 + i as u64));
        quotes_100.push(quote);
        bars_100.push(bars);
    }

    // Seed 16 users with N=100 stocks, plus 1 user (id=17) with N=50 stocks
    let payload_100 = build_sync_payload(&codes_100, &quotes_100, &positions_15);
    let payload_100_json = serde_json::to_string(&payload_100).unwrap();
    let payload_50 = build_sync_payload(&codes_50, &quotes_100[..50], &positions_15);
    let payload_50_json = serde_json::to_string(&payload_50).unwrap();

    let mut user_ids_100 = Vec::with_capacity(16);
    for i in 1..=16 {
        let u = server_db
            .create_user(&format!("bench_u{:02}", i), "$bench$dummy_hash")
            .unwrap();
        server_db.put_sync_snapshot(u.id, 0, &payload_100_json).unwrap();
        user_ids_100.push(u.id);
    }
    let user_50 = server_db
        .create_user("bench_u50", "$bench$dummy_hash")
        .unwrap();
    server_db.put_sync_snapshot(user_50.id, 0, &payload_50_json).unwrap();

    let db_size_mb = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0) as f64 / (1024.0 * 1024.0);
    println!(
        "Seeded ServerDb ({:.2} MB): 16 users (N=100) + 1 user (N=50), 100 A-shares + 5 benchmarks x 360 bars, today={}",
        db_size_mb, today
    );

    // -------------------------------------------------------------------------
    // 1. Server Startup: ServerStrategyEngine::new(db)
    // -------------------------------------------------------------------------
    println!("\n--- 1. Server Startup: ServerStrategyEngine::new(db) (5 runs) ---");
    let mut start_samples = Vec::with_capacity(5);
    let bl_st = reset_alloc_stats();
    for _ in 0..5 {
        let t0 = Instant::now();
        let eng = strategy_api::ServerStrategyEngine::new(Arc::clone(&server_db));
        start_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        black_box(&eng);
        drop(eng);
    }
    let al_st = snapshot_alloc_stats(bl_st);
    let st_startup = calc_stats(start_samples);
    println!(
        "ServerStrategyEngine::new (100+5) | P50={} | P95={} | P99={} | Mean={} | Allocs={:.0} | MB={:.3}",
        fmt_ms(st_startup.p50_ms),
        fmt_ms(st_startup.p95_ms),
        fmt_ms(st_startup.p99_ms),
        fmt_ms(st_startup.mean_ms),
        al_st.alloc_count as f64 / 5.0,
        al_st.alloc_bytes as f64 / 5.0 / (1024.0 * 1024.0),
    );

    // Construct AppState and pre-warm ALL caches (zero external HTTP calls)
    let app_state = state::AppState::new(
        Arc::clone(&server_db),
        "bench-jwt-secret-0123456789abcdef".to_string(),
        false,
        PaidHistConfig::default(),
    );
    let ttl_1h = Duration::from_secs(3600);
    app_state.overview_client.store_summary(MarketSummary {
        turnover: 1.28e12,
        turnover_delta: Some(9.2e10),
        estimated_turnover: Some(1.75e12),
        up: 2850,
        down: 2050,
        flat: 180,
    });
    app_state
        .market_cache
        .set("indices:all".to_string(), ttl_1h, &index_quotes);

    let mut sorted_100 = codes_100.clone();
    sorted_100.sort();
    sorted_100.dedup();
    let quotes_key_100 = format!("quotes:CN:{}", sorted_100.join(","));
    app_state
        .market_cache
        .set(quotes_key_100.clone(), ttl_1h, &quotes_100);

    let mut sorted_50 = codes_50.clone();
    sorted_50.sort();
    sorted_50.dedup();
    let quotes_50: Vec<Quote> = quotes_100[..50].to_vec();
    let quotes_key_50 = format!("quotes:CN:{}", sorted_50.join(","));
    app_state
        .market_cache
        .set(quotes_key_50, ttl_1h, &quotes_50);

    for (i, code) in codes_100.iter().enumerate() {
        let bars_130 = bars_100[i][bars_100[i].len() - 130..].to_vec();
        app_state
            .market_cache
            .set(format!("kline:CN:{}:daily::130", code), ttl_1h, &bars_130);
        app_state
            .market_cache
            .set(format!("intraday:CN:{}", code), ttl_1h, &minute_100[i]);
    }

    // Verify ZERO external HTTP & fully populated JSON response
    for (label, uid, expected_stocks) in [
        ("N=50", user_50.id, 50usize),
        ("N=100", user_ids_100[0], 100usize),
    ] {
        let (status, body) = call_feed_bytes(&app_state, uid).await;
        assert_eq!(status, axum::http::StatusCode::OK, "feed status failed for {}", label);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(!v["overview"].is_null(), "overview must be populated for {}", label);
        let items = v["items"].as_array().expect("items array");
        let stocks: Vec<&serde_json::Value> = items.iter().filter(|it| it["kind"] == "stock").collect();
        assert_eq!(stocks.len(), expected_stocks, "stock count mismatch for {}", label);
        let priced = stocks.iter().filter(|it| !it["price"].is_null()).count();
        let nearby = stocks.iter().filter(|it| !it["nearby_ma"].is_null()).count();
        let signaled = stocks.iter().filter(|it| !it["signal"].is_null()).count();
        let positioned = stocks.iter().filter(|it| !it["position"].is_null()).count();
        println!(
            "Cache sanity check [{}]: HTTP 200, body={:.1} KB, total_items={}, stocks={}, price={}, nearby_ma={}, signal={}, position={}",
            label,
            body.len() as f64 / 1024.0,
            items.len(),
            stocks.len(),
            priced,
            nearby,
            signaled,
            positioned
        );
        assert_eq!(priced, expected_stocks);
        assert_eq!(nearby, expected_stocks);
        assert_eq!(signaled, expected_stocks);
        assert_eq!(positioned, 15);
    }

    // -------------------------------------------------------------------------
    // 2. Single-User End-to-End GET /api/ticker/feed (N=50, N=100, 30 runs)
    // -------------------------------------------------------------------------
    println!("\n--- 2. Single-User End-to-End GET /api/ticker/feed (30 iterations) ---");
    for (label, uid) in [("N=50 ", user_50.id), ("N=100", user_ids_100[0])] {
        for _ in 0..3 {
            black_box(call_feed_bytes(&app_state, uid).await);
        }
        let mut samples = Vec::with_capacity(30);
        let mut total_body_bytes = 0usize;
        let bl = reset_alloc_stats();
        for _ in 0..30 {
            let t0 = Instant::now();
            let (st, body) = call_feed_bytes(&app_state, uid).await;
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
            debug_assert_eq!(st, axum::http::StatusCode::OK);
            total_body_bytes += body.len();
            black_box(body);
        }
        let al = snapshot_alloc_stats(bl);
        let st = calc_stats(samples);
        let rps = 1000.0 / st.mean_ms;
        println!(
            "ticker_feed [{}] | P50={} | P95={} | P99={} | Mean={} | {:6.1} req/s | {:8.0} allocs/req | {:6.3} MB/req | body={:.1} KB",
            label,
            fmt_ms(st.p50_ms),
            fmt_ms(st.p95_ms),
            fmt_ms(st.p99_ms),
            fmt_ms(st.mean_ms),
            rps,
            al.alloc_count as f64 / 30.0,
            al.alloc_bytes as f64 / 30.0 / (1024.0 * 1024.0),
            (total_body_bytes as f64 / 30.0) / 1024.0,
        );
    }

    // -------------------------------------------------------------------------
    // 3. Stage-by-Stage Micro-Profile of ticker_feed (N=100, 30 runs)
    // -------------------------------------------------------------------------
    println!("\n--- 3. Stage-by-Stage Micro-Profile of ticker_feed (N=100, 30 runs) ---");
    const RUNS: usize = 30;
    let uid = user_ids_100[0];

    // Precompute inputs for Stage E
    let a_share_entries: Vec<(String, String, String)> = codes_100
        .iter()
        .enumerate()
        .map(|(i, c)| (c.clone(), "CN".to_string(), quotes_100[i].name.clone()))
        .collect();
    let quote_map: HashMap<String, Quote> = quotes_100
        .iter()
        .map(|q| (sym_key(&q.market, &q.code), q.clone()))
        .collect();
    let positions_map: HashMap<String, StockPosition> = positions_15
        .iter()
        .map(|p| (sym_key(&p.market, &p.code), p.clone()))
        .collect();
    let empty_vr: HashMap<String, f64> = HashMap::new();
    let vwap_map = strategy_api::collect_intraday_snapshots(
        &app_state,
        codes_100.iter().map(|c| (c.clone(), "CN".to_string())),
        &empty_vr,
        &today,
    );
    let kline_keys_100: Vec<String> = codes_100
        .iter()
        .map(|c| format!("kline:CN:{}:daily::130", c))
        .collect();
    let intraday_keys_100: Vec<String> = codes_100
        .iter()
        .map(|c| format!("intraday:CN:{}", c))
        .collect();

    // Total
    let bl_tot = reset_alloc_stats();
    let t_tot = Instant::now();
    for _ in 0..RUNS {
        black_box(call_feed_bytes(&app_state, uid).await);
    }
    let tot_ms = t_tot.elapsed().as_secs_f64() * 1000.0;
    let al_tot = snapshot_alloc_stats(bl_tot);

    // Stage A: load_user_sync_payload
    let bl_a = reset_alloc_stats();
    let t_a = Instant::now();
    for _ in 0..RUNS {
        black_box(strategy_api::load_user_sync_payload(&app_state, uid));
    }
    let a_ms = t_a.elapsed().as_secs_f64() * 1000.0;
    let al_a = snapshot_alloc_stats(bl_a);

    // Stage B: MarketCache::get_arc<Vec<Quote>> + MarketCache::get_arc<Vec<IndexQuote>>
    let bl_b = reset_alloc_stats();
    let t_b = Instant::now();
    for _ in 0..RUNS {
        black_box(app_state.market_cache.get_arc::<Vec<Quote>>(&quotes_key_100));
        black_box(app_state.market_cache.get_arc::<Vec<IndexQuote>>("indices:all"));
    }
    let b_ms = t_b.elapsed().as_secs_f64() * 1000.0;
    let al_b = snapshot_alloc_stats(bl_b);

    // Stage C: 100 x MarketCache::get_arc<Vec<KLineData>> (130 bars)
    let bl_c = reset_alloc_stats();
    let t_c = Instant::now();
    for _ in 0..RUNS {
        for k in &kline_keys_100 {
            black_box(app_state.market_cache.get_arc::<Vec<KLineData>>(k));
        }
    }
    let c_ms = t_c.elapsed().as_secs_f64() * 1000.0;
    let al_c = snapshot_alloc_stats(bl_c);

    // Stage D: collect_cached_vwaps (total) + split D1 (cache get_arc) & D2 (pure VWAP)
    let bl_d = reset_alloc_stats();
    let t_d = Instant::now();
    for _ in 0..RUNS {
        black_box(strategy_api::collect_intraday_snapshots(
            &app_state,
            codes_100.iter().map(|c| (c.clone(), "CN".to_string())),
            &empty_vr,
            &today,
        ));
    }
    let d_ms = t_d.elapsed().as_secs_f64() * 1000.0;
    let al_d = snapshot_alloc_stats(bl_d);

    let bl_d1 = reset_alloc_stats();
    let t_d1 = Instant::now();
    for _ in 0..RUNS {
        for k in &intraday_keys_100 {
            black_box(app_state.market_cache.get_arc::<Vec<MinuteData>>(k));
        }
    }
    let d1_ms = t_d1.elapsed().as_secs_f64() * 1000.0;
    let al_d1 = snapshot_alloc_stats(bl_d1);

    let bl_d2 = reset_alloc_stats();
    let t_d2 = Instant::now();
    for _ in 0..RUNS {
        for m in &minute_100 {
            black_box(compute_intraday_vwap(m, &today));
        }
    }
    let d2_ms = t_d2.elapsed().as_secs_f64() * 1000.0;
    let al_d2 = snapshot_alloc_stats(bl_d2);

    // Stage E: evaluate_live_signals_for_user
    let empty_lsq: HashMap<String, quant_core::datasource::board_strength::LiveStrengthQuote> =
        HashMap::new();
    let phase_timing = quant_core::datasource::market_clock::current_radar_timing();
    let bl_e = reset_alloc_stats();
    let t_e = Instant::now();
    for _ in 0..RUNS {
        black_box(app_state.strategy_engine.evaluate_live_signals_for_user(
            uid,
            &a_share_entries,
            &quote_map,
            &positions_map,
            2850,
            2050,
            &empty_vr,
            &vwap_map,
            quant_core::strategy::StrategyPreference::Balanced,
            &empty_lsq,
            phase_timing,
            false,
        ));
    }
    let e_ms = t_e.elapsed().as_secs_f64() * 1000.0;
    let al_e = snapshot_alloc_stats(bl_e);

    // Stage F: Residual
    let f_ms = (tot_ms - (a_ms + b_ms + c_ms + d_ms + e_ms)).max(0.0);
    let f_allocs = al_tot
        .alloc_count
        .saturating_sub(al_a.alloc_count + al_b.alloc_count + al_c.alloc_count + al_d.alloc_count + al_e.alloc_count);
    let f_bytes = al_tot
        .alloc_bytes
        .saturating_sub(al_a.alloc_bytes + al_b.alloc_bytes + al_c.alloc_bytes + al_d.alloc_bytes + al_e.alloc_bytes);

    let print_st = |name: &str, ms_sum: f64, allocs: u64, bytes: u64| {
        println!(
            "{:<46} | {} | {:6.2}% | {:9.0} | {:6.2}% | {:7.3} MB | {:6.2}%",
            name,
            fmt_ms(ms_sum / RUNS as f64),
            ms_sum / tot_ms * 100.0,
            allocs as f64 / RUNS as f64,
            allocs as f64 / al_tot.alloc_count.max(1) as f64 * 100.0,
            (bytes as f64 / RUNS as f64) / (1024.0 * 1024.0),
            bytes as f64 / al_tot.alloc_bytes.max(1) as f64 * 100.0,
        );
    };

    println!(
        "{:<46} | {:>10} | {:>7} | {:>9} | {:>7} | {:>10} | {:>7}",
        "Stage (mean per req, N=100)", "Latency", "Time%", "Allocs", "Alloc%", "MB alloc", "Byte%"
    );
    println!("{}", "-".repeat(118));
    print_st("TOTAL ticker_feed", tot_ms, al_tot.alloc_count, al_tot.alloc_bytes);
    print_st("  A. load_user_sync_payload (SQLite+Value)", a_ms, al_a.alloc_count, al_a.alloc_bytes);
    print_st("  B. cache get Quotes + Indices", b_ms, al_b.alloc_count, al_b.alloc_bytes);
    print_st("  C. 100 x cache get KLineData(130)", c_ms, al_c.alloc_count, al_c.alloc_bytes);
    print_st("  D. collect_cached_vwaps (total)", d_ms, al_d.alloc_count, al_d.alloc_bytes);
    print_st("     - D1. 100 x cache get MinuteData(242)", d1_ms, al_d1.alloc_count, al_d1.alloc_bytes);
    print_st("     - D2. 100 x compute_intraday_vwap", d2_ms, al_d2.alloc_count, al_d2.alloc_bytes);
    print_st("  E. evaluate_live_signals_for_user(100)", e_ms, al_e.alloc_count, al_e.alloc_bytes);
    print_st("  F. Residual (nearby_ma+spawn+JSON resp)", f_ms, f_allocs, f_bytes);

    // -------------------------------------------------------------------------
    // 4. Concurrent Scaling & Lock Contention (C = 1, 4, 8, 16; 20 reqs/user)
    // -------------------------------------------------------------------------
    println!("\n--- 4. Concurrent Scaling & Lock Contention on GET /api/ticker/feed (N=100, 20 req/user) ---");
    let mut base_rps = 0.0f64;
    for &c in &[1usize, 4, 8, 16] {
        let t_wall = Instant::now();
        let mut handles = Vec::with_capacity(c);
        for task_idx in 0..c {
            let st = app_state.clone();
            let uid = user_ids_100[task_idx];
            handles.push(tokio::spawn(async move {
                let mut lats = Vec::with_capacity(20);
                for _ in 0..20 {
                    let t0 = Instant::now();
                    let (status, body) = call_feed_bytes(&st, uid).await;
                    debug_assert_eq!(status, axum::http::StatusCode::OK);
                    black_box(body);
                    lats.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
                lats
            }));
        }
        let mut all_lats = Vec::with_capacity(c * 20);
        for h in handles {
            all_lats.extend(h.await.unwrap());
        }
        let wall_s = t_wall.elapsed().as_secs_f64();
        let total_reqs = c * 20;
        let agg_rps = total_reqs as f64 / wall_s;
        if c == 1 {
            base_rps = agg_rps;
        }
        let speedup = agg_rps / base_rps;
        let st = calc_stats(all_lats);
        println!(
            "C={:2} ({:3} reqs) | P50={} | P95={} | P99={} | Mean={} | Wall={:.3}s | {:6.1} req/s | speedup={:.2}x",
            c,
            total_reqs,
            fmt_ms(st.p50_ms),
            fmt_ms(st.p95_ms),
            fmt_ms(st.p99_ms),
            fmt_ms(st.mean_ms),
            wall_s,
            agg_rps,
            speedup,
        );
    }
}
