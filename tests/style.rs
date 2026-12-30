//! Checks the rules of the constitution that neither the compiler nor Clippy can check, and those
//! for workflows on GitHub (specs/007-github-ci-releases/contracts/checks.md).

use std::fs;
use std::path::{Path, PathBuf};

const FUNCTION_LINES_MAX: usize = 70;
const LINE_COLUMNS_MAX: usize = 100;
const ASSERTIONS_PER_FUNCTION_MIN: usize = 2;
const FILES_MAX: usize = 1000;

/// A source file without its unit tests, which always come last in a file.
struct Source {
    path: PathBuf,
    whole: String,
    code: String,
}

struct Function {
    name: String,
    line: usize,
    lines: usize,
    body: String,
}

fn sources() -> Vec<Source> {
    files("src", "rs")
}

/// All files below a folder of the project whose name has the given extension.
fn files(folder: &str, wanted: &str) -> Vec<Source> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut pending = vec![root];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == wanted) {
                let whole = fs::read_to_string(&path).unwrap();
                let code = whole.split("#[cfg(test)]\nmod tests").next().unwrap().to_owned();
                found.push(Source { path, whole, code });
            }
            assert!(found.len() < FILES_MAX);
        }
    }
    assert!(!found.is_empty());
    found
}

/// Finds functions by indentation, which is reliable because rustfmt decides it.
fn functions(code: &str) -> Vec<Function> {
    let lines: Vec<&str> = code.lines().collect();
    let mut found = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let is_comment = trimmed.starts_with("//");
        let Some(position) = trimmed.find("fn ") else {
            continue;
        };
        let before = &trimmed[..position];
        let is_function = before.split_whitespace().all(|word| {
            matches!(word, "pub" | "const" | "unsafe" | "extern" | "\"C\"")
                || word.starts_with("pub(")
        });
        if is_comment || !is_function {
            continue;
        }
        let indentation = &line[..line.len() - trimmed.len()];
        let closing = format!("{indentation}}}");
        let single_line = trimmed.ends_with('}');
        let end = if single_line {
            start
        } else {
            let body = lines[start..].iter().position(|line| *line == closing);
            let declaration = lines[start..].iter().position(|line| line.ends_with(';'));
            match (body, declaration) {
                (Some(body), _) => start + body,
                (None, Some(declaration)) => start + declaration,
                (None, None) => panic!("no end found for {trimmed}"),
            }
        };
        let name = trimmed[position + 3..].split(['(', '<']).next().unwrap().to_owned();
        let body = lines[start..=end].join("\n");
        found.push(Function { name, line: start + 1, lines: end - start + 1, body });
    }
    found
}

/// Finds the functions of a Python file. A function ends before the next line of code that is not
/// indented further than its `def`. The contents of longer strings do not count as code.
fn python_functions(code: &str) -> Vec<(String, usize, usize)> {
    let lines: Vec<&str> = code.lines().collect();
    let mut is_code = Vec::new();
    let mut in_text = false;
    for line in &lines {
        is_code.push(!in_text && !line.trim().is_empty());
        in_text ^= line.matches("\"\"\"").count() % 2 == 1;
    }
    let indentation = |line: &str| line.len() - line.trim_start().len();
    let mut found = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !is_code[start] || !trimmed.starts_with("def ") {
            continue;
        }
        let name = trimmed[4..].split('(').next().unwrap().to_owned();
        let is_after = |index: &usize| {
            // The closing bracket of a long list of parameters belongs to the function.
            let is_bracket = lines[*index].trim_start().starts_with(')');
            is_code[*index] && !is_bracket && indentation(lines[*index]) <= indentation(line)
        };
        let next = (start + 1..lines.len()).find(is_after).unwrap_or(lines.len());
        let last = (start..next).rfind(|index| !lines[*index].trim().is_empty()).unwrap();
        found.push((name, start + 1, last - start + 1));
    }
    found
}

/// Goal: the rules for the size of functions and lines also hold for the system tests and the
/// release scripts, which are written in Python. Method: measure every function and line.
#[test]
fn python_files_follow_the_same_limits() {
    let mut names = Vec::new();
    for folder in ["tests/system", "release"] {
        for (path, text) in text_files(folder) {
            let is_script = text.starts_with("#!/usr/bin/env -S python3 -B\n");
            if !is_script && !path.ends_with(".py") {
                continue;
            }
            for (name, line, lines) in python_functions(&text) {
                assert!(lines <= FUNCTION_LINES_MAX, "{path}:{line}: {name} has {lines} lines");
            }
            for (index, line) in text.lines().enumerate() {
                let columns = line.chars().count();
                assert!(columns <= LINE_COLUMNS_MAX, "{path}:{} has {columns} columns", index + 1);
            }
            names.push(path);
        }
    }
    for name in ["tests/system/runner/worker.py", "release/shared.py", "release/publish"] {
        assert!(names.iter().any(|found| found == name), "{name} was not found");
    }
}

/// Goal: the search above cannot miss a function that is too long. Method: measure sample text with
/// functions of 70 and 71 lines, with everything that could end the search too early or too late.
#[test]
fn python_functions_are_measured_correctly() {
    let body = |lines: usize| "        step()\n".repeat(lines);
    let sample = format!(
        "class A:\n    def short(self):\n{}\n\n    @decorated\n    def long(\n        self,\n    ):\n\
         \n        text = \"\"\"\nnot indented\n\"\"\"\n{}\n\nVALUE = 1\n",
        body(69),
        body(64)
    );
    let found = python_functions(&sample);
    let sizes: Vec<_> = found.iter().map(|(name, _, lines)| (name.as_str(), *lines)).collect();
    assert_eq!(sizes, [("short", FUNCTION_LINES_MAX), ("long", FUNCTION_LINES_MAX + 1)]);
}

/// Goal: no function is longer than fits on one screen. Method: measure every function in `src/`,
/// including unit tests.
#[test]
fn functions_have_at_most_70_lines() {
    for source in sources() {
        for function in functions(&source.whole) {
            assert!(
                function.lines <= FUNCTION_LINES_MAX,
                "{}:{}: {} has {} lines",
                source.path.display(),
                function.line,
                function.name,
                function.lines
            );
        }
    }
}

/// Goal: lines stay readable side by side. Method: count the characters of every line in `src/`.
#[test]
fn lines_have_at_most_100_columns() {
    for source in sources() {
        for (index, line) in source.whole.lines().enumerate() {
            let columns = line.chars().count();
            let place = format!("{}:{}", source.path.display(), index + 1);
            assert!(columns <= LINE_COLUMNS_MAX, "{place} has {columns} columns");
        }
    }
}

/// Goal: unsafe code stays in the platform layer. Method: search all other files for the keyword.
#[test]
fn unsafe_code_stays_in_the_platform_layer() {
    for source in sources() {
        let path = source.path.to_string_lossy().into_owned();
        let is_allowed = path.contains("/src/platform/") || path.ends_with("/src/main.rs");
        if is_allowed {
            continue;
        }
        let uses = source.whole.lines().filter(|line| {
            let code = without_text(line);
            code.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == "unsafe")
        });
        assert_eq!(uses.count(), 0, "{path} contains unsafe code");
    }
}

/// Goal: functions do not call themselves. Method: look for a function's own name, called without
/// a receiver or path of another type, in its body. Longer cycles are left to review.
#[test]
fn functions_do_not_call_themselves() {
    for source in sources() {
        for function in functions(&source.code) {
            let (head, body) = function.body.split_once('{').unwrap_or_default();
            // Inside a method, a plain name belongs to a free function.
            let is_method = head.contains("self");
            let prefixes = if is_method { &["self.", "Self::"][..] } else { &[" ", "(", "!"] };
            for prefix in prefixes {
                let call = format!("{prefix}{}(", function.name);
                let place = format!("{}:{}", source.path.display(), function.line);
                assert!(!body.contains(&call), "{place}: {} calls itself", function.name);
            }
        }
    }
}

/// Goal: the code checks its own assumptions. Method: count assertions and functions outside unit
/// tests and compare the average with the minimum from the constitution.
#[test]
fn functions_average_at_least_two_assertions() {
    let mut functions_total = 0;
    let mut assertions_total = 0;
    let mut report = String::new();
    for source in sources() {
        let functions = functions(&source.code).len();
        let assertions = ["assert!(", "assert_eq!(", "assert_ne!("]
            .iter()
            .map(|assertion| source.code.matches(assertion).count())
            .sum::<usize>();
        report += &format!("{}: {assertions} in {functions}\n", source.path.display());
        functions_total += functions;
        assertions_total += assertions;
    }
    assert!(
        assertions_total >= functions_total * ASSERTIONS_PER_FUNCTION_MIN,
        "{assertions_total} assertions in {functions_total} functions\n{report}"
    );
}

/// The part of a line that is code, without the contents of strings.
fn without_text(line: &str) -> String {
    let code = line.split("//").next().unwrap();
    code.split('"').step_by(2).collect::<Vec<_>>().join("\"\"")
}

/// Goal: conditions and assertions test one thing each, so that it is clear which case applies or
/// which assertion failed. Combinations get a name of their own. Method: search the conditions of
/// `if`, `while` and match arms and the contents of assertions for `&&` and `||`, except for the
/// `||` of a closure without arguments.
#[test]
fn conditions_and_assertions_are_not_compound() {
    for source in sources() {
        let lines: Vec<String> = source.code.lines().map(without_text).collect();
        for (index, line) in lines.iter().enumerate() {
            for start in ["if ", "while ", "assert!("] {
                let is_word = |position: &usize| {
                    !line[..*position].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                };
                let mut positions = line.match_indices(start).map(|(position, _)| position);
                let Some(position) = positions.find(is_word) else { continue };
                let rest = [&line[position..], &lines[index + 1..].join(" ")].join(" ");
                let ends: &[&str] = if start == "assert!(" { &[";"] } else { &[" {", " =>"] };
                let end = ends.iter().filter_map(|end| rest.find(end)).min().unwrap_or(rest.len());
                let condition = &rest[..end];
                let place = format!("{}:{}", source.path.display(), index + 1);
                assert!(!condition.contains("&&"), "{place}: {condition}");
                assert!(!condition.contains(" || "), "{place}: {condition}");
            }
        }
    }
}

/// The functions of a shell script: name, first line and number of lines. All of them start and end
/// at the beginning of a line.
fn shell_functions(code: &str) -> Vec<(String, usize, usize)> {
    let lines: Vec<&str> = code.lines().collect();
    let mut found = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let Some(name) = line.strip_suffix("() {").filter(|name| !name.contains(' ')) else {
            continue;
        };
        let end = lines[start..].iter().position(|line| *line == "}").expect("an end");
        found.push((name.to_owned(), start + 1, end + 1));
    }
    found
}

/// Goal: the rules for the size of functions and lines also hold for shell scripts and workflows.
/// Method: measure every file that starts like a script, and every workflow.
#[test]
fn scripts_and_workflows_follow_the_same_limits() {
    let mut functions_total = 0;
    let mut names = Vec::new();
    for folder in ["tests", "release", ".github", "specs/007-github-ci-releases"] {
        for (path, text) in text_files(folder) {
            let is_script = text.starts_with("#!/bin/sh\n");
            if !is_script && !path.ends_with(".yml") {
                continue;
            }
            for (index, line) in text.lines().enumerate() {
                let columns = line.chars().count();
                assert!(columns <= LINE_COLUMNS_MAX, "{path}:{} has {columns} columns", index + 1);
            }
            for (name, line, lines) in shell_functions(&text) {
                assert!(lines <= FUNCTION_LINES_MAX, "{path}:{line}: {name} has {lines} lines");
                functions_total += 1;
            }
            names.push(path);
        }
    }
    assert!(functions_total > 0);
    for name in ["tests/check", "tests/system/run", "tests/alpine/check_aarch64.sh"] {
        assert!(names.iter().any(|found| found == name), "{name} was not found");
    }
}

/// Goal: the search above cannot miss a function that is too long. Method: sample text with
/// functions of 70 and 71 lines.
#[test]
fn shell_functions_are_measured_correctly() {
    let body = |lines: usize| "    step\n".repeat(lines);
    let sample = format!("short() {{\n{}}}\n\nlong() {{\n{}}}\nshort\n", body(68), body(69));
    let found = shell_functions(&sample);
    let sizes: Vec<_> = found.iter().map(|(name, _, lines)| (name.as_str(), *lines)).collect();
    assert_eq!(sizes, [("short", FUNCTION_LINES_MAX), ("long", FUNCTION_LINES_MAX + 1)]);
}

/// All files below a folder that contain text, with their paths from the folder of the project.
fn text_files(folder: &str) -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut pending = vec![root.join(folder)];
    let mut found = Vec::new();
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            pending.extend(fs::read_dir(path).unwrap().map(|entry| entry.unwrap().path()));
        } else if let Ok(text) = fs::read_to_string(&path) {
            found.push((path.strip_prefix(root).unwrap().to_str().unwrap().to_owned(), text));
        }
        assert!(found.len() + pending.len() < FILES_MAX);
    }
    found
}

/// The jobs of a workflow with their lines. Everything below the name of a job is indented further.
fn jobs(workflow: &str) -> Vec<(&str, Vec<&str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in workflow.lines().skip_while(|line| *line != "jobs:").skip(1) {
        let name = line.strip_prefix("  ").and_then(|line| line.strip_suffix(':'));
        match name.filter(|name| !name.starts_with([' ', '#'])) {
            Some(name) => found.push((name, Vec::new())),
            None => {
                if let Some((_, lines)) = found.last_mut() {
                    lines.push(line);
                }
            }
        }
    }
    found
}

/// The commands of each step in a job: the text after `run:`, and all lines indented further.
fn commands(lines: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(column) = line.find("run: ") else { continue };
        if !line[..column].trim_start_matches([' ', '-']).is_empty() {
            continue;
        }
        let is_inside = |line: &&&str| line.trim().is_empty() || line[..=column].trim().is_empty();
        let more = lines[index + 1..].iter().take_while(is_inside);
        let first = &line[column + "run: ".len()..];
        found.push(std::iter::once(&first).chain(more).copied().collect::<Vec<_>>().join("\n"));
    }
    found
}

/// Whether a line fixes a building block to a commit, with the version for readers behind it.
fn is_fixed(building_block: &str) -> bool {
    let (address, comment) = building_block.split_once(" # v").unwrap_or_default();
    let identifier = address.split_once('@').unwrap_or_default().1;
    let is_commit = identifier.len() == 40 && identifier.bytes().all(|b| b.is_ascii_hexdigit());
    is_commit && comment.starts_with(|digit: char| digit.is_ascii_digit())
}

/// Everything in a workflow that breaks a rule.
fn workflow_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for word in ["continue-on-error", "pull_request_target"] {
        if workflow.contains(word) {
            problems.push(format!("{word} is never used"));
        }
    }
    for line in workflow.lines() {
        let Some((_, building_block)) = line.split_once("uses: ") else { continue };
        if !building_block.starts_with("./") && !is_fixed(building_block) {
            problems.push(format!("{building_block} is not fixed to a commit with its version"));
        }
    }
    for (name, lines) in jobs(workflow) {
        let has = |setting: &str| lines.iter().any(|line| line.starts_with(setting));
        // A job that is another workflow gets its time limits from there.
        if !has("    timeout-minutes: ") && !has("    uses: ./") {
            problems.push(format!("{name} has no time limit"));
        }
        if !has("    permissions:") {
            problems.push(format!("{name} has no list of rights"));
        }
        for command in commands(&lines) {
            let own = ["tests/", "release/", ".github/"];
            let words = command.split_whitespace();
            if words.filter(|word| own.iter().any(|own| word.starts_with(own))).count() > 1 {
                problems.push(format!("{name} has a step with more than one command"));
            }
        }
    }
    problems
}

/// Everything in a workflow that could publish too much or too early. Only the job `publish` may
/// write. It waits for all others, except for the one that tries the result.
fn publishing_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, lines) in jobs(workflow) {
        let may_write = |line: &&str| line.contains("write-all") || line.ends_with(": write");
        if name != "publish" {
            problems.extend(
                lines
                    .iter()
                    .find(|line| may_write(line))
                    .map(|line| format!("{name} has the right {}", line.trim())),
            );
            continue;
        }
        for setting in ["if: github.ref_type == 'tag'", "environment: release"] {
            if !lines.iter().any(|line| line.strip_prefix("    ") == Some(setting)) {
                problems.push(format!("publish has no line `{setting}`"));
            }
        }
        let after = lines.iter().skip_while(|line| **line != "    needs:").skip(1);
        let needed: Vec<_> = after.map_while(|line| line.strip_prefix("      - ")).collect();
        for (other, _) in jobs(workflow) {
            if !needed.contains(&other) && !["publish", "download"].contains(&other) {
                problems.push(format!("publish does not wait for {other}"));
            }
        }
    }
    problems
}

/// Goal: 007/FR-004, FR-014, FR-022, FR-023: every check ends, has only the rights that it needs,
/// and runs only building blocks that nobody can change afterwards. Nothing is published before
/// everything else has passed. Method: search all workflows.
#[test]
fn workflows_follow_the_rules() {
    let mut names = Vec::new();
    for (path, text) in text_files(".github/workflows") {
        assert_eq!(workflow_problems(&text), Vec::<String>::new(), "{path}");
        assert_eq!(publishing_problems(&text), Vec::<String>::new(), "{path}");
        assert!(!jobs(&text).is_empty(), "{path} has no jobs");
        names.extend(jobs(&text).iter().map(|(name, _)| (*name).to_owned()));
    }
    for name in ["style", "tests-aarch64", "publish", "download"] {
        assert!(names.iter().any(|found| found == name), "there is no job {name}");
    }
}

/// Goal: the search for publishing too early notices each mistake. Method: a correct example, and
/// the same one with a single mistake each.
#[test]
fn mistakes_in_publishing_are_noticed() {
    let example = "jobs:\n  one:\n    permissions:\n      contents: read\n\
         \x20 two:\n    permissions: {}\n\
         \x20 publish:\n    needs:\n      - one\n      - two\n\
         \x20   if: github.ref_type == 'tag'\n\
         \x20   environment: release\n    permissions:\n      contents: write\n  download:\n\
         \x20   needs: publish\n    permissions:\n      id-token: read\n";
    assert_eq!(jobs(example).len(), 4);
    assert_eq!(publishing_problems(example), Vec::<String>::new());
    for (old, new, problem) in [
        ("contents: read", "contents: write", "one has the right contents: write"),
        ("permissions: {}", "permissions: write-all", "two has the right"),
        ("id-token: read", "id-token: write", "download has the right id-token: write"),
        ("      - one\n", "", "publish does not wait for one"),
        ("      - two\n", "", "publish does not wait for two"),
        ("if: github", "if: always() || github", "publish has no line `if:"),
        ("    environment: release\n", "", "publish has no line `environment: release`"),
    ] {
        assert_eq!(example.matches(old).count(), 1, "{old}");
        let problems = publishing_problems(&example.replace(old, new));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(problem), "{problems:?}");
    }
}

/// Goal: the search above notices each kind of mistake. Method: a correct example, and the same one
/// with a single mistake each.
#[test]
fn mistakes_in_workflows_are_noticed() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let example = format!(
        "on: push\njobs:\n  one:\n    timeout-minutes: 5\n    permissions:\n      contents: read\n\
         \x20   steps:\n      - uses: actions/checkout@{commit} # v7.0.1\n      - name: Test\n\
         \x20       run: |\n          export A=1\n          tests/check style\n\
         \x20 two:\n    permissions: {{}}\n    uses: ./.github/workflows/check.yml\n"
    );
    assert_eq!(jobs(&example).len(), 2);
    assert_eq!(workflow_problems(&example), Vec::<String>::new());
    for (old, new, problem) in [
        (commit, "v7", "actions/checkout@v7 # v7.0.1 is not fixed"),
        (commit, &commit[1..], "is not fixed to a commit"),
        (" # v7.0.1", "", "is not fixed to a commit"),
        ("    timeout-minutes: 5\n", "", "one has no time limit"),
        ("    permissions: {}\n", "", "two has no list of rights"),
        ("check style\n", "check style\n          tests/check tests\n", "more than one command"),
        ("run: |\n", "continue-on-error: true\n        run: |\n", "continue-on-error is never"),
        ("on: push", "on: pull_request_target", "pull_request_target is never"),
    ] {
        assert_eq!(example.matches(old).count(), 1, "{old}");
        let problems = workflow_problems(&example.replace(old, new));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(problem), "{problems:?}");
    }
}
