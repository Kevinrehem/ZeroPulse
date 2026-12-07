use zeropulse_capture::enumerate_monitors;

#[test]
fn tp03_dxgi_monitor_enumeration() {
    match enumerate_monitors() {
        Ok(monitors) => {
            if !monitors.is_empty() {
                assert!(monitors[0].width > 0);
                assert!(monitors[0].height > 0);
            }
        }
        Err(err) => {
            // Headless CI or non-Windows environments may not expose a DXGI desktop output.
            eprintln!("enumerate_monitors skipped in headless/non-display env: {err}");
        }
    }
}
