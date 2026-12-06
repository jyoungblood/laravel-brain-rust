//! Git fixtures must not inherit a developer's signing, hooks, or repository settings.
use std::process::Command;

pub fn command() -> Command {
    let mut command = Command::new("git");
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_COUNT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_DEFAULT_HASH")
        .args([
            "-c",
            "core.hooksPath=",
            "-c",
            "init.templateDir=",
            "-c",
            "commit.gpgsign=false",
        ]);
    command
}
