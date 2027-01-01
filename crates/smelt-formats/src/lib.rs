//! Engine adapters and warm pools for external document converters.

pub mod error;
pub mod pool;
pub mod pools;
pub mod soffice;

pub use error::{PoolError, PoolResult};
pub use pool::{EnginePool, PoolHealth};
pub use pools::{
    CalibrePool, GroffPool, PandocPool, TesseractPool, check_calibre_preconditions,
    check_groff_preconditions, check_pandoc_preconditions, check_tesseract_preconditions,
};
pub use soffice::{SofficePool, check_soffice_preconditions};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_names_are_stable() {
        assert_eq!(SofficePool::new().name(), "soffice");
        assert_eq!(PandocPool::new().name(), "pandoc");
        assert_eq!(CalibrePool::new().name(), "calibre");
        assert_eq!(GroffPool::new().name(), "groff");
        assert_eq!(TesseractPool.name(), "tesseract");
    }

    #[test]
    fn health_checks_never_panic() {
        let _ = SofficePool::new().health();
        let _ = PandocPool::new().health();
        let _ = CalibrePool::new().health();
        let _ = GroffPool::new().health();
        let _ = TesseractPool.health();
        let _ = check_soffice_preconditions();
        let _ = check_pandoc_preconditions();
        let _ = check_calibre_preconditions();
        let _ = check_groff_preconditions();
        let _ = check_tesseract_preconditions();
    }

    #[test]
    fn soffice_pool_lifecycle() {
        let pool = SofficePool::with_workers(2);
        assert_eq!(pool.queue_depth(), 0);
        pool.start(2).expect("start succeeds");
        pool.enqueue_request();
        assert_eq!(pool.queue_depth(), 1);
        pool.recycle_unhealthy();
        pool.shutdown_idle();
        pool.stop();
        let _ = pool.health_check();
    }
}
