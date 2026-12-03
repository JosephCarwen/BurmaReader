//! Помощники для quick-xml.

use quick_xml::XmlVersion;
use quick_xml::events::{BytesRef, BytesStart};

/// Локальное имя элемента без префикса пространства имён.
pub fn local_name(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_string()
}

/// Значение атрибута по локальному имени (`opf:role` → `role`).
pub fn attr(e: &BytesStart<'_>, local: &str) -> Option<String> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .find(|a| a.key.local_name().as_ref() == local)
        .and_then(|a| {
            a.normalized_value(XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// Ссылка на сущность внутри текста (`&amp;`, `&#1041;`).
pub fn push_ref(out: &mut String, r: &BytesRef<'_>) {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        out.push(c);
        return;
    }
    match &**r {
        "lt" => out.push('<'),
        "gt" => out.push('>'),
        "amp" => out.push('&'),
        "apos" => out.push('\''),
        "quot" => out.push('"'),
        "nbsp" => out.push('\u{a0}'),
        other => {
            out.push('&');
            out.push_str(other);
            out.push(';');
        }
    }
}

/// Байты XML → строка: BOM, объявленная кодировка (часто windows-1251 в FB2), иначе UTF-8.
pub fn decode(bytes: &[u8]) -> String {
    decode_detect(bytes).0
}

/// Как `decode`, и ещё кодировка, которой записан файл (`None` — объявлен UTF-8 или ничего,
/// а байты не UTF-8: прочитаны как windows-1251).
pub(super) fn decode_detect(bytes: &[u8]) -> (String, Option<&'static encoding_rs::Encoding>) {
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let text = encoding.decode_without_bom_handling(&bytes[bom_len..]).0;
        return (text.into_owned(), Some(encoding));
    }
    let head = &bytes[..bytes.len().min(256)];
    let declared = declared_encoding(head)
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()));
    let encoding = declared.unwrap_or(encoding_rs::UTF_8);
    if encoding == encoding_rs::UTF_8 {
        match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_string(), Some(encoding)),
            // Неверный UTF-8 в русских книгах — почти всегда windows-1251 без объявления.
            Err(_) => {
                let text = encoding_rs::WINDOWS_1251
                    .decode_without_bom_handling(bytes)
                    .0;
                (text.into_owned(), None)
            }
        }
    } else {
        let text = encoding.decode_without_bom_handling(bytes).0;
        (text.into_owned(), Some(encoding))
    }
}

pub(super) fn declared_encoding(head: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(head);
    let decl_end = head.find("?>")?;
    let decl = &head[..decl_end];
    let pos = decl.find("encoding")?;
    let rest = decl[pos + "encoding".len()..]
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    Some(value[..value.find(quote)?].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_declared_windows_1251() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251
            .encode("<?xml version='1.0' encoding='windows-1251'?><a>Привет</a>");
        assert!(decode(&bytes).contains("Привет"));
    }

    #[test]
    fn falls_back_to_1251_on_invalid_utf8() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("<a>Ёжик</a>");
        assert_eq!(decode(&bytes), "<a>Ёжик</a>");
    }

    #[test]
    fn strips_utf8_bom() {
        assert_eq!(decode(b"\xEF\xBB\xBF<a/>"), "<a/>");
    }
}
