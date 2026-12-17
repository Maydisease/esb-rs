use std::sync::atomic::Ordering;

#[test]
fn use_timer_flag_defaults_false_and_toggles() {
    assert!(!esbuild_api_helpers::use_timer());
    assert!(!esbuild_api_helpers::USE_TIMER.load(Ordering::SeqCst));

    esbuild_api_helpers::set_use_timer(true);
    assert!(esbuild_api_helpers::use_timer());
    assert!(esbuild_api_helpers::USE_TIMER.load(Ordering::SeqCst));

    esbuild_api_helpers::set_use_timer(false);
    assert!(!esbuild_api_helpers::use_timer());
    assert!(!esbuild_api_helpers::USE_TIMER.load(Ordering::SeqCst));
}
