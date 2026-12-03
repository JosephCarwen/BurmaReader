//! Страница для браузера телефона: новые книги, «Читаю», все книги, поиск и скачивание файлов.

use std::fmt::Write as _;

use super::files::book_href;
use super::http::{Request, Response, encode_param};
use super::opds::{load_books, page_param};
use super::{Context, Labels, esc, fill};
use crate::error::Result;
use crate::library::Library;
use crate::library::queries::{self, Sort, SortColumn};

/// Книг на странице.
const PAGE: u32 = 50;

const STYLE: &str = "
:root{color-scheme:light dark;--bg:#fff;--fg:#1f2328;--muted:#656d76;--line:#d8dee4;--accent:#0969da}
@media (prefers-color-scheme:dark){:root{--bg:#1e1f22;--fg:#e6e6e6;--muted:#9da0a6;--line:#393b40;--accent:#5aa2ff}}
*{box-sizing:border-box}
body{margin:0;font:16px/1.4 system-ui,-apple-system,'Segoe UI',Roboto,sans-serif;background:var(--bg);color:var(--fg)}
a{color:var(--accent);text-decoration:none}
header{position:sticky;top:0;z-index:1;background:var(--bg);border-bottom:1px solid var(--line);padding:8px 12px}
form{display:flex;gap:8px}
input{flex:1;min-width:0;font:inherit;padding:8px 10px;border:1px solid var(--line);border-radius:6px;background:transparent;color:inherit}
button{font:inherit;padding:8px 14px;border:0;border-radius:6px;background:var(--accent);color:#fff}
nav{margin-top:8px;display:flex;gap:16px;flex-wrap:wrap}
nav a.on{color:var(--fg);font-weight:600}
main{padding:0 12px 16px;max-width:900px;margin:0 auto}
.count,.muted{color:var(--muted)}
.count{margin:10px 0 4px}
ul{list-style:none;margin:0;padding:0}
li{display:flex;gap:12px;padding:10px 0;border-bottom:1px solid var(--line)}
.cover{width:60px;height:90px;object-fit:cover;flex:none;border-radius:3px;background:var(--line)}
.title{font-weight:600}
.muted{font-size:14px}
.formats a{display:inline-block;margin:6px 8px 0 0;padding:3px 10px;border:1px solid var(--line);border-radius:14px;font-size:14px}
.pages{display:flex;justify-content:space-between;align-items:center;gap:12px;margin-top:14px}
";

pub(super) fn page(
    ctx: &Context,
    lib: &Library,
    labels: &Labels,
    req: &Request,
) -> Result<Option<Response>> {
    let query = req
        .param("q")
        .map(|q| q.trim().to_string())
        .unwrap_or_default();
    let by_title = query.is_empty() && req.param("sort").as_deref() == Some("title");
    let page = page_param(req);
    let offset = (page - 1) * PAGE;
    let (total, books) = ctx.with_conn(lib, |conn| {
        let sort = if query.is_empty() && !by_title {
            Sort {
                column: SortColumn::Added,
                descending: true,
            }
        } else {
            Sort::default()
        };
        let total = if query.is_empty() {
            queries::count_books(conn)?
        } else {
            queries::count_matching(conn, &query)?
        };
        let ids = queries::book_ids(conn, sort, &query, offset, PAGE)?;
        Ok((total, load_books(conn, &ids, false)?))
    })?;
    let href = |page: u32| {
        let mut params = Vec::new();
        if !query.is_empty() {
            params.push(format!("q={}", encode_param(&query)));
        }
        if by_title {
            params.push("sort=title".to_string());
        }
        if page > 1 {
            params.push(format!("page={page}"));
        }
        if params.is_empty() {
            "/".to_string()
        } else {
            format!("/?{}", params.join("&"))
        }
    };

    let mut html = String::with_capacity(32 * 1024);
    let _ = write!(
        html,
        "<!doctype html>\n<html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style></head><body>\n<header><form action=\"/\" method=\"get\">\
         <input type=\"search\" name=\"q\" value=\"{}\" placeholder=\"{}\"><button>{}</button></form>\n<nav>",
        esc(&labels.language),
        esc(&labels.catalog),
        esc(&query),
        esc(&labels.search_placeholder),
        esc(&labels.search_button)
    );
    let reading_query = "status:reading";
    for (link, label, on) in [
        (
            "/".to_string(),
            &labels.new_books,
            query.is_empty() && !by_title,
        ),
        (
            format!("/?q={}", encode_param(reading_query)),
            &labels.reading,
            query == reading_query,
        ),
        ("/?sort=title".to_string(), &labels.all_books, by_title),
    ] {
        let class = if on { " class=\"on\"" } else { "" };
        let _ = write!(html, "<a href=\"{}\"{class}>{}</a>", esc(&link), esc(label));
    }
    html.push_str("</nav></header>\n<main>\n");
    let count = if query.is_empty() || query == reading_query {
        fill(&labels.books_count, &[("count", &total.to_string())])
    } else {
        format!(
            "{} · {}",
            fill(&labels.search_results, &[("query", &query)]),
            fill(&labels.books_count, &[("count", &total.to_string())])
        )
    };
    let _ = writeln!(html, "<p class=\"count\">{}</p>", esc(&count));
    if books.is_empty() {
        let _ = writeln!(html, "<p class=\"muted\">{}</p>", esc(&labels.nothing));
    }
    html.push_str("<ul>\n");
    for b in &books {
        html.push_str("<li>");
        match &b.cover {
            Some((version, _)) => {
                let _ = write!(
                    html,
                    "<img class=\"cover\" src=\"/thumb/{}?v={version}\" alt=\"\" loading=\"lazy\">",
                    b.id
                );
            }
            None => html.push_str("<div class=\"cover\"></div>"),
        }
        let _ = write!(html, "<div><div class=\"title\">{}</div>", esc(&b.title));
        if !b.authors.is_empty() {
            html.push_str("<div>");
            for (i, (_, name)) in b.authors.iter().enumerate() {
                if i > 0 {
                    html.push_str(", ");
                }
                filter_link(&mut html, "author", name);
            }
            html.push_str("</div>");
        }
        if let (Some(series), Some(line)) = (&b.series, b.series_line()) {
            html.push_str("<div class=\"muted\">");
            filter_link(&mut html, "series", series);
            html.push_str(&esc(&line[series.len()..]));
            html.push_str("</div>");
        }
        html.push_str("<div class=\"formats\">");
        for (format, file, _) in &b.formats {
            let _ = write!(
                html,
                "<a href=\"{}\">{}</a>",
                esc(&book_href(b.id, *format, file)),
                format.code()
            );
        }
        html.push_str("</div></div></li>\n");
    }
    html.push_str("</ul>\n");
    let pages = (u32::try_from(total).unwrap_or(u32::MAX))
        .div_ceil(PAGE)
        .max(1);
    if pages > 1 {
        html.push_str("<div class=\"pages\">");
        if page > 1 {
            let _ = write!(
                html,
                "<a href=\"{}\">{}</a>",
                esc(&href(page - 1)),
                esc(&labels.previous)
            );
        } else {
            html.push_str("<span></span>");
        }
        let current = fill(
            &labels.page,
            &[("page", &page.to_string()), ("pages", &pages.to_string())],
        );
        let _ = write!(html, "<span class=\"muted\">{}</span>", esc(&current));
        if page < pages {
            let _ = write!(
                html,
                "<a href=\"{}\">{}</a>",
                esc(&href(page + 1)),
                esc(&labels.next)
            );
        } else {
            html.push_str("<span></span>");
        }
        html.push_str("</div>\n");
    }
    html.push_str("</main></body></html>\n");
    Ok(Some(
        Response::bytes(200, "text/html; charset=utf-8", html.into_bytes())
            .header("Cache-Control", "no-store"),
    ))
}

/// Имя автора или серии — ссылка на поиск книг с ним (поле:"=имя").
fn filter_link(html: &mut String, field: &str, name: &str) {
    if name.contains('"') {
        html.push_str(&esc(name));
        return;
    }
    let query = format!("{field}:\"={name}\"");
    let _ = write!(
        html,
        "<a href=\"/?q={}\">{}</a>",
        esc(&encode_param(&query)),
        esc(name)
    );
}
