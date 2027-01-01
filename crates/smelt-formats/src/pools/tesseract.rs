//! Tesseract engine pool (M3).

use crate::error::PoolResult;
use crate::pool::{EnginePool, PoolHealth};

pub struct TesseractPool;

impl EnginePool for TesseractPool {
    fn name(&self) -> &'static str {
        "tesseract"
    }

    fn health(&self) -> PoolResult<PoolHealth> {
        if check_tesseract_preconditions() {
            Ok(PoolHealth {
                ok: true,
                workers: 0,
                message: Some("binary found".to_string()),
            })
        } else {
            Ok(PoolHealth {
                ok: false,
                workers: 0,
                message: Some("binary not found on PATH".to_string()),
            })
        }
    }

    fn shutdown(&self) {}
}

pub fn check_tesseract_preconditions() -> bool {
    which::which("tesseract").is_ok()
}
