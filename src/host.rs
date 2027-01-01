//! Optional host namespace for agents sharing a PostgreSQL deployment.
//! '+' works in both git branch names and tmux window names.
use std::sync::OnceLock;

static HOST: OnceLock<String> = OnceLock::new();

pub fn initialize() -> anyhow::Result<()> {
    use crate::config::database::{process_environment, user_environment};
    if let Some(host) = user_environment(process_environment())?.get("YGG_HOST_ID") {
        anyhow::ensure!(
            !host.is_empty()
                && host.len() <= 63
                && host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "YGG_HOST_ID must contain 1-63 letters, digits, hyphens or underscores"
        );
        let _ = HOST.set(host.clone());
    }
    Ok(())
}

pub(crate) fn owner(name: &str) -> Option<&str> {
    if let Some(rest) = name.strip_prefix("host+") {
        return rest.split_once('+').map(|(id, _)| id);
    }
    // Explicit per-session identities used by Codex and Claude agents.
    let (_, session) = name.rsplit_once('@')?;
    let (host, suffix) = session
        .rsplit_once("-codex-")
        .or_else(|| session.rsplit_once("-claude-"))?;
    (!host.is_empty() && !suffix.is_empty()).then_some(host)
}

fn qualify(host: Option<&str>, name: String) -> String {
    match host {
        Some(id) if owner(&name).is_none() => format!("host+{id}+{name}"),
        _ => name,
    }
}

pub fn local_name(name: String) -> String {
    qualify(HOST.get().map(String::as_str), name)
}

// Unqualified historical rows have no proven host on shared deployments.
pub fn is_local(name: &str) -> bool {
    owner(name) == HOST.get().map(String::as_str)
}

pub fn local_worker(session: &str, window: &str) -> bool {
    match session.strip_prefix("ygg-") {
        Some(label) if owner(label).is_some() => is_local(label),
        _ => is_local(window),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_idempotent_and_preserve_personas() {
        let name = qualify(Some("mini"), "repo:review".into());
        assert_eq!(name, "host+mini+repo:review");
        assert_eq!(owner(&name), Some("mini"));
        assert_eq!(qualify(Some("mini"), name.clone()), name);
        assert_eq!(qualify(None, "repo@main".into()), "repo@main");
        assert_eq!(owner("repo@mini-2-codex-1234"), Some("mini-2"));
        assert_eq!(owner("repo@mini-2-claude-1234"), Some("mini-2"));
        assert!(!is_local(&name));
        assert!(!local_worker("ygg-host+mini+repo·task", "work"));
    }
}
