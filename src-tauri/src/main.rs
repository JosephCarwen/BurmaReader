// В release-сборке не открываем консольное окно на Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    burmareader_lib::mark_process_start();
    burmareader_lib::run();
}
