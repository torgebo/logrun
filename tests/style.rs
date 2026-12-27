//! Checks the rules of the constitution that neither the compiler nor Clippy can check.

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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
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
            let code = line.split("//").next().unwrap();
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
