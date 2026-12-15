use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quant_core::datasource::hist_minute::PaidHistConfig;
use quant_core::datasource::leading::IndexLeadingClient;
use quant_core::datasource::market::MarketOverviewClient;
use quant_core::datasource::sina::SinaAdapter;
use quant_core::datasource::tencent::TencentAdapter;
use quant_core::datasource::volume_compare::VolumeCompareClient;
use quant_core::datasource::DataSourceManager;

use crate::db::ServerDb;
use crate::strategy_api::ServerStrategyEngine;

/// Simple in-memory TTL cache for market proxy endpoints.
pub struct MarketCache {
    entries: Mutex<HashMap<String, (Instant, Duration, serde_json::Value)>>,
}

impl MarketCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (ts, ttl, val) = guard.get(key)?;
        if ts.elapsed() >= *ttl {
            return None;
        }
        serde_json::from_value(val.clone()).ok()
    }

    pub fn set<T: serde::Serialize>(&self, key: String, ttl: Duration, val: &T) {
        let Ok(json) = serde_json::to_value(val) else {
            return;
        };
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= 1024 && !guard.contains_key(&key) {
            guard.retain(|_, (ts, ttl, _)| ts.elapsed() < *ttl);
            if guard.len() >= 1024 {
                if let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, (ts, _, _))| *ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest);
                }
            }
        }
        guard.insert(key, (Instant::now(), ttl, json));
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<ServerDb>,
    pub jwt_secret: Arc<String>,
    pub allow_registration: bool,
    pub paid_hist: PaidHistConfig,
    pub ds_manager: Arc<DataSourceManager>,
    pub overview_client: Arc<MarketOverviewClient>,
    pub volume_compare_client: Arc<VolumeCompareClient>,
    pub leading_client: Arc<IndexLeadingClient>,
    pub market_cache: Arc<MarketCache>,
    pub strategy_engine: Arc<ServerStrategyEngine>,
}

impl AppState {
    pub fn new(
        db: Arc<ServerDb>,
        jwt_secret: String,
        allow_registration: bool,
        paid_hist: PaidHistConfig,
    ) -> Self {
        let mut ds_manager = DataSourceManager::new();
        ds_manager.register(Box::new(TencentAdapter::new()));
        ds_manager.register(Box::new(SinaAdapter::new()));
        let strategy_engine = Arc::new(ServerStrategyEngine::new(Arc::clone(&db)));

        Self {
            db,
            jwt_secret: Arc::new(jwt_secret),
            allow_registration,
            paid_hist,
            ds_manager: Arc::new(ds_manager),
            overview_client: Arc::new(MarketOverviewClient::new()),
            volume_compare_client: Arc::new(VolumeCompareClient::new()),
            leading_client: Arc::new(IndexLeadingClient::new()),
            market_cache: Arc::new(MarketCache::new()),
            strategy_engine,
        }
    }
}
