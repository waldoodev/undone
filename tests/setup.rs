//! The first-time setup in the window, driven with the keys and clicks a
//! person uses: pick the project folder, tick the AI agents, done.

mod common;

use common::Fixture;
use std::path::Path;
use undone::agents::{Agent, Launch};
use undone::tui::{Start, snapshot_text_from};

/// The window as it is after `keys`, started in `dir` on a computer that
/// has the agents in `found`.
fn screen(fx: &Fixture, dir: &Path, found: &[Agent], setup: bool, keys: &str) -> String {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let start = Start {
        dir: dir.to_path_buf(),
        launch: Launch {
            exe: "undone".into(),
            args: vec![
                "--sandbox".into(),
                text(&fx.sandbox),
                "--home".into(),
                text(&fx.data),
            ],
        },
        found: found.to_vec(),
        apps: Vec::new(),
        plan: None,
        jev_key: false,
        setup,
    };
    snapshot_text_from(
        fx.data.clone(),
        Some(fx.sandbox.clone()),
        start,
        120,
        40,
        keys,
        5,
    )
}

#[track_caller]
fn shows(screen: &str, expected: &[&str]) {
    for text in expected {
        assert!(
            screen.contains(text),
            "{text:?} is not on the screen:\n{screen}"
        );
    }
}

/// A click on `needle`, in the words the snapshot takes as keys.
#[track_caller]
fn click(screen: &str, needle: &str) -> String {
    for (row, line) in screen.lines().enumerate() {
        if let Some(column) = line.find(needle) {
            return format!("{{{},{row}}}", column + 2);
        }
    }
    panic!("{needle:?} is not on the screen:\n{screen}");
}

#[test]
fn the_first_time_the_window_asks_which_project_and_which_agents() {
    let fx = Fixture::new();
    fx.write("src/main.rs", "fn main() {}\n");
    let at = |keys: &str| screen(&fx, &fx.sandbox, &[Agent::Claude], false, keys);

    // Step 1, in the folder the window was started in. The sandbox is as
    // far up as the picker goes.
    let first = at("");
    shows(
        &first,
        &[
            "WHICH PROJECT?",
            "first-time setup: step 1 of 4",
            "data/",
            "work/",
            "Not now (esc)",
        ],
    );
    assert!(!first.contains("one folder up"), "{first}");

    // Down to work/ and into it: this is the project.
    let project = at("Jl");
    shows(
        &project,
        &[
            "This folder can be protected.",
            "Protect this folder (enter)",
            "one folder up",
            "src/",
        ],
    );

    // Step 2: the agent found on this computer is ticked already.
    let agents = at("Jl\n");
    shows(
        &agents,
        &[
            "WHICH AI AGENTS?",
            "[x] Claude Code",
            "[ ] Codex",
            "[ ] Any other agent",
        ],
    );
    // Nothing is written before the last step.
    assert!(!fx.exists(".claude"));
    assert!(fx.open().root_for(&fx.work).is_none());

    // Tick "any other agent" too, and set it up.
    let ticked = at("Jl\nJJJJJJ ");
    shows(&ticked, &["[x] Any other agent"]);
    // Step 3: the AI help, with a field for Jev's key that can stay empty.
    let ai = at("Jl\nJJJJJJ \n");
    shows(
        &ai,
        &[
            "AI HELP (OPTIONAL)",
            "step 3 of 4",
            "EXPLAIN",
            "ON TASK?",
            "Jev key:",
            "(empty: Jev is not connected)",
        ],
    );
    // What is typed is counted, never shown.
    let typed = at("Jl\nJJJJJJ \nsecret");
    shows(&typed, &["******", "6 characters"]);
    assert!(!typed.contains("secret"), "{typed}");
    let done = at("Jl\nJJJJJJ \n\n");
    shows(
        &done,
        &[
            "READY",
            "Now protecting",
            "Claude Code: calls Undone by itself",
            "AGENTS.md",
            "WHAT NOW",
            "Open the window (enter)",
        ],
    );
    assert!(fx.exists(".claude/settings.local.json"));
    assert!(fx.exists(".mcp.json"));
    assert!(fx.read("AGENTS.md").contains("undone: start"));
    assert!(fx.open().root_for(&fx.work).is_some());

    // From now on the window opens as usual.
    shows(&at(""), &["VERSIONS", "first copy"]);
}

#[test]
fn the_setup_works_with_clicks_alone() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let at = |keys: &str| screen(&fx, &fx.sandbox, &[], false, keys);

    let mut keys = click(&at(""), "work/");
    shows(&at(&keys), &["This folder can be protected."]);
    keys += &click(&at(&keys), "Protect this folder");
    // No agent was found on this computer, so none is ticked.
    shows(&at(&keys), &["[ ] Claude Code", "[ ] Codex"]);
    keys += &click(&at(&keys), "Codex");
    shows(&at(&keys), &["[x] Codex"]);
    // A second click takes the tick away again.
    let again = keys.clone() + &click(&at(&keys), "Codex");
    shows(&at(&again), &["[ ] Codex"]);

    keys += &click(&at(&keys), "Next");
    keys += &click(&at(&keys), "Set it up");
    shows(&at(&keys), &["READY", "Codex: calls Undone by itself"]);
    assert!(fx.exists(".codex/hooks.json"));
    assert!(!fx.exists(".claude"));
}

#[test]
fn with_no_agent_ticked_the_folder_is_only_protected() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let done = screen(&fx, &fx.work, &[], false, "\n\n\n");
    shows(
        &done,
        &["READY", "Now protecting", "first copy saved: 1 files"],
    );
    assert_eq!(
        common::snapshot(&fx.work).len(),
        1,
        "nothing was written into the project"
    );
}

#[test]
fn a_folder_that_cannot_be_protected_is_only_looked_into() {
    let fx = Fixture::new();
    // Undone's own data folder is no project.
    let own = screen(&fx, &fx.data, &[], false, "p");
    shows(
        &own,
        &[
            "WHICH PROJECT?",
            "This folder cannot be protected.",
            "Open the marked folder (enter)",
        ],
    );
    assert!(!own.contains("Protect this folder"), "{own}");

    // Started outside the sandbox, the picker begins at the sandbox itself.
    let outside = fx.sandbox.parent().unwrap();
    let begun = screen(&fx, outside, &[], false, "");
    let name = fx.sandbox.file_name().unwrap().to_string_lossy();
    shows(&begun, &["WHICH PROJECT?", "work/", name.as_ref()]);
    assert!(!begun.contains("one folder up"), "{begun}");
}

#[test]
fn the_setup_can_wait_and_come_back() {
    let fx = Fixture::new();
    let at = |keys: &str| screen(&fx, &fx.work, &[], false, keys);
    let later = at("\x1b");
    shows(
        &later,
        &[
            "VERSIONS",
            "Nothing is protected yet",
            "Set up a project (s)",
        ],
    );
    shows(&at("\x1bs"), &["WHICH PROJECT?"]);
    // Back from the agents to the folder, too.
    shows(&at("\n\x1b"), &["WHICH PROJECT?"]);
    assert!(fx.open().root_for(&fx.work).is_none());
}

#[test]
fn asked_for_it_opens_for_a_project_that_is_protected_already() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    fx.open().protect(&fx.work, &[]).unwrap();

    // Not asked for: the window as usual.
    shows(
        &screen(&fx, &fx.work, &[Agent::Claude], false, ""),
        &["VERSIONS"],
    );
    // `undone setup`: the same steps, to connect an agent later on.
    let asked = |keys: &str| screen(&fx, &fx.work, &[Agent::Claude], true, keys);
    shows(
        &asked(""),
        &["Protected already", "Use this folder (enter)"],
    );
    let done = asked("\n\n\n");
    shows(&done, &["READY", "Claude Code: calls Undone by itself"]);
    assert!(!done.contains("Now protecting"), "{done}");
    assert!(fx.exists(".claude/settings.local.json"));
}

#[test]
fn a_folder_of_projects_becomes_one_project_per_folder() {
    let fx = Fixture::new();
    let all = fx.sandbox.join("all");
    for name in ["shop", "blog"] {
        std::fs::create_dir_all(all.join(name)).unwrap();
        std::fs::write(all.join(name).join("a.txt"), "one\n").unwrap();
    }
    // Protected as one at first, as happens when the folder of projects
    // itself is picked.
    fx.open().protect(&all, &[]).unwrap();

    let at = |keys: &str| screen(&fx, &all, &[Agent::Claude], true, keys);
    shows(
        &at(""),
        &["Protected already", "One project per folder in it (m)"],
    );
    shows(&at("m"), &["WHICH AI AGENTS?"]);
    let done = at("m\n\n");
    shows(
        &done,
        &[
            "READY",
            "no longer protected as one folder",
            "Now protecting",
        ],
    );
    let history = fx.open();
    assert!(history.root_for(&all.join("shop")).is_some());
    assert!(history.root_for(&all.join("blog")).is_some());
    let roots: Vec<_> = history
        .config
        .roots
        .iter()
        .map(|root| root.path.clone())
        .collect();
    assert_eq!(roots.len(), 2, "{roots:?}");
    assert!(all.join("shop/.claude/settings.local.json").exists());
    drop(history);

    // The window then lists them one by one.
    let window = screen(&fx, &all.join("shop"), &[], false, "p");
    shows(&window, &["(1) blog", "(2) shop"]);
}

#[test]
fn ai_help_in_the_window_takes_the_jev_key_unseen() {
    // For whoever did not see the setup's third step: an AI agent did the
    // setup, or Jev came later.
    if std::env::var_os("TYPESAFE_API_KEY").is_some() {
        return; // Jev is connected on this computer: no field to type into
    }
    let fx = Fixture::new();
    let shop = fx.sandbox.join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    std::fs::write(shop.join("cart.js"), "old\n").unwrap();
    fx.open().protect(&shop, &[]).unwrap();
    let in_shop = |keys: &str| screen(&fx, &shop, &[], false, keys);

    shows(&in_shop(""), &["AI help (i)"]);
    let open = in_shop("i");
    shows(
        &open,
        &[
            "AI HELP",
            "EXPLAIN",
            "ON TASK?",
            "Jev key:",
            "(empty: Jev is not connected)",
            "Close (esc)",
        ],
    );
    assert!(!open.contains("Connect Jev"), "{open}");

    // Typed letters go into the field, q too, and only stars show.
    let typed = in_shop("isecretq");
    shows(&typed, &["*******", "7 characters", "Connect Jev (enter)"]);
    assert!(!typed.contains("secret"), "{typed}");

    // Enter keeps the key. Here the key store is switched off, so it says
    // so, and Jev stays off.
    let saved = in_shop("isecret\n");
    shows(&saved, &["Jev is not connected"]);
    assert!(!saved.contains("AI HELP"), "{saved}");
    assert!(fx.open().config.decider.is_none());

    // Esc closes it without keeping anything.
    assert!(!in_shop("isecret\x1b").contains("AI HELP"));
}

#[test]
fn with_several_projects_one_can_be_picked_and_undone_alone() {
    let fx = Fixture::new();
    let shop = fx.sandbox.join("shop");
    let blog = fx.sandbox.join("blog");
    for (dir, file) in [(&shop, "cart.js"), (&blog, "post.md")] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(file), "old\n").unwrap();
    }
    let mut history = fx.open();
    history.protect(&shop, &[]).unwrap();
    history.protect(&blog, &[]).unwrap();
    drop(history);
    std::fs::write(shop.join("cart.js"), "new\n").unwrap();
    std::fs::write(blog.join("post.md"), "new\n").unwrap();

    // Started in the shop: only the shop is shown.
    let in_shop = |keys: &str| screen(&fx, &shop, &[], false, keys);
    let first = in_shop("");
    shows(&first, &["shop (p)", "cart.js", "Projects (p)"]);
    assert!(!first.contains("post.md"), "{first}");

    // The list: all, each project, add one.
    shows(
        &in_shop("p"),
        &[
            "PROJECTS",
            "All projects",
            // In the order they were added.
            "(1) shop",
            "(2) blog",
            "+ Add a project",
        ],
    );
    let all = in_shop("p0");
    shows(&all, &["all projects (p)", "cart.js", "post.md"]);
    // A click on a line works too.
    let list = in_shop("p");
    let keys = format!("p{}", click(&list, "blog"));
    let blog_only = in_shop(&keys);
    shows(&blog_only, &["blog (p)", "post.md"]);
    assert!(!blog_only.contains("cart.js"), "{blog_only}");
    // "Add a project" opens the setup.
    shows(&in_shop("pa"), &["WHICH PROJECT?"]);

    // Undoing the step in the shop leaves the blog as it is.
    let asked = in_shop("u");
    shows(&asked, &["projects are not touched"]);
    in_shop("uy");
    assert_eq!(
        std::fs::read_to_string(shop.join("cart.js")).unwrap(),
        "old\n"
    );
    assert_eq!(
        std::fs::read_to_string(blog.join("post.md")).unwrap(),
        "new\n"
    );
}
