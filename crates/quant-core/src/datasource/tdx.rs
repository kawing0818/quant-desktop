//! Pure-Rust lightweight Tongdaxin (TDX) TCP market protocol client.
//!
//! Used as Tier 2 (1-min intraday, ~90 trading days) and Tier 4 (5-min fallback,
//! ~488 trading days) in the historical single-day intraday chain.

use std::io::Read;
use std::time::Duration;

use flate2::read::ZlibDecoder;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::domain::{AppError, HistoricalMinuteData, MinuteData};
use super::cn_category;

/// Public TDX market servers (host:port) with automatic failover.
/// Live fast nodes first to keep connection latency ~50–150ms.
pub const TDX_SERVERS: &[&str] = &[
    "218.75.126.9:7709",
    "60.12.136.250:7709",
    "180.153.18.170:7709",
    "119.147.212.81:7709",
    "114.80.63.12:7709",
    "101.227.73.20:7709",
];

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const IO_TIMEOUT: Duration = Duration::from_secs(4);
const HEADER_LEN: usize = 16;

// Handshake packets matching pytdx SetupCmd1 (0x000d), SetupCmd2 (0x000d), SetupCmd3 (0x0fdb).
const SETUP_CMD1: &[u8] = &[
    0x0c, 0x02, 0x18, 0x93, 0x00, 0x01, 0x03, 0x00, 0x03, 0x00, 0x0d, 0x00, 0x01,
];
const SETUP_CMD2: &[u8] = &[
    0x0c, 0x02, 0x18, 0x94, 0x00, 0x01, 0x03, 0x00, 0x03, 0x00, 0x0d, 0x00, 0x02,
];
const SETUP_CMD3: &[u8] = &[
    0x0c, 0x03, 0x18, 0x99, 0x00, 0x01, 0x20, 0x00, 0x20, 0x00, 0xdb, 0x0f, 0xd5, 0xd0, 0xc9,
    0xcc, 0xd6, 0xa4, 0xa8, 0xaf, 0x00, 0x00, 0x00, 0x8f, 0xc2, 0x25, 0x40, 0x13, 0x00, 0x00,
    0xd5, 0x00, 0xc9, 0xcc, 0xbd, 0xf0, 0xd7, 0xea, 0x00, 0x00, 0x00, 0x02,
];

/// Category IDs for `GetSecurityBars` (`0x052d`).
pub const CATEGORY_5MIN: u16 = 0;
pub const CATEGORY_1MIN: u16 = 8;

/// Parsed TDX symbol descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TdxSymbol {
    /// 0 = Shenzhen (SZ), 1 = Shanghai (SH)
    pub tdx_market: u8,
    /// 6-digit ASCII code (e.g. `"600519"`, `"000001"`, `"399006"`)
    pub code6: String,
    /// Whether this symbol is an index (uses index bar layout with extra up/down counts)
    pub is_index: bool,
    /// Price divisor: 1000.0 for ETFs/LOFs, 100.0 for stocks/indices
    pub is_fund: bool,
}

/// Map `(code, market)` to a TDX market/code descriptor.
/// Returns `None` for non-CN markets, BJ stocks (not on classic TDX 0/1), or malformed codes.
pub fn parse_tdx_symbol(code: &str, market: &str) -> Option<TdxSymbol> {
    if market != "CN" {
        return None;
    }
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_prefix("s_").unwrap_or(trimmed);

    let (full, tdx_market, code6) = if let Some(c) = stripped.strip_prefix("sh") {
        (format!("sh{}", c), 1u8, c.to_string())
    } else if let Some(c) = stripped.strip_prefix("sz") {
        (format!("sz{}", c), 0u8, c.to_string())
    } else if stripped.starts_with("bj") {
        return None;
    } else if stripped.len() == 6 && stripped.bytes().all(|b| b.is_ascii_digit()) {
        if stripped.starts_with('6') || stripped.starts_with('5') || stripped.starts_with('9') {
            (format!("sh{}", stripped), 1u8, stripped.to_string())
        } else {
            (format!("sz{}", stripped), 0u8, stripped.to_string())
        }
    } else {
        return None;
    };

    if code6.len() != 6 || !code6.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let cat = cn_category(&full);
    let is_index = cat == "ZS";
    let is_fund = cat == "ETF" || cat == "LOF";

    Some(TdxSymbol {
        tdx_market,
        code6,
        is_index,
        is_fund,
    })
}

/// Parse `"YYYY-MM-DD"` or `"YYYYMMDD"` into `(year, month, day, yyyymmdd_u32, formatted_ymd)`.
pub fn parse_ymd(raw: &str) -> Option<(i32, u32, u32, u32, String)> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 8 {
        return None;
    }
    let y: i32 = digits[0..4].parse().ok()?;
    let m: u32 = digits[4..6].parse().ok()?;
    let d: u32 = digits[6..8].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let compact: u32 = digits.parse().ok()?;
    let formatted = format!("{:04}-{:02}-{:02}", y, m, d);
    Some((y, m, d, compact, formatted))
}

/// Decode TDX variable-length signed integer (equivalent to pytdx `get_price`).
pub fn decode_varint(data: &[u8], pos: &mut usize) -> Option<i64> {
    if *pos >= data.len() {
        return None;
    }
    let first = data[*pos];
    *pos += 1;

    let negative = (first & 0x40) != 0;
    let mut val = (first & 0x3f) as i64;
    let mut more = (first & 0x80) != 0;
    let mut shift = 6u32;

    while more {
        if *pos >= data.len() || shift >= 63 {
            return None;
        }
        let b = data[*pos];
        *pos += 1;
        val += ((b & 0x7f) as i64) << shift;
        shift += 7;
        more = (b & 0x80) != 0;
    }

    if negative {
        val = -val;
    }
    Some(val)
}

/// Decode TDX custom 32-bit float used for bar volume & turnover (`get_volume` in pytdx).
pub fn decode_tdx_volume(ivol: u32) -> f64 {
    if ivol == 0 {
        return 0.0;
    }
    let logpoint = (ivol >> 24) as i32;
    let hleax = ((ivol >> 16) & 0xff) as i32;
    let lheax = ((ivol >> 8) & 0xff) as i32;
    let lleax = (ivol & 0xff) as i32;

    let dw_ecx = logpoint * 2 - 0x7f;
    let dw_edx = logpoint * 2 - 0x86;
    let dw_esi = logpoint * 2 - 0x8e;
    let dw_eax = logpoint * 2 - 0x96;

    let pow2 = |exp: i32| -> f64 {
        if exp >= 0 {
            2f64.powi(exp)
        } else {
            1.0 / 2f64.powi(-exp)
        }
    };

    let dbl_xmm6 = pow2(dw_ecx);

    let dbl_xmm4 = if hleax > 0x80 {
        let dwtmpeax = dw_edx + 1;
        let tmp_dbl_xmm3 = pow2(dwtmpeax);
        let dbl_xmm0 = pow2(dw_edx) * 128.0;
        let dbl_xmm0 = dbl_xmm0 + (hleax & 0x7f) as f64 * tmp_dbl_xmm3;
        dbl_xmm0
    } else {
        let dbl_xmm0 = if dw_edx >= 0 {
            pow2(dw_edx) * hleax as f64
        } else {
            (1.0 / pow2(-dw_edx)) * hleax as f64
        };
        dbl_xmm0
    };

    let dbl_xmm3 = pow2(dw_esi) * lheax as f64;
    let dbl_xmm1 = pow2(dw_eax) * lleax as f64;

    if (hleax & 0x80) != 0 {
        dbl_xmm4 * 2.0 + dbl_xmm3 + dbl_xmm1
    } else {
        dbl_xmm6 + dbl_xmm4 + dbl_xmm3 + dbl_xmm1
    }
}

/// Decode TDX minute bar `(zipday, tminutes)` into `(year, month, day, hour, minute)`.
pub fn decode_bar_datetime(zipday: u16, tminutes: u16) -> Option<(i32, u32, u32, u32, u32)> {
    let year = ((zipday >> 11) as i32) + 2004;
    let remainder = (zipday % 2048) as u32;
    let month = remainder / 100;
    let day = remainder % 100;
    let hour = (tminutes / 60) as u32;
    let minute = (tminutes % 60) as u32;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    Some((year, month, day, hour, minute))
}

/// Unpack a TDX response body given its 16-byte header and raw body bytes.
/// Decompresses via zlib when `zip_size != unzip_size`.
pub fn unpack_response_body(header: &[u8; HEADER_LEN], raw_body: &[u8]) -> Result<Vec<u8>, AppError> {
    let zip_size = u16::from_le_bytes([header[12], header[13]]) as usize;
    let unzip_size = u16::from_le_bytes([header[14], header[15]]) as usize;
    if raw_body.len() < zip_size {
        return Err(AppError::parse(
            "tdx",
            format!("响应体截断: got {}, expected {}", raw_body.len(), zip_size),
        ));
    }
    let slice = &raw_body[..zip_size];
    if zip_size == unzip_size {
        return Ok(slice.to_vec());
    }
    let mut decoder = ZlibDecoder::new(slice);
    let mut out = Vec::with_capacity(unzip_size);
    decoder
        .read_to_end(&mut out)
        .map_err(|e| AppError::parse("tdx", format!("zlib 解压失败: {}", e)))?;
    Ok(out)
}

/// Build `GetHistoryMinuteTimeData` (`0x0fb4`) request packet.
pub fn build_history_minute_packet(tdx_market: u8, code6: &str, date_yyyymmdd: u32) -> Vec<u8> {
    // 0c 01 30 00 01 01 0d 00 0d 00 b4 0f <date:u32 LE> <market:u8> <code:6B>
    let mut pkt = Vec::with_capacity(23);
    pkt.extend_from_slice(&[
        0x0c, 0x01, 0x30, 0x00, 0x01, 0x01, 0x0d, 0x00, 0x0d, 0x00, 0xb4, 0x0f,
    ]);
    pkt.extend_from_slice(&date_yyyymmdd.to_le_bytes());
    pkt.push(tdx_market);
    pkt.extend_from_slice(&code6.as_bytes()[..6]);
    pkt
}

/// Build `GetSecurityBars` (`0x052d`) request packet.
pub fn build_security_bars_packet(
    tdx_market: u8,
    code6: &str,
    category: u16,
    start: u16,
    count: u16,
) -> Vec<u8> {
    // 0c 01 08 64 01 01 1c 00 1c 00 2d 05 <market:u16> <code:6B> <cat:u16> <1:u16> <start:u16> <count:u16> <10 zeros>
    let mut pkt = Vec::with_capacity(38);
    pkt.extend_from_slice(&[
        0x0c, 0x01, 0x08, 0x64, 0x01, 0x01, 0x1c, 0x00, 0x1c, 0x00, 0x2d, 0x05,
    ]);
    pkt.extend_from_slice(&(tdx_market as u16).to_le_bytes());
    pkt.extend_from_slice(&code6.as_bytes()[..6]);
    pkt.extend_from_slice(&category.to_le_bytes());
    pkt.extend_from_slice(&1u16.to_le_bytes());
    pkt.extend_from_slice(&start.to_le_bytes());
    pkt.extend_from_slice(&count.to_le_bytes());
    pkt.extend_from_slice(&[0u8; 10]);
    pkt
}

/// Map 0-based minute index (0..240) to `(hour, minute)` in A-share trading sessions:
/// - `0..120` -> `09:30..11:29` (or `09:31..11:30`; we map 0->09:30, 119->11:29, 120->13:00, 239->14:59, 240->15:00)
fn minute_index_to_hm(idx: usize) -> (u32, u32) {
    if idx < 120 {
        let total = 9 * 60 + 30 + idx as u32;
        (total / 60, total % 60)
    } else {
        let after = (idx - 120) as u32;
        let total = 13 * 60 + after.min(120);
        (total / 60, total % 60)
    }
}

/// Parse unpacked `GetHistoryMinuteTimeData` (`0x0fb4`) payload into `(prev_close, Vec<MinuteData>)`.
pub fn parse_history_minute_payload(
    body: &[u8],
    formatted_date: &str,
    sym: &TdxSymbol,
) -> Option<(Option<f64>, Vec<MinuteData>)> {
    if body.len() < 6 {
        return None;
    }
    let num = u16::from_le_bytes([body[0], body[1]]) as usize;
    if num == 0 || num > 300 {
        return None;
    }
    let prev_close_raw = f32::from_le_bytes([body[2], body[3], body[4], body[5]]) as f64;
    let prev_close = (prev_close_raw.is_finite() && prev_close_raw > 0.0).then_some(prev_close_raw);

    let mut pos = 6usize;
    let mut raw_records: Vec<(i64, i64)> = Vec::with_capacity(num);
    let mut last_price: i64 = 0;

    for _ in 0..num {
        let price_delta = decode_varint(body, &mut pos)?;
        let _avg_delta = decode_varint(body, &mut pos)?;
        let vol_raw = decode_varint(body, &mut pos)?;
        last_price += price_delta;
        raw_records.push((last_price, vol_raw.max(0)));
    }

    if raw_records.is_empty() {
        return None;
    }

    // Determine price divisor: default 1000.0 for ETFs/LOFs, 100.0 for stocks/indices,
    // cross-checked against `prev_close` when available to avoid 10x scaling errors.
    let mut divisor = if sym.is_fund { 1000.0 } else { 100.0 };
    if let Some(pc) = prev_close {
        let first_raw = raw_records[0].0 as f64;
        let err100 = ((first_raw / 100.0) - pc).abs();
        let err1000 = ((first_raw / 1000.0) - pc).abs();
        if err1000 < err100 {
            divisor = 1000.0;
        } else {
            divisor = 100.0;
        }
    }

    let mut bars = Vec::with_capacity(raw_records.len());
    for (idx, (raw_p, raw_v)) in raw_records.into_iter().enumerate() {
        let price = raw_p as f64 / divisor;
        if !price.is_finite() || price <= 0.0 {
            continue;
        }
        let (hh, mm) = minute_index_to_hm(idx);
        let volume = if sym.is_index {
            raw_v as u64
        } else {
            (raw_v as u64).saturating_mul(super::VOLUME_HANDS_TO_SHARES)
        };
        bars.push(MinuteData {
            time: format!("{} {:02}:{:02}", formatted_date, hh, mm),
            price,
            open: price,
            high: price,
            low: price,
            volume,
            avg_price: price,
            leading_price: None,
        });
    }

    if bars.is_empty() {
        return None;
    }

    Some((prev_close, bars))
}

#[derive(Debug, Clone)]
pub struct ParsedTdxBar {
    pub date_ymd: String, // "YYYY-MM-DD"
    pub hh: u32,
    pub mm: u32,
    pub open: f64,
    pub close: f64,
    pub high: f64,
    pub low: f64,
    pub volume: u64,
}

/// Parse unpacked `GetSecurityBars` (`0x052d`) payload for minute categories (`CATEGORY_1MIN` / `CATEGORY_5MIN`).
pub fn parse_security_bars_payload(body: &[u8], sym: &TdxSymbol) -> Vec<ParsedTdxBar> {
    if body.len() < 2 {
        return Vec::new();
    }
    let count = u16::from_le_bytes([body[0], body[1]]) as usize;
    let mut pos = 2usize;
    let mut pre_diff_base: i64 = 0;
    let mut out = Vec::with_capacity(count);
    let divisor = 1000.0; // GetSecurityBars always uses 1/1000th precision in TDX

    for _ in 0..count {
        if pos + 4 > body.len() {
            break;
        }
        let zipday = u16::from_le_bytes([body[pos], body[pos + 1]]);
        let tminutes = u16::from_le_bytes([body[pos + 2], body[pos + 3]]);
        pos += 4;

        let Some((year, month, day, hh, mm)) = decode_bar_datetime(zipday, tminutes) else {
            break;
        };

        let Some(open_diff) = decode_varint(body, &mut pos) else {
            break;
        };
        let Some(close_diff) = decode_varint(body, &mut pos) else {
            break;
        };
        let Some(high_diff) = decode_varint(body, &mut pos) else {
            break;
        };
        let Some(low_diff) = decode_varint(body, &mut pos) else {
            break;
        };

        if pos + 8 > body.len() {
            break;
        }
        let ivol = u32::from_le_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]]);
        pos += 4;
        // Skip 4-byte turnover float
        pos += 4;

        // Index bars have 4 extra bytes: up_count (u16) + down_count (u16)
        if sym.is_index {
            if pos + 4 > body.len() {
                break;
            }
            pos += 4;
        }

        let open_raw = open_diff + pre_diff_base;
        let close_raw = open_raw + close_diff;
        let high_raw = open_raw + high_diff;
        let low_raw = open_raw + low_diff;
        pre_diff_base = close_raw;

        let open = open_raw as f64 / divisor;
        let close = close_raw as f64 / divisor;
        let high = high_raw as f64 / divisor;
        let low = low_raw as f64 / divisor;
        let vol_f = decode_tdx_volume(ivol);
        let volume = if vol_f.is_finite() && vol_f >= 0.0 {
            if sym.is_index {
                vol_f.round() as u64
            } else {
                // TDX bar volume is in shares for 1m/5m bars on some servers or hands on others;
                // standard pytdx GetSecurityBars returns volume in shares (vol * 100 for hands? No,
                // pytdx vol is in shares for stocks on 0x052d, or 100-share lots depending on server).
                // Keep raw rounded value to avoid 100x overflow when already in shares.
                vol_f.round() as u64
            }
        } else {
            0
        };

        if close.is_finite() && close > 0.0 {
            out.push(ParsedTdxBar {
                date_ymd: format!("{:04}-{:02}-{:02}", year, month, day),
                hh,
                mm,
                open,
                close,
                high,
                low,
                volume,
            });
        }
    }

    out
}

/// Lightweight connected TDX TCP session.
struct TdxConn {
    stream: TcpStream,
}

impl TdxConn {
    async fn connect_any() -> Result<Self, AppError> {
        let mut last_err = String::from("no TDX servers configured");
        for &addr in TDX_SERVERS {
            match Self::connect_one(addr).await {
                Ok(conn) => return Ok(conn),
                Err(e) => {
                    last_err = format!("{}: {}", addr, e);
                    log::debug!("[tdx] server {} failed: {}", addr, e);
                }
            }
        }
        Err(AppError::network(
            "tdx",
            format!("全部通达信行情节点连接失败 (last: {})", last_err),
        ))
    }

    async fn connect_one(addr: &str) -> Result<Self, AppError> {
        let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
            .await
            .map_err(|_| AppError::network("tdx", "TCP 连接超时"))?
            .map_err(|e| AppError::network("tdx", format!("TCP 连接失败: {}", e)))?;
        let mut conn = Self { stream };
        conn.send_and_recv(SETUP_CMD1).await?;
        conn.send_and_recv(SETUP_CMD2).await?;
        conn.send_and_recv(SETUP_CMD3).await?;
        Ok(conn)
    }

    async fn send_and_recv(&mut self, pkt: &[u8]) -> Result<Vec<u8>, AppError> {
        timeout(IO_TIMEOUT, self.stream.write_all(pkt))
            .await
            .map_err(|_| AppError::network("tdx", "写入超时"))?
            .map_err(|e| AppError::network("tdx", format!("写入失败: {}", e)))?;

        let mut header = [0u8; HEADER_LEN];
        timeout(IO_TIMEOUT, self.stream.read_exact(&mut header))
            .await
            .map_err(|_| AppError::network("tdx", "读取响应头超时"))?
            .map_err(|e| AppError::network("tdx", format!("读取响应头失败: {}", e)))?;

        let zip_size = u16::from_le_bytes([header[12], header[13]]) as usize;
        let mut raw_body = vec![0u8; zip_size];
        if zip_size > 0 {
            timeout(IO_TIMEOUT, self.stream.read_exact(&mut raw_body))
                .await
                .map_err(|_| AppError::network("tdx", "读取响应体超时"))?
                .map_err(|e| AppError::network("tdx", format!("读取响应体失败: {}", e)))?;
        }
        unpack_response_body(&header, &raw_body)
    }

    async fn fetch_history_minute_time_data(
        &mut self,
        sym: &TdxSymbol,
        date_yyyymmdd: u32,
        formatted_date: &str,
    ) -> Result<Option<(Option<f64>, Vec<MinuteData>)>, AppError> {
        let pkt = build_history_minute_packet(sym.tdx_market, &sym.code6, date_yyyymmdd);
        let body = self.send_and_recv(&pkt).await?;
        Ok(parse_history_minute_payload(&body, formatted_date, sym))
    }

    async fn fetch_bars_for_date(
        &mut self,
        sym: &TdxSymbol,
        category: u16,
        target_ymd: &str,
        max_pages: usize,
    ) -> Result<Option<(Option<f64>, Vec<MinuteData>)>, AppError> {
        const PAGE_SIZE: u16 = 800;
        let mut target_bars: Vec<ParsedTdxBar> = Vec::new();
        let mut prev_day_close: Option<f64> = None;

        for page in 0..max_pages {
            let start = (page as u16).saturating_mul(PAGE_SIZE);
            let pkt = build_security_bars_packet(sym.tdx_market, &sym.code6, category, start, PAGE_SIZE);
            let body = self.send_and_recv(&pkt).await?;
            let bars = parse_security_bars_payload(&body, sym);
            if bars.is_empty() {
                break;
            }

            let earliest_date = bars.first().map(|b| b.date_ymd.as_str()).unwrap_or("");
            let latest_date = bars.last().map(|b| b.date_ymd.as_str()).unwrap_or("");

            for bar in &bars {
                if bar.date_ymd == target_ymd {
                    target_bars.push(bar.clone());
                } else if bar.date_ymd.as_str() < target_ymd {
                    prev_day_close = Some(bar.close);
                }
            }

            // Once we've reached dates strictly before target_ymd, we have everything for target_ymd
            if earliest_date < target_ymd && (!target_bars.is_empty() || latest_date < target_ymd) {
                break;
            }
            if bars.len() < PAGE_SIZE as usize {
                break;
            }
        }

        if target_bars.is_empty() {
            return Ok(None);
        }

        // Deduplicate and sort chronologically
        target_bars.sort_by(|a, b| (a.hh, a.mm).cmp(&(b.hh, b.mm)));
        target_bars.dedup_by(|a, b| a.hh == b.hh && a.mm == b.mm);

        let minute_bars: Vec<MinuteData> = target_bars
            .into_iter()
            .filter(|b| b.hh * 100 + b.mm <= 1500)
            .map(|b| MinuteData {
                time: format!("{} {:02}:{:02}", b.date_ymd, b.hh, b.mm),
                price: b.close,
                open: b.open,
                high: b.high,
                low: b.low,
                volume: b.volume,
                avg_price: b.close,
                leading_price: None,
            })
            .collect();

        if minute_bars.is_empty() {
            return Ok(None);
        }

        Ok(Some((prev_day_close, minute_bars)))
    }
}

/// Fetch 1-minute historical intraday bars via TDX (`GetHistoryMinuteTimeData` first, then `GetSecurityBars` 1-min).
pub async fn fetch_tdx_history_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let Some(sym) = parse_tdx_symbol(code, market) else {
        return Ok(None);
    };
    let Some((_, _, _, compact, formatted)) = parse_ymd(date_ymd) else {
        return Ok(None);
    };

    let mut conn = TdxConn::connect_any().await?;

    // 1. Try GetHistoryMinuteTimeData (fast single round-trip, includes prev_close)
    if let Ok(Some((prev_close, bars))) = conn
        .fetch_history_minute_time_data(&sym, compact, &formatted)
        .await
    {
        return Ok(Some(HistoricalMinuteData {
            code: code.to_string(),
            market: market.to_string(),
            date: formatted,
            prev_close,
            interval_minutes: 1,
            source: "tdx".to_string(),
            bars,
            volume_compare: None,
        }));
    }

    // 2. Fall back to GetSecurityBars (1-min, ~90 trading days)
    if let Ok(Some((prev_close, bars))) = conn
        .fetch_bars_for_date(&sym, CATEGORY_1MIN, &formatted, 30)
        .await
    {
        return Ok(Some(HistoricalMinuteData {
            code: code.to_string(),
            market: market.to_string(),
            date: formatted,
            prev_close,
            interval_minutes: 1,
            source: "tdx".to_string(),
            bars,
            volume_compare: None,
        }));
    }

    Ok(None)
}

/// Batch-fetch 1-minute historical intraday bars for multiple dates over ONE reused TDX TCP connection.
/// Used to load prior trading days for historical volume-compare (`今昨成交比` + `5日均量`) in ~100–150ms.
pub async fn fetch_tdx_history_minutes_batch(
    code: &str,
    market: &str,
    dates: &[String],
) -> Result<Vec<(String, HistoricalMinuteData)>, AppError> {
    if dates.is_empty() {
        return Ok(Vec::new());
    }
    let Some(sym) = parse_tdx_symbol(code, market) else {
        return Ok(Vec::new());
    };

    let mut conn = TdxConn::connect_any().await?;
    let mut out = Vec::with_capacity(dates.len());

    for raw_date in dates {
        let Some((_, _, _, compact, formatted)) = parse_ymd(raw_date) else {
            continue;
        };
        match conn
            .fetch_history_minute_time_data(&sym, compact, &formatted)
            .await
        {
            Ok(Some((prev_close, bars))) if !bars.is_empty() => {
                out.push((
                    formatted.clone(),
                    HistoricalMinuteData {
                        code: code.to_string(),
                        market: market.to_string(),
                        date: formatted,
                        prev_close,
                        interval_minutes: 1,
                        source: "tdx".to_string(),
                        bars,
                        volume_compare: None,
                    },
                ));
            }
            Ok(_) => {}
            Err(e) => {
                log::debug!(
                    "[tdx] batch 0x0fb4 failed for {}:{} {}: {}",
                    market,
                    code,
                    formatted,
                    e
                );
                // Connection might have closed; stop batch rather than hanging
                break;
            }
        }
    }

    Ok(out)
}

/// Fetch 5-minute historical intraday bars via TDX (`GetSecurityBars` category=0, ~488 trading days).
pub async fn fetch_tdx_5m_history_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let Some(sym) = parse_tdx_symbol(code, market) else {
        return Ok(None);
    };
    let Some((_, _, _, _, formatted)) = parse_ymd(date_ymd) else {
        return Ok(None);
    };

    let mut conn = TdxConn::connect_any().await?;
    if let Some((prev_close, bars)) = conn
        .fetch_bars_for_date(&sym, CATEGORY_5MIN, &formatted, 35)
        .await?
    {
        return Ok(Some(HistoricalMinuteData {
            code: code.to_string(),
            market: market.to_string(),
            date: formatted,
            prev_close,
            interval_minutes: 5,
            source: "tdx_5m".to_string(),
            bars,
            volume_compare: None,
        }));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn decodes_tdx_varint_positive_negative_and_multibyte() {
        // Single-byte positive: 42 = 0x2a (bit 6 = 0, bit 7 = 0)
        let mut pos = 0;
        assert_eq!(decode_varint(&[42], &mut pos), Some(42));
        assert_eq!(pos, 1);

        // Single-byte negative: -15 = 0x40 | 15 = 0x4f
        let mut pos = 0;
        assert_eq!(decode_varint(&[0x40 | 15], &mut pos), Some(-15));
        assert_eq!(pos, 1);

        // Multi-byte positive: 1000 = 0b1111101000
        // low 6 bits: 0b101000 = 40 (with continuation 0x80 -> 0xa8)
        // next 7 bits: 1000 >> 6 = 15 (0x0f, no continuation)
        let mut pos = 0;
        assert_eq!(decode_varint(&[0x80 | 40, 15], &mut pos), Some(1000));
        assert_eq!(pos, 2);

        // Multi-byte negative: -1000 (bit 6 set on first byte)
        let mut pos = 0;
        assert_eq!(decode_varint(&[0x80 | 0x40 | 40, 15], &mut pos), Some(-1000));
        assert_eq!(pos, 2);

        // Truncated multi-byte returns None
        let mut pos = 0;
        assert_eq!(decode_varint(&[0x80 | 1], &mut pos), None);
    }

    #[test]
    fn unpacks_uncompressed_and_zlib_compressed_bodies() {
        // Uncompressed: zip_size == unzip_size
        let payload = b"hello tdx";
        let mut hdr = [0u8; HEADER_LEN];
        let len = payload.len() as u16;
        hdr[12..14].copy_from_slice(&len.to_le_bytes());
        hdr[14..16].copy_from_slice(&len.to_le_bytes());
        let out = unpack_response_body(&hdr, payload).unwrap();
        assert_eq!(out, payload);

        // Compressed: zip_size != unzip_size
        let original = b"repeated repeated repeated tdx payload for zlib compression test";
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(original).unwrap();
        let compressed = encoder.finish().unwrap();
        assert_ne!(compressed.len(), original.len());

        let mut hdr2 = [0u8; HEADER_LEN];
        hdr2[12..14].copy_from_slice(&(compressed.len() as u16).to_le_bytes());
        hdr2[14..16].copy_from_slice(&(original.len() as u16).to_le_bytes());
        let decompressed = unpack_response_body(&hdr2, &compressed).unwrap();
        assert_eq!(decompressed, original);
    }

    #[test]
    fn decodes_bar_datetime_correctly() {
        // 2026-12-10 09:35:
        // year offset = 2026 - 2004 = 22 -> 22 << 11 = 45056
        // month*100 + day = 1210
        let zipday: u16 = ((2026 - 2004) << 11) + 1210;
        let tminutes: u16 = 9 * 60 + 35;
        assert_eq!(
            decode_bar_datetime(zipday, tminutes),
            Some((2026, 12, 10, 9, 35))
        );

        // 2025-01-02 15:00
        let zipday2: u16 = ((2025 - 2004) << 11) + 102;
        let tminutes2: u16 = 15 * 60;
        assert_eq!(
            decode_bar_datetime(zipday2, tminutes2),
            Some((2025, 1, 2, 15, 0))
        );
    }

    #[test]
    fn maps_sh_sz_index_and_fund_symbols() {
        let sh = parse_tdx_symbol("sh600519", "CN").unwrap();
        assert_eq!(sh.tdx_market, 1);
        assert_eq!(sh.code6, "600519");
        assert!(!sh.is_index);
        assert!(!sh.is_fund);

        let sz = parse_tdx_symbol("000001", "CN").unwrap();
        assert_eq!(sz.tdx_market, 0);
        assert_eq!(sz.code6, "000001");
        assert!(!sz.is_index);

        let idx_sh = parse_tdx_symbol("s_sh000001", "CN").unwrap();
        assert_eq!(idx_sh.tdx_market, 1);
        assert_eq!(idx_sh.code6, "000001");
        assert!(idx_sh.is_index);

        let idx_sz = parse_tdx_symbol("s_sz399006", "CN").unwrap();
        assert_eq!(idx_sz.tdx_market, 0);
        assert_eq!(idx_sz.code6, "399006");
        assert!(idx_sz.is_index);

        let etf = parse_tdx_symbol("sh510300", "CN").unwrap();
        assert_eq!(etf.tdx_market, 1);
        assert!(etf.is_fund);

        assert!(parse_tdx_symbol("bj899050", "CN").is_none());
        assert!(parse_tdx_symbol("AAPL", "US").is_none());
    }

    #[test]
    fn parses_history_minute_payload_with_prev_close_and_deltas() {
        // Construct a synthetic 2-bar GetHistoryMinuteTimeData payload:
        // num = 2, prev_close = 10.00f32
        // bar 0: price_raw = +1005 (10.05), avg = 0, vol = 50 (hands -> 5000 shares)
        // bar 1: price_raw = +5 (10.10), avg = 0, vol = 30 (hands -> 3000 shares)
        let mut body = Vec::new();
        body.extend_from_slice(&2u16.to_le_bytes());
        body.extend_from_slice(&10.0f32.to_le_bytes());
        // encode 1005: low 6 bits = 1005 & 0x3f = 45, hi = 1005 >> 6 = 15
        body.extend_from_slice(&[0x80 | 45, 15, 0, 50]);
        // bar 1: +5, 0, 30
        body.extend_from_slice(&[5, 0, 30]);

        let sym = parse_tdx_symbol("sz000001", "CN").unwrap();
        let (pc, bars) = parse_history_minute_payload(&body, "2026-12-10", &sym).unwrap();
        assert!((pc.unwrap() - 10.0).abs() < 1e-5);
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].time, "2026-12-10 09:30");
        assert!((bars[0].price - 10.05).abs() < 1e-6);
        assert_eq!(bars[0].volume, 5000);
        assert_eq!(bars[1].time, "2026-12-10 09:31");
        assert!((bars[1].price - 10.10).abs() < 1e-6);
        assert_eq!(bars[1].volume, 3000);
    }

    #[test]
    fn decodes_zero_and_nonzero_tdx_volume() {
        assert_eq!(decode_tdx_volume(0), 0.0);
        let v = decode_tdx_volume(0x4600_0000);
        assert!(v.is_finite() && v > 0.0);
    }
}
