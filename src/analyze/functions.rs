//! Which functions a change added, deleted, renamed or edited. This is a
//! line-based reading of the source, not a parser: good enough to say
//! "total() changed", for a dozen common languages.

use super::{FnChange, FnKind};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// The body is between { and }.
    Braces,
    /// The body is everything indented deeper than the definition.
    Indent,
}

struct Language {
    patterns: Vec<Regex>,
    style: Style,
    /// A definition may end at the line's end without braces (arrow functions).
    one_line_ok: bool,
}

fn language(patterns: &[&str], style: Style, one_line_ok: bool) -> Language {
    Language {
        patterns: patterns
            .iter()
            .map(|pattern| Regex::new(pattern).expect("valid pattern"))
            .collect(),
        style,
        one_line_ok,
    }
}

static RUST: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[
            r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+\S+\s+)?fn\s+(?P<name>[A-Za-z_]\w*)",
        ],
        Style::Braces,
        false,
    )
});
static SCRIPT: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[
            r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*(?P<name>[A-Za-z_$][\w$]*)",
            r"^\s*(?:export\s+)?(?:const|let|var)\s+(?P<name>[A-Za-z_$][\w$]*)\s*(?::[^=]+)?=\s*(?:async\s+)?(?:function\b|\([^)]*\)\s*(?::[^=]+)?=>|[A-Za-z_$][\w$]*\s*=>)",
            r"^\s+(?:(?:public|private|protected|static|async|override|readonly|get|set)\s+)*(?P<name>[A-Za-z_$][\w$]*)\s*\([^)]*\)\s*(?::\s*[^{]+)?\{\s*$",
        ],
        Style::Braces,
        true,
    )
});
static PYTHON: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^\s*(?:async\s+)?def\s+(?P<name>[A-Za-z_]\w*)"],
        Style::Indent,
        false,
    )
});
static RUBY: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^\s*def\s+(?:self\.)?(?P<name>[\w?!]+)"],
        Style::Indent,
        false,
    )
});
static LUA: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^\s*(?:local\s+)?function\s+(?P<name>[\w.:]+)"],
        Style::Indent,
        false,
    )
});
static GO: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^func\s+(?:\([^)]*\)\s*)?(?P<name>[A-Za-z_]\w*)"],
        Style::Braces,
        false,
    )
});
static PHP: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[
            r"^\s*(?:(?:public|private|protected|static|final|abstract)\s+)*function\s+(?P<name>\w+)",
        ],
        Style::Braces,
        false,
    )
});
static KOTLIN: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[
            r"^\s*(?:(?:public|private|protected|internal|override|suspend|inline|open|abstract)\s+)*fun\s+(?:<[^>]*>\s*)?(?:[\w.]+\.)?(?P<name>\w+)",
        ],
        Style::Braces,
        true,
    )
});
static SWIFT: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[
            r"^\s*(?:(?:public|private|internal|fileprivate|open|static|class|override|mutating|@\w+)\s+)*func\s+(?P<name>\w+)",
        ],
        Style::Braces,
        false,
    )
});
static C_LIKE: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^\s*(?:[\w:<>\[\],\*&~]+\s+)+\**&?(?P<name>[A-Za-z_~][\w:~]*)\s*\([^;]*$"],
        Style::Braces,
        false,
    )
});
static SHELL: LazyLock<Language> = LazyLock::new(|| {
    language(
        &[r"^\s*(?:function\s+)?(?P<name>[A-Za-z_][\w-]*)\s*\(\)\s*\{?\s*$"],
        Style::Braces,
        false,
    )
});

const NOT_NAMES: [&str; 14] = [
    "if", "for", "while", "switch", "return", "else", "catch", "new", "sizeof", "do", "try",
    "until", "elif", "function",
];

fn language_for(path: &str) -> Option<&'static Language> {
    let extension = path
        .rsplit('/')
        .next()?
        .rsplit_once('.')?
        .1
        .to_ascii_lowercase();
    Some(match extension.as_str() {
        "rs" => &RUST,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" | "svelte" => &SCRIPT,
        "py" | "pyw" => &PYTHON,
        "rb" => &RUBY,
        "lua" => &LUA,
        "go" => &GO,
        "php" => &PHP,
        "kt" | "kts" => &KOTLIN,
        "swift" => &SWIFT,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "cs" | "java" | "m" | "mm"
        | "dart" | "scala" => &C_LIKE,
        "sh" | "bash" | "zsh" => &SHELL,
        _ => return None,
    })
}

struct Function {
    pub(super) line: usize,
    /// The whole definition, trimmed.
    body: String,
    /// The definition without its first line, to recognise a renamed function.
    tail: String,
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).count()
}

/// Where a brace-style definition starting at `start` ends, or `None` when
/// it is only a declaration.
fn brace_end(lines: &[&str], start: usize, one_line_ok: bool) -> Option<usize> {
    let mut depth = 0i32;
    let mut opened = false;
    let mut quote: Option<char> = None;
    for (index, line) in lines.iter().enumerate().skip(start).take(5000) {
        let chars: Vec<char> = line.chars().collect();
        let mut previous = ' ';
        for (at, &c) in chars.iter().enumerate() {
            if let Some(q) = quote {
                if c == q && previous != '\\' {
                    quote = None;
                }
                previous = if previous == '\\' && c == '\\' {
                    ' '
                } else {
                    c
                };
                continue;
            }
            match c {
                '"' | '`' => quote = Some(c),
                // A character literal ('a', '\n'); a lone ' (a Rust lifetime) is not a quote.
                '\'' if chars.get(at + 2) == Some(&'\'')
                    || (chars.get(at + 1) == Some(&'\\')
                        && chars[at + 2..].iter().take(8).any(|c| *c == '\'')) =>
                {
                    quote = Some(c)
                }
                '/' if chars.get(at + 1) == Some(&'/') => break,
                '{' => {
                    depth += 1;
                    opened = true;
                }
                '}' => {
                    depth -= 1;
                    if opened && depth <= 0 {
                        return Some(index);
                    }
                }
                ';' if !opened && depth == 0 => {
                    return if one_line_ok { Some(index) } else { None };
                }
                _ => {}
            }
            previous = c;
        }
        // Single and double quotes do not span lines.
        if quote != Some('`') {
            quote = None;
        }
        if !opened && index > start + 3 {
            return if one_line_ok { Some(start) } else { None };
        }
    }
    if opened {
        Some((start + 5000).min(lines.len() - 1))
    } else if one_line_ok {
        Some(start)
    } else {
        None
    }
}

fn functions(path: &str, text: &str) -> BTreeMap<String, Function> {
    let mut found = BTreeMap::new();
    let Some(language) = language_for(path) else {
        return found;
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let name = language
            .patterns
            .iter()
            .find_map(|pattern| pattern.captures(line))
            .and_then(|captures| captures.name("name"))
            .map(|name| name.as_str().to_string());
        let Some(name) = name.filter(|name| !NOT_NAMES.contains(&name.as_str())) else {
            index += 1;
            continue;
        };
        let end = match language.style {
            Style::Braces => brace_end(&lines, index, language.one_line_ok),
            Style::Indent => {
                let base = indent_of(line);
                let mut end = index;
                for (next, text) in lines.iter().enumerate().skip(index + 1) {
                    if text.trim().is_empty() {
                        continue;
                    }
                    if indent_of(text) <= base {
                        break;
                    }
                    end = next;
                }
                // Ruby and Lua close with `end` at the same depth.
                if let Some(text) = lines.get(end + 1)
                    && text.trim() == "end"
                    && indent_of(text) == base
                {
                    end += 1;
                }
                Some(end)
            }
        };
        let Some(end) = end else {
            index += 1;
            continue;
        };
        let trimmed: Vec<&str> = lines[index..=end]
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .collect();
        let body = trimmed.join("\n");
        let tail = trimmed
            .get(1..)
            .map(|rest| rest.join("\n"))
            .unwrap_or_default();
        let mut key = name.clone();
        let mut number = 2;
        while found.contains_key(&key) {
            key = format!("{name} ({number})");
            number += 1;
        }
        found.insert(
            key,
            Function {
                line: index + 1,
                body,
                tail,
            },
        );
        // Carry on from the next line, so functions nested inside this one
        // (methods, inner functions) are found too.
        index += 1;
    }
    found
}

/// Which functions were added, removed, changed or renamed between two
/// versions of a file. Empty for languages that are not recognised.
pub fn compare_functions(path: &str, before: &str, after: &str) -> Vec<FnChange> {
    let old = functions(path, before);
    let new = functions(path, after);
    let mut changes = Vec::new();
    let mut removed: Vec<&String> = Vec::new();
    for (name, function) in &old {
        match new.get(name) {
            Some(now) if now.body != function.body => changes.push(FnChange {
                kind: FnKind::Changed,
                name: name.clone(),
                from: None,
                line: now.line,
            }),
            Some(_) => {}
            None => removed.push(name),
        }
    }
    let mut added: Vec<&String> = new.keys().filter(|name| !old.contains_key(*name)).collect();
    removed.retain(|old_name| {
        let tail = &old[*old_name].tail;
        if tail.lines().count() < 2 {
            return true;
        }
        match added
            .iter()
            .position(|new_name| &new[*new_name].tail == tail)
        {
            Some(position) => {
                let new_name = added.remove(position);
                changes.push(FnChange {
                    kind: FnKind::Renamed,
                    name: new_name.clone(),
                    from: Some((*old_name).clone()),
                    line: new[new_name].line,
                });
                false
            }
            None => true,
        }
    });
    for name in added {
        changes.push(FnChange {
            kind: FnKind::Added,
            name: name.clone(),
            from: None,
            line: new[name].line,
        });
    }
    for name in removed {
        changes.push(FnChange {
            kind: FnKind::Removed,
            name: name.clone(),
            from: None,
            line: old[name].line,
        });
    }
    changes.sort_by_key(|change| change.line);
    changes
}
