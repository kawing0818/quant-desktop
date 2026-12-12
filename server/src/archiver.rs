use std::collections::BTreeSet;
use std::time::Duration;

use chrono::{Datelike, FixedOffset, NaiveTime, Utc, Weekday};
use quant_core::datasource::volume_compare::fetch_tencent_day_minute;
use quant_core::datasource::INDEX_POOL_NAMES;

use crate::state::AppState;

/// Spawn background daily post-close archiver task.
/// Wakes at 15:10 UTC+8 on weekdays (Mon–Fri) and archives today's 1-min intraday bars
/// for all distinct symbols across all users' `user_sync_state` + `INDEX_POOL_NAMES`.
pub fn spawn_daily_archiver(state: AppState) {
    tokio::spawn(async move {
        let cst = FixedOffset::east_opt(8 * 3600).expect("UTC+8 valid");
        let target_time = NaiveTime::from_hms_opt(15, 10, 0).expect("valid 15:10");

        loop {
            let now = Utc::now().with_timezone(&cst);
            let wait = duration_until_next_run(now, target_time);
            tracing::info!(
                "[archiver] next post-close archive scheduled in {}s",
                wait.as_secs()
            );
            tokio::time::sleep(wait).await;

            let run_now = Utc::now().with_timezone(&cst);
            if matches!(run_now.weekday(), Weekday::Sat | Weekday::Sun) {
                continue;
            }
            let today_ymd = run_now.format("%Y-%m-%d").to_string();
            run_archive_pass(&state, &today_ymd).await;

            // Avoid double-triggering within the same minute
            tokio::time::sleep(Duration::from_secs(65)).await;
        }
    });
}

fn duration_until_next_run(
    now: chrono::DateTime<FixedOffset>,
    target_time: NaiveTime,
) -> Duration {
    let mut candidate_date = now.date_naive();
    if now.time() >= target_time {
        candidate_date = candidate_date.succ_opt().unwrap_or(candidate_date);
    }
    while matches!(candidate_date.weekday(), Weekday::Sat | Weekday::Sun) {
        candidate_date = candidate_date.succ_opt().unwrap_or(candidate_date);
    }
    let candidate_naive = candidate_date.and_time(target_time);
    let candidate_dt = candidate_naive
        .and_local_timezone(*now.offset())
        .single()
        .unwrap_or(now);
    let secs = (candidate_dt.timestamp() - now.timestamp()).max(60) as u64;
    Duration::from_secs(secs)
}

async fn run_archive_pass(state: &AppState, today_ymd: &str) {
    let mut symbols: BTreeSet<(String, String)> = BTreeSet::new();

    // Always include all 16 pool indices
    for &(raw_code, _) in INDEX_POOL_NAMES {
        let code = raw_code.strip_prefix("s_").unwrap_or(raw_code).to_string();
        symbols.insert(("CN".to_string(), code));
    }

    // Collect distinct watchlist symbols across all users' sync payloads
    if let Ok(payloads) = state.db.list_all_sync_payloads() {
        for raw in payloads {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(arr) = val
                    .pointer("/watchlist/items")
                    .or_else(|| val.get("items"))
                    .and_then(|v| v.as_array())
                {
                    for item in arr {
                        let Some(code) = item.get("code").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let market = item
                            .get("market")
                            .and_then(|v| v.as_str())
                            .unwrap_or("CN");
                        if !code.trim().is_empty() && market == "CN" {
                            symbols.insert((market.to_string(), code.trim().to_string()));
                        }
                    }
                }
            }
        }
    }

    tracing::info!(
        "[archiver] starting post-close archive for {} ({} symbols)",
        today_ymd,
        symbols.len()
    );

    let mut archived = 0usize;
    let mut skipped = 0usize;

    for (market, code) in symbols {
        let archive_symbol = format!("{}:{}", market.to_uppercase(), code);
        if state
            .db
            .get_archived_hist_minute(&archive_symbol, &code, &market, today_ymd)
            .ok()
            .flatten()
            .is_some()
        {
            skipped += 1;
            continue;
        }

        match fetch_tencent_day_minute(&code, &market, today_ymd).await {
            Ok(Some(data)) if !data.bars.is_empty() => {
                if let Err(e) = state.db.store_archived_hist_minute(&archive_symbol, &data) {
                    tracing::warn!(
                        "[archiver] failed to store {} {}: {}",
                        archive_symbol,
                        today_ymd,
                        e
                    );
                } else {
                    archived += 1;
                }
            }
            Ok(_) => {}
            Err(e) => {
                tracing::debug!(
                    "[archiver] fetch failed for {} {}: {}",
                    archive_symbol,
                    today_ymd,
                    e
                );
            }
        }

        // Gentle rate limit (~4 req/s) so we never trip upstream throttles
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    tracing::info!(
        "[archiver] finished {} — archived={}, skipped={}",
        today_ymd,
        archived,
        skipped
    );
}
