//! Строка поиска: разбор и условие SQL.
//!
//! Синтаксис (упрощённый Calibre):
//! - слова ищутся по началу слов в названии, авторах, серии и тегах: `толст войн`;
//! - `"слова в кавычках"` — фраза;
//! - `поле:значение` — подстрока без учёта регистра: `author:толст`, `tag:фант`, `series:маяк`;
//! - `поле:"=значение"` — точное совпадение: `author:"=Лев Толстой"`;
//! - `title:`, `publisher:`, `description:` — по началу слов в этом поле;
//! - `format:epub`, `language:ru`, `isbn:978…`, `rating:4`, `rating:>=4`, `rating:0` (без оценки);
//! - минус перед условием исключает его: `-tag:фантастика`;
//! - все условия должны выполняться одновременно (И). Поля можно писать по-русски: `автор:`, `тег:`…

use rusqlite::types::Value;

use super::sort::fold;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// Совпадение целиком (значение уже приведено через fold).
    Exact(String),
    /// Подстрока (значение уже приведено через fold).
    Contains(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    /// Название, авторы, серия и теги.
    Any,
    Title,
    Publisher,
    Description,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// Полнотекстовый поиск по началу слов.
    Text {
        field: TextField,
        text: String,
    },
    Author(Match),
    Series(Match),
    Tag(Match),
    /// Код формата в базе (EPUB, FB2, FBZ, PDF).
    Format(String),
    Rating(Cmp, u8),
    /// Начало кода языка в нижнем регистре.
    Language(String),
    /// Цифры ISBN (подстрока).
    Isbn(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    pub negated: bool,
    pub term: Term,
}

#[derive(Clone, Copy)]
enum Field {
    Author,
    Series,
    Tag,
    Format,
    Rating,
    Title,
    Publisher,
    Description,
    Language,
    Isbn,
}

fn field(name: &str) -> Option<Field> {
    Some(match name.to_lowercase().as_str() {
        "author" | "authors" | "автор" | "авторы" => Field::Author,
        "series" | "серия" => Field::Series,
        "tag" | "tags" | "тег" | "теги" | "метка" => Field::Tag,
        "format" | "formats" | "формат" => Field::Format,
        "rating" | "рейтинг" | "оценка" => Field::Rating,
        "title" | "название" => Field::Title,
        "publisher" | "издатель" => Field::Publisher,
        "description" | "comments" | "описание" | "аннотация" => {
            Field::Description
        }
        "language" | "lang" | "язык" => Field::Language,
        "isbn" => Field::Isbn,
        _ => return None,
    })
}

/// Разбирает строку поиска. Ошибок не бывает: непонятное ищется как обычный текст,
/// пустые и недописанные условия (`rating:`) пропускаются.
pub fn parse(input: &str) -> Vec<Clause> {
    let chars: Vec<char> = input.chars().collect();
    let mut clauses = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut negated = false;
        if chars[i] == '-' && chars.get(i + 1).is_some_and(|c| !c.is_whitespace()) {
            negated = true;
            i += 1;
        }
        let name_end = (i..chars.len())
            .find(|&j| !chars[j].is_alphabetic())
            .unwrap_or(chars.len());
        if name_end > i && chars.get(name_end) == Some(&':') {
            let name: String = chars[i..name_end].iter().collect();
            if let Some(f) = field(&name) {
                let (value, next) = read_value(&chars, name_end + 1);
                i = next;
                if let Some(term) = make_term(f, &value) {
                    clauses.push(Clause { negated, term });
                }
                continue;
            }
        }
        let (value, next) = read_value(&chars, i);
        i = next;
        if !value.trim().is_empty() {
            clauses.push(Clause {
                negated,
                term: Term::Text {
                    field: TextField::Any,
                    text: value,
                },
            });
        }
    }
    clauses
}

/// Значение: в кавычках (`""` внутри — кавычка) или до пробела.
fn read_value(chars: &[char], start: usize) -> (String, usize) {
    if chars.get(start) == Some(&'"') {
        let mut value = String::new();
        let mut k = start + 1;
        while k < chars.len() {
            if chars[k] == '"' {
                if chars.get(k + 1) == Some(&'"') {
                    value.push('"');
                    k += 2;
                    continue;
                }
                k += 1;
                break;
            }
            value.push(chars[k]);
            k += 1;
        }
        (value, k)
    } else {
        let end = (start..chars.len())
            .find(|&k| chars[k].is_whitespace())
            .unwrap_or(chars.len());
        (chars[start..end].iter().collect(), end)
    }
}

fn make_term(f: Field, raw: &str) -> Option<Term> {
    let value = raw.trim();
    let (exact, value) = match value.strip_prefix('=') {
        Some(rest) => (true, rest.trim()),
        None => (false, value),
    };
    if value.is_empty() {
        return None;
    }
    let name_match = || {
        let v = fold(value);
        if exact {
            Match::Exact(v)
        } else {
            Match::Contains(v)
        }
    };
    Some(match f {
        Field::Author => Term::Author(name_match()),
        Field::Series => Term::Series(name_match()),
        Field::Tag => Term::Tag(name_match()),
        Field::Format => Term::Format(format_code(value)),
        Field::Rating => {
            let (cmp, n) = rating(if exact { raw.trim() } else { value })?;
            Term::Rating(cmp, n)
        }
        Field::Title => Term::Text {
            field: TextField::Title,
            text: value.to_string(),
        },
        Field::Publisher => Term::Text {
            field: TextField::Publisher,
            text: value.to_string(),
        },
        Field::Description => Term::Text {
            field: TextField::Description,
            text: value.to_string(),
        },
        Field::Language => Term::Language(value.to_lowercase()),
        Field::Isbn => {
            let digits: String = value
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_uppercase();
            if digits.is_empty() {
                return None;
            }
            Term::Isbn(digits)
        }
    })
}

fn format_code(value: &str) -> String {
    match value.to_lowercase().as_str() {
        "fb2.zip" | "fbz" | "fb2zip" => "FBZ".to_string(),
        other => other.to_uppercase(),
    }
}

fn rating(value: &str) -> Option<(Cmp, u8)> {
    let v = value.trim();
    let (cmp, rest) = if let Some(r) = v.strip_prefix(">=") {
        (Cmp::Ge, r)
    } else if let Some(r) = v.strip_prefix("<=") {
        (Cmp::Le, r)
    } else if let Some(r) = v.strip_prefix('>') {
        (Cmp::Gt, r)
    } else if let Some(r) = v.strip_prefix('<') {
        (Cmp::Lt, r)
    } else if let Some(r) = v.strip_prefix('=') {
        (Cmp::Eq, r)
    } else {
        (Cmp::Eq, v)
    };
    let n: u8 = rest.trim().parse().ok()?;
    (n <= 5).then_some((cmp, n))
}

/// Условие для WHERE: части объединяются через AND.
#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub conditions: Vec<String>,
    pub params: Vec<Value>,
}

impl Filter {
    /// ` WHERE a AND b` или пустая строка.
    pub fn where_clause(&self) -> String {
        if self.conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", self.conditions.join(" AND "))
        }
    }
}

/// Строка поиска → условие SQL (таблица книг в запросе называется `b`).
pub fn filter(query: &str) -> Filter {
    compile(&parse(query))
}

pub fn compile(clauses: &[Clause]) -> Filter {
    let mut filter = Filter::default();
    // Все положительные текстовые условия — один запрос к полнотекстовому индексу.
    let positive: Vec<String> = clauses
        .iter()
        .filter(|c| !c.negated)
        .filter_map(|c| match &c.term {
            Term::Text { field, text } => fts_query(*field, text),
            _ => None,
        })
        .collect();
    if !positive.is_empty() {
        filter
            .conditions
            .push("b.id IN (SELECT rowid FROM books_fts WHERE books_fts MATCH ?)".into());
        filter.params.push(Value::Text(positive.join(" AND ")));
    }
    for clause in clauses {
        match &clause.term {
            Term::Text { field, text } => {
                if clause.negated
                    && let Some(q) = fts_query(*field, text)
                {
                    filter.conditions.push(
                        "b.id NOT IN (SELECT rowid FROM books_fts WHERE books_fts MATCH ?)".into(),
                    );
                    filter.params.push(Value::Text(q));
                }
            }
            term => {
                let condition = condition(term, clause.negated, &mut filter.params);
                filter.conditions.push(condition);
            }
        }
    }
    filter
}

/// Запрос FTS5: фраза по началу слов в нужных столбцах. None — если в тексте нет ни буквы, ни цифры.
fn fts_query(field: TextField, text: &str) -> Option<String> {
    if !text.chars().any(char::is_alphanumeric) {
        return None;
    }
    let columns = match field {
        TextField::Any => "title authors series tags",
        TextField::Title => "title",
        TextField::Publisher => "publisher",
        TextField::Description => "description",
    };
    Some(format!(
        "{{{columns}}} : \"{}\" *",
        text.replace('"', "\"\"")
    ))
}

fn like_pattern(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

fn name_condition(column: &str, m: &Match, params: &mut Vec<Value>) -> String {
    match m {
        Match::Exact(v) => {
            params.push(Value::Text(v.clone()));
            format!("{column} = ?")
        }
        Match::Contains(v) => {
            params.push(Value::Text(like_pattern(v)));
            format!("{column} LIKE ? ESCAPE '\\'")
        }
    }
}

/// Условие для нетекстового поля. Подзапросы выбирают id книг, поэтому отрицание (NOT IN)
/// работает и для книг без серии или тегов.
fn condition(term: &Term, negated: bool, params: &mut Vec<Value>) -> String {
    let not = if negated { "NOT " } else { "" };
    match term {
        Term::Author(m) => {
            let c = name_condition("a.key", m, params);
            format!(
                "b.id {not}IN (SELECT ba.book_id FROM book_authors ba JOIN authors a ON a.id = ba.author_id WHERE {c})"
            )
        }
        Term::Tag(m) => {
            let c = name_condition("t.sort", m, params);
            format!(
                "b.id {not}IN (SELECT bt.book_id FROM book_tags bt JOIN tags t ON t.id = bt.tag_id WHERE {c})"
            )
        }
        Term::Series(m) => {
            let c = name_condition("s.sort", m, params);
            format!(
                "b.id {not}IN (SELECT sb.id FROM books sb JOIN series s ON s.id = sb.series_id WHERE {c})"
            )
        }
        Term::Format(code) => {
            params.push(Value::Text(code.clone()));
            format!("b.id {not}IN (SELECT f.book_id FROM formats f WHERE f.format = ?)")
        }
        Term::Rating(cmp, n) => {
            params.push(Value::Integer(i64::from(*n)));
            let op = match cmp {
                Cmp::Eq => "=",
                Cmp::Lt => "<",
                Cmp::Le => "<=",
                Cmp::Gt => ">",
                Cmp::Ge => ">=",
            };
            format!("{not}(b.rating {op} ?)")
        }
        Term::Language(code) => {
            params.push(Value::Text(format!("{}%", code.replace(['%', '_'], ""))));
            format!("{not}(lower(coalesce(b.language, '')) LIKE ?)")
        }
        Term::Isbn(digits) => {
            params.push(Value::Text(like_pattern(digits)));
            format!("{not}(coalesce(b.isbn, '') LIKE ? ESCAPE '\\')")
        }
        Term::Text { .. } => unreachable!("текстовые условия собираются в запрос FTS"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Clause {
        Clause {
            negated: false,
            term: Term::Text {
                field: TextField::Any,
                text: t.into(),
            },
        }
    }

    #[test]
    fn parses_words_phrases_and_fields() {
        let clauses =
            parse(r#"война "и мир" author:толст tag:"=Русская классика" -format:pdf rating:>=4"#);
        assert_eq!(
            clauses,
            vec![
                text("война"),
                text("и мир"),
                Clause {
                    negated: false,
                    term: Term::Author(Match::Contains("толст".into()))
                },
                Clause {
                    negated: false,
                    term: Term::Tag(Match::Exact("русская классика".into()))
                },
                Clause {
                    negated: true,
                    term: Term::Format("PDF".into())
                },
                Clause {
                    negated: false,
                    term: Term::Rating(Cmp::Ge, 4)
                },
            ]
        );
    }

    #[test]
    fn russian_field_names_and_quotes_inside_values() {
        let clauses = parse(r#"автор:"=Лев Толстой" серия:маяк тег:"a ""b""""#);
        assert_eq!(
            clauses[0].term,
            Term::Author(Match::Exact("лев толстой".into()))
        );
        assert_eq!(
            clauses[1].term,
            Term::Series(Match::Contains("маяк".into()))
        );
        assert_eq!(
            clauses[2].term,
            Term::Tag(Match::Contains(r#"a "b""#.into()))
        );
    }

    #[test]
    fn unknown_fields_and_unfinished_terms_are_text_or_skipped() {
        assert_eq!(parse("foo:bar"), vec![text("foo:bar")]);
        assert_eq!(parse("rating: author:"), vec![]);
        assert_eq!(parse("rating:9"), vec![]);
        assert_eq!(parse("-"), vec![text("-")]);
        assert_eq!(parse("   "), vec![]);
    }

    #[test]
    fn formats_have_aliases() {
        assert_eq!(parse("format:fb2.zip")[0].term, Term::Format("FBZ".into()));
        assert_eq!(parse("формат:Epub")[0].term, Term::Format("EPUB".into()));
    }

    #[test]
    fn compiles_text_into_single_fts_query() {
        let f = filter("война мир -наполеон");
        assert_eq!(f.conditions.len(), 2);
        assert_eq!(
            f.params[0],
            Value::Text(r#"{title authors series tags} : "война" * AND {title authors series tags} : "мир" *"#.into())
        );
        assert!(f.conditions[1].starts_with("b.id NOT IN"));
    }

    #[test]
    fn escapes_like_wildcards() {
        let f = filter("tag:100%_x");
        assert_eq!(f.params[0], Value::Text(r"%100\%\_x%".into()));
    }

    #[test]
    fn punctuation_only_text_is_ignored() {
        assert!(filter("— …").conditions.is_empty());
    }
}
