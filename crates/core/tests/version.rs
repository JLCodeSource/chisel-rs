#[test]
fn build_version_defaults_to_go_source_build_version() {
    assert_eq!(chisel_core::BUILD_VERSION, "0.0.0-src");
}
