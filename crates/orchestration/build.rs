//! Build-time git SHA injection (MAMBO-5-05): the endpoint build identity
//! must come from compilation, never runtime guessing. An explicit
//! `MAMBO_BUILD_GIT_SHA` environment value wins (container builds have no
//! `.git` directory and pass the SHA as a build argument); otherwise the
//! script resolves `HEAD` of the enclosing checkout; otherwise `unknown`.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=MAMBO_BUILD_GIT_SHA");
    let git_sha = std::env::var("MAMBO_BUILD_GIT_SHA")
        .ok()
        .map(|sha| sha.trim().to_owned())
        .filter(|sha| !sha.is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|sha| sha.trim().to_owned())
                .filter(|sha| !sha.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_owned());

    println!("cargo:rustc-env=MAMBO_BUILD_GIT_SHA={git_sha}");
}
