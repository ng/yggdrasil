//! Install native lifecycle hooks without replacing other clients' configuration.
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub const EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PreCompact",
    "Stop",
    "SessionEnd",
];

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Client {
    Claude,
    Codex,
}
impl Client {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

#[derive(Args)]
pub struct Targets {
    /// Configure Claude Code.
    #[arg(long)]
    claude: bool,
    /// Configure Codex CLI.
    #[arg(long)]
    codex: bool,
    /// Target Linux home instead of Windows clients under WSL.
    #[arg(long)]
    local: bool,
    /// Override the auto-detected Windows user directory with a mounted path.
    #[arg(long, conflicts_with = "local")]
    windows_home: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Operation {
    Install,
    Status,
    Uninstall,
}

fn windows_home() -> Result<PathBuf> {
    let profile = Command::new("/mnt/c/Windows/System32/cmd.exe")
        .current_dir("/mnt/c")
        .args(["/d", "/c", "echo", "%USERPROFILE%"])
        .output()?;
    ensure!(
        profile.status.success(),
        "Cannot resolve Windows home. Use --windows-home or --local"
    );
    let path = Command::new("wslpath")
        .arg("-u")
        .arg(std::str::from_utf8(&profile.stdout)?.trim())
        .output()?;
    ensure!(path.status.success(), "Cannot translate Windows home");
    let dir = PathBuf::from(std::str::from_utf8(&path.stdout)?.trim());
    ensure!(dir.is_absolute() && dir.is_dir(), "Invalid Windows home");
    Ok(dir)
}

fn arg(s: &str) -> Result<String> {
    ensure!(
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || "/. _-".contains(c)),
        "Unsupported hook command path or user"
    );
    Ok(if s.contains(' ') {
        format!("\"{s}\"")
    } else {
        s.to_owned()
    })
}

fn owned(command: &str, client: Client) -> bool {
    command.ends_with(&format!("/ygg/ygg-hooks.mjs\" run {}", client.name()))
        || command.contains(&format!(
            " hook dispatch --client {} --bindings ",
            client.name()
        ))
        || [
            "session-start",
            "prompt-submit",
            "pre-tool-use",
            "pre-compact",
            "stop",
        ]
        .iter()
        .any(|sub| {
            command == format!("ygg hook {sub}") || command.ends_with(&format!("/ygg hook {sub}"))
        })
}

fn configure(path: &Path, client: Client, command: &str, op: Operation) -> Result<()> {
    let original = match fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err.into()),
    };
    let mut settings: Value = serde_json::from_str(
        original
            .as_deref()
            .unwrap_or("{}")
            .trim_start_matches('\u{feff}'),
    )?;
    let obj = settings
        .as_object_mut()
        .context("Expected a settings object")?;
    let hooks = obj
        .entry("hooks")
        .or_insert(json!({}))
        .as_object_mut()
        .context("Invalid hooks")?;
    let mut installed = 0;
    let mut found = 0;
    for &event in EVENTS {
        let mut groups = hooks.remove(event).unwrap_or(json!([]));
        let list = groups.as_array_mut().context("Invalid hook groups")?;
        let mut current = 0;
        for group in list.iter_mut() {
            let entries = group
                .get_mut("hooks")
                .and_then(Value::as_array_mut)
                .context("Invalid hook list")?;
            entries.retain(|entry| {
                let cmd = entry["command"].as_str().unwrap_or_default();
                if cmd == command {
                    current += 1;
                }
                if owned(cmd, client) {
                    found += 1;
                    false
                } else {
                    true
                }
            });
        }
        if current == 1 {
            installed += 1;
        }
        list.retain(|group| group["hooks"].as_array().is_some_and(|h| !h.is_empty()));
        if op == Operation::Install {
            list.push(json!({"hooks":[{"type":"command","command":command,"timeout":15}]}));
        }
        if !list.is_empty() {
            hooks.insert(event.into(), groups);
        }
    }
    let label = client.name();
    if op == Operation::Status {
        let state = if found == 0 {
            "absent"
        } else if installed == EVENTS.len() && found == installed {
            "configured"
        } else {
            "partial or outdated"
        };
        println!(
            "{label}: {state} ({installed}/{}) {}",
            EVENTS.len(),
            path.display()
        );
        return Ok(());
    }
    if op == Operation::Uninstall && found == 0 {
        println!("{label}: absent");
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&settings)? + "\n";
    if original.as_deref() != Some(&text) {
        let dir = path.parent().context("No settings directory")?;
        fs::create_dir_all(dir)?;
        ensure!(!path.is_symlink(), "Refusing to replace a symlink");
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(text.as_bytes())?;
        tmp.as_file().sync_all()?;
        if let Some(old) = original {
            ensure!(
                fs::read_to_string(path)? == old,
                "Settings changed during install"
            );
            tmp.persist(path)?;
        } else {
            tmp.persist_noclobber(path)?;
        }
    }
    println!(
        "{label}: {} {}",
        if op == Operation::Install {
            "installed"
        } else {
            "removed"
        },
        path.display()
    );
    Ok(())
}

pub fn manage(options: Targets, op: Operation) -> Result<()> {
    let home = PathBuf::from(env::var_os("HOME").context("HOME is unset")?);
    let distro = env::var("WSL_DISTRO_NAME").ok().filter(|_| !options.local);
    let windows = match options.windows_home {
        Some(path) => Some(path),
        None if distro.is_some() => Some(windows_home()?),
        None => None,
    };
    let mut exe = env::current_exe()?;
    let link = home.join(".cargo/bin/ygg");
    if fs::canonicalize(&link).ok().as_ref() == Some(&exe) {
        exe = link;
    }
    let mut prefix = String::new();
    if let Some(d) = distro {
        let user = env::var("USER").context("Missing WSL user")?;
        prefix = format!("wsl.exe -d {} -u {} --exec ", arg(&d)?, arg(&user)?);
    } else {
        ensure!(windows.is_none(), "--windows-home requires WSL");
    }
    for client in [Client::Claude, Client::Codex] {
        if matches!(client, Client::Claude) && options.codex && !options.claude
            || matches!(client, Client::Codex) && options.claude && !options.codex
        {
            continue;
        }
        let (env_key, filename) = match client {
            Client::Claude => ("CLAUDE_CONFIG_DIR", "settings.json"),
            Client::Codex => ("CODEX_HOME", "hooks.json"),
        };
        let root = windows
            .as_ref()
            .unwrap_or(&home)
            .join(format!(".{}", client.name()));
        let root = if windows.is_some() {
            root
        } else {
            env::var_os(env_key).map(PathBuf::from).unwrap_or(root)
        };
        ensure!(root.is_absolute(), "Expected an absolute client directory");
        // Claude Code launches Windows hooks via Git Bash, which otherwise
        // rewrites WSL paths like /home/... into C:/Program Files/Git/home/...
        let msys = if windows.is_some() && matches!(client, Client::Claude) {
            "MSYS_NO_PATHCONV=1 "
        } else {
            ""
        };
        let command = format!(
            "{msys}{prefix}{} hook dispatch --client {} --bindings {}",
            arg(exe.to_str().context("Invalid binary path")?)?,
            client.name(),
            arg(root.join("ygg").to_str().context("Invalid binding path")?)?
        );
        let path = root.join(filename);
        configure(&path, client, &command, op)
            .with_context(|| format!("Configuring {}", path.display()))?;
    }
    if op != Operation::Uninstall && (options.codex || !options.claude) {
        println!("Codex: review trust in /hooks. Configuration alone does not grant trust.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unrelated_hooks_and_replaces_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        let command = "/bin/ygg hook dispatch --client codex --bindings /tmp/bind";
        let other =
            json!({"hooks":{"SessionStart":[{"hooks":[{"command":"other"}]}]},"extra":true});
        let mut old = other.clone();
        old["hooks"]["SessionStart"][0]["hooks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"command":"node \"/home/u/.codex/ygg/ygg-hooks.mjs\" run codex"}));
        fs::write(&path, old.to_string()).unwrap();
        let run = |op| configure(&path, Client::Codex, command, op);
        run(Operation::Install).unwrap();
        let first = fs::read_to_string(&path).unwrap();
        assert_eq!(first.matches(command).count(), EVENTS.len());
        assert!(!first.contains(".mjs"));
        run(Operation::Install).unwrap();
        run(Operation::Status).unwrap();
        assert_eq!(first, fs::read_to_string(&path).unwrap());
        run(Operation::Uninstall).unwrap();
        assert_eq!(
            other,
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap()
        );
        fs::write(&path, "broken").unwrap();
        assert!(run(Operation::Install).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
    }
}
