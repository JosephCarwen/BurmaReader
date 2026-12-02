//! Строка поиска: разбор и условие SQL.
//!
//! Синтаксис (упрощённый Calibre):
//! - слова ищутся по началу слов в названии, авторах, серии и тегах: `толст войн`;
//! - `"слова в кавычках"` — фраза;
//! - `поле:значение` — подстрока без учёта регистра: `author:толст`, `tag:фант`, `series:маяк`;
//! - `поле:"=значение"` — точное совпадение: `author:"=Лев Толстой"`;
//! - `publisher:` — подстрока в издателе, как у серии;
//! - `title:`, `description:` — по началу слов в этом поле;
//! - `format:epub`, `language:ru`, `isbn:978…`, `rating:4`, `rating:>=4`, `rating:0` (без оценки);
//! - минус перед условием исключает его: `-tag:фантастика`;
//! - условия без связки должны выполняться одновременно; `or` — любое из них, `and` — все,
//!   `not` — исключить; скобки группируют: `(tag:фэнтези or tag:сказки) -rating:0`
//!   (`and` связывает сильнее `or`, как в Calibre);
//! - `status:read` (`reading`, `want`, `none`; по-русски — `статус:прочитано`, `читаю`, `хочу`, `нет`),
//!   `status:true` — любой статус; `shelf:имя` — полка (подстрока или `=` точно);
//! - `search:имя` — сохранённый поиск (подставляется его запрос);
//! - поля можно писать по-русски: `автор:`, `тег:`, `поиск:`…

use rusqlite::types::Value;

use super::custom::{self, CustomColumn};
use super::shelves::{self, StatusFilter};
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
    Publisher(Match),
    /// Код формата в базе (EPUB, FB2, FBZ, PDF).
    Format(String),
    Rating(Cmp, u8),
    /// Начало кода языка в нижнем регистре.
    Language(String),
    /// Цифры ISBN (подстрока).
    Isbn(String),
    /// Статус чтения.
    Status(StatusFilter),
    /// Полка.
    Shelf(Match),
    /// Сохранённый поиск по имени (приведённому через fold).
    Saved(String),
    /// Свой столбец: имя для поиска и значение как есть (его разбирает custom::condition).
    Custom {
        label: String,
        value: String,
    },
    /// Дубли: книги с теми же названием и авторами (или только названием).
    Duplicate {
        title_only: bool,
    },
    /// Книги по номерам (по возрастанию, без повторов).
    Ids(Vec<i64>),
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
    Saved,
    Custom,
    Duplicate,
    Id,
    Status,
    Shelf,
}

fn field(name: &str) -> Option<Field> {
    if name.starts_with('#') {
        return (name.len() > 1).then_some(Field::Custom);
    }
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
        "id" => Field::Id,
        "status" | "статус" => Field::Status,
        "shelf" | "shelves" | "полка" | "полки" => Field::Shelf,
        "search" | "поиск" => Field::Saved,
        "duplicate" | "duplicates" | "дубли" | "дубль" | "дубликат" | "дубликаты" => {
            Field::Duplicate
        }
        _ => return None,
    })
}

/// Выражение поиска.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Clause(Clause),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Not(Box<Expr>),
}

impl Expr {
    fn group(mut items: Vec<Expr>, make: fn(Vec<Expr>) -> Expr) -> Option<Expr> {
        match items.len() {
            0 => None,
            1 => items.pop(),
            _ => Some(make(items)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    And,
    Or,
    Not,
    Clause(Clause),
}

/// Имя поля: необязательная `#` (свой столбец), затем буквы, цифры и `_`.
fn field_name_end(chars: &[char], start: usize) -> usize {
    let mut end = start;
    if chars.get(end) == Some(&'#') {
        end += 1;
    }
    while chars
        .get(end)
        .is_some_and(|c| c.is_alphanumeric() || *c == '_')
    {
        end += 1;
    }
    end
}

fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => {
                i += 1;
                continue;
            }
            '(' => {
                tokens.push(Token::Open);
                i += 1;
                continue;
            }
            ')' => {
                tokens.push(Token::Close);
                i += 1;
                continue;
            }
            _ => {}
        }
        let mut negated = false;
        if chars[i] == '-' && chars.get(i + 1).is_some_and(|c| !c.is_whitespace()) {
            i += 1;
            if chars[i] == '(' {
                tokens.push(Token::Not);
                continue;
            }
            negated = true;
        }
        let name_end = field_name_end(&chars, i);
        if name_end > i && chars.get(name_end) == Some(&':') {
            let name: String = chars[i..name_end].iter().collect();
            if let Some(f) = field(&name) {
                let (value, next) = read_value(&chars, name_end + 1);
                i = next;
                if let Some(term) = make_term(f, &name, &value) {
                    tokens.push(Token::Clause(Clause { negated, term }));
                }
                continue;
            }
        }
        let quoted = chars[i] == '"';
        let (value, next) = read_value(&chars, i);
        i = next;
        if !negated && !quoted {
            let op = match value.to_lowercase().as_str() {
                "and" => Some(Token::And),
                "or" => Some(Token::Or),
                "not" => Some(Token::Not),
                _ => None,
            };
            if let Some(op) = op {
                tokens.push(op);
                continue;
            }
        }
        if !value.trim().is_empty() {
            tokens.push(Token::Clause(Clause {
                negated,
                term: Term::Text {
                    field: TextField::Any,
                    text: value,
                },
            }));
        }
    }
    tokens
}

/// Разбор по приоритетам: or < and (в том числе без связки) < not.
struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn or(&mut self) -> Option<Expr> {
        let mut items = Vec::new();
        loop {
            items.extend(self.and());
            if self.peek() == Some(&Token::Or) {
                self.pos += 1;
            } else {
                break;
            }
        }
        Expr::group(items, Expr::Or)
    }

    fn and(&mut self) -> Option<Expr> {
        let mut items = Vec::new();
        loop {
            match self.peek() {
                None | Some(Token::Or | Token::Close) => break,
                Some(Token::And) => self.pos += 1,
                Some(_) => items.extend(self.unary()),
            }
        }
        Expr::group(items, Expr::And)
    }

    fn unary(&mut self) -> Option<Expr> {
        let token = self.tokens.get(self.pos).cloned()?;
        self.pos += 1;
        match token {
            Token::Not => self.unary().map(|e| Expr::Not(Box::new(e))),
            Token::Open => {
                let inner = self.or();
                if self.peek() == Some(&Token::Close) {
                    self.pos += 1;
                }
                inner
            }
            Token::Clause(clause) => Some(Expr::Clause(clause)),
            Token::Close | Token::And | Token::Or => None,
        }
    }
}

/// Разбирает строку поиска. Ошибок не бывает: непонятное ищется как обычный текст,
/// пустые и недописанные условия (`rating:`) и лишние скобки пропускаются. None — без условий.
pub fn parse(input: &str) -> Option<Expr> {
    let mut parser = Parser {
        tokens: tokenize(input),
        pos: 0,
    };
    let mut items = Vec::new();
    while parser.pos < parser.tokens.len() {
        items.extend(parser.or());
        // Лишняя закрывающая скобка.
        if parser.peek() == Some(&Token::Close) {
            parser.pos += 1;
        }
    }
    Expr::group(items, Expr::And)
}

/// Значение: в кавычках (`""` внутри — кавычка) или до пробела или скобки.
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
            .find(|&k| chars[k].is_whitespace() || chars[k] == '(' || chars[k] == ')')
            .unwrap_or(chars.len());
        (chars[start..end].iter().collect(), end)
    }
}

fn make_term(f: Field, name: &str, raw: &str) -> Option<Term> {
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
        Field::Status => Term::Status(shelves::parse_status(value)?),
        Field::Shelf => Term::Shelf(name_match()),
        Field::Id => {
            let mut ids: Vec<i64> = value
                .split([',', ';', '|'])
                .filter_map(|s| s.trim().parse().ok())
                .filter(|&n: &i64| n > 0)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                return None;
            }
            Term::Ids(ids)
        }
        Field::Rating => {
            let (cmp, n) = rating(if exact { raw.trim() } else { value })?;
            Term::Rating(cmp, n)
        }
        Field::Title => Term::Text {
            field: TextField::Title,
            text: value.to_string(),
        },
        Field::Publisher => Term::Publisher(name_match()),
        Field::Description => Term::Text {
            field: TextField::Description,
            text: value.to_string(),
        },
        Field::Language => Term::Language(value.to_lowercase()),
        Field::Saved => Term::Saved(fold(value)),
        Field::Duplicate => match fold(value).as_str() {
            "true" | "yes" | "да" => Term::Duplicate { title_only: false },
            "title" | "название" => Term::Duplicate { title_only: true },
            _ => return None,
        },
        Field::Custom => Term::Custom {
            label: name.trim_start_matches('#').to_lowercase(),
            value: raw.trim().to_string(),
        },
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

/// Запрос сохранённого поиска по имени (приведённому через fold).
pub type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Глубина подстановки сохранённых поисков друг в друга.
const MAX_SAVED_DEPTH: usize = 8;

/// Строка поиска → условие SQL (таблица книг в запросе называется `b`), без сохранённых поисков.
pub fn filter(query: &str) -> Filter {
    filter_with(query, &|_| None, &[])
}

/// Строка поиска → условие SQL; `saved` даёт запросы сохранённых поисков.
pub fn filter_with(query: &str, saved: Lookup<'_>, columns: &[CustomColumn]) -> Filter {
    let mut compiler = Compiler {
        saved,
        columns,
        stack: Vec::new(),
    };
    let parts = match parse(query) {
        None => Vec::new(),
        // Условия верхнего уровня — отдельными частями WHERE (к ним добавляется курсор).
        Some(Expr::And(items)) => compiler.and_parts(&items),
        Some(expr) => compiler.sql(&expr).into_iter().collect(),
    };
    let mut filter = Filter::default();
    for (sql, params) in parts {
        filter.conditions.push(sql);
        filter.params.extend(params);
    }
    filter
}

/// Часть условия со своими параметрами.
type Part = (String, Vec<Value>);

struct Compiler<'a> {
    saved: Lookup<'a>,
    /// Свои столбцы (для `#имя:`).
    columns: &'a [CustomColumn],
    /// Сохранённые поиски, которые сейчас подставляются (защита от циклов).
    stack: Vec<String>,
}

fn join(parts: Vec<Part>, op: &str) -> Part {
    let mut sql = Vec::with_capacity(parts.len());
    let mut params = Vec::new();
    for (s, p) in parts {
        sql.push(s);
        params.extend(p);
    }
    (format!("({})", sql.join(op)), params)
}

impl Compiler<'_> {
    /// Части группы «и»: все положительные текстовые условия — один запрос к полнотекстовому индексу.
    fn and_parts(&mut self, items: &[Expr]) -> Vec<Part> {
        let is_text = |e: &Expr| {
            matches!(
                e,
                Expr::Clause(Clause {
                    negated: false,
                    term: Term::Text { .. }
                })
            )
        };
        let positive: Vec<String> = items
            .iter()
            .filter_map(|e| match e {
                Expr::Clause(Clause {
                    negated: false,
                    term: Term::Text { field, text },
                }) => fts_query(*field, text),
                _ => None,
            })
            .collect();
        let mut parts = Vec::new();
        if !positive.is_empty() {
            parts.push((
                "+b.id IN (SELECT rowid FROM books_fts WHERE books_fts MATCH ?)".to_string(),
                vec![Value::Text(positive.join(" AND "))],
            ));
        }
        for item in items.iter().filter(|e| !is_text(e)) {
            parts.extend(self.sql(item));
        }
        parts
    }

    /// Условие выражения; None — подходят все книги.
    fn sql(&mut self, expr: &Expr) -> Option<Part> {
        match expr {
            Expr::Clause(clause) => self.clause(clause),
            Expr::And(items) => {
                let mut parts = self.and_parts(items);
                match parts.len() {
                    0 => None,
                    1 => parts.pop(),
                    _ => Some(join(parts, " AND ")),
                }
            }
            Expr::Or(items) => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    // Ветка без условий подходит ко всем книгам — и всё «или» тоже.
                    parts.push(self.sql(item)?);
                }
                Some(join(parts, " OR "))
            }
            Expr::Not(inner) => Some(match self.sql(inner) {
                Some((sql, params)) => (format!("NOT ({sql})"), params),
                None => ("0".into(), Vec::new()),
            }),
        }
    }

    fn clause(&mut self, clause: &Clause) -> Option<Part> {
        let not = if clause.negated { "NOT " } else { "" };
        match &clause.term {
            Term::Text { field, text } => {
                let query = fts_query(*field, text)?;
                Some((
                    format!("+b.id {not}IN (SELECT rowid FROM books_fts WHERE books_fts MATCH ?)"),
                    vec![Value::Text(query)],
                ))
            }
            Term::Saved(name) => Some(self.saved(name, clause.negated)),
            Term::Custom { label, value } => Some(self.custom(label, value, clause.negated)),
            term => {
                let mut params = Vec::new();
                let sql = condition(term, clause.negated, &mut params);
                Some((sql, params))
            }
        }
    }

    /// Свой столбец: подзапрос книг по его типу. Неизвестный столбец или значение не того
    /// вида — ни одной книги.
    fn custom(&self, label: &str, value: &str, negated: bool) -> Part {
        let nothing = || (if negated { "1" } else { "0" }.to_string(), Vec::new());
        let Some(column) = self.columns.iter().find(|c| c.label == label) else {
            return nothing();
        };
        let Some((sql, params)) = custom::condition(column, value) else {
            return nothing();
        };
        let not = if negated { "NOT " } else { "" };
        (format!("+b.id {not}IN ({sql})"), params)
    }

    /// Сохранённый поиск: его запрос в скобках. Неизвестный или зациклившийся — ни одной книги.
    fn saved(&mut self, name: &str, negated: bool) -> Part {
        let nothing = || (if negated { "1" } else { "0" }.to_string(), Vec::new());
        if self.stack.iter().any(|n| n == name) || self.stack.len() >= MAX_SAVED_DEPTH {
            return nothing();
        }
        let Some(query) = (self.saved)(name) else {
            return nothing();
        };
        self.stack.push(name.to_string());
        let part = parse(&query).and_then(|expr| self.sql(&expr));
        self.stack.pop();
        match (part, negated) {
            (Some((sql, params)), false) => (format!("({sql})"), params),
            (Some((sql, params)), true) => (format!("NOT ({sql})"), params),
            (None, false) => ("1".into(), Vec::new()),
            (None, true) => ("0".into(), Vec::new()),
        }
    }
}

/// Запрос FTS5: фраза по началу слов в нужных столбцах. None — если в тексте нет ни буквы, ни цифры.
fn fts_query(field: TextField, text: &str) -> Option<String> {
    if !text.chars().any(char::is_alphanumeric) {
        return None;
    }
    let columns = match field {
        TextField::Any => "title authors series tags",
        TextField::Title => "title",
        TextField::Description => "description",
    };
    Some(format!(
        "{{{columns}}} : \"{}\" *",
        text.replace('"', "\"\"")
    ))
}

pub(crate) fn like_pattern(value: &str) -> String {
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

/// Условие для нетекстового поля: «id книги в подзапросе». Подзапрос считается один раз, а `+`
/// не даёт SQLite начинать с него (перебирать найденные книги по одной и потом сортировать —
/// тысячи чтений строк вразброс): список идёт по индексу сортировки и сверяется с подзапросом.
/// Отрицание (NOT IN) работает и для книг без серии или тегов. Справочник (авторы, теги, серии)
/// фильтруется первым: он маленький.
fn condition(term: &Term, negated: bool, params: &mut Vec<Value>) -> String {
    let not = if negated { "NOT " } else { "" };
    let books = |sql: &str| format!("+b.id {not}IN ({sql})");
    match term {
        Term::Author(m) => {
            let c = name_condition("a.key", m, params);
            books(&format!(
                "SELECT ba.book_id FROM book_authors ba WHERE ba.author_id IN (SELECT a.id FROM authors a WHERE {c})"
            ))
        }
        Term::Tag(m) => {
            let c = name_condition("t.sort", m, params);
            books(&format!(
                "SELECT bt.book_id FROM book_tags bt WHERE bt.tag_id IN (SELECT t.id FROM tags t WHERE {c})"
            ))
        }
        Term::Series(m) => {
            let c = name_condition("s.sort", m, params);
            books(&format!(
                "SELECT sb.id FROM books sb WHERE sb.series_id IN (SELECT s.id FROM series s WHERE {c})"
            ))
        }
        Term::Publisher(m) => {
            let c = name_condition("pb.publisher_key", m, params);
            books(&format!("SELECT pb.id FROM books pb WHERE {c}"))
        }
        Term::Format(code) => {
            params.push(Value::Text(code.clone()));
            books("SELECT f.book_id FROM formats f WHERE f.format = ?")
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
            books(&format!(
                "SELECT rb.id FROM books rb WHERE rb.rating {op} ?"
            ))
        }
        Term::Language(code) => {
            params.push(Value::Text(format!("{}%", code.replace(['%', '_'], ""))));
            books("SELECT lb.id FROM books lb WHERE lower(coalesce(lb.language, '')) LIKE ?")
        }
        Term::Duplicate { title_only } => {
            let key = if *title_only {
                "sort_title"
            } else {
                "dedup_key"
            };
            books(&format!(
                "SELECT d.id FROM books d WHERE d.{key} IN
                   (SELECT {key} FROM books GROUP BY {key} HAVING count(*) > 1)"
            ))
        }
        Term::Status(StatusFilter::Any) => {
            books("SELECT sb.id FROM books sb WHERE sb.read_status > 0")
        }
        Term::Status(StatusFilter::Is(status)) => {
            params.push(Value::Integer(status.code()));
            books("SELECT sb.id FROM books sb WHERE sb.read_status = ?")
        }
        Term::Shelf(m) => {
            let c = name_condition("sh.sort", m, params);
            books(&format!(
                "SELECT bs.book_id FROM book_shelves bs WHERE bs.shelf_id IN (SELECT sh.id FROM shelves sh WHERE {c})"
            ))
        }
        // Числа уже разобраны: в запрос вставляются как есть.
        Term::Ids(ids) => books(&ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")),
        Term::Isbn(digits) => {
            params.push(Value::Text(like_pattern(digits)));
            books("SELECT ib.id FROM books ib WHERE coalesce(ib.isbn, '') LIKE ? ESCAPE '\\'")
        }
        Term::Text { .. } | Term::Saved(_) | Term::Custom { .. } => {
            unreachable!("текст и сохранённые поиски разбирает Compiler")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Expr {
        Expr::Clause(Clause {
            negated: false,
            term: Term::Text {
                field: TextField::Any,
                text: t.into(),
            },
        })
    }

    fn term(negated: bool, term: Term) -> Expr {
        Expr::Clause(Clause { negated, term })
    }

    #[test]
    fn parses_words_phrases_and_fields() {
        let expr =
            parse(r#"война "и мир" author:толст tag:"=Русская классика" -format:pdf rating:>=4"#);
        assert_eq!(
            expr,
            Some(Expr::And(vec![
                text("война"),
                text("и мир"),
                term(false, Term::Author(Match::Contains("толст".into()))),
                term(false, Term::Tag(Match::Exact("русская классика".into()))),
                term(true, Term::Format("PDF".into())),
                term(false, Term::Rating(Cmp::Ge, 4)),
            ]))
        );
    }

    #[test]
    fn russian_field_names_and_quotes_inside_values() {
        let Some(Expr::And(items)) = parse(r#"автор:"=Лев Толстой" серия:маяк тег:"a ""b""""#)
        else {
            panic!("ожидалось «и»");
        };
        assert_eq!(
            items[0],
            term(false, Term::Author(Match::Exact("лев толстой".into())))
        );
        assert_eq!(
            items[1],
            term(false, Term::Series(Match::Contains("маяк".into())))
        );
        assert_eq!(
            items[2],
            term(false, Term::Tag(Match::Contains(r#"a "b""#.into())))
        );
    }

    #[test]
    fn unknown_fields_and_unfinished_terms_are_text_or_skipped() {
        assert_eq!(parse("foo:bar"), Some(text("foo:bar")));
        assert_eq!(parse("rating: author:"), None);
        assert_eq!(parse("rating:9"), None);
        assert_eq!(parse("-"), Some(text("-")));
        assert_eq!(parse("   "), None);
        assert_eq!(parse("()"), None);
        assert_eq!(parse("or and not"), None);
    }

    #[test]
    fn operators_precedence_and_parentheses() {
        let a = || term(false, Term::Tag(Match::Contains("a".into())));
        let b = || term(false, Term::Tag(Match::Contains("b".into())));
        let c = || term(false, Term::Tag(Match::Contains("c".into())));
        assert_eq!(
            parse("tag:a or tag:b tag:c"),
            Some(Expr::Or(vec![a(), Expr::And(vec![b(), c()])]))
        );
        assert_eq!(
            parse("(tag:a OR tag:b) and tag:c"),
            Some(Expr::And(vec![Expr::Or(vec![a(), b()]), c()]))
        );
        assert_eq!(
            parse("not tag:a -(tag:b or tag:c)"),
            Some(Expr::And(vec![
                Expr::Not(Box::new(a())),
                Expr::Not(Box::new(Expr::Or(vec![b(), c()]))),
            ]))
        );
        // Незакрытая и лишняя скобки не мешают.
        assert_eq!(parse("(tag:a or tag:b"), Some(Expr::Or(vec![a(), b()])));
        assert_eq!(parse("tag:a) tag:b"), Some(Expr::And(vec![a(), b()])));
        // Скобка обрывает значение без кавычек; слова-связки в кавычках — обычный текст.
        assert_eq!(parse("(tag:a)"), Some(a()));
        assert_eq!(parse(r#""or""#), Some(text("or")));
    }

    #[test]
    fn ids() {
        assert_eq!(
            parse("id:12,3;12|7"),
            Some(term(false, Term::Ids(vec![3, 7, 12])))
        );
        assert_eq!(parse("-id:5"), Some(term(true, Term::Ids(vec![5]))));
        assert_eq!(parse("id:abc"), None);
        let f = filter("id:2,1");
        assert_eq!(f.conditions, vec!["+b.id IN (1,2)".to_string()]);
    }

    #[test]
    fn status_and_shelves() {
        use super::shelves::ReadStatus;
        assert_eq!(
            parse("статус:прочитано -shelf:\"=Отпуск\""),
            Some(Expr::And(vec![
                term(false, Term::Status(StatusFilter::Is(ReadStatus::Read))),
                term(true, Term::Shelf(Match::Exact("отпуск".into()))),
            ]))
        );
        assert_eq!(parse("status:скоро"), None);
        let f = filter("status:true полка:море");
        assert_eq!(f.conditions.len(), 2);
        assert!(
            f.conditions[0].contains("read_status > 0"),
            "{}",
            f.conditions[0]
        );
        assert_eq!(f.params, vec![Value::Text("%море%".into())]);
    }

    #[test]
    fn formats_have_aliases() {
        assert_eq!(
            parse("format:fb2.zip"),
            Some(term(false, Term::Format("FBZ".into())))
        );
        assert_eq!(
            parse("формат:Epub"),
            Some(term(false, Term::Format("EPUB".into())))
        );
    }

    #[test]
    fn compiles_text_into_single_fts_query() {
        let f = filter("война мир -наполеон");
        assert_eq!(f.conditions.len(), 2);
        assert_eq!(
            f.params[0],
            Value::Text(r#"{title authors series tags} : "война" * AND {title authors series tags} : "мир" *"#.into())
        );
        assert!(f.conditions[1].starts_with("+b.id NOT IN"));
    }

    #[test]
    fn compiles_or_and_not_with_params_in_order() {
        let f = filter("(tag:a or rating:5) not format:pdf");
        assert_eq!(f.conditions.len(), 2);
        assert!(f.conditions[0].contains(" OR "), "{}", f.conditions[0]);
        assert!(f.conditions[1].starts_with("NOT ("), "{}", f.conditions[1]);
        assert_eq!(
            f.params,
            vec![
                Value::Text("%a%".into()),
                Value::Integer(5),
                Value::Text("PDF".into())
            ]
        );
        // Ветка «или» без условий — подходят все книги.
        assert!(filter("tag:a or —").conditions.is_empty());
    }

    #[test]
    fn expands_saved_searches_and_stops_cycles() {
        let saved = |name: &str| match name {
            "фантастика" => Some("tag:фантаст or tag:фэнтези".to_string()),
            "цикл" => Some("search:цикл tag:x".to_string()),
            _ => None,
        };
        let f = filter_with("поиск:Фантастика rating:5", &saved, &[]);
        assert_eq!(f.conditions.len(), 2);
        assert!(
            f.conditions[0].starts_with("((+b.id IN"),
            "{}",
            f.conditions[0]
        );
        assert_eq!(f.params.len(), 3);
        let negated = filter_with("-search:фантастика", &saved, &[]);
        assert!(negated.conditions[0].starts_with("NOT ("));
        // Неизвестный — ни одной книги; цикл обрывается.
        assert_eq!(filter_with("search:нет", &saved, &[]).conditions, vec!["0"]);
        let cycle = filter_with("search:цикл", &saved, &[]);
        assert!(cycle.conditions[0].contains('0'), "{:?}", cycle.conditions);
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
