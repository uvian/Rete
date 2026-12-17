//! Headless Limes CLI node used for local/LAN multi-node and dual-homed relay integration tests.

fn main() -> anyhow::Result<()> {
    println!(
        "limes cli-node skeleton ready (proto v{})",
        lm_core::protocol_version()
    );
    Ok(())
}
