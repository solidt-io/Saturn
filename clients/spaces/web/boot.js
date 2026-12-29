// The application and UI, including authentication, run in Rust.
const status = document.getElementById("startup");
try {
    const { default: init } = await import("./spaces.js");
    await init();
    status.remove();
} catch {
    status.textContent = "Could not load Spaces. Check your connection and WebAssembly support, then reload.";
}
