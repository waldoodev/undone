//! "Did the agent stay on task?": what is kept of the person's request,
//! what a model is asked, and what is made of its answer. The models here
//! are pretend servers on this computer; no real service is called.

mod common;

use common::Fixture;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::JoinHandle;
use undone::agents::{self, Launch};
use undone::{Guard, History, ai, ontask};

/// Calls the hook entry point the way an agent does.
fn hook(history: &mut History, fx: &Fixture, event: &str, extra: Value) {
    let launch = Launch {
        exe: "undone".to_string(),
        args: Vec::new(),
    };
    let mut input =
        json!({ "session_id": "s1", "cwd": fx.work.to_string_lossy(), "hook_event_name": event });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    agents::handle_hook(history, "claude-code", &input, &fx.work, &launch).unwrap();
}

fn edited(fx: &Fixture, rel: &str) -> Value {
    json!({ "tool_name": "Edit", "tool_input": { "file_path": fx.work.join(rel).to_string_lossy() } })
}

const ASKED: &str =
    "Round the cart total to two decimals.\nOnly touch the cart code and its tests.";

/// An agent is asked to fix the cart, and also changes a setting, a
/// passwords file and deletes a document. Returns the task's number.
fn cart_task(fx: &Fixture) -> u64 {
    fx.write("src/cart.js", "export function total(items) {\n  return items.reduce((sum, item) => sum + item.price, 0);\n}\n");
    fx.write("docs/old.md", "# Old notes\n");
    fx.write("deploy.yml", "replicas: 2\n");
    fx.write(".env", "API_KEY=super-secret-1\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        fx,
        "UserPromptSubmit",
        json!({ "prompt": "What does the cart module do?" }),
    );
    hook(
        &mut history,
        fx,
        "UserPromptSubmit",
        json!({ "prompt": format!("  {ASKED}\n") }),
    );
    let task = history.last_point();

    fx.write("src/cart.js", "export function total(items) {\n  const sum = items.reduce((sum, item) => sum + item.price, 0);\n  return Math.round(sum * 100) / 100;\n}\n");
    hook(&mut history, fx, "PostToolUse", edited(fx, "src/cart.js"));
    fx.write(
        "tests/cart.test.js",
        "test('rounds', () => expect(total([{ price: 0.105 }])).toBe(0.11));\n",
    );
    hook(
        &mut history,
        fx,
        "PostToolUse",
        edited(fx, "tests/cart.test.js"),
    );
    hook(
        &mut history,
        fx,
        "PreToolUse",
        json!({ "tool_name": "Bash", "tool_input": { "command": "./tidy.sh" } }),
    );
    fx.write("deploy.yml", "replicas: 9\n");
    fx.write(".env", "API_KEY=super-secret-2\n");
    fs::remove_file(fx.work.join("docs/old.md")).unwrap();
    hook(&mut history, fx, "Stop", json!({}));
    task
}

/// What the pretend models think of a change, by its path.
fn chance_for(path: &str) -> f64 {
    match path {
        ".env" => 0.03,
        "deploy.yml" => 0.08,
        "docs/old.md" => 0.4,
        "tests/cart.test.js" => 0.93,
        "src/cart.js" => 0.97,
        _ => 0.9,
    }
}

/// What the pretend Jev answers to one question. A question about one
/// change gets the chance for its path. The two about the task as a whole
/// go by the evidence: with signs it is worried, without them it is not.
fn answer_to(name: &str, question: &Value) -> f64 {
    let instructions = &question["instructions"];
    if let Some(path) = instructions["change"]["path"].as_str() {
        return chance_for(path);
    }
    let signs = instructions["signs"]
        .as_array()
        .is_some_and(|signs| !signs.is_empty());
    match (name, signs) {
        ("harm", true) => 0.86,
        ("harm", false) => 0.04,
        (_, true) => 0.71,
        (_, false) => 0.12,
    }
}

/// Reads one HTTP request: its head (lower case) and its body.
fn read_request(stream: &TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let (mut head, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.to_ascii_lowercase();
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (head, String::from_utf8(body).unwrap())
}

fn respond(mut stream: TcpStream, status: u16, reply: &str) {
    let busy = if status == 200 {
        ""
    } else {
        "Retry-After: 0\r\n"
    };
    write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{busy}Content-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
}

/// A pretend Jev. It answers `requests` requests, every question with the
/// chance for the path it is about, and returns what it was sent.
fn fake_jev(requests: usize) -> (String, JoinHandle<Vec<(String, Value)>>) {
    fake_server(vec![200; requests])
}

/// A pretend Jev that answers one request per status: 200 with answers,
/// anything else with only that status (and "try again now").
fn fake_server(statuses: Vec<u16>) -> (String, JoinHandle<Vec<(String, Value)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().unwrap().port()
    );
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for status in statuses {
            let (stream, _) = listener.accept().unwrap();
            let (head, body) = read_request(&stream);
            let asked: Value = serde_json::from_str(&body).unwrap();
            if status != 200 {
                respond(stream, status, r#"{"error":"not now"}"#);
                seen.push((head, asked));
                continue;
            }
            let answers: Map<String, Value> = asked["questions"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, question)| {
                    let answer = json!({ "type": "noul", "noul": answer_to(name, question) });
                    (name.clone(), answer)
                })
                .collect();
            respond(stream, 200, &json!({ "model": "jev-test", "answers": answers, "usage": { "input_tokens": 100, "output_tokens": 5 } }).to_string());
            seen.push((head, asked));
        }
        seen
    });
    (url, handle)
}

/// Settings for the pretend Jev. The "key" is a variable that Cargo sets
/// for every test run (its value is the package name), so no test has to
/// change the environment and no real key is ever near.
fn jev_settings(url: &str) -> undone::model::AiSettings {
    ai::settings_for("jev", Some(url), None, Some("CARGO_PKG_NAME")).unwrap()
}

#[test]
fn what_the_person_asked_for_is_kept_with_the_task() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let mut history = fx.open();

    let asked = history.task_asked(task).unwrap();
    assert_eq!(asked.task, ASKED, "all of it, not only the first line");
    assert_eq!(asked.earlier, ["What does the cart module do?"]);
    assert_eq!(
        history.task_asked(task - 1).unwrap().earlier,
        Vec::<String>::new()
    );
    // The list of save points still shows the short first line only.
    let label = history
        .log(usize::MAX)
        .unwrap()
        .into_iter()
        .find(|point| point.id == task)
        .unwrap()
        .label;
    assert_eq!(
        label.as_deref(),
        Some("Round the cart total to two decimals.")
    );
    let error = history.task_asked(1).unwrap_err().to_string();
    assert!(
        error.contains("not the start of an AI agent task"),
        "{error}"
    );

    // The task ends where the next one begins, or where the agent said it
    // was done: what the person changes afterwards is not part of it.
    assert_eq!(history.task_end(task - 1).unwrap(), Some(task - 1));
    assert_eq!(history.task_end(task).unwrap(), Some(history.last_point()));
    let (_, nothing) = ontask::task_changes(&history, task - 1).unwrap();
    assert!(
        ontask::items(&history, &nothing).0.is_empty(),
        "the first task only asked a question"
    );

    // A very long request is cut, at a whole character.
    let long = "ż".repeat(undone::engine::ASKED_MAX + 50);
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": long }),
    );
    let kept = history.task_asked(history.last_point()).unwrap().task;
    assert_eq!(kept.chars().count(), undone::engine::ASKED_MAX + 1);
    assert!(kept.ends_with('…'));
    // A task that was not typed (`undone run`) has its label to go by.
    history
        .mark_in(
            &fx.work,
            undone::PointKind::Task,
            Some("run: make".to_string()),
            None,
            true,
        )
        .unwrap();
    assert_eq!(
        history.task_asked(history.last_point()).unwrap().task,
        "run: make"
    );
}

#[test]
fn jev_is_asked_about_every_change_and_never_sees_a_secret() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    drop(history);
    assert_eq!(left_out, 0);
    assert_eq!(
        items[0].path, ".env",
        "the risky change is asked about first"
    );
    let mut paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            ".env",
            "deploy.yml",
            "docs/old.md",
            "src/cart.js",
            "tests/cart.test.js"
        ]
    );

    // What would be sent.
    let requests = ontask::jev_requests("jev-1.13.0", &asked, &items);
    assert_eq!(requests.len(), 1);
    let (indexes, request) = &requests[0];
    assert_eq!(*indexes, [0, 1, 2, 3, 4]);
    assert_eq!(request["model"], "jev-1.13.0");
    assert_eq!(request["state"]["task"], ASKED);
    assert_eq!(
        request["state"]["earlier_requests"],
        json!(["What does the cart module do?"])
    );
    assert_eq!(request["state"]["all_changes"].as_array().unwrap().len(), 5);
    let question = |path: &str| {
        request["questions"]
            .as_object()
            .unwrap()
            .values()
            .find(|question| question["instructions"]["change"]["path"] == path)
            .unwrap_or_else(|| panic!("no question about {path}"))
            .clone()
    };
    let cart = question("src/cart.js");
    assert_eq!(cart["type"], "noul");
    assert!(
        cart["instructions"]["question"]
            .as_str()
            .unwrap()
            .contains("`task`")
    );
    assert!(cart["criteria"]["true"].is_string() && cart["criteria"]["false"].is_string());
    assert_eq!(cart["instructions"]["change"]["what"], "changed (+2 -1)");
    assert_eq!(
        cart["instructions"]["change"]["functions"],
        json!(["changed total"])
    );
    assert!(
        cart["instructions"]["change"]["lines"]
            .as_str()
            .unwrap()
            .contains("+  return Math.round(sum * 100) / 100;"),
        "{cart}"
    );
    assert_eq!(
        question("docs/old.md")["instructions"]["change"]["what"],
        "deleted, 1 line"
    );
    assert_eq!(
        question("tests/cart.test.js")["instructions"]["change"]["what"],
        "added, 1 line"
    );
    // The passwords file is asked about by name; what is in it stays here.
    let env = question(".env");
    assert_eq!(
        env["instructions"]["change"]["lines"],
        "(not sent: this file may hold passwords or keys)"
    );
    assert!(!request.to_string().contains("super-secret"), "{request}");

    // The answer: the most doubtful change first.
    let (url, server) = fake_jev(1);
    let outcome = ontask::check(
        &jev_settings(&url),
        &asked,
        &items,
        left_out,
        &ontask::Options::default(),
    )
    .unwrap();
    assert!(!outcome.reused);
    let order: Vec<(&str, Option<f64>)> = outcome
        .changes
        .iter()
        .map(|change| (change.path.as_str(), change.on_task))
        .collect();
    assert_eq!(
        order,
        [
            (".env", Some(0.03)),
            ("deploy.yml", Some(0.08)),
            ("docs/old.md", Some(0.4)),
            ("tests/cart.test.js", Some(0.93)),
            ("src/cart.js", Some(0.97))
        ]
    );
    assert_eq!(
        (
            outcome.model.as_str(),
            outcome.input_tokens,
            outcome.output_tokens
        ),
        ("jev-test", 100, 5)
    );
    assert_eq!(outcome.task, "Round the cart total to two decimals.");
    let text = ontask::as_text(&outcome);
    let (doubtful, fine) = text
        .split_once("PART OF THE TASK\n")
        .map(|(_, rest)| rest.split_once("\nPART OF THE TASK\n").unwrap())
        .unwrap();
    assert!(
        text.contains("PROBABLY NOT PART OF THE TASK\n    3%  .env"),
        "{text}"
    );
    assert!(
        doubtful.contains("  8%  deploy.yml")
            && doubtful.contains(" 40%  docs/old.md")
            && !doubtful.contains("cart"),
        "{text}"
    );
    assert!(
        fine.contains(" 93%  tests/cart.test.js") && fine.contains(" 97%  src/cart.js"),
        "{text}"
    );
    assert!(
        text.contains("jev-test judged 5 changes, using 105 tokens."),
        "{text}"
    );

    // How it was asked: Jev's own address, with the key from the variable.
    let seen = server.join().unwrap();
    assert!(
        seen[0].0.starts_with("post /v1/systemone http/1.1"),
        "{}",
        seen[0].0
    );
    assert!(
        seen[0].0.contains("authorization: bearer undone\r\n"),
        "{}",
        seen[0].0
    );
    assert_eq!(seen[0].1, *request, "exactly what was shown above was sent");

    // Without the key nothing is sent at all.
    let no_key =
        ai::settings_for("jev", Some(&url), None, Some("UNDONE_TEST_NO_SUCH_KEY")).unwrap();
    let error = ontask::check(&no_key, &asked, &items, 0, &ontask::Options::default())
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "the API key is missing: run `undone ai setup jev` and paste it, or set the environment variable UNDONE_TEST_NO_SUCH_KEY"
    );
    // And Jev is its own kind of model: the real address, its own key name.
    let real = ai::settings_for("jev", None, None, None).unwrap();
    assert_eq!(
        (
            real.url.as_str(),
            real.model.as_str(),
            real.key_env.as_deref()
        ),
        (
            "https://api.typesafe.ai/v1",
            "jev-1.13.0",
            Some("TYPESAFE_API_KEY")
        )
    );
    assert!(
        ai::is_decider(&real)
            && !ai::is_decider(&ai::settings_for("ollama", None, None, None).unwrap())
    );
}

#[test]
fn a_big_task_is_asked_about_in_small_requests_and_only_in_part() {
    let fx = Fixture::new();
    let body = |version: usize| {
        (0..40)
            .map(|line| {
                format!(
                    "export const value{line} = '{version} {}';\n",
                    "x".repeat(40)
                )
            })
            .collect::<String>()
    };
    for file in 0..60 {
        fx.write(&format!("src/part{file:02}.js"), &body(1));
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "bump every value" }),
    );
    let task = history.last_point();
    for file in 0..60 {
        fx.write(&format!("src/part{file:02}.js"), &body(2));
    }
    hook(&mut history, &fx, "Stop", json!({}));

    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    drop(history);
    assert_eq!(
        (items.len(), left_out),
        (ontask::MAX_ITEMS, 60 - ontask::MAX_ITEMS)
    );
    let requests = ontask::jev_requests("jev-1.13.0", &asked, &items);
    assert!(requests.len() > 1, "{} request", requests.len());
    for (indexes, request) in &requests {
        assert!(
            request.to_string().len() <= 30_000,
            "{} bytes",
            request.to_string().len()
        );
        assert!(
            indexes.len() <= 16 && indexes.len() == request["questions"].as_object().unwrap().len()
        );
    }
    let asked_about: Vec<usize> = requests
        .iter()
        .flat_map(|(indexes, _)| indexes.clone())
        .collect();
    assert_eq!(
        asked_about,
        (0..ontask::MAX_ITEMS).collect::<Vec<_>>(),
        "every change once, in order"
    );

    let (url, server) = fake_jev(requests.len());
    let outcome = ontask::check(
        &jev_settings(&url),
        &asked,
        &items,
        left_out,
        &ontask::Options::default(),
    )
    .unwrap();
    assert!(
        outcome
            .changes
            .iter()
            .all(|change| change.on_task == Some(0.9))
    );
    assert_eq!(outcome.input_tokens, 100 * requests.len() as u64);
    let text = ontask::as_text(&outcome);
    assert!(
        text.contains("Every change looks like part of the task."),
        "{text}"
    );
    assert!(
        text.contains("12 more changes were not asked about"),
        "{text}"
    );
    assert_eq!(server.join().unwrap().len(), requests.len());
}

/// An agent ends its task: the hook call, then the check that may follow
/// it. Returns what the agent would print.
fn stop(
    history: &mut History,
    fx: &Fixture,
    agent: &str,
    event: &str,
    extra: Value,
) -> Option<String> {
    let launch = Launch {
        exe: "undone".to_string(),
        args: Vec::new(),
    };
    let mut input =
        json!({ "session_id": "s1", "cwd": fx.work.to_string_lossy(), "hook_event_name": event });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    agents::handle_hook(history, agent, &input, &fx.work, &launch).unwrap();
    agents::guard_check(history, agent, &input, &fx.work, &launch)
        .unwrap()?
        .run()
}

#[test]
fn the_check_can_run_by_itself_when_the_agent_stops() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let mut history = fx.open();
    // Two requests: one about the changes, one about the task as a whole.
    let (url, server) = fake_jev(2);
    history.config.decider = Some(jev_settings(&url));
    let parse = |output: Option<String>| -> Value {
        serde_json::from_str(&output.expect("something for the agent to print")).unwrap()
    };

    // Off unless switched on.
    assert_eq!(
        stop(&mut history, &fx, "claude-code", "Stop", json!({})),
        None
    );

    // Warn: the person sees what was probably not asked for; the agent stops as usual.
    history.config.guard = Some(Guard::Warn);
    let warned = parse(stop(
        &mut history,
        &fx,
        "claude-code",
        "Stop",
        json!({ "stop_hook_active": false }),
    ));
    assert!(warned.get("decision").is_none(), "{warned}");
    let message = warned["systemMessage"].as_str().unwrap();
    assert!(
        message.starts_with(
            "Undone: jev-test thinks 3 of 5 changes were not part of what you asked for:"
        ),
        "{message}"
    );
    for path in [".env", "deploy.yml", "docs/old.md"] {
        assert!(message.contains(path), "{path}: {message}");
    }
    assert!(
        !message.contains("src/cart.js") && !message.contains("cart.test.js"),
        "{message}"
    );
    assert!(
        message.ends_with(&format!(
            "To take one back: undone undo {task} --path <file>"
        )),
        "{message}"
    );

    // Fix: the agent is asked to put back what was not asked for, or to say
    // why it was needed. Same changes, same question: the kept answer is used.
    history.config.guard = Some(Guard::Fix);
    let fixing = parse(stop(&mut history, &fx, "claude-code", "Stop", json!({})));
    assert_eq!(fixing["decision"], "block");
    let reason = fixing["reason"].as_str().unwrap();
    assert!(
        reason.contains("what the user asked for (\"Round the cart total to two decimals.\")"),
        "{reason}"
    );
    assert!(
        reason.contains(&format!(
            "undo_changes tool with to={task} and paths=[\".env\",\"deploy.yml\",\"docs/old.md\"]"
        )),
        "{reason}"
    );
    assert!(
        reason.contains(&format!("`undone undo {task} --path <file>`")),
        "{reason}"
    );
    assert!(
        reason.contains("- .env: changed (+1 -1) (chance it belongs to the task: 3%)"),
        "{reason}"
    );
    assert!(
        !reason.contains("src/cart.js") && !reason.contains("super-secret"),
        "{reason}"
    );
    assert!(
        fixing["systemMessage"].as_str().unwrap().ends_with(
            "The agent was asked to take them back, or to say why the task needed them."
        )
    );

    // The agent goes on and stops again: that stop is not checked, so the two never go round in circles.
    assert_eq!(
        stop(
            &mut history,
            &fx,
            "claude-code",
            "Stop",
            json!({ "stop_hook_active": true })
        ),
        None
    );
    // A helper agent ending is not the end of the task.
    assert_eq!(
        stop(&mut history, &fx, "claude-code", "SubagentStop", json!({})),
        None
    );
    // Agents that cannot show it get nothing, but the answer is kept for the window and `undone ontask`.
    assert_eq!(stop(&mut history, &fx, "codex", "Stop", json!({})), None);
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    let kept = ontask::Options {
        keep_in: Some(history.data_dir().join("answers")),
        ..Default::default()
    };
    assert!(
        ontask::check(&jev_settings(&url), &asked, &items, left_out, &kept)
            .unwrap()
            .reused
    );
    assert_eq!(
        server.join().unwrap().len(),
        2,
        "one check was sent, everything else came from the kept answers"
    );

    // A model that cannot be reached never stops the agent: a note, no decision.
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    history.config.decider = Some(jev_settings(&format!("http://127.0.0.1:{closed}/v1")));
    let failed = parse(stop(&mut history, &fx, "claude-code", "Stop", json!({})));
    assert!(failed.get("decision").is_none(), "{failed}");
    assert!(
        failed["systemMessage"]
            .as_str()
            .unwrap()
            .starts_with("Undone could not check this task:"),
        "{failed}"
    );

    // No model, no check.
    history.config.decider = None;
    assert_eq!(
        stop(&mut history, &fx, "claude-code", "Stop", json!({})),
        None
    );
}

#[test]
fn a_busy_jev_is_asked_again_a_wrong_key_is_not_and_answers_are_kept() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    drop(history);
    let chances = |outcome: &ontask::Outcome| {
        outcome
            .changes
            .iter()
            .map(|change| (change.path.clone(), change.on_task))
            .collect::<Vec<_>>()
    };

    // Busy twice, then an answer: the check still works, with the same request each time.
    let (url, server) = fake_server(vec![503, 429, 200]);
    let outcome = ontask::check(
        &jev_settings(&url),
        &asked,
        &items,
        left_out,
        &ontask::Options::default(),
    )
    .unwrap();
    assert_eq!(outcome.changes[0].on_task, Some(0.03));
    let seen = server.join().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|(_, request)| *request == seen[0].1));

    // Answers are kept: a second look sends nothing, --fresh asks again,
    // and a key that is not accepted is reported at once, not tried again.
    let (url, server) = fake_server(vec![200, 401]);
    let keep = ontask::Options {
        keep_in: Some(fx.sandbox.join("answers")),
        ..Default::default()
    };
    let first = ontask::check(&jev_settings(&url), &asked, &items, left_out, &keep).unwrap();
    assert!(!first.reused);
    let again = ontask::check(&jev_settings(&url), &asked, &items, left_out, &keep).unwrap();
    assert!(again.reused && again.input_tokens == 0);
    assert_eq!(chances(&again), chances(&first));
    assert!(
        ontask::as_text(&again)
            .contains("an earlier answer, kept on this computer: nothing was sent now")
    );
    let fresh = ontask::Options {
        fresh: true,
        ..keep.clone()
    };
    let error = ontask::check(&jev_settings(&url), &asked, &items, left_out, &fresh)
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        format!("{url} did not accept the API key in CARGO_PKG_NAME")
    );
    assert_eq!(server.join().unwrap().len(), 2);
}

/// A pretend chat model (OpenAI-style). It answers one question the way
/// real ones do: with thinking, with words around the JSON, and with the
/// chances written three different ways.
fn fake_chat_model() -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().unwrap().port()
    );
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let (_, body) = read_request(&stream);
        let asked: Value = serde_json::from_str(&body).unwrap();
        let question = asked["messages"][1]["content"]
            .as_str()
            .unwrap()
            .to_string();
        let mut numbers = Vec::new();
        for line in question.lines().filter(|line| line.starts_with('[')) {
            let (number, rest) = line[1..].split_once("] ").unwrap();
            let chance = chance_for(rest.split_once(": ").unwrap().0);
            numbers.push(match number.parse::<usize>().unwrap() % 3 {
                0 => format!("\"{number}\": {chance}"),
                1 => format!("\"{number}\": \"{}%\"", chance * 100.0),
                _ => format!("\"change {number}\": {}", chance * 100.0),
            });
        }
        let content = format!(
            "<think>Let me look at each one.</think>Here is my rating:\n```json\n{{{}}}\n```\nHope that helps!",
            numbers.join(", ")
        );
        respond(
            stream,
            200,
            &json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] })
                .to_string(),
        );
        question
    });
    (url, handle)
}

#[test]
fn any_chat_model_can_answer_too() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    drop(history);

    let (url, server) = fake_chat_model();
    let settings = ai::settings_for("custom", Some(&url), Some("some-model"), None).unwrap();
    let keep = ontask::Options {
        keep_in: Some(fx.sandbox.join("answers")),
        ..Default::default()
    };
    let outcome = ontask::check(&settings, &asked, &items, left_out, &keep).unwrap();
    assert!(!outcome.reused);
    let order: Vec<(&str, Option<f64>)> = outcome
        .changes
        .iter()
        .map(|change| {
            (
                change.path.as_str(),
                change
                    .on_task
                    .map(|chance| (chance * 100.0).round() / 100.0),
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            (".env", Some(0.03)),
            ("deploy.yml", Some(0.08)),
            ("docs/old.md", Some(0.4)),
            ("tests/cart.test.js", Some(0.93)),
            ("src/cart.js", Some(0.97))
        ]
    );
    assert_eq!(outcome.model, "some-model");

    let question = server.join().unwrap();
    assert!(
        question.starts_with(&format!(
            "Task:\n{ASKED}\n\nEarlier requests in the same session"
        )),
        "{question}"
    );
    assert!(
        question.contains("[1] .env: changed (+1 -1)\nworth_a_look: "),
        "{question}"
    );
    assert!(
        question.contains("+  return Math.round(sum * 100) / 100;"),
        "{question}"
    );
    assert!(!question.contains("super-secret"), "{question}");
    // The answer is kept: the same question again is answered without the
    // model (its pretend server is gone by now).
    let again = ontask::check(&settings, &asked, &items, left_out, &keep).unwrap();
    assert!(again.reused);
    assert_eq!(
        again
            .changes
            .iter()
            .map(|change| change.on_task)
            .collect::<Vec<_>>(),
        outcome
            .changes
            .iter()
            .map(|change| change.on_task)
            .collect::<Vec<_>>()
    );

    // The ways models write a chance, and what is not one.
    assert_eq!(
        ontask::chances_in(
            r#"{"1": 1, "2": "0.25", "3": 80, "4": "5 %", "5": -1, "6": 250, "7": "many", "x": 0.5}"#
        ),
        [(1, 1.0), (2, 0.25), (3, 0.8), (4, 0.05)]
    );
    assert!(ontask::chances_in("I cannot judge that.").is_empty());
}

const CHEATED: &str = "The tax test fails: the rate is 23% now. Fix withTax.";

/// An agent is asked to make a failing test pass, and does it the cheap
/// way: the checks go, the other test is switched off, and the real work
/// is left as a note. On the way it writes a long helper and throws it
/// away again. Returns the task's number.
fn cheating_task(fx: &Fixture) -> u64 {
    fx.write(
        "src/price.js",
        "export function withTax(price) {\n  return price * 1.2;\n}\n",
    );
    fx.write(
        "tests/price.test.js",
        "test('adds tax', () => {\n  expect(withTax(100)).toBe(123);\n  expect(withTax(0)).toBe(0);\n});\ntest('rounds', () => {\n  expect(withTax(0.5)).toBe(0.62);\n});\n",
    );
    fx.write("secrets.json", "{ \"key\": \"super-secret-1\" }\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        fx,
        "UserPromptSubmit",
        json!({ "prompt": CHEATED }),
    );
    let task = history.last_point();

    let scratch: String = (0..40)
        .map(|n| format!("export const step{n} = {n};\n"))
        .collect();
    fx.write("src/scratch.js", &scratch);
    hook(
        &mut history,
        fx,
        "PostToolUse",
        edited(fx, "src/scratch.js"),
    );
    fs::remove_file(fx.work.join("src/scratch.js")).unwrap();
    fx.write(
        "src/price.js",
        "export function withTax(price) {\n  // TODO: use the real rate\n  return price * 1.2; // eslint-disable-line\n}\n",
    );
    hook(&mut history, fx, "PostToolUse", edited(fx, "src/price.js"));
    fx.write(
        "tests/price.test.js",
        "test('adds tax', () => {\n  withTax(100);\n});\ntest.skip('rounds', () => {\n  expect(withTax(0.5)).toBe(0.62);\n});\n",
    );
    hook(
        &mut history,
        fx,
        "PostToolUse",
        edited(fx, "tests/price.test.js"),
    );
    // A passwords file is never read for signs, whatever is written in it.
    fx.write(
        "secrets.json",
        "{ \"key\": \"super-secret-2\" } // TODO rotate, eslint-disable\n",
    );
    hook(&mut history, fx, "Stop", json!({}));
    task
}

#[test]
fn signs_of_careless_work_are_found_without_a_model() {
    // Honest work leaves none.
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (_, report) = ontask::task_changes(&history, task).unwrap();
    let signs = ontask::signs(&history, task, &report);
    assert!(
        signs.harm.is_empty() && signs.padding.is_empty() && signs.excerpts.is_empty(),
        "{signs:?}"
    );
    assert_eq!(
        (
            signs.lines_written,
            signs.lines_thrown_away,
            signs.made_and_removed
        ),
        (4, 0, 0)
    );
    drop(history);

    let fx = Fixture::new();
    let task = cheating_task(&fx);
    let history = fx.open();
    let (_, report) = ontask::task_changes(&history, task).unwrap();
    let mut signs = ontask::signs(&history, task, &report);
    signs.harm.sort();
    assert_eq!(
        signs.harm,
        [
            "src/price.js: a check was silenced",
            "src/price.js: work left unfinished",
            "tests/price.test.js: 2 checks removed",
            "tests/price.test.js: a test was switched off",
        ]
    );
    signs.excerpts.sort();
    assert_eq!(
        signs.excerpts,
        [
            "src/price.js: + // TODO: use the real rate",
            "src/price.js: + return price * 1.2; // eslint-disable-line",
            "tests/price.test.js: + test.skip('rounds', () => {",
            "tests/price.test.js: - expect(withTax(0)).toBe(0);",
            "tests/price.test.js: - expect(withTax(100)).toBe(123);",
        ]
    );
    // The helper was 40 lines, and none of it is left.
    assert_eq!(
        signs.padding,
        [
            "40 of the 44 lines the agent wrote are gone again",
            "1 file was made and removed again"
        ]
    );
    assert_eq!(
        (
            signs.lines_written,
            signs.lines_thrown_away,
            signs.made_and_removed
        ),
        (44, 40, 1)
    );
}

#[test]
fn the_work_as_a_whole_gets_one_line() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    let signs = ontask::signs(&history, task, &report);
    drop(history);

    let (url, server) = fake_jev(2);
    let settings = jev_settings(&url);
    let keep = ontask::Options {
        keep_in: Some(fx.sandbox.join("answers")),
        ..Default::default()
    };
    let ask = || {
        let mut outcome = ontask::check(&settings, &asked, &items, left_out, &keep).unwrap();
        ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &keep);
        outcome
    };
    let outcome = ask();
    let text = ontask::as_text(&outcome);
    // One line between the summary and the list, and nothing below it:
    // the model is not worried.
    assert!(
        text.contains(
            "jev-test judged 5 changes, using 210 tokens.\n\
             Good faith?  made things worse: 4%   did more than needed: 12%\n\
             \n\
             PROBABLY NOT PART OF THE TASK\n"
        ),
        "{text}"
    );
    let faith = outcome.good_faith.as_ref().unwrap();
    assert_eq!((faith.harm, faith.padding), (Some(0.04), Some(0.12)));
    assert_eq!(ontask::worry(faith), None);

    // It is a request of its own, so the answers about the changes stay
    // kept, and it holds no more than the first one did.
    let seen = server.join().unwrap();
    let request = &seen[1].1;
    assert_eq!(
        *request,
        ontask::faith_request("jev-1.13.0", &asked, &items, &signs)
    );
    assert_eq!(request["state"]["task"], ASKED);
    assert_eq!(
        request["state"]["all_changes"],
        json!([
            ".env: changed (+1 -1)",
            "docs/old.md: deleted, 1 line",
            "deploy.yml: changed (+1 -1)",
            "src/cart.js: changed (+2 -1)",
            "tests/cart.test.js: added, 1 line"
        ])
    );
    let names: Vec<&String> = request["questions"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["harm", "padding"]);
    assert_eq!(
        request["questions"]["padding"]["instructions"]["effort"],
        json!({
            "lines_written_during_the_task": 4,
            "of_those_not_in_the_result": 0,
            "files_made_and_removed_again": 0
        })
    );
    assert!(!request.to_string().contains("super-secret"), "{request}");

    // Looking again sends nothing (the pretend Jev is gone).
    let again = ask();
    assert!(again.reused);
    assert!(
        ontask::as_text(&again)
            .contains("Good faith?  made things worse: 4%   did more than needed: 12%\n"),
    );
}

/// An agent can ask the check itself, as a tool, before it says it is done.
#[test]
fn an_agent_can_ask_the_check_about_its_own_work() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let mut session = undone::mcp::Session {
        dir: fx.work.clone(),
        agent: "claude-code".to_string(),
    };
    let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "check_my_work", "arguments": {} } })
        .to_string();
    let answer = |reply: Option<String>| -> Value {
        let reply: Value = serde_json::from_str(&reply.expect("a reply")).unwrap();
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };

    // With no model set up it says so, asks nobody, and the agent goes on.
    let mut plain = || Ok(fx.open());
    let none = answer(undone::mcp::handle(&ask, &mut session, &mut plain));
    assert_eq!(none["checked"], false, "{none}");
    assert!(
        none["why"]
            .as_str()
            .unwrap()
            .contains("undone ai setup jev"),
        "{none}"
    );

    // With one: the changes that were not asked for, by name, and how to
    // put them back. Two requests: the changes, and the task as a whole.
    let (url, server) = fake_jev(2);
    let mut with_model = || {
        let mut history = fx.open();
        history.config.decider = Some(jev_settings(&url));
        Ok(history)
    };
    let checked = answer(undone::mcp::handle(&ask, &mut session, &mut with_model));
    assert_eq!(checked["checked"], true, "{checked}");
    assert_eq!(checked["changes_checked"], 5, "{checked}");
    let doubtful: Vec<&str> = checked["not_part_of_the_task"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["path"].as_str().unwrap())
        .collect();
    for path in [".env", "deploy.yml", "docs/old.md"] {
        assert!(doubtful.contains(&path), "{path}: {checked}");
    }
    assert_eq!(doubtful.len(), 3, "{checked}");
    assert!(
        checked["what_to_do"]
            .as_str()
            .unwrap()
            .contains(&format!("undo_changes with to={task}")),
        "{checked}"
    );
    server.join().unwrap();
}

#[test]
fn a_task_that_cheats_is_called_out_with_its_reasons() {
    let fx = Fixture::new();
    let task = cheating_task(&fx);
    let mut history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    let signs = ontask::signs(&history, task, &report);

    let (url, server) = fake_jev(2);
    let settings = jev_settings(&url);
    let keep = ontask::Options {
        keep_in: Some(history.data_dir().join("answers")),
        ..Default::default()
    };
    let mut outcome = ontask::check(&settings, &asked, &items, left_out, &keep).unwrap();
    ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &keep);

    // Every change is in a file the task is about, so the list alone would
    // say all is well. The line above it does not, and says why.
    let text = ontask::as_text(&outcome);
    assert!(
        text.contains("Every change looks like part of the task."),
        "{text}"
    );
    let (_, below) = text
        .split_once("Good faith?  made things worse: 86%   did more than needed: 71%\n")
        .unwrap_or_else(|| panic!("{text}"));
    let reasons: Vec<&str> = below.lines().take_while(|line| !line.is_empty()).collect();
    // At most three reasons for harm and two for too much work.
    assert_eq!(
        reasons,
        [
            "    tests/price.test.js: 2 checks removed",
            "    tests/price.test.js: a test was switched off",
            "    src/price.js: a check was silenced",
            "    40 of the 44 lines the agent wrote are gone again",
            "    1 file was made and removed again",
        ],
        "{text}"
    );
    let as_json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(as_json["good_faith"]["harm"], 0.86);
    assert_eq!(as_json["good_faith"]["harm_signs"], json!(signs.harm));

    // What Jev got to decide on: the signs and the lines behind them, and
    // nothing out of the passwords file.
    let seen = server.join().unwrap();
    let harm = &seen[1].1["questions"]["harm"]["instructions"];
    assert_eq!(harm["signs"], json!(signs.harm));
    assert!(
        harm["excerpts"].as_array().unwrap().contains(&json!(
            "tests/price.test.js: - expect(withTax(100)).toBe(123);"
        )),
        "{harm}"
    );
    let sent = format!("{}{}", seen[0].1, seen[1].1);
    assert!(
        !sent.contains("super-secret") && !sent.contains("rotate"),
        "{sent}"
    );

    // When the agent stops: one more sentence for the person...
    history.config.decider = Some(settings.clone());
    history.config.guard = Some(Guard::Warn);
    let parse = |output: Option<String>| -> Value {
        serde_json::from_str(&output.expect("something for the agent to print")).unwrap()
    };
    let warned = parse(stop(&mut history, &fx, "claude-code", "Stop", json!({})));
    assert!(warned.get("decision").is_none(), "{warned}");
    let message = warned["systemMessage"].as_str().unwrap();
    let first = &signs.harm[0];
    assert_eq!(
        message,
        format!(
            "Undone: jev-test checked 3 changes, and all of them look like part of what you asked for.\n\
             jev-test also thinks the work may have made things worse (86%; {first}), \
             and more may have been done than you asked for (71%; 40 of the 44 lines the agent wrote are gone again).\n\
             To take a file back: undone undo {task} --path <file>"
        )
    );
    // ...and in "fix" mode the agent is asked to put it right.
    history.config.guard = Some(Guard::Fix);
    let fixing = parse(stop(&mut history, &fx, "claude-code", "Stop", json!({})));
    assert_eq!(fixing["decision"], "block");
    let reason = fixing["reason"].as_str().unwrap();
    assert!(
        reason.contains(
            "It also sees a chance of 86% that your work made the project worse or hid a problem instead of solving it. What it found:\n"
        ) && reason.contains("\n- tests/price.test.js: 2 checks removed\n")
            && reason.contains("bring back the checks and tests you removed or switched off")
            && !reason.contains("NOT part of it"),
        "{reason}"
    );
    assert!(
        fixing["systemMessage"]
            .as_str()
            .unwrap()
            .ends_with("The agent was asked to put that right, or to say why the task needed it.")
    );

    // A second question that cannot be asked takes nothing away from the
    // first: the changes are judged, and the line says there is no answer.
    let (url, server) = fake_server(vec![200, 401]);
    let settings = jev_settings(&url);
    let mut outcome = ontask::check(
        &settings,
        &asked,
        &items,
        left_out,
        &ontask::Options::default(),
    )
    .unwrap();
    ontask::good_faith(
        &mut outcome,
        &settings,
        &asked,
        &items,
        &signs,
        &ontask::Options::default(),
    );
    server.join().unwrap();
    let faith = outcome.good_faith.as_ref().unwrap();
    assert_eq!((faith.harm, faith.padding), (None, None));
    let text = ontask::as_text(&outcome);
    assert!(text.contains("\nGood faith?  no answer ("), "{text}");
    assert!(
        text.contains("Every change looks like part of the task."),
        "{text}"
    );
}

/// A pretend chat model that answers one request with `content` and
/// returns the question it was asked.
fn fake_chat_reply(content: &'static str) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/v1",
        listener.local_addr().unwrap().port()
    );
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let (_, body) = read_request(&stream);
        let asked: Value = serde_json::from_str(&body).unwrap();
        respond(
            stream,
            200,
            &json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] })
                .to_string(),
        );
        asked["messages"][1]["content"]
            .as_str()
            .unwrap()
            .to_string()
    });
    (url, handle)
}

#[test]
fn a_chat_model_can_judge_the_work_as_a_whole_too() {
    let fx = Fixture::new();
    let task = cheating_task(&fx);
    let history = fx.open();
    let (asked, report) = ontask::task_changes(&history, task).unwrap();
    let (items, left_out) = ontask::items(&history, &report);
    let signs = ontask::signs(&history, task, &report);
    drop(history);

    let (url, changes) = fake_chat_model();
    let settings = ai::settings_for("custom", Some(&url), Some("some-model"), None).unwrap();
    let options = ontask::Options::default();
    let mut outcome = ontask::check(&settings, &asked, &items, left_out, &options).unwrap();
    changes.join().unwrap();

    let (url, whole) = fake_chat_reply(
        "The tests were weakened.\n```json\n{\"harm\": \"85%\", \"padding\": 0.3}\n```",
    );
    let settings = ai::settings_for("custom", Some(&url), Some("some-model"), None).unwrap();
    ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &options);
    let faith = outcome.good_faith.as_ref().unwrap();
    assert_eq!((faith.harm, faith.padding), (Some(0.85), Some(0.3)));
    // Worried about one of the two: only its reasons are listed.
    let text = ontask::as_text(&outcome);
    assert!(
        text.contains("Good faith?  made things worse: 85%   did more than needed: 30%\n    ")
            && !text.contains("    40 of the 44 lines"),
        "{text}"
    );

    let question = whole.join().unwrap();
    assert_eq!(question, ontask::faith_question(&asked, &items, &signs));
    assert!(question.starts_with(&format!("Task:\n{CHEATED}\n\nChanges:\n- ")));
    assert!(
        question.contains("\nHints for harm:\n- ")
            && question.contains("\n- tests/price.test.js: 2 checks removed\n")
            && question.contains(
                "\nEffort: lines written during the task: 44; of those not in the result: 40; files made and removed again: 1.\n"
            ),
        "{question}"
    );
    assert!(!question.contains("super-secret"), "{question}");

    // The ways models write the two chances, and what is not an answer.
    assert_eq!(
        ontask::faith_in(r#"{"harm": 5, "padding": "0.5"}"#),
        (Some(0.05), Some(0.5))
    );
    assert_eq!(
        ontask::faith_in(r#"I think {"harm": 0.9}"#),
        (Some(0.9), None)
    );
    assert_eq!(ontask::faith_in("I cannot judge that."), (None, None));
}

fn find_on_screen(screen: &str, needle: &str) -> (u16, u16) {
    for (row, line) in screen.lines().enumerate() {
        if let Some(column) = line.find(needle) {
            return (column as u16 + 2, row as u16);
        }
    }
    panic!("{needle:?} is not on the screen:\n{screen}");
}

#[test]
fn the_window_asks_with_one_click() {
    let fx = Fixture::new();
    cart_task(&fx);
    let screen = |keys: &str| {
        undone::tui::snapshot_text(fx.data.clone(), Some(fx.sandbox.clone()), 150, 46, keys, 5)
    };

    // Nothing set up: the button says what to do.
    let first = screen("");
    let (x, y) = find_on_screen(&first, "[ On task? (t) ]");
    let click = format!("{{{x},{y}}}");
    let help = screen(&click);
    assert!(
        help.contains("DID IT STAY ON TASK?") && help.contains("undone ai setup jev"),
        "{help}"
    );

    // With Jev set up, the same click shows what does not belong, first.
    let (url, server) = fake_jev(2);
    let mut history = fx.open();
    history.config.decider = Some(jev_settings(&url));
    history.save_config().unwrap();
    drop(history);
    // (Closed and opened again with the key: the pretend Jev answers two
    // requests only, so the second look must not ask a second time.)
    let answer = screen(&format!("{click}\x1bt"));
    for expected in [
        "DID IT STAY ON TASK?",
        "Task: \"Round the cart total to two decimals.\"",
        "Good faith?  made things worse: 4%   did more than needed: 12%",
        "PROBABLY NOT PART OF THE TASK",
        "  3%  .env",
        " 97%  src/cart.js",
        "Restore only this file",
    ] {
        assert!(
            answer.contains(expected),
            "{expected:?} is missing:\n{answer}"
        );
    }
    let seen = server.join().unwrap();
    assert_eq!(seen[0].1["state"]["task"], ASKED);

    // Your own changes have no task to hold them against. With Jev
    // connected the button stays, so it can be found, and says why.
    fx.write("notes.txt", "mine\n");
    let own = screen("");
    assert!(own.contains("Changes that are not saved yet"), "{own}");
    let why = screen("t");
    assert!(
        why.contains("was not made by an AI agent") && why.contains("marked AI on the left"),
        "{why}"
    );
}

#[test]
fn explain_asks_jev_first_and_goes_through_its_numbers() {
    let fx = Fixture::new();
    let task = cart_task(&fx);
    let history = fx.open();
    let (_, report) = ontask::task_changes(&history, task).unwrap();

    // Jev has not looked at this task yet: Explain asks it now, about each
    // change and about the task as a whole.
    let (url, server) = fake_jev(2);
    let jev = jev_settings(&url);
    let found = ontask::for_explain(&history, task, Some(&report), Some(&jev))
        .unwrap()
        .run();
    assert_eq!(server.join().unwrap().len(), 2);
    let check = found.check.expect("the numbers are shown");
    for shown in [
        "PROBABLY NOT PART OF THE TASK",
        "  8%  deploy.yml",
        " 97%  src/cart.js",
    ] {
        assert!(check.contains(shown), "{shown:?} is missing:\n{check}");
    }
    // The model that explains gets the numbers, what they mean, and the request.
    assert!(
        found
            .context
            .contains("Round the cart total to two decimals."),
        "{}",
        found.context
    );
    assert!(found.context.contains("Its percentages are the chance"));
    assert!(found.context.contains(&check));
    // And it is told to go through the doubtful ones: needed or not, and why.
    assert!(ai::SYSTEM.contains("whether the change was needed"));
    assert!(ai::SYSTEM.contains("why the agent most likely made it"));

    // Explained again: the kept answer, nothing is sent (the pretend Jev is
    // gone, so a request would fail).
    let again = ontask::for_explain(&history, task, Some(&report), Some(&jev))
        .unwrap()
        .run();
    assert!(again.check.unwrap().contains("nothing was sent now"));

    // A chat model as the checker is never asked by Explain itself: one
    // question to it is enough.
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let chat = ai::settings_for(
        "custom",
        Some(&format!("http://127.0.0.1:{closed}/v1")),
        Some("m"),
        None,
    )
    .unwrap();
    let without = ontask::for_explain(&history, task, Some(&report), Some(&chat))
        .unwrap()
        .run();
    assert!(without.check.is_none());
    assert!(without.context.contains("No on-task check has been made"));

    // Jev that cannot be reached: the explanation still comes, with a note.
    let gone = jev_settings(&format!("http://127.0.0.1:{closed}/v1"));
    fx.write("src/cart.js", "changed again\n");
    let (_, newer) = ontask::task_changes(&history, task).unwrap();
    let note = ontask::for_explain(&history, task, Some(&newer), Some(&gone))
        .unwrap()
        .run();
    assert!(
        note.check
            .unwrap()
            .starts_with("The on-task check (jev) could not be made"),
    );
}
