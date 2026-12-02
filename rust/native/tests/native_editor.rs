// This harness includes the real host's tests so it can exercise native input
// without exposing test-only editor handles as public application API.
fn main() {
    if std::env::args().any(|argument| argument == "--retained-background") {
        gpuio_native::run_native_editor_document_test();
    } else {
        gpuio_native::run_native_editor_test();
    }
}
