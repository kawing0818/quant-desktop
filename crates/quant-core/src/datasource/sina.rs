use async_trait::async_trait;
use crate::domain::*;
use crate::domain::AppError;
use super::{
    headers::{self, SINA_REFERER},
    resolve_cn_symbol, split_js_assignment, DataSource, INDEX_CODES,
};

const SINA_URL: &str = "http://hq.sinajs.cn/list=";

/// 将图表周期映射为新浪 getKLineData 的 `scale` 参数：
/// 分钟 5/15/30/60 → 对应分钟数，日 K → 240，周 K → 1200，月 K → 7200。
/// 新浪不支持 1 分钟 K 线。
fn sina_scale(period: &str) -> Result<u32, AppError> {
    match period {
        "daily" => Ok(240),
        "weekly" => Ok(1200),
        "monthly" => Ok(7200),
        "1min" => Err(AppError::Unsupported(
            "备用源不支持1分钟K线，请切换到主数据源查看".into(),
        )),
        other => super::minute_span(other)
            .ok_or_else(|| AppError::Unsupported(
                "备用源不支持该周期，请切换到主数据源查看".into(),
            )),
    }
}

pub struct SinaAdapter;

impl SinaAdapter {
    pub fn new() -> Self {
        Self
    }

    fn calc_change(price: f64, prev_close: f64) -> (f64, f64) {
        if price > 0.0 && prev_close > 0.0 {
            let c = price - prev_close;
            (c, (c / prev_close) * 100.0)
        } else {
            (0.0, 0.0)
        }
    }

    /// Parse Sina quote line: var hq_str_sh600519="name,open,prev_close,price,..."
    /// Stock-format volume/turnover are already in 股/元 — do NOT multiply.
    fn parse_sina_line(line: &str) -> Option<Quote> {
        let (code_raw, data) = split_js_assignment(line, "var hq_str_")?;
        let fields: Vec<&str> = data.split(',').collect();
        if fields.len() < 10 { return None; }

        let prev_close = fields[2].parse::<f64>().unwrap_or(0.0);
        let price = fields[3].parse::<f64>().unwrap_or(0.0);
        let (change, change_pct) = Self::calc_change(price, prev_close);

        Some(Quote {
            code: code_raw.to_string(),
            market: "CN".to_string(),
            name: fields[0].to_string(),
            price,
            // 同腾讯：ETF/LOF/可转债的涨跌额保留 4 位精度
            change: (change * 10000.0).round() / 10000.0,
            change_pct: (change_pct * 100.0).round() / 100.0,
            open: fields[1].parse::<f64>().unwrap_or(0.0),
            high: fields[4].parse::<f64>().unwrap_or(0.0),
            low: fields[5].parse::<f64>().unwrap_or(0.0),
            volume: fields[8].parse::<u64>().unwrap_or(0),
            turnover: fields[9].parse::<f64>().unwrap_or(0.0),
            turnover_rate: None,
            timestamp: chrono::Utc::now().timestamp(),
        })
    }

    /// Parse index data from Sina's stock-format API (codes without `s_` prefix).
    /// Shanghai (`sh*`) index volume is 1/100 in Sina and must be multiplied by 100.
    fn parse_sina_index(line: &str) -> Option<IndexQuote> {
        let (code_raw, data) = split_js_assignment(line, "var hq_str_")?;
        let fields: Vec<&str> = data.split(',').collect();
        if fields.len() < 10 { return None; }

        let prev_close = fields[2].parse::<f64>().unwrap_or(0.0);
        let price = fields[3].parse::<f64>().unwrap_or(0.0);
        let (change, change_pct) = Self::calc_change(price, prev_close);
        let volume = fields[8].parse::<u64>().unwrap_or(0);
        let volume = if code_raw.starts_with("sh") { volume.saturating_mul(100) } else { volume };

        Some(IndexQuote {
            code: format!("s_{code_raw}"),
            name: fields[0].to_string(),
            price,
            change: (change * 100.0).round() / 100.0,
            change_pct: (change_pct * 100.0).round() / 100.0,
            volume,
            turnover: fields[9].parse::<f64>().unwrap_or(0.0),
        })
    }

    async fn fetch_raw_kline(
        &self,
        symbol: &str,
        scale: u32,
        datalen: u32,
    ) -> Result<Vec<KLineData>, AppError> {
        let url = format!(
            "http://money.finance.sina.com.cn/quotes_service/api/json_v2.php/CN_MarketData.getKLineData?symbol={symbol}&scale={scale}&ma=no&datalen={datalen}"
        );
        let body_text = headers::http_get_text(&url, SINA_REFERER, "sina", "K线", None).await?;
        if body_text.is_empty() || body_text == "null" {
            log::warn!("Sina kline empty body for code={symbol}");
            return Ok(vec![]);
        }
        let json_str = body_text.trim_end_matches(|c| c != ']').trim();
        if json_str.is_empty() || !json_str.starts_with('[') {
            return Err(AppError::network("sina", "K线响应格式异常：未找到 JSON 数组"));
        }
        let raw: Vec<serde_json::Value> = serde_json::from_str(json_str)
            .map_err(|e| AppError::parse("sina", format!("K线解析失败: {e}")))?;
        if raw.is_empty() {
            log::warn!("Sina kline empty for code={symbol} scale={scale}");
        }
        Ok(raw
            .iter()
            .filter_map(|pt| {
                Some(KLineData {
                    date: pt.get("day")?.as_str()?.to_string(),
                    open: pt.get("open")?.as_str()?.parse().ok()?,
                    high: pt.get("high")?.as_str()?.parse().ok()?,
                    low: pt.get("low")?.as_str()?.parse().ok()?,
                    close: pt.get("close")?.as_str()?.parse().ok()?,
                    volume: pt.get("volume")?.as_str()?.parse().unwrap_or(0),
                    turnover: 0.0,
                })
            })
            .collect())
    }

    /// 从新浪实时报价行解析当日在途日 K 柱（新浪 `getKLineData?scale=240` 盘中不含当日 bar）。
    fn parse_sina_daily_live_bar(line: &str) -> Option<KLineData> {
        let (code_raw, data) = split_js_assignment(line, "var hq_str_")?;
        let fields: Vec<&str> = data.split(',').collect();
        if fields.len() < 31 { return None; }

        let date = fields[30].trim();
        if date.len() != 10 || date.as_bytes()[4] != b'-' || date.as_bytes()[7] != b'-' {
            return None;
        }
        let (open, close, high, low): (f64, f64, f64, f64) = (
            fields[1].parse().ok()?,
            fields[3].parse().ok()?,
            fields[4].parse().ok()?,
            fields[5].parse().ok()?,
        );
        if !(open > 0.0 && close > 0.0 && high > 0.0 && low > 0.0) {
            return None;
        }
        let raw_volume: u64 = fields[8].parse().unwrap_or(0);
        let volume = if code_raw.starts_with("sh") && super::cn_category(code_raw) == "ZS" {
            raw_volume.saturating_mul(100)
        } else {
            raw_volume
        };
        Some(KLineData {
            date: date.to_string(),
            open,
            high,
            low,
            close,
            volume,
            turnover: fields[9].parse().unwrap_or(0.0),
        })
    }

    async fn fetch_today_live_bar(&self, symbol: &str) -> Option<KLineData> {
        let body = headers::http_get_gbk(&format!("{SINA_URL}{symbol}"), SINA_REFERER, "sina", "实时")
            .await
            .ok()?;
        body.lines().find_map(Self::parse_sina_daily_live_bar)
    }
}

#[async_trait]
impl DataSource for SinaAdapter {
    fn name(&self) -> &str { "sina" }

    fn display_name(&self) -> &str { "备用源" }

    async fn fetch_realtime(
        &self,
        codes: &[String],
        market: &str,
    ) -> Result<Vec<Quote>, AppError> {
        let joined = codes.iter().map(|c| resolve_cn_symbol(c, market)).collect::<Vec<_>>().join(",");
        let body = headers::http_get_gbk(&format!("{SINA_URL}{joined}"), SINA_REFERER, "sina", "").await?;
        Ok(body.lines().filter_map(Self::parse_sina_line).collect())
    }

    async fn fetch_indices(&self) -> Result<Vec<IndexQuote>, AppError> {
        // Strip "s_" prefix for stock-format endpoint (reliable volume/turnover for all indices).
        let stock_codes = INDEX_CODES
            .split(',')
            .map(|c| c.strip_prefix("s_").unwrap_or(c))
            .collect::<Vec<_>>()
            .join(",");
        let body = headers::http_get_gbk(&format!("{SINA_URL}{stock_codes}"), SINA_REFERER, "sina", "指数").await?;
        Ok(body.lines().filter_map(Self::parse_sina_index).collect())
    }

    async fn fetch_minute_data(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Vec<MinuteData>, AppError> {
        let symbol = resolve_cn_symbol(code, market);
        // "2026-09-23 09:35:00" → "2026-09-23 09:35"，保留日期供前端切出当日分时。
        let bars = self.fetch_raw_kline(&symbol, 5, 240).await?;
        Ok(bars
            .into_iter()
            .map(|b| MinuteData {
                time: if b.date.len() >= 16 { b.date[..16].to_string() } else { b.date },
                price: b.close,
                open: b.open,
                high: b.high,
                low: b.low,
                volume: b.volume,
                // Sina 5-min K-line API omits VWAP; fall back to bar open price.
                avg_price: b.open,
                leading_price: None,
            })
            .collect())
    }

    async fn fetch_kline(
        &self,
        code: &str,
        market: &str,
        period: &str,
        end_date: Option<&str>,
        count: Option<u32>,
    ) -> Result<Vec<KLineData>, AppError> {
        let symbol = resolve_cn_symbol(code, market);
        if end_date.is_some() || count.is_some() {
            log::debug!("Sina adapter does not support end_date/count pagination; ignoring");
        }
        let scale = sina_scale(period)?;
        let mut bars = self.fetch_raw_kline(&symbol, scale, 600).await?;
        // 新浪日 K 接口盘中不含当日在途柱，补拉一次实时报价按交易日期（fields[30]）合并当日柱
        if period == "daily" && !bars.is_empty() {
            if let Some(live_bar) = self.fetch_today_live_bar(&symbol).await {
                if let Some(last) = bars.last_mut() {
                    if live_bar.date > last.date {
                        bars.push(live_bar);
                    } else if live_bar.date == last.date {
                        *last = live_bar;
                    }
                }
            }
        }
        Ok(bars)
    }

    async fn fetch_depth(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Depth, AppError> {
        // Sina's depth API is dead — delegate to Tencent's quote endpoint.
        super::tencent::fetch_tencent_depth(code, market, "sina").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sina_line_preserves_exchange_prefix() {
        let line = "var hq_str_sz000852=\"石化机械,6.00,5.51,6.06,6.10,5.90,0,0,581842,348293126.000\"";
        let q = SinaAdapter::parse_sina_line(line).unwrap();
        assert_eq!(q.code, "sz000852");
        assert_eq!(q.name, "石化机械");
        assert_eq!(q.price, 6.06);
    }

    #[test]
    fn sina_scale_maps_supported_periods() {
        assert_eq!(sina_scale("daily").unwrap(), 240);
        assert_eq!(sina_scale("weekly").unwrap(), 1200);
        assert_eq!(sina_scale("monthly").unwrap(), 7200);
        assert_eq!(sina_scale("5min").unwrap(), 5);
        assert_eq!(sina_scale("15min").unwrap(), 15);
        assert_eq!(sina_scale("30min").unwrap(), 30);
        assert_eq!(sina_scale("60min").unwrap(), 60);
    }

    #[test]
    fn sina_scale_rejects_unsupported_periods() {
        assert!(sina_scale("1min").is_err());
    }

    #[test]
    fn parse_sina_daily_live_bar_handles_stock_sh_index_and_closed_guard() {
        let stock_line = "var hq_str_sz002164=\"宁波东力,27.180,27.050,25.720,27.680,25.700,25.720,25.750,37668335,1004430944.370,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,2026-12-14,10:08:21,00\";";
        let bar = SinaAdapter::parse_sina_daily_live_bar(stock_line).unwrap();
        assert_eq!(bar.date, "2026-12-14");
        assert_eq!(bar.open, 27.18);
        assert_eq!(bar.close, 25.72);
        assert_eq!(bar.high, 27.68);
        assert_eq!(bar.low, 25.70);
        assert_eq!(bar.volume, 37_668_335);

        // 上证指数成交量需 ×100 与日 K 历史股数对齐
        let sh_idx = "var hq_str_sh000001=\"上证指数,3630.0644,3629.0979,3636.2769,3648.4103,3630.0644,0,0,203779843,284588127162,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,2026-12-14,10:08:20,00,\";";
        let idx_bar = SinaAdapter::parse_sina_daily_live_bar(sh_idx).unwrap();
        assert_eq!(idx_bar.date, "2026-12-14");
        assert_eq!(idx_bar.volume, 20_377_984_300);

        // 停牌/盘前未开盘（open=0 或 price=0）返回 None，不拼假柱
        let halted = "var hq_str_sz002164=\"宁波东力,0.000,27.050,0.000,0.000,0.000,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,2026-12-14,09:15:00,00\";";
        assert!(SinaAdapter::parse_sina_daily_live_bar(halted).is_none());
    }
}
