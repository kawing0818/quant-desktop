use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use serde::Deserialize;
use tauri::State;
use crate::cache::QuoteCache;
use crate::datasource::leading::{self, IndexLeadingClient};
use crate::datasource::volume_compare::VolumeCompareClient;
use crate::datasource::DataSourceManager;
use crate::db::Database;
use crate::domain::{
    Depth, HistoricalMinuteData, IndexQuote, KLineData, MinuteData, Quote, SymbolTurnoverDelta,
    VolumeCompareData,
};

#[tauri::command]
pub fn get_quotes(cache: State<'_, Arc<QuoteCache>>) -> Vec<Quote> {
    cache.get_all_quotes()
}

#[tauri::command]
pub fn get_indices(cache: State<'_, Arc<QuoteCache>>) -> Vec<IndexQuote> {
    cache.get_indices()
}

#[tauri::command]
pub async fn get_depth(
    code: String,
    market: String,
    manager: State<'_, Arc<DataSourceManager>>,
) -> Result<Depth, String> {
    let source = manager.active_source().ok_or_else(|| {
        crate::logging::warn_throttled("quote.depth.no-source", || {
            "Depth fetch skipped: no active data source".to_string()
        });
        "No active data source".to_string()
    })?;
    source.fetch_depth(&code, &market).await.map_err(|e| {
        // 深度面板打开时 3s 拉一次：断网时逐次记 warn 会把日志刷满，
        // 同一个代码五分钟只记一条。失败原因仍原样交给面板显示。
        crate::logging::warn_throttled(&format!("quote.depth:{}:{}", market, code), || {
            format!("Depth fetch failed ({}:{}): {}", market, code, e)
        });
        e.to_string()
    })
}

#[tauri::command]
pub async fn get_intraday(
    code: String,
    market: String,
    include_leading: Option<bool>,
    manager: State<'_, Arc<DataSourceManager>>,
    leading_client: State<'_, Arc<IndexLeadingClient>>,
) -> Result<Vec<MinuteData>, String> {
    let want_leading = include_leading.unwrap_or(true) && leading::is_cn_index(&code, &market);

    let fetch_bars = async {
        // 优先用活跃源；返回空时回退到备用源（如腾讯对北交所 bj 代码无分时数据）。
        let active_name = manager.active_name();
        if let Some(source) = manager.get_source(&active_name) {
            match source.fetch_minute_data(&code, &market).await {
                Ok(data) if !data.is_empty() => return data,
                Ok(_) => log::debug!(
                    "Intraday empty from active source {} for {}:{}",
                    active_name, market, code
                ),
                Err(e) => {
                    // 活跃源报错以前被 `if let Ok` 吞掉，图表空白时日志里什么都没有
                    crate::logging::warn_throttled(
                        &format!("quote.intraday:{}:{}", market, code),
                        || format!(
                            "Intraday fetch failed on active source {} ({}:{}): {}",
                            active_name, market, code, e
                        ),
                    );
                }
            }
        }
        for (name, source) in manager.all_sources() {
            if name == active_name {
                continue;
            }
            match source.fetch_minute_data(&code, &market).await {
                Ok(data) if !data.is_empty() => return data,
                Ok(_) => {}
                Err(e) => crate::logging::warn_throttled(
                    &format!("quote.intraday-fallback:{}:{}:{}", name, market, code),
                    || format!("分时回退数据源 {} 失败: {}", name, e),
                ),
            }
        }
        log::debug!("No intraday data for {}:{} from any source", market, code);
        vec![]
    };

    let fetch_leading = async {
        if !want_leading {
            return None;
        }
        match leading_client.fetch_leading(&code, &market).await {
            Ok(curve) => curve,
            Err(e) => {
                crate::logging::warn_throttled(
                    &format!("quote.leading:{}:{}", market, code),
                    || format!("Index leading indicator fetch failed ({}:{}): {}", market, code, e),
                );
                None
            }
        }
    };

    let (mut data, leading_curve) = tokio::join!(fetch_bars, fetch_leading);
    if let Some(curve) = leading_curve {
        leading::attach_leading_prices(&mut data, &curve);
    }
    Ok(data)
}

#[tauri::command]
pub async fn get_kline(
    code: String,
    market: String,
    period: String,
    end_date: Option<String>,
    count: Option<u32>,
    manager: State<'_, Arc<DataSourceManager>>,
) -> Result<Vec<KLineData>, String> {
    // 优先用活跃源；仅返回单根 K 线时视为数据缺失（如腾讯对北交所仅返回当日），回退备用源。
    let active_name = manager.active_name();
    let mut active_result: Vec<KLineData> = Vec::new();
    if let Some(source) = manager.get_source(&active_name) {
        match source
            .fetch_kline(&code, &market, &period, end_date.as_deref(), count)
            .await
        {
            Ok(data) => {
                active_result = data;
                if active_result.len() >= 2 {
                    return Ok(active_result);
                }
                log::debug!(
                    "Kline {} from active source {} for {}:{} has {} bar(s), trying fallback",
                    period, active_name, market, code, active_result.len()
                );
            }
            Err(e) => {
                crate::logging::warn_throttled(
                    &format!("quote.kline:{}:{}:{}", market, code, period),
                    || format!(
                        "Kline {} fetch failed on active source {} ({}:{}): {}",
                        period, active_name, market, code, e
                    ),
                );
            }
        }
    }
    for (name, source) in manager.all_sources() {
        if name == active_name {
            continue;
        }
        match source
            .fetch_kline(&code, &market, &period, end_date.as_deref(), count)
            .await
        {
            Ok(data) if !data.is_empty() => return Ok(data),
            Ok(_) => {}
            Err(e) => crate::logging::warn_throttled(
                &format!("quote.kline-fallback:{}:{}:{}:{}", name, market, code, period),
                || format!("K线回退数据源 {} 失败: {}", name, e),
            ),
        }
    }
    // 回退失败时返回活跃源的结果（可能为空或单根）。
    Ok(active_result)
}

#[derive(Debug, Deserialize)]
pub struct SymbolReq {
    pub code: String,
    pub market: String,
}

/// 获取单只股票/指数的「今昨成交比」完整分时对比曲线及最新较昨同期指标。
#[tauri::command]
pub async fn get_volume_compare(
    code: String,
    market: String,
    client: State<'_, Arc<VolumeCompareClient>>,
) -> Result<Option<VolumeCompareData>, String> {
    client
        .fetch_volume_compare(&code, &market)
        .await
        .map_err(|e| {
            crate::logging::warn_throttled(
                &format!("quote.volume_compare:{}:{}", market, code),
                || format!("Volume compare fetch failed ({}:{}): {}", market, code, e),
            );
            e.to_string()
        })
}

/// 批量获取行情条可见标的的较昨日同期放量/缩量资金与量比。
#[tauri::command]
pub async fn get_ticker_turnover_deltas(
    symbols: Vec<SymbolReq>,
    client: State<'_, Arc<VolumeCompareClient>>,
) -> Result<HashMap<String, SymbolTurnoverDelta>, String> {
    let pairs: Vec<(String, String)> = symbols
        .into_iter()
        .map(|s| (s.code, s.market))
        .collect();
    Ok(client.inner().fetch_ticker_deltas(pairs).await)
}

/// 获取指定历史交易日的单日分时数据。
/// 若已配置云端同步服务器与访问令牌，优先向云端 `/api/market/hist-minute` 查询（命中归档库）；
/// 未配置或云端不可用时自动回退到本地多级链路（腾讯 5 日 → 通达信 1 分钟 → 通达信 5 分钟）。
#[tauri::command]
pub async fn get_historical_intraday(
    code: String,
    market: String,
    date: String,
    prev_close_hint: Option<f64>,
    prior_dates: Option<Vec<String>>,
    db: State<'_, Arc<Database>>,
) -> Result<Option<HistoricalMinuteData>, String> {
    let prior = prior_dates.unwrap_or_default();
    let server_url = db
        .get_setting(crate::db::keys::SYNC_SERVER_URL)
        .ok()
        .flatten()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let access_token = db
        .get_setting(crate::db::keys::SYNC_ACCESS_TOKEN)
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let (Some(base), Some(token)) = (server_url, access_token) {
        let mut params = vec![
            ("code", code.clone()),
            ("market", market.clone()),
            ("date", date.clone()),
        ];
        if let Some(pc) = prev_close_hint.filter(|v| v.is_finite() && *v > 0.0) {
            params.push(("prev_close", format!("{}", pc)));
        }
        if !prior.is_empty() {
            params.push(("prior_dates", prior.join(",")));
        }
        let url = format!("{}/api/market/hist-minute", base);
        let req = crate::datasource::shared_client()
            .get(&url)
            .query(&params)
            .bearer_auth(&token)
            .timeout(Duration::from_secs(6));
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(Some(data)) = resp.json::<Option<HistoricalMinuteData>>().await {
                    if !data.bars.is_empty() {
                        return Ok(Some(data));
                    }
                }
            }
            Ok(resp) => {
                log::debug!(
                    "[hist-minute] cloud server returned HTTP {} for {}:{} {}, falling back locally",
                    resp.status(),
                    market,
                    code,
                    date
                );
            }
            Err(e) => {
                log::debug!(
                    "[hist-minute] cloud server request failed for {}:{} {}: {}, falling back locally",
                    market,
                    code,
                    date,
                    e
                );
            }
        }
    }

    quant_core::datasource::hist_minute::fetch_historical_minute_with_compare(
        &code,
        &market,
        &date,
        prev_close_hint,
        &prior,
        None,
    )
    .await
    .map_err(|e| e.to_string())
}
