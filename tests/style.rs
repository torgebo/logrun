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

/// Goal: the rules for the size of functions and lines also hold for the system tests, which are
/// written in Python. Method: measure every function and line in `tests/system/`.
#[test]
fn python_files_follow_the_same_limits() {
    let mut functions_total = 0;
    for source in files("tests/system", "py") {
        let path = source.path.display();
        for (name, line, lines) in python_functions(&source.whole) {
            assert!(lines <= FUNCTION_LINES_MAX, "{path}:{line}: {name} has {lines} lines");
            functions_total += 1;
        }
        for (index, line) in source.whole.lines().enumerate() {
            let columns = line.chars().count();
            assert!(columns <= LINE_COLUMNS_MAX, "{path}:{} has {columns} columns", index + 1);
        }
    }
    assert!(functions_total > 0);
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
