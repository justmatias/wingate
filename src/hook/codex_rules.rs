//! Reads Codex's `.rules` files, which are written in Starlark, a small Python.
//!
//! This reads only literal `prefix_rule(...)` calls. Anything else that could hold a
//! rule counts as one that may match, so no rule is missed.

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Text(String),
    Name(String),
    Symbol(char),
}

/// A rule that forbids a command or asks about it.
#[derive(Debug, PartialEq)]
pub enum Rule {
    /// It matches a command with one choice of each group. `None` is any word.
    Words(Vec<Vec<Option<String>>>),
    /// We cannot tell what it matches.
    Unknown,
}

/// Find the rules in a file, except those that only allow commands.
pub fn read_rules(text: &str) -> Vec<Rule> {
    let Some(tokens) = tokenize(text) else {
        return vec![Rule::Unknown];
    };
    if !is_balanced(&tokens) {
        return vec![Rule::Unknown];
    }
    let is_rule = |token: &Token| *token == Token::Name("prefix_rule".into());
    (0..tokens.len())
        .filter(|index| is_rule(&tokens[*index]))
        .filter_map(|index| read_rule(&tokens[index + 1..]))
        .collect()
}

/// Read the arguments after `prefix_rule`. Returns `None` for a rule that allows.
fn read_rule(tokens: &[Token]) -> Option<Rule> {
    let Some(arguments) = read_group(tokens, '(') else {
        // It was given another name, so its calls cannot be found.
        return Some(Rule::Unknown);
    };
    let (mut pattern, mut decision) = (None, None);
    for argument in split_items(arguments) {
        let [Token::Name(name), Token::Symbol('='), value @ ..] = argument else {
            return Some(Rule::Unknown);
        };
        match name.as_str() {
            "pattern" => pattern = Some(value),
            "decision" => decision = Some(value),
            _ => {}
        }
    }
    if decision.is_none_or(|value| *value == [Token::Text("allow".into())]) {
        return None;
    }
    let Some(items) = pattern.and_then(|value| read_whole_group(value, '[')) else {
        return Some(Rule::Unknown);
    };
    let words = split_items(items).map(|item| match read_whole_group(item, '[') {
        Some(choices) => split_items(choices).map(read_word).collect(),
        None => vec![read_word(item)],
    });
    Some(Rule::Words(words.collect()))
}

fn read_word(tokens: &[Token]) -> Option<String> {
    match tokens {
        [Token::Text(text)] => Some(text.clone()),
        _ => None,
    }
}

/// Read what is between `open`, which must come first, and the bracket that closes it.
fn read_group(tokens: &[Token], open: char) -> Option<&[Token]> {
    if tokens.first() != Some(&Token::Symbol(open)) {
        return None;
    }
    let mut depth = 0;
    let end = tokens.iter().position(|token| {
        depth += measure_depth(token);
        depth == 0
    })?;
    Some(&tokens[1..end])
}

/// The same, when nothing may follow the closing bracket.
fn read_whole_group(tokens: &[Token], open: char) -> Option<&[Token]> {
    read_group(tokens, open).filter(|group| group.len() + 2 == tokens.len())
}

/// Split at the commas that are not inside brackets.
fn split_items(tokens: &[Token]) -> impl Iterator<Item = &[Token]> {
    let mut depth = 0;
    tokens
        .split(move |token| {
            depth += measure_depth(token);
            depth == 0 && *token == Token::Symbol(',')
        })
        .filter(|item| !item.is_empty())
}

fn measure_depth(token: &Token) -> i32 {
    match token {
        Token::Symbol('(' | '[' | '{') => 1,
        Token::Symbol(')' | ']' | '}') => -1,
        _ => 0,
    }
}

fn is_balanced(tokens: &[Token]) -> bool {
    let mut open = Vec::new();
    for token in tokens {
        match token {
            Token::Symbol('(') => open.push(')'),
            Token::Symbol('[') => open.push(']'),
            Token::Symbol('{') => open.push('}'),
            Token::Symbol(close @ (')' | ']' | '}')) if open.pop() != Some(*close) => {
                return false;
            }
            _ => {}
        }
    }
    open.is_empty()
}

/// Split a file into tokens. Returns `None` for text that never ends, and for text
/// that has escapes or a prefix, whose value we would have to work out.
fn tokenize(text: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let end = if first == '#' {
            rest.find('\n').unwrap_or(rest.len())
        } else if matches!(first, '\'' | '"') {
            let long_quote = first.to_string().repeat(3);
            let quote = if rest.starts_with(&long_quote) {
                long_quote
            } else {
                first.to_string()
            };
            let content = &rest[quote.len()..];
            let content = &content[..content.find(&quote)?];
            if content.contains('\\') || (quote.len() == 1 && content.contains('\n')) {
                return None;
            }
            if matches!(tokens.last(), Some(Token::Name(name)) if rest_is_prefixed(text, rest, name))
            {
                return None;
            }
            tokens.push(Token::Text(content.to_owned()));
            content.len() + 2 * quote.len()
        } else if first.is_alphanumeric() || first == '_' {
            let is_part = |next: char| next.is_alphanumeric() || next == '_';
            let end = rest.find(|next| !is_part(next)).unwrap_or(rest.len());
            tokens.push(Token::Name(rest[..end].to_owned()));
            end
        } else {
            if !first.is_whitespace() {
                tokens.push(Token::Symbol(first));
            }
            first.len_utf8()
        };
        rest = &rest[end..];
    }
    Some(tokens)
}

/// Whether `name` touches the quote that starts `rest`, as in `r"text"`.
fn rest_is_prefixed(text: &str, rest: &str, name: &str) -> bool {
    text[..text.len() - rest.len()].ends_with(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(groups: &[&[&str]]) -> Rule {
        let read = |group: &&[&str]| group.iter().map(|word| Some((*word).to_owned())).collect();
        Rule::Words(groups.iter().map(read).collect())
    }

    #[test]
    fn rules_are_read_when_they_are_literal() {
        let text = r#"
# prefix_rule(pattern=["commented"], decision="forbidden")
prefix_rule(
    pattern=["git", ["push", 'fetch'],],  # trailing commas are fine
    decision="prompt",
    justification="""Ask (first,
please""",
    match=["git push origin", ["git", "fetch"]],
)
"#;
        assert_eq!(read_rules(text), [words(&[&["git"], &["push", "fetch"]])]);
    }

    #[test]
    fn rules_that_allow_are_left_out() {
        let text = "prefix_rule(pattern=['a'])\nprefix_rule(pattern=['b'], decision='allow')";
        assert_eq!(read_rules(text), []);
    }

    #[test]
    fn rule_is_unknown_when_it_is_not_literal() {
        for text in [
            "prefix_rule(['a'], 'forbidden')",
            "prefix_rule(pattern=words, decision='prompt')",
            "prefix_rule(pattern=['a'] + words, decision='prompt')",
            "prefix_rule(decision='prompt')",
            "rule = prefix_rule",
            r"prefix_rule(pattern=['\x61'], decision='prompt')",
            "prefix_rule(pattern=[r'a'], decision='prompt')",
            "prefix_rule(pattern=['a], decision='prompt')",
            "not a rule (",
            "[)",
        ] {
            assert_eq!(read_rules(text), [Rule::Unknown], "{text}");
        }
    }

    #[test]
    fn word_is_unknown_when_it_is_not_literal() {
        let text = "prefix_rule(pattern=['a', word, 'b' 'c'], decision=choice)";
        let expected = vec![vec![Some("a".into())], vec![None], vec![None]];
        assert_eq!(read_rules(text), [Rule::Words(expected)]);
    }
}
