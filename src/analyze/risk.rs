//! Which changes deserve a second look: passwords and keys, databases,
//! dependency lists, deploy settings, big deletions.

use super::{Category, FileChange, Flag, FnKind, Risk};

pub(super) fn base_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase()
}

fn extension_of(name: &str) -> &str {
    name.rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("")
}

/// True for a file whose content is never sent to an AI model, only its
/// name: every passwords or keys file, and git's settings file, which can
/// carry a sign-in token inside a repository address.
pub fn stays_here(path: &str) -> bool {
    holds_secrets(path) || crate::model::git_split(path).is_some_and(|(_, rest)| rest == "config")
}

/// True for a file that usually holds passwords or keys (`.env`, `*.pem`,
/// `id_rsa`, ...). The contents of such a file are never sent to an AI model.
pub fn holds_secrets(path: &str) -> bool {
    let name = base_name(path);
    if [".example", ".sample", ".template", ".dist", ".pub"]
        .iter()
        .any(|ending| name.ends_with(ending))
    {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || matches!(
            extension_of(&name),
            "pem" | "key" | "pfx" | "p12" | "jks" | "keystore" | "kdbx"
        )
        || matches!(
            name.as_str(),
            "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
                | ".npmrc"
                | ".pypirc"
                | ".netrc"
                | ".htpasswd"
                | ".git-credentials"
                | "credentials"
                | "credentials.json"
                | "secrets.json"
                | "secrets.yml"
                | "secrets.yaml"
                | "secrets.toml"
                | "wallet.dat"
        )
        || (name.starts_with("service-account") && name.ends_with(".json"))
}

fn is_database(path: &str) -> bool {
    matches!(
        extension_of(&base_name(path)),
        "db" | "sqlite" | "sqlite3" | "mdb" | "accdb"
    )
}

fn is_dependency_list(path: &str) -> bool {
    matches!(
        base_name(path).as_str(),
        "package.json"
            | "package-lock.json"
            | "yarn.lock"
            | "pnpm-lock.yaml"
            | "cargo.toml"
            | "cargo.lock"
            | "requirements.txt"
            | "pyproject.toml"
            | "poetry.lock"
            | "pipfile"
            | "pipfile.lock"
            | "go.mod"
            | "go.sum"
            | "gemfile"
            | "gemfile.lock"
            | "composer.json"
            | "composer.lock"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
    )
}

fn is_agent_settings(path: &str) -> bool {
    let lower = format!("/{}", path.to_ascii_lowercase());
    [
        "/.claude/",
        "/.codex/",
        "/.gemini/",
        "/.cursor/",
        "/.husky/",
        "/.git/hooks/",
    ]
    .iter()
    .any(|folder| lower.contains(folder))
        || matches!(
            base_name(path).as_str(),
            ".mcp.json" | "claude.md" | "agents.md" | "gemini.md"
        )
}

fn is_setup(path: &str) -> bool {
    let name = base_name(path);
    name == "dockerfile"
        || name.starts_with("docker-compose")
        || name == "makefile"
        || name == "jenkinsfile"
        || name == ".gitlab-ci.yml"
        || path.to_ascii_lowercase().contains(".github/workflows/")
}

fn is_migration(path: &str) -> bool {
    let lower = format!("/{}", path.to_ascii_lowercase());
    lower.contains("/migrations/")
        || lower.contains("/migrate/")
        || extension_of(&base_name(path)) == "sql"
}

/// True for a file that looks like a test, by its folder or its name.
pub fn is_test(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = base_name(path);
    lower
        .split('/')
        .any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec" | "specs"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.starts_with("test_")
        || name
            .rsplit_once('.')
            .is_some_and(|(stem, _)| stem.ends_with("_test"))
}

pub(super) fn flag(risk: Risk, why: impl Into<String>) -> Flag {
    Flag {
        risk,
        why: why.into(),
    }
}

fn lines_text(count: usize) -> String {
    if count == 1 {
        "1 line".to_string()
    } else {
        format!("{count} lines")
    }
}

/// Decides whether a change deserves a second look, and says why.
/// `old_lines` is how long the file was before; `emptied` says that a file
/// with content now has none.
pub(super) fn assess(file: &FileChange, old_lines: usize, emptied: bool) -> Vec<Flag> {
    let mut flags = Vec::new();
    let path = file.path.as_str();
    let deleted = file.category == Category::Deleted;
    let verb = match file.category {
        Category::Added => "added",
        Category::Deleted => "deleted",
        Category::Modified => "changed",
        Category::Renamed => "moved",
    };
    if holds_secrets(path) || file.from.as_deref().is_some_and(holds_secrets) {
        match file.category {
            Category::Added => flags.push(flag(
                Risk::Check,
                "new file that may hold passwords or keys",
            )),
            _ => flags.push(flag(
                Risk::Critical,
                format!("passwords or keys file was {verb}"),
            )),
        }
    } else if deleted {
        if is_database(path) {
            flags.push(flag(Risk::Critical, "database file was deleted"));
        } else if is_test(path) {
            flags.push(flag(Risk::Check, "test file was deleted"));
        } else if file.binary {
            flags.push(flag(Risk::Check, "deleted (not a text file)"));
        } else if old_lines > 0 {
            flags.push(flag(
                Risk::Check,
                format!("deleted ({})", lines_text(old_lines)),
            ));
        } else {
            flags.push(flag(Risk::Check, "deleted"));
        }
    }
    if emptied {
        flags.push(flag(
            Risk::Critical,
            format!("emptied: all {} are gone", lines_text(old_lines)),
        ));
    } else if file.category == Category::Modified
        && old_lines >= 20
        && file.lines_removed * 10 >= old_lines * 6
        && file.lines_added * 2 < file.lines_removed
    {
        flags.push(flag(
            Risk::Check,
            format!(
                "most of it was removed ({} of {})",
                file.lines_removed,
                lines_text(old_lines)
            ),
        ));
    }
    if !deleted {
        let removed: Vec<&str> = file
            .functions
            .iter()
            .filter(|function| function.kind == FnKind::Removed)
            .map(|function| function.name.as_str())
            .collect();
        if !removed.is_empty() {
            let shown: Vec<String> = removed
                .iter()
                .take(3)
                .map(|name| format!("{name}()"))
                .collect();
            let more = if removed.len() > 3 {
                format!(" +{} more", removed.len() - 3)
            } else {
                String::new()
            };
            let what = if removed
                .iter()
                .all(|name| name.to_ascii_lowercase().starts_with("test"))
            {
                "test"
            } else {
                "function"
            };
            let plural = if removed.len() == 1 { "" } else { "s" };
            flags.push(flag(
                Risk::Check,
                format!("{what}{plural} deleted: {}{more}", shown.join(", ")),
            ));
        }
        if is_dependency_list(path) {
            flags.push(flag(Risk::Check, format!("list of dependencies {verb}")));
        } else if is_agent_settings(path) {
            flags.push(flag(
                Risk::Check,
                format!("AI agent or hook settings {verb}"),
            ));
        } else if is_setup(path) {
            flags.push(flag(Risk::Check, format!("build or deploy setup {verb}")));
        } else if is_migration(path) {
            flags.push(flag(Risk::Check, format!("database change script {verb}")));
        }
    }
    flags.sort_by_key(|flag| std::cmp::Reverse(flag.risk));
    flags
}
