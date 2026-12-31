fn main() {
    // Gives the .exe the logo in Explorer and on the taskbar.
    #[cfg(windows)]
    winresource::WindowsResource::new().set_icon("assets/icon.ico").compile().expect("could not embed the icon");
}
