//! Шрифты Windows для списка шрифтов читалки: семейства системной коллекции DirectWrite.

/// Имена семейств шрифтов по алфавиту (без учёта регистра), без повторов. Имя — английское (en-us),
/// если оно есть: по нему CSS находит шрифт при любом языке Windows.
#[cfg(windows)]
pub fn system_families() -> Vec<String> {
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    };
    use windows::core::{BOOL, w};

    let mut names = Vec::new();
    // SAFETY: вызовы DirectWrite с проверкой каждого результата; буфер имени — длины, которую
    // вернул GetStringLength, плюс завершающий ноль.
    unsafe {
        let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else {
            return names;
        };
        let mut collection: Option<IDWriteFontCollection> = None;
        if factory
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return names;
        }
        let Some(collection) = collection else {
            return names;
        };
        for i in 0..collection.GetFontFamilyCount() {
            let Ok(family) = collection.GetFontFamily(i) else {
                continue;
            };
            let Ok(localized) = family.GetFamilyNames() else {
                continue;
            };
            let mut index = 0;
            let mut exists = BOOL(0);
            if localized
                .FindLocaleName(w!("en-us"), &mut index, &mut exists)
                .is_err()
                || !exists.as_bool()
            {
                index = 0;
            }
            let Ok(len) = localized.GetStringLength(index) else {
                continue;
            };
            let mut buffer = vec![0u16; len as usize + 1];
            if localized.GetString(index, &mut buffer).is_ok() {
                names.push(String::from_utf16_lossy(&buffer[..len as usize]));
            }
        }
    }
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup();
    names
}

#[cfg(not(windows))]
pub fn system_families() -> Vec<String> {
    Vec::new()
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn lists_system_fonts() {
        let names = super::system_families();
        assert!(names.iter().any(|name| name == "Segoe UI"), "{names:?}");
        assert!(
            names
                .windows(2)
                .all(|pair| pair[0].to_lowercase() <= pair[1].to_lowercase())
        );
    }
}
