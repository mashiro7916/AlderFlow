#![windows_subsystem = "windows"]
mod archive;
mod history;
mod integration;
mod language;
mod media_compare;
mod model;
mod shell;
mod space;
mod storage;
mod ui;
mod update;
mod video_decode;

fn main() {
    let startup = integration::timing::process_entry();
    if !update::handle_startup() {
        integration::main_entry(startup);
    }
}
