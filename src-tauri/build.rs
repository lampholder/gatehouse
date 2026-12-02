fn main() {
    // Only these commands exist, and the capability file allowlists them.
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["get_status"])),
    )
    .expect("failed to run tauri-build");
}
