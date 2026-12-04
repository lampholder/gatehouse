//! Tidying Google's Markdown export so that what Claude reads is the
//! document's own text.
//!
//! Drive escapes punctuation that Markdown could misread (`Hello\!`,
//! `1\. Item`). Left in, the backslashes stop Claude quoting the document
//! exactly and turn up in any diff against it. They're removed everywhere
//! except code, where a backslash is the document's own. The cost: a literal
//! `*` or `#` reads the same as Markdown syntax. For reading, that's the
//! better trade.

/// The text with Markdown backslash escapes undone outside code.
pub fn unescape(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    // The open fence's character and length, inside a fenced code block.
    let mut fence: Option<(char, usize)> = None;
    for line in md.split_inclusive('\n') {
        match (fence, fence_of(line)) {
            (None, Some(f)) => {
                fence = Some(f);
                out.push_str(line);
            }
            (Some((c, n)), Some((c2, n2))) if c == c2 && n2 >= n && closes(line) => {
                fence = None;
                out.push_str(line);
            }
            (Some(_), _) => out.push_str(line),
            (None, None) => unescape_line(line, &mut out),
        }
    }
    out
}

/// The fence a line starts with: up to three spaces, then three or more
/// backticks or tildes.
fn fence_of(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.chars().take_while(|x| *x == c).count();
    // A backtick fence's info string can't hold a backtick: "```x```" is code
    // inside a line.
    if c == '`' && rest[n..].contains('`') {
        return None;
    }
    (n >= 3).then_some((c, n))
}

/// A closing fence has nothing after it but spaces.
fn closes(line: &str) -> bool {
    let t = line.trim();
    let c = t.chars().next().unwrap_or(' ');
    t.chars().all(|x| x == c)
}

fn unescape_line(line: &str, out: &mut String) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && chars.get(i + 1).is_some_and(|n| n.is_ascii_punctuation()) {
            out.push(chars[i + 1]);
            i += 2;
        } else if c == '`' {
            let n = run(&chars, i);
            // A code span ends at the next run of exactly as many backticks.
            let mut j = i + n;
            let end = loop {
                if j >= chars.len() {
                    break None;
                }
                if chars[j] == '`' {
                    let m = run(&chars, j);
                    if m == n {
                        break Some(j + m);
                    }
                    j += m;
                } else {
                    j += 1;
                }
            };
            let stop = end.unwrap_or(i + n);
            out.extend(&chars[i..stop]);
            i = stop;
        } else {
            out.push(c);
            i += 1;
        }
    }
}

fn run(chars: &[char], at: usize) -> usize {
    chars[at..].iter().take_while(|c| **c == '`').count()
}

#[cfg(test)]
mod tests {
    use super::unescape;

    #[test]
    fn escapes_are_undone_in_text() {
        assert_eq!(
            unescape("Hello\\! It's 1\\. done\\_now"),
            "Hello! It's 1. done_now"
        );
        assert_eq!(unescape("a \\\\ b"), "a \\ b");
        assert_eq!(unescape("\\# Not a heading\n"), "# Not a heading\n");
        // Links, as Drive exports them.
        assert_eq!(
            unescape(
                "[doc](https\\://docs.google.com/d/a\\_b) and <https\\://x.io> \\$1 \\<tag\\>"
            ),
            "[doc](https://docs.google.com/d/a_b) and <https://x.io> $1 <tag>"
        );
        // Only punctuation is escaped: anything else keeps its backslash.
        assert_eq!(unescape("C:\\Users and \\n"), "C:\\Users and \\n");
        // A backslash at the end of a line is a line break.
        assert_eq!(unescape("one\\\ntwo"), "one\\\ntwo");
    }

    #[test]
    fn code_is_left_alone() {
        assert_eq!(unescape("run `a\\!b` now\\!"), "run `a\\!b` now!");
        assert_eq!(unescape("``x ` \\* y`` \\*"), "``x ` \\* y`` *");
        // An escaped backtick doesn't open a span.
        assert_eq!(unescape("\\`not code\\*"), "`not code*");
        // A backtick with no partner is just a backtick.
        assert_eq!(unescape("it`s \\*fine\\*"), "it`s *fine*");
        let fenced = "```sh\necho hi\\!\n```\nafter\\!\n";
        assert_eq!(unescape(fenced), "```sh\necho hi\\!\n```\nafter!\n");
        // A shorter fence or one of the other kind doesn't close it.
        let nested = "````\n```\nx\\!\n~~~\n````\ny\\!";
        assert_eq!(unescape(nested), "````\n```\nx\\!\n~~~\n````\ny!");
        assert_eq!(unescape("```x\\!``` y\\!"), "```x\\!``` y!");
        // An unclosed fence runs to the end.
        assert_eq!(unescape("~~~\na\\!"), "~~~\na\\!");
    }

    #[test]
    fn other_text_passes_through() {
        let s = "# Title\n\n| a | b |\n|---|---|\n| ünï | 🦀 |\n";
        assert_eq!(unescape(s), s);
    }
}
