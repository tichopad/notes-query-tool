use std::{env, path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn main() {
    println!(
        "cargo:rustc-env=NQT_BUILD_PROFILE={}",
        env::var("PROFILE").unwrap_or_default()
    );
    if let Some(revision) = git(&["rev-parse", "HEAD"]) {
        println!("cargo:rustc-env=NQT_BUILD_REVISION={revision}");
    }
    let sources = ["../../Cargo.toml", "../../Cargo.lock", ".."];
    if let Some(status) = git(&[
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--",
        sources[0],
        sources[1],
        sources[2],
    ]) {
        println!(
            "cargo:rustc-env=NQT_BUILD_SOURCE_STATE={}",
            if status.is_empty() {
                "clean"
            } else {
                "modified"
            }
        );
    }
    for path in sources {
        println!("cargo:rerun-if-changed={path}");
    }
    // Keep the revision current across commits and linked worktrees.
    let reference = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "index", "packed-refs"]
        .into_iter()
        .chain(reference.as_deref())
    {
        if let Some(path) = git(&["rev-parse", "--git-path", name])
            && Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
