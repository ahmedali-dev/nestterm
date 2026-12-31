//! Checks for bugs which were fixed once.

use super::*;

fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["Documents", "Downloads", "My Folder/inner"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    for name in ["notes.txt", "main.rs", ".hidden"] {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    dir
}

fn typed(dir: &tempfile::TempDir, keys: &str) -> CommandInput {
    let cwd = Some(dir.path().to_string_lossy().into_owned());
    let mut input = CommandInput { cwd, ..Default::default() };
    for c in keys.chars() {
        input.type_text(&c.to_string());
    }
    input
}

#[test]
fn a_search_without_results_can_be_left() {
    let mut input = CommandInput { palette_open: true, ..Default::default() };
    input.palette_query = "zzqq".into();
    input.refresh_palette();
    assert_eq!((input.popup.len(), input.popup[0].1), (1, "none"));
    assert!(input.popup_open);
    input.close_popup();
    assert!(!input.palette_open && !input.popup_open);
    input.type_text("l");
    assert_eq!(input.text, "l");
}

#[test]
fn the_palette_forgives_missing_letters() {
    let mut input = CommandInput { palette_open: true, ..Default::default() };
    input.palette_query = "blcks".into();
    input.refresh_palette();
    assert!(input.popup[0].0.starts_with("Blocks"), "{:?}", input.popup[0]);
}

#[test]
fn files_follow_a_subcommand_not_other_subcommands() {
    let dir = folder();
    for line in ["git add ", "git commit "] {
        let input = typed(&dir, line);
        let names: Vec<_> = input.popup.iter().map(|e| e.0.as_str()).collect();
        assert!(names.contains(&"notes.txt"), "{line}: {names:?}");
        assert!(!names.contains(&"clone") && !names.contains(&"init"), "{line}: {names:?}");
    }
    assert!(typed(&dir, "git cl").popup.iter().any(|e| e.0 == "clone"));
}

#[test]
fn variables_in_paths_stay_variables() {
    let dir = folder();
    let mut input = typed(&dir, "cd $PWD/Doc");
    input.accept_popup();
    assert_eq!(input.text, "cd $PWD/Documents/");
    let mut input = typed(&dir, "cd $PWD/My");
    input.accept_popup();
    assert_eq!(input.text, "cd $PWD/My\\ Folder/");
    // A file which is really called that is still escaped.
    assert_eq!(paths::escape("$no_such_name/x", None), "\\$no_such_name/x");
}

#[test]
fn completing_inside_a_word_replaces_all_of_it() {
    let dir = folder();
    let mut input = typed(&dir, "git checkout main");
    input.cursor = 8;
    input.follow_caret();
    input.accept_popup();
    assert_eq!((input.text.as_str(), input.cursor), ("git checkout main", 12));
    // Not when the caret is in front of a word.
    let mut input = typed(&dir, "cat  main.rs");
    input.cursor = 4;
    input.follow_caret();
    input.accept_popup();
    assert_eq!(input.text, "cat Documents/ main.rs");
}

#[test]
fn moving_the_caret_drops_the_old_menu() {
    let dir = folder();
    let mut input = typed(&dir, "cat D");
    assert!(input.popup_open);
    input.cursor = 0;
    input.follow_caret();
    assert!(!input.popup_open && input.popup.is_empty());
    input.accept_popup();
    assert_eq!(input.text, "cat D");
}

#[test]
fn right_takes_what_is_shown() {
    let dir = folder();
    let mut input = typed(&dir, "cat ma");
    input.history = vec!["cat main.rs | wc -l".into()];
    input.ghost.take();
    assert_eq!(input.suggestion().as_deref(), Some("in.rs | wc -l"));
    // Picking an entry changes both the grey text and what Right takes.
    input.history.clear();
    let mut input = typed(&dir, "cat D");
    input.popup_step(true);
    assert_eq!(input.suggestion().as_deref(), Some("ownloads/"));
}

#[test]
fn cd_lists_folders_at_once() {
    let dir = folder();
    let input = typed(&dir, "cd ");
    assert!(input.popup_open);
    let names: Vec<_> = input.popup.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(names, ["Documents/", "Downloads/", "My Folder/"]);
    assert!(typed(&dir, "ls && cd ").popup_open);
    assert!(!typed(&dir, "echo cd ").popup_open);
}

#[test]
fn up_finds_commands_which_start_the_same() {
    let history = ["git push", "ls", "git status", "make"].map(String::from).to_vec();
    let mut input = CommandInput { history, ..Default::default() };
    input.insert_text("git");
    input.history_move(true);
    assert_eq!(input.text, "git status");
    input.history_move(true);
    assert_eq!(input.text, "git push");
    input.history_move(true);
    assert_eq!(input.text, "git push", "the oldest stays");
    input.history_move(false);
    input.history_move(false);
    assert_eq!(input.text, "git");
    input.clear();
    input.history_move(true);
    assert_eq!(input.text, "make");
}

#[test]
fn undo_takes_words() {
    let dir = folder();
    let mut input = typed(&dir, "echo hello world");
    input.undo();
    assert_eq!(input.text, "echo hello");
    input.undo();
    input.undo();
    assert_eq!(input.text, "");
    input.redo();
    assert_eq!(input.text, "echo");

    // Erasing an empty pair is one step.
    let mut input = typed(&dir, "f (");
    input.backspace();
    assert_eq!(input.text, "f ");
    input.undo();
    assert_eq!(input.text, "f ()");
    input.undo();
    assert_ne!(input.text, "f ()");
}

#[test]
fn slips_and_pastes() {
    let dir = folder();
    let mut input = typed(&dir, "git chekcout");
    assert_eq!(input.popup[0].0, "checkout");
    input.clear();
    input.paste("ls -la\n");
    assert_eq!(input.text, "ls -la");
    input.delete_part(false);
    assert_eq!(input.text, "ls -");
}

fn names(input: &CommandInput) -> Vec<&str> {
    input.popup.iter().map(|entry| entry.0.as_str()).collect()
}

fn with_history(dir: &tempfile::TempDir, history: &[&str], keys: &str) -> CommandInput {
    let mut input = typed(dir, "");
    input.history = history.iter().map(|command| command.to_string()).collect();
    for c in keys.chars() {
        input.type_text(&c.to_string());
    }
    input
}

#[test]
fn what_is_used_most_comes_first() {
    let dir = folder();
    let history = ["git status", "git stash", "git status", "git status", "git show x"];
    assert_eq!(names(&with_history(&dir, &history, "git st"))[..2], ["status", "stash"]);
    let history = ["ssh web.example.com", "ssh db", "ssh db", "ls"];
    let input = with_history(&dir, &history, "ssh d");
    assert_eq!((input.popup[0].0.as_str(), input.popup[0].1), ("db", "used"));
}

#[test]
fn plain_names_come_before_longer_ones() {
    let dir = folder();
    let mut input = typed(&dir, "");
    input.shell = std::sync::Arc::new(paths::ShellInfo {
        commands: ["docker-proxy", "docker", "dockerd"].map(String::from).to_vec(),
        ..Default::default()
    });
    for c in "docke".chars() {
        input.type_text(&c.to_string());
    }
    assert_eq!(names(&input), ["docker", "dockerd", "docker-proxy"]);
    assert_eq!(input.suggestion().as_deref(), Some("r"));
}

#[test]
fn earlier_words_are_offered_only_where_they_belong() {
    let dir = folder();
    let history = ["kubectl get pods", "kubectl delete podling", "kubectl get gone.txt"];
    let input = with_history(&dir, &history, "kubectl get po");
    assert_eq!(names(&input), ["pods"]);
    // Files of another folder and pieces of quoted text are not.
    let history = ["cat elsewhere.txt", "git commit -m 'elsewhere we go'"];
    assert!(names(&with_history(&dir, &history, "cat else")).is_empty());
    assert!(names(&with_history(&dir, &history, "git commit else")).is_empty());
}

#[test]
fn what_is_on_the_line_is_not_pushed_again() {
    let dir = folder();
    let input = typed(&dir, "cat main.rs ");
    let all = names(&input);
    assert_eq!(all.last(), Some(&"main.rs"), "{all:?}");
}

#[test]
fn small_windows_keep_room_for_text() {
    for width in (1..1500).step_by(7) {
        let mut size = SizeInfo::for_window(width as f32, 90., 9., 18., 200., 100., false);
        assert!(size.columns() >= LEAST_COLUMNS);
        if width >= 180 {
            assert!(size.columns() >= 20 && size.padding_x() * 2. <= width as f32);
        }
        size.reserve_left(400.);
        assert!(size.columns() >= LEAST_COLUMNS);
    }
}

#[test]
fn the_input_always_fits_the_window() {
    for style in [PromptStyle::Warp, PromptStyle::Boxed] {
        for above in 0..=MAX_PROMPT_LINES {
            for rows in 0..80 {
                for lines in [0, 1, 2, 8, 30, 5000] {
                    let shown = lines_shown(rows, style, above, lines);
                    assert!((1..=MAX_INPUT_LINES).contains(&shown) && shown <= lines.max(1));
                    let tall = input_layout(style, 0, shown, above).rows;
                    // One line stays, whatever the window's size.
                    assert!(shown == 1 || tall + MIN_SCREEN_LINES <= rows, "{rows} {lines}");
                }
            }
        }
    }
    assert_eq!(lines_shown(40, PromptStyle::Warp, 0, 30), MAX_INPUT_LINES);
}

#[test]
fn slips_are_corrected() {
    let dir = folder();
    let cwd = dir.path().to_string_lossy().into_owned();
    let shell = paths::ShellInfo {
        commands: ["git", "gtk", "cargo", "ls"].map(String::from).to_vec(),
        ..Default::default()
    };
    let history = ["git status".to_string()];
    let fix = |line: &str, code| correction(line, code, &history, Some(&cwd), &shell);
    assert_eq!(fix("gti status -s", 127).as_deref(), Some("git status -s"));
    assert_eq!(fix("git chekcout main", 1).as_deref(), Some("git checkout main"));
    assert_eq!(fix("cd Docuemnts", 1).as_deref(), Some("cd Documents"));
    assert_eq!(fix("cargo buidl", 101).as_deref(), Some("cargo build"));
    // Real failures are left alone.
    for (line, code) in [("git push", 1), ("ls nothing", 2), ("zzzz", 127), ("gti a | ls", 127)] {
        assert_eq!(fix(line, code), None, "{line}");
    }
}

#[test]
fn an_empty_input_offers_the_next_command() {
    let history = ["git add .", "git commit", "ls", "git add .", "git commit", "git add ."];
    let mut input =
        CommandInput { history: history.map(String::from).to_vec(), ..Default::default() };
    assert_eq!(input.suggestion(), None);
    input.plan_next("git add .", Some(0));
    assert_eq!(input.suggestion().as_deref(), Some("git commit"));
    input.type_text("g");
    assert_eq!(input.suggestion().as_deref(), Some("it commit"));
    input.plan_next("git chekcout x", Some(design::STOPPED));
    input.clear();
    assert_eq!(input.suggestion(), None);
    input.plan_next("git add .", Some(1));
    input.clear();
    assert_eq!(input.suggestion(), None);
}

#[test]
fn suggestions_prefer_this_folder_and_real_commands() {
    let history = ["make test", "make all", "x"].map(String::from);
    let here = ["make test".to_string()];
    let any = |_: &str| true;
    assert_eq!(history_suggestion(&history, &here, "ma", None, &any).as_deref(), Some("ke test"));
    assert_eq!(history_suggestion(&history, &[], "ma", None, &any).as_deref(), Some("ke all"));
    let history = ["git log", "gitt log"].map(String::from);
    let known = |name: &str| name == "git";
    assert_eq!(history_suggestion(&history, &[], "gi", None, &known).as_deref(), Some("t log"));
}

#[test]
fn new_letters_are_told_from_other_changes() {
    assert_eq!(inserted("", "l"), Some((0, 1)));
    assert_eq!(inserted("gt", "git"), Some((1, 1)));
    assert_eq!(inserted("cd D", "cd Documents/"), Some((4, 9)));
    assert_eq!(inserted("cat", "ca"), None);
    assert_eq!(inserted("abc", "xyzw"), None);
}

#[test]
fn shell_words_and_paths_are_known_commands() {
    let shell = paths::ShellInfo { commands: vec!["ls".into()], ..Default::default() };
    for name in ["ls", "cd", "./x", "A=1", "[", "for", "if"] {
        assert!(known_command(name, &shell), "{name}");
    }
    assert!(!known_command("gti", &shell));
}

#[test]
fn long_names_with_spaces_complete_whole() {
    let dir = folder();
    for end in ["1.pdf", "2.pdf"] {
        let name = format!("Quarterly report for the office 2026 - final version {end}");
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    // Any word of the name finds it, also one from its end.
    for keys in ["cat Qu", "cat final", "cat office"] {
        let mut input = typed(&dir, keys);
        assert_eq!(input.popup.len(), 2, "{keys}");
        input.popup_step(true);
        input.accept_popup();
        let whole = r"cat Quarterly\ report\ for\ the\ office\ 2026\ -\ final\ version\ 2.pdf ";
        assert_eq!(input.text, whole, "{keys}");
    }
}

#[test]
fn files_which_are_gone_are_not_suggested() {
    let dir = folder();
    assert!(with_history(&dir, &["cat nope"], "cat ").popup.iter().all(|e| e.0 != "nope"));
    assert_eq!(with_history(&dir, &["cat nope"], "cat n").suggestion().as_deref(), None);
    let input = with_history(&dir, &["cat -n notes.txt | wc -l", "cat nope"], "cat -");
    assert_eq!(input.suggestion().as_deref(), Some("n notes.txt | wc -l"));
}
