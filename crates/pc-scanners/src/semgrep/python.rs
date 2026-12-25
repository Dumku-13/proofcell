//! What Semgrep's output does not say about a Python project: where a handler begins and
//! ends, and which names stand for a dependency.

use regex::Regex;
use std::sync::LazyLock;

/// Lines that start a statement: their number and indent. Lines inside brackets, inside a
/// string, blank ones and comments are not among them.
fn statements(text: &str) -> Vec<(u32, usize)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    // The quote character of the string that is open, and whether it is a triple quote.
    let mut quote: Option<(char, bool)> = None;
    let mut continued = false;
    for (number, line) in (1u32..).zip(text.lines()) {
        let starts = depth == 0 && quote.is_none() && !continued;
        let code = line.trim_start();
        if starts && !code.is_empty() && !code.starts_with('#') {
            out.push((number, line.len() - code.len()));
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        continued = false;
        while i < chars.len() {
            let c = chars[i];
            let triple = chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c);
            match quote {
                Some((open, three)) => {
                    if c == '\\' {
                        i += 1;
                    } else if c == open && (!three || triple) {
                        quote = None;
                        i += if three { 2 } else { 0 };
                    }
                }
                None => match c {
                    '#' => break,
                    '"' | '\'' => {
                        quote = Some((c, triple));
                        i += if triple { 2 } else { 0 };
                    }
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth = depth.saturating_sub(1),
                    '\\' if i + 1 == chars.len() => continued = true,
                    _ => {}
                },
            }
            i += 1;
        }
        // A string in single quotes ends with its line, whatever was meant.
        if matches!(quote, Some((_, false))) && !line.ends_with('\\') {
            quote = None;
        }
    }
    out
}

/// The last line of the function whose `def` is at or after `from`, and the line of that
/// `def`. `None` if no function starts there.
pub(super) fn function_at(text: &str, from: u32) -> Option<(u32, u32)> {
    let lines: Vec<&str> = text.lines().collect();
    let statements = statements(text);
    let mut following = statements.iter().skip_while(|(number, _)| *number < from);
    // Only decorators may stand between the registration and its function.
    let (def, indent) = following.find_map(|&(number, indent)| {
        let code = lines.get(number as usize - 1)?.trim_start();
        match code {
            _ if code.starts_with("def ") || code.starts_with("async def ") => {
                Some(Some((number, indent)))
            }
            _ if code.starts_with('@') => None,
            _ => Some(None),
        }
    })??;
    let next = statements
        .iter()
        .find(|&&(number, inner)| number > def && inner <= indent)
        .map_or(lines.len() as u32 + 1, |&(number, _)| number);
    let mut last = next - 1;
    while last > def && lines[last as usize - 1].trim().is_empty() {
        last -= 1;
    }
    Some((def, last))
}

/// `CurrentUser = Annotated[User, Depends(current_user)]`: the name on the left.
static ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    // A constant pattern, built by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(
        r"(?m)^(\w+)[ \t]*(?::[ \t]*TypeAlias[ \t]*)?=[ \t]*(?:typing\.)?Annotated\[(?:[^\[\]]|\[[^\[\]]*\])*?\bDepends\(",
    )
    .unwrap()
});

pub(super) fn dependency_aliases<'a>(sources: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut names: Vec<String> = sources
        .flat_map(|text| ALIAS.captures_iter(text).map(|c| c[1].to_owned()))
        .collect();
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = r#"import os

@router.get("/a")
@limit(
    "5/minute",
)
def a(
    q: str,
):
    sql = """
select
"""
    if q:  # not the end: )
        return q

    return sql
# a comment at the margin

async def b():
    return 1

LIMIT = 3
"#;

    #[test]
    fn a_function_runs_to_the_next_statement_at_its_indent() {
        assert_eq!(function_at(APP, 3), Some((7, 17)));
        assert_eq!(function_at(APP, 7), Some((7, 17)));
        assert_eq!(function_at(APP, 19), Some((19, 20)));
    }

    #[test]
    fn a_line_that_is_no_registration_has_no_function() {
        assert_eq!(function_at(APP, 1), None);
        assert_eq!(function_at(APP, 22), None);
        assert_eq!(function_at(APP, 99), None);
    }

    #[test]
    fn dependency_aliases_are_the_annotated_ones_with_depends() {
        let text = "Db = Annotated[Session, Depends(get_db)]\nUser = Annotated[\n    Optional[Account],\n    Depends(me),\n]\nName = Annotated[str, Query()]\nPage: TypeAlias = typing.Annotated[int, Depends(page)]\n";
        assert_eq!(
            dependency_aliases([text].into_iter()),
            ["Db", "Page", "User"]
        );
    }
}
