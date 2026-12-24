// Prevents additional console window on Windows in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if mortisbox_lib::modules::proxy::guard::maybe_run_sysproxy_guard_from_args() {
        return;
    }
    mortisbox_lib::run();
}
