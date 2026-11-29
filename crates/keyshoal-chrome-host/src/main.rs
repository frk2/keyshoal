//! `keyshoal-chrome-host`: see the library documentation.
#![forbid(unsafe_code)]

fn main() {
    #[cfg(unix)]
    let code = keyshoal_chrome_host::unix::main();
    #[cfg(windows)]
    let code = keyshoal_chrome_host::windows::main();
    #[cfg(not(any(unix, windows)))]
    let code = 1;
    std::process::exit(code);
}
