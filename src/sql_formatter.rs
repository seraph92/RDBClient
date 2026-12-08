// SQL 구문을 키워드 대문자화 및 절 단위 줄바꿈·들여쓰기로 가독성 있게 포맷팅하는 모듈

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    StringLit(String),
    QuotedIdent(String),
    LineComment(String),
    BlockComment(String),
    Punct(char),
    Operator(String),
}

pub fn format_sql(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let tokens = tokenize(trimmed);
    if tokens.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    let mut indent: usize = 0;
    let mut paren_stack: Vec<bool> = Vec::new(); // true면 서브쿼리 괄호
    let mut at_line_start = true;
    let mut prev_was_space_needing = false;
    let mut i = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        match tok {
            Token::LineComment(c) => {
                if !at_line_start {
                    out.push(' ');
                } else {
                    push_indent(&mut out, indent);
                }
                out.push_str(c.trim_end());
                out.push('\n');
                at_line_start = true;
                prev_was_space_needing = false;
            }
            Token::BlockComment(c) => {
                if at_line_start {
                    push_indent(&mut out, indent);
                } else {
                    out.push(' ');
                }
                out.push_str(c);
                at_line_start = false;
                prev_was_space_needing = true;
            }
            Token::Punct(';') => {
                out.push(';');
                out.push('\n');
                if i + 1 < tokens.len() {
                    out.push('\n');
                }
                indent = 0;
                paren_stack.clear();
                at_line_start = true;
                prev_was_space_needing = false;
            }
            Token::Punct(',') => {
                out.push(',');
                // SELECT 절 안이나 최상위 괄호 밖이면 줄바꿈으로 가독성 향상
                if paren_stack.is_empty() || *paren_stack.last().unwrap_or(&false) {
                    out.push('\n');
                    push_indent(&mut out, indent + 1);
                    at_line_start = false;
                    prev_was_space_needing = false;
                } else {
                    prev_was_space_needing = true;
                }
            }
            Token::Punct('(') => {
                let is_subquery = matches!(
                    tokens.get(i + 1),
                    Some(Token::Word(w)) if w.eq_ignore_ascii_case("SELECT") || w.eq_ignore_ascii_case("WITH")
                );
                if prev_was_space_needing && !at_line_start {
                    out.push(' ');
                } else if at_line_start {
                    push_indent(&mut out, indent);
                }
                out.push('(');
                paren_stack.push(is_subquery);
                if is_subquery {
                    indent += 1;
                    out.push('\n');
                    at_line_start = true;
                } else {
                    at_line_start = false;
                }
                prev_was_space_needing = false;
            }
            Token::Punct(')') => {
                let is_subquery = paren_stack.pop().unwrap_or(false);
                if is_subquery {
                    indent = indent.saturating_sub(1);
                    if !at_line_start {
                        out.push('\n');
                    }
                    push_indent(&mut out, indent);
                } else if at_line_start {
                    push_indent(&mut out, indent);
                }
                out.push(')');
                at_line_start = false;
                prev_was_space_needing = true;
            }
            Token::Punct('.') => {
                out.push('.');
                at_line_start = false;
                prev_was_space_needing = false;
            }
            Token::Punct(ch) => {
                if at_line_start {
                    push_indent(&mut out, indent);
                } else if prev_was_space_needing {
                    out.push(' ');
                }
                out.push(*ch);
                at_line_start = false;
                prev_was_space_needing = true;
            }
            Token::Operator(op) => {
                if at_line_start {
                    push_indent(&mut out, indent);
                } else {
                    out.push(' ');
                }
                out.push_str(op);
                at_line_start = false;
                prev_was_space_needing = true;
            }
            Token::StringLit(s) | Token::QuotedIdent(s) => {
                if at_line_start {
                    push_indent(&mut out, indent);
                } else if prev_was_space_needing {
                    out.push(' ');
                }
                out.push_str(s);
                at_line_start = false;
                prev_was_space_needing = true;
            }
            Token::Word(w) => {
                let upper = w.to_ascii_uppercase();

                // 2단어 절 확인 (GROUP BY, ORDER BY, LEFT JOIN 등)
                if let Some(Token::Word(next_w)) = tokens.get(i + 1) {
                    let pair = format!("{} {}", upper, next_w.to_ascii_uppercase());
                    if is_two_word_clause(&pair) {
                        if !at_line_start {
                            out.push('\n');
                        }
                        push_indent(&mut out, indent);
                        out.push_str(&pair);
                        at_line_start = false;
                        prev_was_space_needing = true;
                        i += 2;
                        continue;
                    }
                }

                if is_major_clause(&upper) {
                    if !at_line_start {
                        out.push('\n');
                    }
                    push_indent(&mut out, indent);
                    out.push_str(&upper);
                    if upper == "SELECT" {
                        out.push('\n');
                        push_indent(&mut out, indent + 1);
                        at_line_start = false;
                        prev_was_space_needing = false;
                    } else {
                        at_line_start = false;
                        prev_was_space_needing = true;
                    }
                } else if upper == "AND" || upper == "OR" {
                    if !at_line_start {
                        out.push('\n');
                    }
                    push_indent(&mut out, indent + 1);
                    out.push_str(&upper);
                    at_line_start = false;
                    prev_was_space_needing = true;
                } else {
                    let rendered = if is_sql_keyword(&upper) {
                        upper
                    } else {
                        w.clone()
                    };
                    if at_line_start {
                        push_indent(&mut out, indent);
                    } else if prev_was_space_needing {
                        out.push(' ');
                    }
                    out.push_str(&rendered);
                    at_line_start = false;
                    // 함수 호출 `COUNT(` 앞에서는 공백 생략
                    prev_was_space_needing = !matches!(tokens.get(i + 1), Some(Token::Punct('(')));
                }
            }
        }
        i += 1;
    }

    out.trim_end().to_string()
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn is_two_word_clause(s: &str) -> bool {
    matches!(
        s,
        "GROUP BY"
            | "ORDER BY"
            | "INNER JOIN"
            | "LEFT JOIN"
            | "RIGHT JOIN"
            | "FULL JOIN"
            | "CROSS JOIN"
            | "OUTER JOIN"
            | "INSERT INTO"
            | "DELETE FROM"
            | "UNION ALL"
            | "FETCH FIRST"
            | "FETCH NEXT"
    )
}

fn is_major_clause(s: &str) -> bool {
    matches!(
        s,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "JOIN"
            | "ON"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "VALUES"
            | "UPDATE"
            | "SET"
            | "UNION"
            | "WITH"
    )
}

fn is_sql_keyword(s: &str) -> bool {
    matches!(
        s,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "AND"
            | "OR"
            | "NOT"
            | "IN"
            | "IS"
            | "NULL"
            | "AS"
            | "ON"
            | "JOIN"
            | "INNER"
            | "LEFT"
            | "RIGHT"
            | "FULL"
            | "OUTER"
            | "CROSS"
            | "GROUP"
            | "BY"
            | "ORDER"
            | "ASC"
            | "DESC"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "FETCH"
            | "FIRST"
            | "NEXT"
            | "ROWS"
            | "ONLY"
            | "INSERT"
            | "INTO"
            | "VALUES"
            | "UPDATE"
            | "SET"
            | "DELETE"
            | "CREATE"
            | "TABLE"
            | "VIEW"
            | "INDEX"
            | "ALTER"
            | "DROP"
            | "TRUNCATE"
            | "DISTINCT"
            | "COUNT"
            | "SUM"
            | "AVG"
            | "MIN"
            | "MAX"
            | "CASE"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "BETWEEN"
            | "LIKE"
            | "ILIKE"
            | "EXISTS"
            | "UNION"
            | "ALL"
            | "WITH"
            | "PRIMARY"
            | "KEY"
            | "DUAL"
    )
}

fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 줄 주석 --
        if ch == '-' && chars.get(i + 1) == Some(&'-') {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            tokens.push(Token::LineComment(chars[start..i].iter().collect()));
            continue;
        }
        // 블록 주석 /* ... */
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            let start = i;
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            tokens.push(Token::BlockComment(chars[start..i].iter().collect()));
            continue;
        }
        // 문자열 리터럴 '...'
        if ch == '\'' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(Token::StringLit(chars[start..i].iter().collect()));
            continue;
        }
        // 큰따옴표/백틱 식별자
        if ch == '"' || ch == '`' {
            let quote = ch;
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            tokens.push(Token::QuotedIdent(chars[start..i].iter().collect()));
            continue;
        }
        // 2글자 연산자
        if let Some(&next) = chars.get(i + 1) {
            let two: String = [ch, next].iter().collect();
            if matches!(two.as_str(), "<=" | ">=" | "<>" | "!=" | "||" | "::") {
                tokens.push(Token::Operator(two));
                i += 2;
                continue;
            }
        }
        if matches!(ch, '(' | ')' | ',' | ';' | '.') {
            tokens.push(Token::Punct(ch));
            i += 1;
            continue;
        }
        if matches!(ch, '=' | '<' | '>' | '+' | '-' | '*' | '/') {
            tokens.push(Token::Operator(ch.to_string()));
            i += 1;
            continue;
        }
        // 단어 / 숫자 / 식별자
        let start = i;
        while i < chars.len()
            && !chars[i].is_whitespace()
            && !matches!(
                chars[i],
                '(' | ')' | ',' | ';' | '.' | '=' | '<' | '>' | '+' | '-' | '*' | '/' | '\'' | '"' | '`'
            )
        {
            i += 1;
        }
        tokens.push(Token::Word(chars[start..i].iter().collect()));
    }

    tokens
}
