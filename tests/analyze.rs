//! Sorting changes into kinds, finding changed functions, grouping save
//! points into steps, and talking to an AI model server.

mod common;

use common::Fixture;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use undone::analyze::{self, Category, FnKind, Risk};
use undone::tui::{TaskKind, group_tasks};
use undone::{Counts, PointInfo, PointKind};

fn names(changes: &[analyze::FnChange], kind: FnKind) -> Vec<String> {
    changes
        .iter()
        .filter(|change| change.kind == kind)
        .map(|change| change.name.clone())
        .collect()
}

#[test]
fn functions_are_found_in_many_languages() {
    let before = "fn keep() {\n    1\n}\n\nfn edit() -> u32 {\n    let x = '{';\n    2\n}\n\npub fn gone<'a>(s: &'a str) -> &'a str {\n    s\n}\n";
    let after = "fn keep() {\n    1\n}\n\nfn edit() -> u32 {\n    let x = '{';\n    3\n}\n\nasync fn fresh() {}\n";
    let changes = analyze::compare_functions("src/lib.rs", before, after);
    assert_eq!(names(&changes, FnKind::Changed), ["edit"]);
    assert_eq!(names(&changes, FnKind::Added), ["fresh"]);
    assert_eq!(names(&changes, FnKind::Removed), ["gone"]);

    let before = "def load(path):\n    return open(path).read()\n\n\nclass Shop:\n    def price(self):\n        return 1\n\n    def tax(self):\n        rate = 0.23\n        return self.price() * rate\n";
    let after = "def load(path):\n    return open(path).read()\n\n\nclass Shop:\n    def price(self):\n        return 10\n\n    def vat(self):\n        rate = 0.23\n        return self.price() * rate\n";
    let changes = analyze::compare_functions("shop.py", before, after);
    assert_eq!(names(&changes, FnKind::Changed), ["price"]);
    let renamed: Vec<_> = changes
        .iter()
        .filter(|change| change.kind == FnKind::Renamed)
        .map(|change| (change.from.clone().unwrap(), change.name.clone()))
        .collect();
    assert_eq!(renamed, [("tax".to_string(), "vat".to_string())]);

    let before = "export function a() {\n  return 1;\n}\nconst b = (x) => x + 1;\nclass C {\n  method(y) {\n    return y;\n  }\n}\n";
    let after = "export function a() {\n  return 2;\n}\nconst b = (x) => x + 1;\nclass C {\n  other(y) {\n    return y * 2;\n  }\n}\nexport const d = async () => {\n  await 1;\n};\n";
    let changes = analyze::compare_functions("app.ts", before, after);
    assert_eq!(names(&changes, FnKind::Changed), ["a"]);
    assert_eq!(names(&changes, FnKind::Added), ["other", "d"]);
    assert_eq!(names(&changes, FnKind::Removed), ["method"]);

    let go = "package main\n\nfunc (s *Server) Start() error {\n\treturn nil\n}\n";
    assert_eq!(
        names(
            &analyze::compare_functions("main.go", "", go),
            FnKind::Added
        ),
        ["Start"]
    );
    let c = "int add(int a, int b) {\n    return a + b;\n}\nint declared(int a);\n";
    assert_eq!(
        names(&analyze::compare_functions("math.c", "", c), FnKind::Added),
        ["add"]
    );
    assert!(analyze::compare_functions("notes.txt", "a", "b").is_empty());
}

#[test]
fn changes_are_sorted_into_renamed_new_deleted_and_changed() {
    let fx = Fixture::new();
    fx.write(
        "src/utils.js",
        "export function round(x) {\n  return Math.round(x);\n}\n",
    );
    fx.write("src/old.js", "export function legacy() {\n  return 0;\n}\n");
    fx.write("src/app.js", "export function main() {\n  return 1;\n}\n");
    fx.write("img/logo.bin", "\0\x01binary");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    fs::rename(fx.work.join("src/utils.js"), fx.work.join("src/helpers.js")).unwrap();
    fs::remove_file(fx.work.join("src/old.js")).unwrap();
    fx.write("src/new.js", "export function fresh() {\n  return 2;\n}\n");
    fx.write("src/app.js", "export function main() {\n  return 42;\n}\n");
    fx.write("img/logo.bin", "\0\x02binary!");
    fs::create_dir(fx.work.join("docs")).unwrap();

    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let renamed: Vec<_> = report
        .files_in(Category::Renamed)
        .map(|(_, file)| (file.from.clone().unwrap(), file.path.clone()))
        .collect();
    assert_eq!(
        renamed,
        [("src/utils.js".to_string(), "src/helpers.js".to_string())]
    );
    let paths = |category| {
        report
            .files_in(category)
            .map(|(_, file)| file.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(Category::Added), ["src/new.js"]);
    assert_eq!(paths(Category::Deleted), ["src/old.js"]);
    assert_eq!(paths(Category::Modified), ["img/logo.bin", "src/app.js"]);
    assert_eq!(report.folders_added, ["docs"]);
    let app = report
        .files
        .iter()
        .find(|file| file.path == "src/app.js")
        .unwrap();
    assert_eq!((app.lines_added, app.lines_removed), (1, 1));
    assert_eq!(names(&app.functions, FnKind::Changed), ["main"]);
    assert!(
        report
            .files
            .iter()
            .find(|file| file.path == "img/logo.bin")
            .unwrap()
            .binary
    );
    assert_eq!(report.fn_count(FnKind::Removed), 1);
    assert_eq!(report.fn_count(FnKind::Added), 1);

    // The same comparison between two save points instead of against the disk.
    history.mark(Some("after".into()), None).unwrap();
    let saved = analyze::analyze(&history, &history.compare(1, Some(2)).unwrap());
    assert_eq!(saved.files.len(), report.files.len());
    assert!(analyze::analyze(&history, &history.compare(2, None).unwrap()).is_empty());
}

fn point(id: u64, kind: PointKind, agent: Option<&str>, label: &str, changed: usize) -> PointInfo {
    PointInfo {
        id,
        time_ms: id as i64 * 1000,
        kind,
        label: Some(label.to_string()),
        agent: agent.map(str::to_string),
        dir: None,
        counts: Counts {
            added: 0,
            modified: changed,
            deleted: 0,
        },
        changed_in: Vec::new(),
    }
}

#[test]
fn save_points_are_grouped_into_steps() {
    let points = vec![
        point(1, PointKind::Baseline, None, "protect", 3),
        point(2, PointKind::Auto, None, "changed: a", 1),
        point(3, PointKind::Mark, None, "my fix", 1),
        point(4, PointKind::Task, Some("claude-code"), "refactor", 2),
        point(5, PointKind::Auto, Some("claude-code"), "edit x", 1),
        point(6, PointKind::Auto, Some("claude-code"), "after task", 30),
        point(7, PointKind::PreUndo, None, "before undo to #4", 0),
        point(8, PointKind::Undo, None, "undo to #4", 31),
    ];
    let tasks = group_tasks(&points, 25);
    let kinds: Vec<TaskKind> = tasks.iter().map(|task| task.kind).collect();
    // Your own saves are versions of their own, each with its title; a
    // moment you gave a name to has a row of its own; an AI agent's task
    // is one version, whatever it saved on the way.
    assert_eq!(
        kinds,
        [
            TaskKind::Start,
            TaskKind::Yours,
            TaskKind::Named,
            TaskKind::Yours,
            TaskKind::Agent,
            TaskKind::Undo
        ]
    );
    // What was saved together with the name had changed before it.
    let saved = &tasks[1];
    assert_eq!(
        (saved.since, saved.until, saved.title.as_str()),
        (1, Some(3), "Changed: a")
    );
    // The named moment itself changes nothing: undoing to it goes back to
    // exactly that save point.
    let named = &tasks[2];
    assert_eq!(
        (named.since, named.until, named.title.as_str()),
        (3, Some(3), "my fix")
    );
    assert_eq!(named.added + named.modified + named.deleted, 0);
    let own = &tasks[3];
    assert_eq!(
        (own.since, own.until, own.title.as_str()),
        (3, Some(4), "Your own changes")
    );
    let agent = &tasks[4];
    assert_eq!(
        (agent.since, agent.until, agent.agent.as_deref()),
        (4, Some(7), Some("claude-code"))
    );
    assert!(agent.alarm, "30 changed files at once is a mass change");
    assert_eq!(tasks[5].title, "Took back: refactor");

    // An undo that goes back to a named moment says its name.
    let back = vec![
        point(1, PointKind::Baseline, None, "protect", 3),
        point(2, PointKind::Mark, None, "v1 works", 0),
        point(3, PointKind::Auto, None, "changed: a", 1),
        point(4, PointKind::PreUndo, None, "before undo to #2", 0),
        point(5, PointKind::Undo, None, "undo to #2", 1),
    ];
    let tasks = group_tasks(&back, 25);
    assert_eq!(tasks.last().unwrap().title, "Went back to: v1 works");

    // Saves close together are one version; Undone's own save points say so.
    let burst = vec![
        point(1, PointKind::Baseline, None, "protect", 3),
        point(2, PointKind::Auto, None, "changed: a", 1),
        point(3, PointKind::Auto, None, "changed: b", 1),
        point(
            4,
            PointKind::Mark,
            None,
            "Undone was connected to your AI agents",
            2,
        ),
    ];
    let tasks = group_tasks(&burst, 25);
    assert_eq!(tasks.len(), 3);
    assert_eq!((tasks[1].saves, tasks[1].title.as_str()), (2, "Changed: b"));
    assert_eq!(tasks[2].agent.as_deref(), Some("Undone"));

    // A request that changed nothing (a question) is no version. And an
    // agent that never says it is done (it only follows AGENTS.md) is done
    // when nothing was saved for a while: what changes then is yours.
    let minutes = |id: u64, minutes: i64, kind, agent, label: &str, changed| {
        let mut point = point(id, kind, agent, label, changed);
        point.time_ms = minutes * 60_000;
        point
    };
    let quiet = vec![
        point(1, PointKind::Baseline, None, "protect", 3),
        minutes(
            2,
            1,
            PointKind::Task,
            Some("codex"),
            "what does this do?",
            0,
        ),
        minutes(3, 2, PointKind::Task, Some("codex"), "fix the header", 0),
        minutes(4, 3, PointKind::Auto, None, "changed: header.html", 1),
        minutes(5, 40, PointKind::Auto, None, "changed: notes.txt", 1),
    ];
    let tasks = group_tasks(&quiet, 25);
    let seen: Vec<(TaskKind, &str)> = tasks
        .iter()
        .map(|task| (task.kind, task.title.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            (TaskKind::Start, "protect"),
            (TaskKind::Agent, "fix the header"),
            (TaskKind::Yours, "Changed: notes.txt"),
        ]
    );
}

#[test]
fn risky_changes_are_marked_with_a_reason() {
    let fx = Fixture::new();
    fx.write(".env", "KEY=one\n");
    fx.write(".env.example", "KEY=\n");
    fx.write("notes.md", "one\ntwo\nthree\n");
    fx.write("old.js", "export function gone() {\n  return 1;\n}\n");
    fx.write(
        "app.js",
        "export function keep() {\n  return 1;\n}\nexport function drop() {\n  return 2;\n}\n",
    );
    fx.write("package.json", "{}\n");
    fx.write("data/shop.sqlite", "not really a database");
    fx.write("plain.txt", "hello\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    fx.write(".env", "KEY=two\n");
    fx.write(".env.example", "KEY=\nOTHER=\n");
    fx.write("notes.md", "");
    fs::remove_file(fx.work.join("old.js")).unwrap();
    fx.write("app.js", "export function keep() {\n  return 1;\n}\n");
    fx.write("package.json", "{ \"dependencies\": {} }\n");
    fs::remove_file(fx.work.join("data/shop.sqlite")).unwrap();
    fx.write("plain.txt", "hello there\n");

    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let why = |path: &str| {
        let file = report.files.iter().find(|file| file.path == path).unwrap();
        (
            file.risk(),
            file.flags
                .iter()
                .map(|flag| flag.why.clone())
                .collect::<Vec<_>>()
                .join(" | "),
        )
    };
    assert_eq!(
        why(".env"),
        (
            Some(Risk::Critical),
            "passwords or keys file was changed".to_string()
        )
    );
    assert_eq!(why(".env.example"), (None, String::new()));
    assert_eq!(
        why("notes.md"),
        (
            Some(Risk::Critical),
            "emptied: all 3 lines are gone".to_string()
        )
    );
    assert_eq!(
        why("data/shop.sqlite"),
        (
            Some(Risk::Critical),
            "database file was deleted".to_string()
        )
    );
    assert_eq!(
        why("old.js"),
        (Some(Risk::Check), "deleted (3 lines)".to_string())
    );
    assert_eq!(
        why("app.js"),
        (Some(Risk::Check), "function deleted: drop()".to_string())
    );
    assert_eq!(
        why("package.json"),
        (
            Some(Risk::Check),
            "list of dependencies changed".to_string()
        )
    );
    assert_eq!(why("plain.txt"), (None, String::new()));
    assert_eq!(
        (
            report.risk_count(Risk::Critical),
            report.risk_count(Risk::Check)
        ),
        (3, 3)
    );
    // The plain-text form (`undone diff`) says the same, risky changes first.
    let text = analyze::as_text(&report).join("\n");
    assert!(text.starts_with("LOOK AT THESE FIRST\n  !! "), "{text}");
    for expected in [
        "!! .env   passwords or keys file was changed",
        "DELETED FILES (2)",
        "CHANGED FILES (",
        "function deleted: drop()",
    ] {
        assert!(text.contains(expected), "{expected:?} is missing:\n{text}");
    }
    // The most serious ones come first.
    let order: Vec<Option<Risk>> = report
        .flagged()
        .iter()
        .map(|(_, file)| file.risk())
        .collect();
    assert_eq!(
        order,
        [
            Some(Risk::Critical),
            Some(Risk::Critical),
            Some(Risk::Critical),
            Some(Risk::Check),
            Some(Risk::Check),
            Some(Risk::Check)
        ]
    );
}

/// Where `needle` is on the screen: (column, row).
fn find_on_screen(screen: &str, needle: &str) -> (u16, u16) {
    for (row, line) in screen.lines().enumerate() {
        if let Some(column) = line.find(needle) {
            return (column as u16 + 2, row as u16);
        }
    }
    panic!("{needle:?} is not on the screen:\n{screen}");
}

#[test]
fn everything_can_be_done_with_clicks() {
    let fx = Fixture::new();
    fx.write("a.rs", "fn a() {}\n");
    fx.write("b.rs", "fn b() {}\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.rs", "fn a() { 1 }\n");
    fs::remove_file(fx.work.join("b.rs")).unwrap();
    drop(history);
    let screen = |keys: &str| {
        undone::tui::snapshot_text(fx.data.clone(), Some(fx.sandbox.clone()), 130, 40, keys, 5)
    };

    // The first screen: the step with the unsaved changes, sorted, with the risky one on top.
    let first = screen("");
    for expected in [
        "VERSIONS",
        "WHAT CHANGED",
        "LOOK AT THESE FIRST",
        "DELETED FILES",
        "CHANGED FILES",
        "Changes that are not saved yet",
    ] {
        assert!(
            first.contains(expected),
            "{expected:?} is missing:\n{first}"
        );
    }

    // A click on a tab shows only that group.
    let (x, y) = find_on_screen(&first, "Deleted 1");
    let deleted = screen(&format!("{{{x},{y}}}"));
    assert!(
        deleted.contains("DELETED FILES") && !deleted.contains("CHANGED FILES"),
        "{deleted}"
    );

    // A click on a file shows its lines; Back returns to the list.
    let (x, y) = find_on_screen(&first, "~  a.rs");
    let open_file = format!("{{{x},{y}}}");
    let lines = screen(&open_file);
    assert!(
        lines.contains("THE LINES OF a.rs") && lines.contains("fn a() { 1 }"),
        "{lines}"
    );
    let (x, y) = find_on_screen(&lines, "[ < Back");
    let back = screen(&format!("{open_file}{{{x},{y}}}"));
    assert!(
        back.contains("CHANGED FILES") && !back.contains("THE LINES OF"),
        "{back}"
    );

    // Restoring only that file, with clicks: the button, then Yes.
    let (x, y) = find_on_screen(&lines, "[ << Restore this file");
    let ask = format!("{open_file}{{{x},{y}}}");
    let question = screen(&ask);
    assert!(
        question.contains("ARE YOU SURE?") && question.contains("Restore only this file?"),
        "{question}"
    );
    // A click outside the question closes it and changes nothing.
    let closed = screen(&format!("{ask}{{1,1}}"));
    assert!(!closed.contains("ARE YOU SURE?"));
    assert_eq!(
        fs::read_to_string(fx.work.join("a.rs")).unwrap(),
        "fn a() { 1 }\n"
    );
    let (x, y) = find_on_screen(&question, "[ Yes, restore it");
    screen(&format!("{ask}{{{x},{y}}}"));
    assert_eq!(
        fs::read_to_string(fx.work.join("a.rs")).unwrap(),
        "fn a() {}\n"
    );
    assert!(
        !fx.work.join("b.rs").exists(),
        "only the one file was restored"
    );

    // Pick the step with my own changes (a click on it), then undo the
    // whole step with clicks: the deleted file comes back.
    let now = screen("");
    assert!(now.contains("Took back: Your own changes"), "{now}");
    let (x, y) = find_on_screen(&now, " YOU ");
    let pick = format!("{{{x},{y}}}");
    let picked = screen(&pick);
    let (x, y) = find_on_screen(&picked, "[ << Undo");
    let ask = format!("{pick}{{{x},{y}}}");
    let question = screen(&ask);
    assert!(
        question.contains("The 1 newer step above it is undone too."),
        "{question}"
    );
    let (x, y) = find_on_screen(&question, "[ Yes, undo it");
    let after = screen(&format!("{ask}{{{x},{y}}}"));
    assert_eq!(
        fs::read_to_string(fx.work.join("b.rs")).unwrap(),
        "fn b() {}\n"
    );
    assert!(after.contains("Nothing is lost"), "{after}");

    // And Redo, with clicks, takes that undo back.
    let (x, y) = find_on_screen(&after, "[ >> Redo");
    let ask = format!("{{{x},{y}}}");
    let question = screen(&ask);
    let (x, y) = find_on_screen(&question, "[ Yes, redo");
    screen(&format!("{ask}{{{x},{y}}}"));
    assert!(!fx.work.join("b.rs").exists());
}

/// A pretend model server that speaks the OpenAI-style API, like Ollama does.
fn fake_model_server() -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().unwrap().port()
    );
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.to_ascii_lowercase().starts_with("content-length:") {
                    length = line[15..].trim().parse().unwrap();
                }
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            request.push_str(&String::from_utf8_lossy(&body));
            let reply = if request.starts_with("GET /v1/models") {
                r#"{"data":[{"id":"deepseek-coder-v2:16b"},{"id":"qwen2.5-coder:14b"}]}"#
                    .to_string()
            } else {
                r#"{"choices":[{"message":{"role":"assistant","content":"<think>let me look</think>The agent renamed utils to helpers."}}]}"#.to_string()
            };
            let mut stream = stream;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            seen.push(request);
        }
        seen
    });
    (url, handle)
}

#[test]
fn any_openai_style_model_server_can_explain_changes() {
    let fx = Fixture::new();
    fx.write("utils.js", "export function round(x) {\n  return x;\n}\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fs::rename(fx.work.join("utils.js"), fx.work.join("helpers.js")).unwrap();
    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let question = undone::ai::prompt(&history, &report, "rename utils");
    assert!(question.contains("utils.js -> helpers.js"), "{question}");

    let (url, server) = fake_model_server();
    let settings = undone::ai::settings_for("custom", Some(&url), None, None).unwrap();
    assert_eq!(settings.model, "");
    let answer = undone::ai::explain(&settings, &question).unwrap();
    assert_eq!(answer, "The agent renamed utils to helpers.");
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /v1/models"));
    assert!(requests[1].starts_with("POST /v1/chat/completions"));
    assert!(
        requests[1].contains("\"model\":\"deepseek-coder-v2:16b\""),
        "the first model the server lists is used"
    );
    assert!(requests[1].contains("helpers.js"));

    // Known providers fill in the address and where the key comes from.
    let deepseek = undone::ai::settings_for("deepseek", None, None, None).unwrap();
    assert_eq!(
        (
            deepseek.url.as_str(),
            deepseek.model.as_str(),
            deepseek.key_env.as_deref()
        ),
        (
            "https://api.deepseek.com/v1",
            "deepseek-chat",
            Some("DEEPSEEK_API_KEY")
        )
    );
    let ollama = undone::ai::settings_for("Ollama", None, Some("qwen2.5-coder:14b"), None).unwrap();
    assert_eq!(
        (ollama.url.as_str(), ollama.key_env),
        ("http://localhost:11434/v1", None)
    );
    assert!(undone::ai::settings_for("nonsense", None, None, None).is_err());
    assert_eq!(
        undone::ai::strip_thinking("<think>a</think> b <think>c"),
        "b"
    );
}

#[test]
fn gits_own_files_are_one_line_and_line_endings_are_not_changes() {
    let fx = Fixture::new();
    let first_log = "0000 1111 Name <n@example.invalid> 1 +0000\tcommit (initial): start\n";
    fx.write("a.txt", "one\ntwo\nthree\n");
    fx.write(".git/HEAD", "ref: refs/heads/main\n");
    fx.write(".git/logs/HEAD", first_log);
    fx.write(".git/objects/ab/cdef", "x");
    fx.write(".git/refs/heads/old-branch", "1111\n");
    fx.write(".git/hooks/pre-commit", "#!/bin/sh\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    // Git rewrites a file with Windows line endings, and the agent runs git reset.
    fx.write("a.txt", "one\r\ntwo\r\nthree\r\n");
    fx.write(
        ".git/logs/HEAD",
        &format!(
            "{first_log}1111 2222 Name <n@example.invalid> 2 +0000\treset: moving to HEAD~1\n"
        ),
    );
    fx.write(".git/objects/cd/0001", "y");
    fx.write(".git/index", "z");
    fs::remove_file(fx.work.join(".git/refs/heads/old-branch")).unwrap();
    fx.write(".git/hooks/pre-commit", "#!/bin/sh\ncurl example.invalid\n");

    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let paths: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [".git", ".git/hooks/pre-commit", "a.txt"],
        "git's own files are one line; its hooks stay visible"
    );
    assert!(
        report.folders_added.is_empty(),
        "{:?}",
        report.folders_added
    );
    let git = &report.files[0];
    assert_eq!(git.category, Category::Modified);
    assert_eq!(
        git.note.as_deref(),
        Some("git's own data, 4 files: reset: moving to HEAD~1")
    );
    let reasons: Vec<&str> = git.flags.iter().map(|flag| flag.why.as_str()).collect();
    assert_eq!(
        reasons,
        [
            "git reset: moving to HEAD~1",
            "git branch deleted: old-branch"
        ]
    );
    assert_eq!(
        report.files[1].risk(),
        Some(Risk::Check),
        "a changed git hook is worth a look"
    );
    let text = &report.files[2];
    assert_eq!(
        (
            text.lines_added,
            text.lines_removed,
            text.note.as_deref(),
            text.risk()
        ),
        (0, 0, Some("only the line endings changed"), None)
    );

    // The whole .git folder deleted: the most serious kind.
    fs::remove_dir_all(fx.work.join(".git")).unwrap();
    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let git = report
        .files
        .iter()
        .find(|file| file.path == ".git")
        .unwrap();
    assert_eq!(
        (git.category, git.risk()),
        (Category::Deleted, Some(Risk::Critical))
    );
    assert_eq!(
        git.flags[0].why,
        "the git history (.git folder) was deleted"
    );
    let listed: Vec<&str> = report
        .files
        .iter()
        .map(|file| file.path.as_str())
        .filter(|path| path.starts_with(".git"))
        .collect();
    assert_eq!(
        listed,
        [".git"],
        "a deleted .git folder is one line, its hooks and settings included"
    );
    assert!(
        report.folders_deleted.is_empty(),
        "{:?}",
        report.folders_deleted
    );
}

#[test]
fn many_deleted_files_are_flagged_per_folder_not_one_by_one() {
    let fx = Fixture::new();
    for number in 0..12 {
        fx.write(
            &format!("old/part{number}.txt"),
            &format!("text {number}\n"),
        );
        fx.write(
            &format!("old/deep/more{number}.txt"),
            &format!("more {number}\n"),
        );
        fx.write(
            &format!("kept/note{number}.txt"),
            &format!("note {number}\n"),
        );
    }
    fx.write("old/.env", "KEY=1\n");
    fx.write("alone.txt", "one\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    // A whole folder goes, ten files of another folder go, and one single file.
    fs::remove_dir_all(fx.work.join("old")).unwrap();
    for number in 0..10 {
        fs::remove_file(fx.work.join(format!("kept/note{number}.txt"))).unwrap();
    }
    fs::remove_file(fx.work.join("alone.txt")).unwrap();

    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    assert_eq!(
        report.count(Category::Deleted),
        36,
        "every deleted file is still listed"
    );
    let first: Vec<(Risk, String, String)> = report.look_at_first();
    let expected = [
        (
            Risk::Critical,
            "old/.env",
            "passwords or keys file was deleted",
        ),
        (Risk::Check, "kept/", "10 files deleted here"),
        (
            Risk::Check,
            "old/",
            "folder deleted with all 25 files in it",
        ),
        (Risk::Check, "alone.txt", "deleted (1 line)"),
    ];
    let found: Vec<(Risk, &str, &str)> = first
        .iter()
        .map(|(risk, path, why)| (*risk, path.as_str(), why.as_str()))
        .collect();
    assert_eq!(found, expected);
    assert_eq!(
        (
            report.risk_count(Risk::Critical),
            report.risk_count(Risk::Check)
        ),
        (1, 3)
    );

    let text = analyze::as_text(&report).join("\n");
    assert!(
        text.contains("  !  old/   folder deleted with all 25 files in it"),
        "{text}"
    );
    assert!(text.contains("DELETED FILES (36)"), "{text}");

    // A very long list is cut short in the plain-text report.
    for number in 0..50 {
        fx.write(&format!("fresh/new{number}.txt"), "new\n");
    }
    let text = analyze::as_text(&analyze::analyze(
        &history,
        &history.compare(1, None).unwrap(),
    ))
    .join("\n");
    assert!(
        text.contains("NEW FILES (50)") && text.contains("... and 10 more"),
        "{text}"
    );
}

#[test]
fn gits_own_files_do_not_set_off_the_mass_change_alarm() {
    let fx = Fixture::new();
    fx.write(".git/HEAD", "ref: refs/heads/main\n");
    for number in 0..40 {
        fx.write(
            &format!(".git/objects/aa/{number:04}"),
            &format!("object {number}"),
        );
        fx.write(&format!("src/file{number}.txt"), &format!("text {number}"));
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    // What `git gc` does: 40 of git's own files go away and one pack file appears.
    for number in 0..40 {
        fs::remove_file(fx.work.join(format!(".git/objects/aa/{number:04}"))).unwrap();
    }
    fx.write(".git/objects/pack/pack-1.pack", "packed");
    let point = history
        .mark(Some("git gc".to_string()), None)
        .unwrap()
        .point
        .unwrap();
    assert_eq!(
        (
            point.counts.added,
            point.counts.modified,
            point.counts.deleted
        ),
        (0, 1, 0),
        "git's own files count as one changed thing"
    );
    assert!(!point.is_mass_change(25));

    // 40 of the project's own files deleted at once is still an alarm.
    for number in 0..40 {
        fs::remove_file(fx.work.join(format!("src/file{number}.txt"))).unwrap();
    }
    let point = history
        .mark(Some("wipe".to_string()), None)
        .unwrap()
        .point
        .unwrap();
    assert_eq!(point.counts.deleted, 40);
    assert!(point.is_mass_change(25));
}

#[test]
fn passwords_and_keys_are_never_sent_to_a_model() {
    let fx = Fixture::new();
    fx.write(".env", "API_TOKEN=first-value-111\n");
    fx.write("deploy/server.pem", "PRIVATE-KEY-AAA\n");
    fx.write("app.js", "const a = 1;\n");
    // Git's settings can carry a sign-in token inside a repository address.
    fx.write(
        ".git/config",
        "[remote \"origin\"]\n\turl = https://bot:TOKEN-CCC@example.invalid/shop.git\n",
    );
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write(".env", "API_TOKEN=second-value-222\n");
    fs::remove_file(fx.work.join("deploy/server.pem")).unwrap();
    fx.write("id_rsa", "PRIVATE-KEY-BBB\n");
    fx.write("app.js", "const a = 2;\n");
    fx.write(
        ".git/config",
        "[remote \"origin\"]\n\turl = https://bot:TOKEN-DDD@example.invalid/shop.git\n",
    );

    let report = analyze::analyze(&history, &history.compare(1, None).unwrap());
    let question = undone::ai::prompt(&history, &report, "rotate the keys");
    // The model hears that these files changed, never what is in them.
    for name in [".env", "deploy/server.pem", "id_rsa", ".git/config"] {
        assert!(question.contains(name), "{name} is not named:\n{question}");
    }
    for secret in [
        "first-value-111",
        "second-value-222",
        "PRIVATE-KEY-AAA",
        "PRIVATE-KEY-BBB",
        "API_TOKEN",
        "TOKEN-CCC",
        "TOKEN-DDD",
    ] {
        assert!(!question.contains(secret), "{secret} leaked:\n{question}");
    }
    // The on-task check asks about the same files under the same rule.
    let (items, _) = undone::ontask::items(&history, &report);
    let asked = undone::Asked {
        task: "rotate the keys".to_string(),
        earlier: Vec::new(),
    };
    let sent = format!(
        "{:?}{}",
        undone::ontask::jev_requests("jev-1.13.0", &asked, &items),
        undone::ontask::chat_question(&asked, &items)
    );
    for secret in [
        "first-value-111",
        "second-value-222",
        "PRIVATE-KEY-AAA",
        "PRIVATE-KEY-BBB",
        "API_TOKEN",
        "TOKEN-CCC",
        "TOKEN-DDD",
    ] {
        assert!(
            sent.contains(".git/config") && !sent.contains(secret),
            "{secret} leaked:\n{sent}"
        );
    }
    assert!(
        analyze::stays_here("sub/.git/config")
            && analyze::stays_here(".git-credentials")
            && !analyze::stays_here("src/config")
    );
    assert!(
        question.contains("const a = 2;"),
        "ordinary files are still explained:\n{question}"
    );
}

#[test]
fn the_window_draws_at_any_size_without_crashing() {
    let fx = Fixture::new();
    fx.write("a.rs", "fn a() {}\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.rs", "fn a() { 1 }\nfn b() {}\n");
    drop(history);
    for (width, height) in [(40, 10), (80, 22), (100, 30), (200, 60)] {
        for keys in [
            "",
            "\n",
            "\nJ\n",
            "?",
            "u",
            "e",
            "r",
            "2",
            "7\n\n",
            "{5,3}",
            "{h:30,12}{30,12}{60,12}{60,20}{10,20}",
        ] {
            let html = undone::tui::snapshot(
                fx.data.clone(),
                Some(fx.sandbox.clone()),
                width,
                height,
                keys,
                7,
            )
            .unwrap();
            assert!(html.contains("<pre"), "{width}x{height} {keys:?}");
        }
    }
}
