//! Ядро BurmaReader.

mod activity;
mod backup;
pub mod book_files;
mod commands;
mod config;
mod context_menu;
pub mod convert;
pub mod covers;
pub mod device;
pub mod dict;
pub mod error;
mod fonts;
pub mod formats;
pub mod import;
pub mod jobs;
pub mod library;
mod memory;
pub mod network;
pub mod online;
pub mod open_with;
#[cfg(windows)]
mod pdf_render;
mod protocol;
pub mod reader;
pub mod server;
mod state;
pub mod text;
pub mod time;
mod update;
pub mod watch;
mod window;

use tauri::Manager;

pub use window::mark_process_start;

use crate::state::AppState;

pub fn run() {
    tauri::Builder::default()
        // Первым: второй запуск (книга из Проводника) передаёт аргументы уже открытой программе.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            let files = open_with::book_args(&args, std::path::Path::new(&cwd));
            if files.is_empty() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            } else {
                open_with::open_files(app, files);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("cover", protocol::cover)
        .register_asynchronous_uri_scheme_protocol("book", protocol::book)
        .invoke_handler(tauri::generate_handler![
            window::frontend_ready,
            window::set_ui_theme,
            window::report_ui_stats,
            commands::library_info,
            commands::list_books,
            commands::book_ids,
            commands::book_details,
            commands::filter_tree,
            commands::searches,
            commands::save_search,
            commands::remove_search,
            commands::set_virtual_library,
            commands::catalog_items,
            commands::rename_catalog_item,
            commands::remove_catalog_item,
            commands::set_author_sort,
            commands::create_shelf,
            commands::book_marks,
            commands::custom_columns,
            commands::create_custom_column,
            commands::update_custom_column,
            commands::remove_custom_column,
            commands::replace_preview,
            commands::replace_in_books,
            commands::add_format,
            commands::remove_format,
            commands::cover_from_book,
            commands::trim_cover,
            commands::set_cover_bytes,
            commands::merge_books,
            commands::folder_template,
            commands::set_folder_template,
            commands::check_library,
            commands::fix_library,
            commands::trash_extra,
            commands::export_books,
            commands::export_csv,
            commands::import_books,
            commands::cancel_import,
            commands::delete_books,
            commands::update_book,
            commands::update_books,
            commands::convert_books,
            commands::jobs,
            commands::cancel_job,
            commands::set_cover,
            commands::remove_cover,
            commands::switch_library,
            reader::open_reader,
            reader::replace_reader,
            open_with::add_external_book,
            update::update_status,
            update::check_update,
            update::install_update,
            update::update_check_enabled,
            update::set_update_check,
            reader::reader_ready,
            reader::set_reader_look,
            reader::reader_book,
            reader::save_reading_progress,
            reader::save_reading_session,
            reader::set_reading_status,
            reader::system_fonts,
            commands::reading_stats,
            commands::moon_preview,
            commands::moon_import,
            reader::add_bookmark,
            reader::remove_bookmark,
            reader::add_highlight,
            reader::update_highlight,
            reader::remove_highlight,
            reader::resolve_imported,
            reader::export_highlights,
            reader::choose_image_path,
            reader::save_image,
            dict::service::dictionaries,
            dict::service::set_dictionaries_folder,
            dict::service::rescan_dictionaries,
            dict::service::set_dictionary_enabled,
            dict::service::move_dictionary,
            dict::service::lookup_word,
            watch::watch_settings,
            watch::count_watch_files,
            watch::add_watch_folder,
            watch::remove_watch_folder,
            watch::set_watch_delete,
            server::service::server_status,
            server::service::server_addresses,
            server::service::set_server_settings,
            server::service::start_server,
            online::online_search,
            online::online_close,
            online::online_settings,
            online::set_online_settings,
            commands::online_cover_apply,
            device::devices,
            device::device_folders,
            device::set_device_target,
            device::send_to_device,
            device::device_options,
            device::set_device_options,
        ])
        .on_window_event(|window, event| {
            memory::on_window_event(window, event);
            reader::on_window_event(window, event);
        })
        .setup(|app| {
            app.manage(AppState::new(app.handle())?);
            // База открывается параллельно с запуском WebView2 и не задерживает показ окна.
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("open-library".into())
                .spawn(move || handle.state::<AppState>().open_startup_library())?;
            window::spawn_show_fallback(app);
            let args: Vec<String> = std::env::args().collect();
            let cwd = std::env::current_dir().unwrap_or_default();
            let files = open_with::book_args(&args, &cwd);
            if !files.is_empty() {
                open_with::open_files(app.handle(), files);
            }
            backup::spawn(app.handle().clone())?;
            watch::spawn(app.handle().clone())?;
            update::spawn(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("не удалось запустить BurmaReader");
}
