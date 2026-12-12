use std::env;
use std::path::PathBuf;

use quant_core::datasource::hist_minute::PaidHistConfig;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: String,
    pub db_path: PathBuf,
    pub jwt_secret: Option<String>,
    pub allow_registration: bool,
    pub static_dir: PathBuf,
    pub paid_hist: PaidHistConfig,
    pub archive_enabled: bool,
}

impl ServerConfig {
    pub fn from_env() -> Self {
        let bind_addr = env::var("BIND_ADDR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());

        let db_path = env::var("DB_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/quant-server.db"));

        let jwt_secret = env::var("JWT_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let allow_registration = parse_bool_env("ALLOW_REGISTRATION", true);

        let static_dir = env::var("STATIC_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./dist-mobile"));

        let paid_hist = PaidHistConfig {
            provider: env::var("HIST_MINUTE_PROVIDER")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            api_key: env::var("HIST_MINUTE_API_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        };

        let archive_enabled = parse_bool_env("ARCHIVE_ENABLED", true);

        Self {
            bind_addr,
            db_path,
            jwt_secret,
            allow_registration,
            static_dir,
            paid_hist,
            archive_enabled,
        }
    }
}

fn parse_bool_env(key: &str, default: bool) -> bool {
    match env::var(key) {
        Ok(val) => match val.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        },
        Err(_) => default,
    }
}
