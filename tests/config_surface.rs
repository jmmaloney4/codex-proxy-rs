//! The operator's configuration surface, read through the command-line parser
//! the binary uses: defaults, the name of every variable and every flag,
//! precedence between them, and the values the parser refuses.
//!
//! This file holds exactly ONE test, on purpose. The parser reads the process
//! environment, so the test sets and clears variables. The suite runs two test
//! threads per binary; a second test here could be reading the environment
//! while this one changes it. A test that needs the environment belongs in its
//! own file.

use std::ffi::OsString;

use clap::Parser;
use codex_proxy_rs::config::{Config, CredsStore, ProxyMode};
use codex_proxy_rs::upstream::DEFAULT_CODEX_CLI_VERSION;

/// Every environment variable the binary reads for its own settings. The
/// `OTEL_*` and `RUST_LOG` variables are not here: the tracing crates read
/// them, not the parser.
const VARIABLES: [&str; 14] = [
    "PORT",
    "ADMIN_API_KEY",
    "ENV",
    "CODEX_PROXY_MODE",
    "CODEX_PROXY_ACCOUNTS",
    "CODEX_PROXY_REDIS_URL",
    "CODEX_PROXY_AFFINITY_TTL_SECS",
    "CODEX_PROXY_CREDS_STORE",
    "CODEX_PROXY_CREDS_PATH",
    "CODEX_PROXY_KEEPALIVE_SECS",
    "CODEX_PROXY_CODEX_CLI_VERSION",
    "ANTHROPIC_API_KEY",
    "CLAUDE_USER_ID",
    "CODEX_PROXY_ACCOUNT",
];

const ENVIRONMENT: [(&str, &str); 14] = [
    ("PORT", "7001"),
    ("ADMIN_API_KEY", "key-from-env"),
    ("ENV", "env-from-env"),
    ("CODEX_PROXY_MODE", "router"),
    ("CODEX_PROXY_ACCOUNTS", "acct=http://env-accounts:1"),
    ("CODEX_PROXY_REDIS_URL", "redis://env-redis:1"),
    ("CODEX_PROXY_AFFINITY_TTL_SECS", "61"),
    ("CODEX_PROXY_CREDS_STORE", "fs"),
    ("CODEX_PROXY_CREDS_PATH", "/env/auth.json"),
    ("CODEX_PROXY_KEEPALIVE_SECS", "7"),
    ("CODEX_PROXY_CODEX_CLI_VERSION", "9.9.9"),
    ("ANTHROPIC_API_KEY", "token-from-env"),
    ("CLAUDE_USER_ID", "account-from-env"),
    ("CODEX_PROXY_ACCOUNT", "alias-from-env"),
];

const FLAGS: [&str; 28] = [
    "--port",
    "7002",
    "--admin-api-key",
    "key-from-flag",
    "--env",
    "env-from-flag",
    "--mode",
    "router",
    "--codex-accounts",
    "acct=http://flag-accounts:1",
    "--redis-url",
    "redis://flag-redis:1",
    "--affinity-ttl-secs",
    "62",
    "--creds-store",
    "fs",
    "--creds-path",
    "/flag/auth.json",
    "--keepalive-secs",
    "8",
    "--codex-cli-version",
    "9.9.8",
    "--anthropic-api-key",
    "token-from-flag",
    "--claude-user-id",
    "account-from-flag",
    "--account",
    "alias-from-flag",
];

/// Puts the fourteen variables aside and removes them; restores them on drop.
struct CleanEnv {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl CleanEnv {
    fn enter() -> Self {
        let saved = VARIABLES
            .iter()
            .map(|name| (*name, std::env::var_os(name)))
            .collect();
        clear_all();
        Self { saved }
    }
}

impl Drop for CleanEnv {
    fn drop(&mut self) {
        for (name, value) in &self.saved {
            // Safety: no other thread of this one-test binary reads the
            // environment while it is restored.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

// Safety for the two helpers below: this is the only test in this binary, so
// no other thread of the process reads the environment while it is changed.

fn clear_all() {
    for name in VARIABLES {
        unsafe { std::env::remove_var(name) }
    }
}

fn set(name: &str, value: &str) {
    unsafe { std::env::set_var(name, value) }
}

fn parse(args: &[&str]) -> Result<Config, clap::Error> {
    Config::try_parse_from(std::iter::once("codex-proxy").chain(args.iter().copied()))
}

/// A setting the parser refuses: exit status 2, and text that says what was
/// wrong. Returns the text the operator would read.
fn refusal(args: &[&str], setting: &str) -> String {
    let err = parse(args).expect_err(&format!("{setting} must be refused"));
    assert_eq!(err.exit_code(), 2, "{setting}: exit status");
    err.to_string()
}

#[test]
fn configuration_surface() {
    let _guard = CleanEnv::enter();

    // 1. Nothing set: the defaults.
    clear_all();
    let config = parse(&[]).expect("no flag and no variable");
    assert_eq!(config.port, 9879, "default port");
    assert_eq!(config.mode, ProxyMode::Backend, "default mode");
    assert_eq!(
        config.creds_store,
        CredsStore::Env,
        "default credential store"
    );
    assert_eq!(config.keepalive_secs, 15, "default keepalive interval");
    assert_eq!(config.affinity_ttl_secs, 86_400, "default affinity TTL");
    assert_eq!(config.env, "development", "default ENV");
    assert_eq!(config.codex_cli_version, DEFAULT_CODEX_CLI_VERSION);
    assert_eq!(config.codex_accounts, "");
    assert_eq!(config.admin_api_key, None);
    assert_eq!(config.redis_url, None);
    assert_eq!(config.creds_path, None);
    assert_eq!(config.anthropic_api_key, "");
    assert_eq!(config.claude_user_id, "");
    assert_eq!(config.account, "");

    // 2. Every variable is read, by this name.
    for (name, value) in ENVIRONMENT {
        set(name, value);
    }
    let config = parse(&[]).expect("environment only");
    assert_eq!(config.port, 7001, "PORT");
    assert_eq!(
        config.admin_api_key.as_deref(),
        Some("key-from-env"),
        "ADMIN_API_KEY"
    );
    assert_eq!(config.env, "env-from-env", "ENV");
    assert_eq!(config.mode, ProxyMode::Router, "CODEX_PROXY_MODE");
    assert_eq!(
        config.codex_accounts, "acct=http://env-accounts:1",
        "CODEX_PROXY_ACCOUNTS"
    );
    assert_eq!(
        config.redis_url.as_deref(),
        Some("redis://env-redis:1"),
        "CODEX_PROXY_REDIS_URL"
    );
    assert_eq!(
        config.affinity_ttl_secs, 61,
        "CODEX_PROXY_AFFINITY_TTL_SECS"
    );
    assert_eq!(
        config.creds_store,
        CredsStore::Fs,
        "CODEX_PROXY_CREDS_STORE"
    );
    assert_eq!(
        config.creds_path.as_deref(),
        Some(std::path::Path::new("/env/auth.json")),
        "CODEX_PROXY_CREDS_PATH"
    );
    assert_eq!(config.keepalive_secs, 7, "CODEX_PROXY_KEEPALIVE_SECS");
    assert_eq!(
        config.codex_cli_version, "9.9.9",
        "CODEX_PROXY_CODEX_CLI_VERSION"
    );
    assert_eq!(
        config.anthropic_api_key, "token-from-env",
        "ANTHROPIC_API_KEY"
    );
    assert_eq!(config.claude_user_id, "account-from-env", "CLAUDE_USER_ID");
    assert_eq!(config.account, "alias-from-env", "CODEX_PROXY_ACCOUNT");

    // 3. Every flag is read, by this name.
    clear_all();
    let config = parse(&FLAGS).expect("flags only");
    assert_eq!(config.port, 7002, "--port");
    assert_eq!(
        config.admin_api_key.as_deref(),
        Some("key-from-flag"),
        "--admin-api-key"
    );
    assert_eq!(config.env, "env-from-flag", "--env");
    assert_eq!(config.mode, ProxyMode::Router, "--mode");
    assert_eq!(
        config.codex_accounts, "acct=http://flag-accounts:1",
        "--codex-accounts"
    );
    assert_eq!(
        config.redis_url.as_deref(),
        Some("redis://flag-redis:1"),
        "--redis-url"
    );
    assert_eq!(config.affinity_ttl_secs, 62, "--affinity-ttl-secs");
    assert_eq!(config.creds_store, CredsStore::Fs, "--creds-store");
    assert_eq!(
        config.creds_path.as_deref(),
        Some(std::path::Path::new("/flag/auth.json")),
        "--creds-path"
    );
    assert_eq!(config.keepalive_secs, 8, "--keepalive");
    assert_eq!(config.codex_cli_version, "9.9.8", "--codex-cli-version");
    assert_eq!(
        config.anthropic_api_key, "token-from-flag",
        "--anthropic-api-key"
    );
    assert_eq!(
        config.claude_user_id, "account-from-flag",
        "--claude-user-id"
    );
    assert_eq!(config.account, "alias-from-flag", "--account");

    // 4. A flag wins over its variable; the other variables still apply.
    for (name, value) in ENVIRONMENT {
        set(name, value);
    }
    let config = parse(&["--port", "7002"]).expect("one flag over the environment");
    assert_eq!(config.port, 7002, "the flag beats PORT");
    assert_eq!(
        config.keepalive_secs, 7,
        "CODEX_PROXY_KEEPALIVE_SECS still applies"
    );
    assert_eq!(
        config.creds_store,
        CredsStore::Fs,
        "CODEX_PROXY_CREDS_STORE still applies"
    );

    // 5. The mode and the store are named exactly, in lower case; the CLI
    //    version is trimmed.
    clear_all();
    set("CODEX_PROXY_MODE", "Router");
    assert!(refusal(&[], "mode with a capital letter").contains("backend, router"));
    set("CODEX_PROXY_MODE", "router");
    set("CODEX_PROXY_CREDS_STORE", "FS");
    assert!(refusal(&[], "store with capital letters").contains("env, fs"));
    set("CODEX_PROXY_CREDS_STORE", "fs");
    set("CODEX_PROXY_CODEX_CLI_VERSION", " 9.9.9 ");
    let config = parse(&[]).expect("lower-case choices");
    assert_eq!(config.mode, ProxyMode::Router);
    assert_eq!(config.creds_store, CredsStore::Fs);
    assert_eq!(config.codex_cli_version, "9.9.9", "trimmed");

    // 6. Refusals. Each is exit status 2 with a message.
    clear_all();
    assert!(refusal(&["--keepalive-secs", "0"], "keepalive 0").contains("0"));
    set("CODEX_PROXY_KEEPALIVE_SECS", "0");
    assert!(refusal(&[], "keepalive 0 from the environment").contains("0"));
    set("CODEX_PROXY_KEEPALIVE_SECS", "seven");
    assert!(refusal(&[], "keepalive that is not a number").contains("seven"));
    clear_all();
    assert!(refusal(&["--affinity-ttl-secs", "0"], "affinity TTL 0").contains("0"));
    assert!(refusal(&["--mode", "sideways"], "unknown mode").contains("sideways"));
    assert!(refusal(&["--creds-store", "vault"], "unknown credential store").contains("vault"));
    assert!(refusal(&["--port", "70000"], "port out of range").contains("70000"));
    assert!(refusal(&["--port", "http"], "port that is not a number").contains("http"));
    assert!(
        refusal(&["--codex-cli-version", "   "], "blank CLI version").contains("must not be empty")
    );
    assert!(
        refusal(
            &["--codex-cli-version", "0.1\n"],
            "CLI version with a newline"
        )
        .contains("invalid header character")
    );
    set("CODEX_PROXY_CODEX_CLI_VERSION", "0.1\t");
    assert!(
        refusal(&[], "CLI version with a tab, from the environment")
            .contains("invalid header character")
    );
}
