//! Read-only smoke test: scans the current host's game launchers (Steam, Heroic, Faugus, etc.)
//! and prints detected installations without writing or modifying any files.

use kymod_core::core::models::{Catalog, ScannerConfig};
use kymod_core::scanner::{scan_library, ScanContext};

fn main() {
    let ctx = ScanContext::from_current_host();
    let cfg = ScannerConfig::default();
    let empty_catalog = Catalog {
        schema_version: 1,
        catalog_version: "0.0.0-smoke".to_string(),
        updated_at: String::new(),
        min_app_version: "0.1.0".to_string(),
        request_endpoint: None,
        games: Vec::new(),
    };

    let output = scan_library(&ctx, &cfg, &[], &empty_catalog);
    println!("DETECTED_COUNT={}", output.games.len());
    println!("WARNING_COUNT={}", output.warnings.len());
    for g in &output.games {
        println!(
            "  [{:?}] {} | app_id={:?} | build={:?} | prefix={} | root={}",
            g.store,
            g.title,
            g.store_app_id,
            g.store_build_id,
            g.proton_prefix.is_some(),
            g.install_root
        );
    }
    for w in &output.warnings {
        println!("  [WARN:{}] {}", w.scanner, w.message);
    }
}
