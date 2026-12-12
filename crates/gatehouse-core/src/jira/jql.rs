//! Putting Claude's JQL inside the profile's projects (Jira handoff 4.2).
//!
//! Gatehouse sends `project in (<ids>) AND (<narrowing>) AND (<Claude's
//! where>) ORDER BY <Claude's order>`. That's only safe if Claude's part
//! can't close the brackets around it: `a) OR (b` is balanced overall, but
//! wrapped it becomes `(a) OR (b)`, and `OR` then escapes the project
//! limit. So each part is scanned first, with strings and escapes
//! understood, and refused unless its brackets never close more than they
//! opened and all close by the end. Jira checks the rest of the syntax when
//! the query runs, and every result's project is checked again anyway.

/// Longest JQL Claude may send.
pub const MAX_JQL_CHARS: usize = 2000;
/// Longest narrowing search a profile may have.
pub const MAX_NARROW_CHARS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JqlError {
    #[error("The JQL has a bracket that closes before it opens, or one that never closes.")]
    Unbalanced,
    #[error("The JQL has a string that never ends.")]
    UnclosedString,
    #[error("The JQL has more than one ORDER BY.")]
    TwoOrderBys,
    #[error("The JQL is too long (at most {0} characters).")]
    TooLong(usize),
    #[error("The JQL contains a control character.")]
    ControlCharacter,
}

/// A query split at its top-level `ORDER BY`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// The conditions, trimmed. Empty if there are none.
    pub conditions: String,
    /// What follows `ORDER BY`, trimmed. Empty if there's no ORDER BY.
    pub order: String,
}

/// Checks `jql` and splits off its ORDER BY.
pub fn split(jql: &str, max: usize) -> Result<Split, JqlError> {
    if jql.chars().count() > max {
        return Err(JqlError::TooLong(max));
    }
    // A newline is fine in JQL; other control characters aren't, and they
    // have no business in a query.
    if jql
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(JqlError::ControlCharacter);
    }
    let chars: Vec<char> = jql.chars().collect();
    let mut depth: i64 = 0;
    let mut order_at: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            q @ ('"' | '\'') => {
                i += 1;
                loop {
                    match chars.get(i) {
                        None => return Err(JqlError::UnclosedString),
                        Some('\\') => i += 2,
                        Some(&c) if c == q => break,
                        Some(_) => i += 1,
                    }
                }
            }
            // A backslash outside a string escapes the next character.
            '\\' => i += 1,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return Err(JqlError::Unbalanced);
                }
            }
            c if depth == 0 && is_word_start(&chars, i) && (c == 'o' || c == 'O') => {
                if let Some(end) = order_by_at(&chars, i) {
                    if order_at.is_some() {
                        return Err(JqlError::TwoOrderBys);
                    }
                    order_at = Some((i, end));
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if depth != 0 {
        return Err(JqlError::Unbalanced);
    }
    let text = |a: usize, b: usize| chars[a..b].iter().collect::<String>().trim().to_owned();
    Ok(match order_at {
        Some((start, end)) => Split {
            conditions: text(0, start),
            order: text(end, chars.len()),
        },
        None => Split {
            conditions: text(0, chars.len()),
            order: String::new(),
        },
    })
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_word_start(chars: &[char], i: usize) -> bool {
    i == 0 || !is_word_char(chars[i - 1])
}

/// If `ORDER BY` (any case, any whitespace between) starts at `i`, the index
/// just after it.
fn order_by_at(chars: &[char], i: usize) -> Option<usize> {
    let word = |at: usize, w: &str| -> Option<usize> {
        let n = w.chars().count();
        let got: String = chars.get(at..at + n)?.iter().collect();
        (got.eq_ignore_ascii_case(w) && chars.get(at + n).is_none_or(|c| !is_word_char(*c)))
            .then_some(at + n)
    };
    let mut j = word(i, "order")?;
    let ws = j;
    while chars.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    if j == ws {
        return None;
    }
    word(j, "by")
}

/// Whether `jql` could refer to the labels field, for Set labels (rework
/// handoff 4.2): with a narrowing search on labels, adding one could pull
/// an issue into Claude's own reach. Errs on yes: any word or string that
/// is `labels` in any case counts, even inside a text search, and so does
/// JQL that can't be read.
pub fn mentions_labels(jql: &str) -> bool {
    let chars: Vec<char> = jql.chars().collect();
    let is = |t: &str| t.trim().eq_ignore_ascii_case("labels");
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || c == '\'' {
            let mut t = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return true,
                    Some('\\') => {
                        if let Some(&n) = chars.get(i + 1) {
                            t.push(n);
                        }
                        i += 2;
                    }
                    Some(&q) if q == c => break,
                    Some(&x) => {
                        t.push(x);
                        i += 1;
                    }
                }
            }
            if is(&t) {
                return true;
            }
            i += 1;
        } else if is_word_char(c) {
            let start = i;
            while chars.get(i).is_some_and(|c| is_word_char(*c)) {
                i += 1;
            }
            if is(&chars[start..i].iter().collect::<String>()) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// The query Gatehouse sends: Claude's conditions inside the profile's
/// projects and narrowing search. `project_ids` must not be empty.
pub fn combine(project_ids: &[String], narrow: &str, claude: &Split) -> String {
    debug_assert!(!project_ids.is_empty());
    let mut q = format!("project in ({})", project_ids.join(", "));
    if !narrow.trim().is_empty() {
        q.push_str(&format!(" AND ({})", narrow.trim()));
    }
    if !claude.conditions.is_empty() {
        q.push_str(&format!(" AND ({})", claude.conditions));
    }
    if !claude.order.is_empty() {
        q.push_str(&format!(" ORDER BY {}", claude.order));
    }
    q
}

#[cfg(test)]
mod tests {

    #[test]
    fn labels_are_spotted_however_they_are_written() {
        for yes in [
            "labels = x",
            "status = Done AND LABELS in (a, b)",
            "\"labels\" = x",
            "'Labels' = x",
            "(labels is EMPTY)",
            "text ~ \"unclosed",
        ] {
            assert!(mentions_labels(yes), "{yes}");
        }
        for no in [
            "",
            "status != Done",
            "label = x",
            "summary ~ \"labelsX\"",
            "mylabels = 1",
        ] {
            assert!(!mentions_labels(no), "{no}");
        }
    }

    use super::*;

    fn s(jql: &str) -> Result<Split, JqlError> {
        split(jql, MAX_JQL_CHARS)
    }

    fn ids() -> Vec<String> {
        vec!["10001".into(), "10002".into()]
    }

    #[test]
    fn plain_conditions_are_wrapped_inside_the_projects() {
        let q = combine(&ids(), "", &s("status = Done").unwrap());
        assert_eq!(q, "project in (10001, 10002) AND (status = Done)");
    }

    #[test]
    fn or_project_stays_inside_the_brackets() {
        let q = combine(&ids(), "", &s("text ~ x OR project = SEC").unwrap());
        assert_eq!(
            q,
            "project in (10001, 10002) AND (text ~ x OR project = SEC)"
        );
    }

    #[test]
    fn brackets_that_close_early_are_refused() {
        for bad in [
            "a) OR (b",
            "status = Done) OR (project = SEC",
            ")",
            "((a)",
            "a)",
        ] {
            assert_eq!(s(bad), Err(JqlError::Unbalanced), "{bad}");
        }
        assert!(s("(a) OR (b)").is_ok());
    }

    #[test]
    fn brackets_inside_strings_dont_count() {
        let got = s(r#"summary ~ "a) OR (b" AND text ~ 'it\'s ) fine'"#).unwrap();
        assert_eq!(got.order, "");
        let got = s(r#"summary ~ "say \"hi)\"""#).unwrap();
        assert_eq!(got.conditions, r#"summary ~ "say \"hi)\"""#);
        assert_eq!(s(r#"summary ~ "never ends"#), Err(JqlError::UnclosedString));
        assert_eq!(s(r#"summary ~ "ends in \""#), Err(JqlError::UnclosedString));
    }

    #[test]
    fn order_by_is_split_off() {
        let got = s("status = Done order   by created DESC, key").unwrap();
        assert_eq!(got.conditions, "status = Done");
        assert_eq!(got.order, "created DESC, key");
        let q = combine(&ids(), "labels = x", &got);
        assert_eq!(
            q,
            "project in (10001, 10002) AND (labels = x) AND (status = Done) ORDER BY created DESC, key"
        );
    }

    #[test]
    fn order_by_alone_or_nothing_lists_the_profile() {
        let got = s("ORDER BY updated DESC").unwrap();
        assert_eq!(
            combine(&ids(), "", &got),
            "project in (10001, 10002) ORDER BY updated DESC"
        );
        assert_eq!(
            combine(&ids(), "", &s("  ").unwrap()),
            "project in (10001, 10002)"
        );
    }

    #[test]
    fn a_stray_or_second_order_by_is_refused_or_left_to_jira() {
        assert_eq!(
            s("a = 1 ORDER BY key ORDER BY created"),
            Err(JqlError::TwoOrderBys)
        );
        // Inside brackets it isn't the query's ORDER BY; Jira will reject
        // it, still inside the projects.
        let got = s("(a = 1 ORDER BY key)").unwrap();
        assert_eq!(got.order, "");
        // Words that only contain "order" aren't it.
        let got = s("reorder = x AND orderby = y AND summary ~ \"order by\"").unwrap();
        assert_eq!(got.order, "");
    }

    #[test]
    fn order_by_can_t_smuggle_conditions_out() {
        // Whatever follows ORDER BY is outside the brackets, so it must not
        // be able to add conditions: Jira only accepts fields there, and
        // the brackets check still applies to it.
        assert_eq!(
            s("ORDER BY key) OR (project = SEC"),
            Err(JqlError::Unbalanced)
        );
    }

    #[test]
    fn long_or_odd_queries_are_refused() {
        assert_eq!(
            s(&"a".repeat(MAX_JQL_CHARS + 1)),
            Err(JqlError::TooLong(MAX_JQL_CHARS))
        );
        assert_eq!(s("a = 1\u{0}"), Err(JqlError::ControlCharacter));
        assert!(s("a = 1\nAND b = 2").is_ok());
    }

    #[test]
    fn backslashes_outside_strings_escape_one_character() {
        // `\)` isn't a closing bracket to Jira's parser either.
        assert!(s(r"summary ~ a\)").is_ok());
    }
}
